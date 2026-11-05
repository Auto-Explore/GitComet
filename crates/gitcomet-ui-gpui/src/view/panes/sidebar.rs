mod contributions;
mod details;
mod dock;
mod header;
pub(in crate::view) mod hidden_sections;
mod keyboard;
pub(in crate::view) mod section_preferences;
pub(in crate::view) use dock::{SidebarDockConfig, SidebarTabSet};

pub(in crate::view) struct SidebarHeaderChanged;

impl gpui::EventEmitter<SidebarHeaderChanged> for SidebarPaneView {}
use super::super::branch_sidebar::{BranchSection, BranchSidebarRow, SidebarSection};
use super::super::caches::BranchSidebarFingerprint;
use super::super::file_icons;
use super::super::preferences::SidebarPreferences;
use super::super::sidebar_presentation::{SidebarPresentation, SidebarPresentationCache};
use super::super::*;
use crate::kit::interaction::{self as controls, ControlInteractionExt as _};
use crate::kit::variable_height_list::{VariableHeightListDecoration, variable_height_list};
use crate::view::gitcomet_view_requests::{RootRequest, RootRequests as _};
use gitcomet_core::domain::{FileEntry, FileEntryKind, LogScope};
use gitcomet_state::history_filter::HistoryFilterMsg;
use gitcomet_state::model::{Loadable, RepoLoadEpoch, SidebarDataRequest, SidebarMode};
use gitcomet_state::msg::Msg;
use rustc_hash::{FxHashSet, FxHasher};
use std::cell::Cell;
use std::collections::{BTreeMap, BTreeSet};
use std::hash::{Hash, Hasher};
use std::path::PathBuf;
use std::rc::Rc;
use std::sync::Arc;

use crate::kit::TextInput;
use crate::kit::{TextInputChrome, TextInputOptions};
use crate::view::components::InteractiveRowExt as _;
use gitcomet_core::text_search::{TextSearchMatcher, TextSearchOptions};
pub(in crate::view) mod explorer_operations;
pub(in crate::view) use explorer_operations::ExplorerAction;
mod file_browser_status;
use file_browser_status::FileBrowserStatusCache;
// File rows borrow the branch tree's row height: one rhythm for both lists.
use crate::view::rows::sidebar::{
    sidebar_details_gap, sidebar_details_line_height, sidebar_list_row_height,
    sidebar_list_row_height_px, sidebar_section_height,
};

type FileBrowserRowsCache = std::cell::RefCell<
    Option<(
        (RepoId, u64, TextSearchOptions, u64, bool),
        Rc<[FileBrowserVisibleRow]>,
    )>,
>;
type ExplorerCutCache = std::cell::RefCell<Option<(u64, Option<Rc<[PathBuf]>>)>>;

type FileSearchMatcherCache =
    std::cell::RefCell<Option<(String, TextSearchOptions, Rc<Vec<TextSearchMatcher>>)>>;

/// One row of the file explorer list.
///
/// Most rows are tree entries, but the list is prefixed by a pinned section for
/// files the editor is holding unsaved buffers for — those files are the ones
/// the user is in the middle of something with, and hunting for them in a tree
/// they may have collapsed is the opposite of what that moment needs.
///
/// The pinned rows are a *separate* section rather than tree entries hoisted to
/// the top: a tree row carries a depth and a parent, and a file lifted out of
/// its folder has neither.
#[derive(Clone, Debug)]
enum FileBrowserVisibleRow {
    NameEntry {
        depth: usize,
    },
    /// Header of the unsaved-edits section. Click toggles the section.
    FileSetHeader {
        count: usize,
    },
    /// A file with an unsaved editor buffer, shown by its full repo-relative
    /// path since it is out of its folder here.
    FileSetFile {
        path: Arc<PathBuf>,
        open: gitcomet_extension_api::HostedAction,
    },
    Entry {
        entry_index: usize,
        depth: usize,
        is_directory: bool,
        is_expanded: bool,
    },
}

impl FileBrowserVisibleRow {
    /// The tree entry this row points at, or `None` for the pinned section.
    ///
    /// Every index-space walk over the row list has to go through this: the
    /// pinned rows share the list with the tree but not its index space, and a
    /// position computed as if they did lands on the wrong file.
    fn entry_index(&self) -> Option<usize> {
        match self {
            Self::Entry { entry_index, .. } => Some(*entry_index),
            _ => None,
        }
    }
}

/// Storage key for the unsaved-edits section's collapsed state, in the same map
/// the branch tree's sections use.
const FILE_BROWSER_UNSAVED_SECTION_KEY: &str = "file_browser:unsaved_edits";

/// How long a queued reveal may wait for the expanded rows it needs. Generous
/// enough for the store round trip, short enough that a request the user has
/// moved on from never fires.
const FILE_BROWSER_REVEAL_MAX_WAIT: std::time::Duration = std::time::Duration::from_secs(2);

/// The checked-out local branch and its tip, but only once both pieces of
/// sidebar data agree. A detached `HEAD` and a branch list that has not landed
/// yet deliberately leave the locate action disabled.
fn active_local_branch_target(repo: &RepoState) -> Option<(&str, &CommitId)> {
    let branch = repo.current_local_branch()?;
    Some((&branch.name, &branch.target))
}

/// Expand the Local section and every possible slash-group on the path to a
/// branch. Including the full branch name matters when a ref is both a leaf and
/// a group (`feature` alongside `feature/one`); for an ordinary leaf its key is
/// simply absent and this is a no-op.
fn expand_local_branch_path(collapsed_items: &mut BTreeSet<String>, branch_name: &str) -> bool {
    let mut changed = branch_sidebar::unfold_section(
        collapsed_items,
        branch_sidebar::local_section_storage_key(),
    );
    let mut expand = |key: &str| {
        if branch_sidebar::is_collapsed(collapsed_items, key) {
            branch_sidebar::set_collapse_state(collapsed_items, key, false);
            changed = true;
        }
    };

    let mut group_path = String::new();
    for segment in branch_name.split('/') {
        if !group_path.is_empty() {
            group_path.push('/');
        }
        group_path.push_str(segment);
        expand(&branch_sidebar::local_group_storage_key(&group_path));
    }
    changed
}

/// Prefer the branch's row in the Local tree over a duplicate in the Pinned
/// section, which is emitted earlier in the presentation.
fn local_branch_home_row_index(rows: &[BranchSidebarRow], branch_name: &str) -> Option<usize> {
    rows.iter().rposition(|row| {
        matches!(
            row,
            BranchSidebarRow::Branch {
                name,
                section: BranchSection::Local,
                ..
            } if name.as_ref() == branch_name
        )
    })
}

fn file_browser_row_label_color(theme: AppTheme, selected: bool) -> gpui::Rgba {
    if selected {
        selected_branch_label_color(theme)
    } else {
        theme.colors.foreground.primary
    }
}

/// A section of the sidebar that gets its own icon in the collapsed rail and,
/// when clicked, opens in a floating popover without expanding the sidebar.
#[derive(Clone, Debug, Eq, PartialEq)]
pub(in crate::view) enum CollapsedSidebarSection {
    Builtin(SidebarSection),
    Files,
    /// A section an extension contributes, by its header's key
    /// (`section:extension:…`): the one name that outlives a provider's
    /// rebuild, which renumbers the sections.
    Contributed(SharedString),
}

/// One icon of the collapsed rail.
#[derive(Clone, Debug, Eq, PartialEq)]
pub(in crate::view) struct CollapsedSidebarItem {
    pub(in crate::view) section: CollapsedSidebarSection,
    pub(in crate::view) icon: SharedString,
    pub(in crate::view) title: SharedString,
    /// The icon's element id and debug selector.
    pub(in crate::view) element_id: SharedString,
}

impl SidebarSection {
    /// Whether the branch list shows this section for `repo`. The git-annex
    /// section exists only where annex is in use.
    pub(in crate::view) fn is_available(self, repo: Option<&RepoState>) -> bool {
        match self {
            Self::Annex => repo.is_some_and(repo_uses_annex),
            Self::Worktrees
            | Self::Local
            | Self::Remote
            | Self::Submodules
            | Self::Stashes
            | Self::Tags => true,
        }
    }

    /// The section's rail icon.
    fn rail_item(self) -> CollapsedSidebarItem {
        let (icon, title, element_id) = match self {
            Self::Local => (
                "icons/computer.svg",
                "Local Branches",
                "collapsed_sidebar_icon_local",
            ),
            Self::Remote => (
                "icons/cloud.svg",
                "Remote Branches",
                "collapsed_sidebar_icon_remote",
            ),
            Self::Worktrees => (
                "icons/git_worktree.svg",
                "Worktrees",
                "collapsed_sidebar_icon_worktrees",
            ),
            Self::Submodules => (
                crate::view::icons::SUBMODULE_ICON_PATH,
                "Submodules",
                "collapsed_sidebar_icon_submodules",
            ),
            Self::Annex => (
                "icons/disk.svg",
                "git-annex",
                "collapsed_sidebar_icon_annex",
            ),
            Self::Stashes => (
                super::super::icons::STASH_ICON_PATH,
                "Stashes",
                "collapsed_sidebar_icon_stashes",
            ),
            Self::Tags => ("icons/tag.svg", "Tags", "collapsed_sidebar_icon_tags"),
        };
        CollapsedSidebarItem {
            section: CollapsedSidebarSection::Builtin(self),
            icon: icon.into(),
            title: title.into(),
            element_id: element_id.into(),
        }
    }

    /// The section's own menu. Ask [`SidebarPaneView::section_header_menu`]
    /// instead: it also knows the contributed sections, by their titles.
    fn menu(self, repo_id: RepoId) -> (SharedString, PopoverKind) {
        let (invoker, kind): (String, PopoverKind) = match self {
            Self::Local => (
                format!("branch_section_menu_{}_local", repo_id.0),
                PopoverKind::BranchSectionMenu {
                    repo_id,
                    section: BranchSection::Local,
                },
            ),
            Self::Remote => (
                format!("branch_section_menu_{}_remote", repo_id.0),
                PopoverKind::BranchSectionMenu {
                    repo_id,
                    section: BranchSection::Remote,
                },
            ),
            Self::Worktrees => (
                format!("worktrees_section_menu_{}", repo_id.0),
                PopoverKind::worktree(repo_id, WorktreePopoverKind::SectionMenu),
            ),
            Self::Submodules => (
                format!("submodules_section_menu_{}", repo_id.0),
                PopoverKind::submodule(repo_id, SubmodulePopoverKind::SectionMenu),
            ),
            Self::Annex => (
                format!("annex_section_menu_{}", repo_id.0),
                PopoverKind::annex(repo_id, AnnexPopoverKind::SectionMenu),
            ),
            Self::Stashes => (
                format!("stash_section_menu_{}", repo_id.0),
                PopoverKind::StashSectionMenu { repo_id },
            ),
            Self::Tags => (
                format!("tags_section_menu_{}", repo_id.0),
                PopoverKind::TagSectionMenu { repo_id },
            ),
        };
        (invoker.into(), kind)
    }
}

impl CollapsedSidebarSection {
    /// A built-in section's rail icon, or Files'. A contributed section's
    /// comes from its extension, so it has none here.
    fn builtin_item(&self) -> Option<CollapsedSidebarItem> {
        match self {
            Self::Builtin(section) => Some(section.rail_item()),
            Self::Files => Some(CollapsedSidebarItem {
                section: Self::Files,
                icon: "icons/file.svg".into(),
                title: "Files".into(),
                element_id: "collapsed_sidebar_icon_files".into(),
            }),
            Self::Contributed(_) => None,
        }
    }

    /// The built-in section the extension API names, if this is one.
    fn builtin_section(&self) -> Option<gitcomet_extension_api::BuiltinSection> {
        match self {
            Self::Builtin(section) => Some(section.builtin()),
            Self::Files | Self::Contributed(_) => None,
        }
    }

    /// A built-in section's own menu, or Files' settings. Ask
    /// [`SidebarPaneView::section_header_menu`] instead: it also knows the
    /// contributed sections, by their titles.
    fn builtin_menu(&self, repo_id: RepoId) -> Option<(SharedString, PopoverKind)> {
        match self {
            Self::Builtin(section) => Some(section.menu(repo_id)),
            Self::Files => Some((
                format!("explorer_settings_menu_{}", repo_id.0).into(),
                PopoverKind::ExplorerSettingsMenu { repo_id },
            )),
            Self::Contributed(_) => None,
        }
    }

    /// The key of this section's header in the branch list, which scopes the
    /// rail's popover to the section's rows.
    fn storage_key(&self) -> Option<&str> {
        match self {
            Self::Builtin(section) => Some(section.storage_key()),
            Self::Files => None,
            Self::Contributed(key) => Some(key.as_ref()),
        }
    }
}

/// Extension tabs after Branches and Files for the active repository, as
/// the window routes them.
#[derive(Clone)]
pub(in crate::view) struct SidebarExtensionTabs {
    /// Each listed tab's position among the registered ones, and its title.
    pub(in crate::view) tabs: Vec<(usize, SharedString, Option<SharedString>)>,
    pub(in crate::view) selected: Option<usize>,
    pub(in crate::view) host_tabs: bool,
    /// The selected tab's view, once built.
    pub(in crate::view) view: Option<gpui::AnyView>,
}

impl SidebarExtensionTabs {
    /// The selected tab, when its view is there to show.
    fn showing(&self) -> Option<usize> {
        self.selected.filter(|_| self.view.is_some())
    }

    fn same(&self, other: &Self) -> bool {
        self.host_tabs == other.host_tabs
            && self.tabs == other.tabs
            && self.selected == other.selected
            && self.view.as_ref().map(gpui::AnyView::entity_id)
                == other.view.as_ref().map(gpui::AnyView::entity_id)
    }
}

/// A visible-row list and the indices of its rows the file search matches.
type FileSearchMatchRows = (Rc<[FileBrowserVisibleRow]>, Rc<[usize]>);

struct ClickedWorktree {
    repo_id: RepoId,
    path: PathBuf,
    tip: Option<CommitId>,
}

impl ClickedWorktree {
    fn source_changed(&self, previous: &AppState, next: &AppState) -> bool {
        if next.active_repo != Some(self.repo_id) {
            return false;
        }
        let source = |state: &AppState| {
            let listing = state
                .repos
                .iter()
                .find(|repo| repo.id == self.repo_id)
                .map(|repo| (repo.lifetime(), repo.worktrees_rev));
            let tab = state
                .repos
                .iter()
                .find(|repo| repo.spec.workdir == self.path && !repo.is_backend_parked())
                .map(|repo| {
                    (
                        repo.id,
                        repo.lifetime(),
                        repo.head_branch_rev,
                        repo.branches_rev,
                        repo.detached_head_commit.clone(),
                    )
                });
            (listing, tab)
        };
        previous.active_repo != next.active_repo || source(previous) != source(next)
    }
}

pub(in super::super) struct SidebarPaneView {
    /// The tabs and sections the dock layout gives this pane.
    dock: SidebarDockConfig,
    /// Tabs contributed after Branches and Files; `None` without any.
    extension_tabs: Option<SidebarExtensionTabs>,
    file_history: Option<(
        Entity<panes::file_history::FileHistoryPaneView>,
        gpui::Subscription,
    )>,
    pub(in crate::view) file_history_selected: bool,
    explorer_focus: gpui::FocusHandle,
    /// Input events can arrive before the store publishes the preceding click.
    explorer_pending_focus: Option<(RepoId, PathBuf)>,
    explorer_name_input: Entity<TextInput>,
    explorer_name_edit: Option<explorer_operations::NameEdit>,
    /// Cut paths mirrored from the clipboard, keyed on
    /// `clipboard::files_revision`. The row builder used to read the platform
    /// clipboard itself, which on Linux/X11 is a synchronous selection transfer
    /// -- once per prepaint, and gpui re-renders on every mouse move during a
    /// drag.
    explorer_cut_cache: ExplorerCutCache,
    explorer_drop_target: Option<PathBuf>,
    explorer_drop_region: std::cell::RefCell<Option<explorer_operations::DropRegion>>,
    explorer_drag_repo: Option<RepoId>,
    /// The row that claimed `explorer_drop_target`. Rows are not one-to-one
    /// with destinations, so only this identifies the claimant.
    explorer_drop_row: Option<PathBuf>,
    explorer_hover_task: Option<gpui::Task<()>>,
    explorer_scroll_task: Option<gpui::Task<()>>,
    explorer_empty_bounds: Rc<Cell<Option<gpui::Bounds<Pixels>>>>,
    contributions: Option<contributions::SidebarContributions>,
    pub(in super::super) store: Arc<AppStore>,
    state: Arc<AppState>,
    active_repo_index: ActiveRepoIndex,
    pub(in crate::view) sidebar_focus: gpui::FocusHandle,
    keyboard_row: Option<keyboard::Cursor>,
    _ui_model_subscription: gpui::Subscription,
    pub(in crate::view) selected_lanes: Entity<crate::view::lane_colors::SelectedLaneColors>,
    documents: crate::view::documents::buffers::DocumentOwner,
    _documents_subscription: gpui::Subscription,
    // Only one surface is mounted at a time. Park the other handle when
    // switching between the expanded tree and a rail popover.
    branches_scroll: UniformListScrollHandle,
    inactive_branches_scroll: UniformListScrollHandle,
    sticky_context: Option<sticky::StickyContext>,
    sidebar_selection_cache: Option<sticky::SelectionCache>,
    pending_sidebar_navigation: Option<sticky::NavigationTarget>,
    sidebar_scroll_animation: Option<sticky::ScrollAnimation>,
    expanded_branches_visible: bool,
    file_browser_scroll: UniformListScrollHandle,
    file_browser_search_input: Entity<TextInput>,
    _search_input_subscription: gpui::Subscription,
    /// Live filter for the branch sidebar (Local/Remote/pinned sections). The
    /// input entity owns the text; `branch_filter_query` mirrors it for the row
    /// builder, kept in sync by `_branch_filter_subscription`.
    branch_filter_input: Entity<TextInput>,
    pub(in super::super) branch_filter_query: String,
    _branch_filter_subscription: gpui::Subscription,
    branch_search_open: bool,
    pub(in crate::view) file_search_open: bool,
    branch_search_options: TextSearchOptions,
    /// Each search bar's own layout: its width tier and overflow menu.
    file_search_bar: Rc<components::QuickSearchState>,
    branch_search_bar: Rc<components::QuickSearchState>,
    /// The multi-line file query grows to three lines, then scrolls.
    file_search_scroll: ScrollHandle,
    /// The row (in the branch presentation) the last ↑/↓ step landed on;
    /// cleared whenever the query or options change.
    branch_search_cursor: Option<search::SteppedMatch>,
    file_matchers_cache: FileSearchMatcherCache,
    /// The visible rows that match the file search, by their row index.
    file_match_count_cache: std::cell::RefCell<Option<FileSearchMatchRows>>,
    section_locator_cache: std::cell::RefCell<Option<search::SectionLocatorCache>>,
    sidebar_presentation_cache: SidebarPresentationCache,
    /// The active repository's branch colours.
    branch_lane_colors: crate::view::lane_colors::BranchLaneColorsCache,
    path_display_cache: std::cell::RefCell<path_display::PathDisplayCache>,
    // Folds use the shared layout path. The pin menu still looks up pins by checkout.
    sidebar_collapsed_items_by_repo: BTreeMap<std::path::PathBuf, BTreeSet<String>>,
    sidebar_pinned_branches_by_repo: BTreeMap<std::path::PathBuf, BTreeSet<String>>,
    /// Hidden sections and the built-in sections' order; a global preference.
    sidebar_preferences: SidebarPreferences,
    root_view: WeakEntity<GitCometView>,
    pub(in crate::view) tooltip_host: WeakEntity<TooltipHost>,
    notify_fingerprint: SidebarNotifyFingerprint,
    last_sidebar_request: Option<(RepoId, RepoLoadEpoch, SidebarDataRequest)>,
    pub(in super::super) active_context_menu_invoker: Option<SharedString>,
    selected_branch: Option<SelectedBranch>,
    clicked_worktree: Option<ClickedWorktree>,
    item_selection: Option<details::ItemSelection>,
    /// The day a tag's age falls on is read in this timezone.
    pub(in super::super) timezone: date_time::Timezone,
    /// How an item's details write a full date.
    pub(in crate::view) date_time_format: date_time::DateTimeFormat,
    pub(in crate::view) show_timezone: bool,
    /// The item rows whose details are open, per repository.
    pub(in crate::view) open_details: crate::view::sidebar_details::OpenDetails,
    worktree_summary_cache: WorktreeSummaryCache,
    // A branch can appear in several pinned groups and as an individual pin.
    // Keep the clicked copy's stable row key; None selects the tree copy.
    selected_branch_pin_key: Option<SharedString>,
    file_search_options: TextSearchOptions,
    file_browser_rows_cache: FileBrowserRowsCache,
    file_search_folds: file_browser_view::FileSearchFolds,
    file_browser_status_cache: std::cell::RefCell<FileBrowserStatusCache>,
    /// When set (and the sidebar is collapsed), this pane renders only the given
    /// section as popover content instead of the full sidebar. The root view
    /// syncs this to its `sidebar_collapsed_popover` before embedding the pane.
    pub(in crate::view) collapsed_popover_section: Option<CollapsedSidebarSection>,
    /// A file the explorer has been asked to scroll to, held until the store
    /// snapshot with its folders expanded arrives.
    pending_file_browser_reveal: Option<std::path::PathBuf>,
    /// When the request was made. Bounded so an unresolvable reveal expires
    /// instead of firing at some unrelated later moment.
    pending_file_browser_reveal_at: Option<std::time::Instant>,
    #[cfg(any(test, feature = "benchmarks"))]
    pub(in crate::view) render_count: usize,
    #[cfg(any(test, feature = "benchmarks"))]
    pub(in crate::view) rendered_rows: usize,
}

#[derive(Clone, Debug, Eq, PartialEq)]
struct SidebarNotifyFingerprint {
    sidebar_mode: SidebarMode,
    active_repo_id: Option<RepoId>,
    repository_mode: Option<gitcomet_core::domain::RepositoryMode>,
    repo_fingerprint: Option<BranchSidebarFingerprint>,
    open_repo_workdirs_count: usize,
    open_repo_workdirs_hash: u64,
    active_worktree_badges_count: usize,
    active_worktree_badges_hash: u64,
    file_browser_rev: u64,
    /// The file the main pane has open. The tree highlights it, so the sidebar
    /// has to repaint when it changes — nothing else in this fingerprint moves
    /// when the user opens a different file.
    diff_target_rev: u64,
    /// The focused refs. The sidebar draws them in the accent colour, gives
    /// every branch and tag row an eye toggle and puts a banner above the branch list,
    /// and none of that is part of the cached row data — it is all computed at
    /// render time — so the pane has to be told to repaint when the set
    /// changes. Hashed because this fingerprint is `Copy`.
    history_focus_hash: u64,
    status_revs: (u64, u64),
    selected_commit: Option<CommitId>,
    /// A selected worktree changes row selects that worktree's rows.
    worktree_selection_rev: u64,
    /// Worktree rows show their uncommitted change counts.
    worktree_dirty_rev: u64,
    worktrees_in_flight: u32,
    worktree_removals: Vec<PathBuf>,
}

impl SidebarNotifyFingerprint {
    #[cfg(test)]
    fn from_state(state: &AppState) -> Self {
        Self::from_state_with_cache(
            state,
            ActiveRepoIndex::default().get(state),
            &mut SidebarPresentationCache::default(),
        )
    }

    fn from_state_with_cache(
        state: &AppState,
        repo: Option<&RepoState>,
        cache: &mut SidebarPresentationCache,
    ) -> Self {
        let active_repo_id = state.active_repo;
        let repo_fingerprint = repo.map(BranchSidebarFingerprint::from_repo);
        let (open_repo_workdirs_count, open_repo_workdirs_hash) =
            open_repo_workdirs_fingerprint(state);
        let (active_worktree_badges_count, active_worktree_badges_hash) =
            cache.active_worktree_badges_fingerprint(repo, &state.repos);
        let file_browser_rev = repo.map(|r| r.file_browser.file_browser_rev).unwrap_or(0);
        let diff_target_rev = repo.map(|r| r.diff_state.diff_target_rev).unwrap_or(0);
        let status_revs = repo
            .map(|r| (r.worktree_status_cache_rev(), r.staged_status_cache_rev()))
            .unwrap_or_default();
        let history_focus_hash = repo
            .map(|r| {
                let mut hasher = FxHasher::default();
                r.history_state.history_focus.hash(&mut hasher);
                hasher.finish()
            })
            .unwrap_or(0);
        Self {
            sidebar_mode: state.sidebar_mode,
            active_repo_id,
            repository_mode: repo.and_then(|repo| repo.repository_mode),
            repo_fingerprint,
            open_repo_workdirs_count,
            open_repo_workdirs_hash,
            active_worktree_badges_count,
            active_worktree_badges_hash,
            file_browser_rev,
            diff_target_rev,
            history_focus_hash,
            status_revs,
            selected_commit: repo.and_then(|repo| repo.history_state.selected_commit.clone()),
            worktree_selection_rev: repo
                .map_or(0, |repo| repo.history_state.worktree_selection_rev),
            worktree_dirty_rev: repo.map_or(0, |repo| repo.worktree_dirty_rev),
            worktrees_in_flight: repo.map_or(0, |repo| repo.worktrees_in_flight),
            worktree_removals: state
                .worktree_removals
                .running()
                .map(|removal| removal.path.clone())
                .collect(),
        }
    }
}

impl SidebarPaneView {
    fn on_ui_model_changed(&mut self, model: Entity<AppUiModel>, cx: &mut gpui::Context<Self>) {
        let next = Arc::clone(&model.read(cx).state);
        let next_fingerprint = SidebarNotifyFingerprint::from_state_with_cache(
            &next,
            self.active_repo_index.get(&next),
            &mut self.sidebar_presentation_cache,
        );
        let head_changed = self
            .clicked_worktree
            .as_ref()
            .is_some_and(|clicked| clicked.source_changed(&self.state, &next));
        let should_notify = next_fingerprint != self.notify_fingerprint || head_changed;
        let repo_changed =
            self.notify_fingerprint.active_repo_id != next_fingerprint.active_repo_id;

        if repo_changed
            || self.item_selection.as_ref().is_some_and(|item| {
                self.active_repo()
                    .zip(self.active_repo_index.get(&next))
                    .is_none_or(|(before, after)| !item.retains_selection(before, after))
            })
        {
            self.item_selection = None;
        }
        self.notify_fingerprint = next_fingerprint;
        if self.state.sidebar_mode != next.sidebar_mode {
            self.sidebar_scroll_animation = None;
            self.pending_sidebar_navigation = None;
        }
        if !self.file_search_folds.is_empty()
            && (repo_changed
                || self
                    .active_repo()
                    .zip(self.active_repo_index.get(&next))
                    .is_none_or(|(before, after)| {
                        before.file_browser.search_query != after.file_browser.search_query
                            || before.file_browser.source != after.file_browser.source
                    }))
        {
            self.file_search_folds = Default::default();
        }
        self.sync_shared_sidebar_preferences(&next, cx);
        self.state = next;
        if head_changed && let Some(mut clicked) = self.clicked_worktree.take() {
            clicked.tip = self.worktree_head(&clicked.path);
            self.clicked_worktree = Some(clicked);
        }
        if self
            .explorer_pending_focus
            .as_ref()
            .is_some_and(|(id, path)| {
                self.active_repo_id() != Some(*id)
                    || self.active_repo().is_some_and(|repo| {
                        repo.file_browser.selection.focused.as_ref() == Some(path)
                    })
            })
        {
            self.explorer_pending_focus = None;
        }
        if selected_remote_branch_is_missing(&self.state, self.selected_branch.as_ref()) {
            self.selected_branch = None;
            self.selected_branch_pin_key = None;
        }
        self.dispatch_sidebar_data_request_if_needed(cx);

        // Reflect the newly-active repo's stored search query in the input.
        // Guarded by repo change so it never fights per-keystroke edits.
        if repo_changed {
            self.keyboard_row = None;
            self.branch_search_cursor = None;
            self.sidebar_presentation_cache.clear_search_folds();
            self.sticky_context = None;
            self.pending_sidebar_navigation = None;
            self.sidebar_scroll_animation = None;
            self.branches_scroll
                .scroll_to_item_strict(0, gpui::ScrollStrategy::Top);
            self.inactive_branches_scroll
                .scroll_to_item_strict(0, gpui::ScrollStrategy::Top);
            self.sync_search_input_with_state(cx);
        }

        if should_notify {
            cx.notify();
        }
    }

    pub(in super::super) fn new(
        store: Arc<AppStore>,
        ui_model: Entity<AppUiModel>,
        sidebar_collapsed_items_by_repo: BTreeMap<std::path::PathBuf, BTreeSet<String>>,
        sidebar_pinned_branches_by_repo: BTreeMap<std::path::PathBuf, BTreeSet<String>>,
        root_view: WeakEntity<GitCometView>,
        tooltip_host: WeakEntity<TooltipHost>,
        cx: &mut gpui::Context<Self>,
    ) -> Self {
        let state = Arc::clone(&ui_model.read(cx).state);
        let sidebar_preferences = ui_model.read(cx).preferences.sidebar.clone();
        let appearance = &ui_model.read(cx).preferences.appearance;
        let (timezone, date_time_format, show_timezone) = (
            appearance.timezone,
            appearance.date_time_format,
            appearance.show_timezone,
        );
        let documents = ui_model.read(cx).documents.clone();
        let documents_subscription = cx.observe(documents.changes(), |_, _, cx| cx.notify());
        let mut sidebar_presentation_cache = SidebarPresentationCache::default();
        let initial_fingerprint = SidebarNotifyFingerprint::from_state_with_cache(
            &state,
            ui_model.read(cx).active_repo_index.get(&state),
            &mut sidebar_presentation_cache,
        );
        let subscription = cx.observe(&ui_model, Self::on_ui_model_changed);

        let search_colors =
            |theme: AppTheme| (theme.colors.sidebar.foreground, theme.colors.sidebar.muted);
        let file_search_scroll = ScrollHandle::new();
        let file_browser_search_input = cx.new(|cx| {
            let mut input = TextInput::new(
                TextInputOptions {
                    placeholder: "Search files".into(),
                    chrome: TextInputChrome::None,
                    multiline: true,
                    ..Default::default()
                },
                cx,
            )
            .with_text_colors(search_colors);
            input.set_vertical_scroll_handle(Some(file_search_scroll.clone()));
            input.set_line_height(
                Some(ui_scale::design_px_from_percent(
                    search::FILE_SEARCH_LINE_HEIGHT_PX,
                    ui_scale::current(cx).percent,
                )),
                cx,
            );
            input
        });
        let store_for_search = Arc::clone(&store);
        let search_input_subscription = cx.subscribe(
            &file_browser_search_input,
            move |this, input, _: &crate::kit::TextInputChanged, cx| {
                // The TextInput entity owns its text (uncontrolled). We only read
                // the typed value and mirror it into app state for filtering — we
                // never write back into the input on a keystroke, which would reset
                // the cursor and flicker between the old and new value.
                let text = input.read(cx).text().to_string();
                if let Some(repo) = this.active_repo()
                    && repo.file_browser.search_query != text
                {
                    let repo_id = repo.id;
                    store_for_search.dispatch(Msg::SetFileBrowserSearch {
                        repo_id,
                        query: text,
                    });
                }
                cx.notify();
            },
        );

        let branch_filter_input = cx.new(|cx| {
            TextInput::new(
                TextInputOptions {
                    placeholder: "Search branches".into(),
                    chrome: TextInputChrome::None,
                    ..Default::default()
                },
                cx,
            )
            .with_text_colors(search_colors)
        });
        let branch_filter_subscription = cx.subscribe(
            &branch_filter_input,
            move |this, input, _: &crate::kit::TextInputChanged, cx| {
                // The input owns its text (uncontrolled); mirror it into the
                // local query used by the row builder, never writing back.
                let text = input.read(cx).text().to_string();
                if this.branch_filter_query != text {
                    this.branch_search_cursor = None;
                    this.sticky_context = None;
                    this.pending_sidebar_navigation = None;
                    this.sidebar_scroll_animation = None;
                    this.branch_filter_query = text;
                    this.branches_scroll
                        .scroll_to_item(0, gpui::ScrollStrategy::Top);
                    this.sync_popover_branch_filter(cx);
                    this.dispatch_sidebar_data_request_if_needed(cx);
                    cx.notify();
                }
            },
        );

        let mut this = Self {
            dock: SidebarDockConfig::default(),
            explorer_focus: cx.focus_handle(),
            explorer_pending_focus: None,
            explorer_name_input: cx.new(|cx| {
                TextInput::new(
                    TextInputOptions {
                        placeholder: "Name".into(),
                        chrome: TextInputChrome::None,
                        ..Default::default()
                    },
                    cx,
                )
            }),
            explorer_name_edit: None,
            explorer_cut_cache: std::cell::RefCell::new(None),
            explorer_drop_target: None,
            explorer_drop_region: Default::default(),
            explorer_drag_repo: None,
            explorer_drop_row: None,
            explorer_hover_task: None,
            explorer_scroll_task: None,
            explorer_empty_bounds: Rc::new(Cell::new(None)),
            contributions: contributions::SidebarContributions::new(cx),
            store,
            state,
            active_repo_index: ui_model.read(cx).active_repo_index.clone(),
            sidebar_focus: cx.focus_handle().tab_stop(true),
            keyboard_row: None,
            _ui_model_subscription: subscription,
            selected_lanes: AppUiModel::observe_lane_colors(&ui_model, cx),
            documents,
            _documents_subscription: documents_subscription,
            branches_scroll: UniformListScrollHandle::default(),
            inactive_branches_scroll: UniformListScrollHandle::default(),
            sticky_context: None,
            sidebar_selection_cache: None,
            pending_sidebar_navigation: None,
            sidebar_scroll_animation: None,
            expanded_branches_visible: false,
            file_browser_scroll: UniformListScrollHandle::default(),
            file_browser_search_input,
            _search_input_subscription: search_input_subscription,
            branch_filter_input,
            branch_filter_query: String::new(),
            _branch_filter_subscription: branch_filter_subscription,
            branch_search_open: false,
            file_search_open: false,
            branch_search_options: TextSearchOptions::default(),
            file_search_bar: components::QuickSearchState::new(),
            branch_search_bar: components::QuickSearchState::new(),
            file_search_scroll,
            branch_search_cursor: None,
            file_matchers_cache: Default::default(),
            file_match_count_cache: Default::default(),
            section_locator_cache: Default::default(),
            sidebar_presentation_cache,
            branch_lane_colors: ui_model.read(cx).branch_lane_colors.clone(),
            path_display_cache: std::cell::RefCell::new(path_display::PathDisplayCache::default()),
            sidebar_collapsed_items_by_repo,
            sidebar_pinned_branches_by_repo,
            sidebar_preferences,
            extension_tabs: None,
            file_history: None,
            file_history_selected: false,
            root_view,
            tooltip_host,
            notify_fingerprint: initial_fingerprint,
            last_sidebar_request: None,
            active_context_menu_invoker: None,
            selected_branch: None,
            clicked_worktree: None,
            item_selection: None,
            timezone,
            date_time_format,
            show_timezone,
            open_details: Default::default(),
            worktree_summary_cache: WorktreeSummaryCache::default(),
            selected_branch_pin_key: None,
            file_search_options: TextSearchOptions::default(),
            file_browser_rows_cache: std::cell::RefCell::new(None),
            file_search_folds: Default::default(),
            file_browser_status_cache: Default::default(),
            collapsed_popover_section: None,
            pending_file_browser_reveal: None,
            pending_file_browser_reveal_at: None,
            #[cfg(any(test, feature = "benchmarks"))]
            render_count: 0,
            #[cfg(any(test, feature = "benchmarks"))]
            rendered_rows: 0,
        };
        let initial_state = Arc::clone(&this.state);
        this.state = Arc::new(AppState::default());
        this.sync_shared_sidebar_preferences(&initial_state, cx);
        this.state = initial_state;
        this.dispatch_sidebar_data_request_if_needed(cx);
        // Reflect any already-active repo's stored search query on first mount.
        this.sync_search_input_with_state(cx);
        this
    }

    /// Sync the section this pane should render as collapsed-rail popover content.
    /// Notifies on change: the expanded pane is mounted as a cached view, which
    /// only re-renders when it is marked dirty, so a silent field change could
    /// leave a stale frame on screen.
    pub(in super::super) fn set_collapsed_popover_section(
        &mut self,
        section: Option<CollapsedSidebarSection>,
        cx: &mut gpui::Context<Self>,
    ) {
        if self.collapsed_popover_section == section {
            return;
        }
        if self.collapsed_popover_section.is_some() != section.is_some() {
            std::mem::swap(
                &mut self.branches_scroll,
                &mut self.inactive_branches_scroll,
            );
        }
        self.sidebar_scroll_animation = None;
        self.collapsed_popover_section = section;
        self.dispatch_sidebar_data_request_if_needed(cx);
        self.branch_search_cursor = None;
        self.sticky_context = None;
        if self.collapsed_popover_section.is_some() {
            self.branches_scroll
                .scroll_to_item_strict(0, gpui::ScrollStrategy::Top);
        }
        cx.notify();
    }

    /// Push the active repo's stored search query into the input. Call this only
    /// on active-repo change — calling it per keystroke creates a feedback loop
    /// with the input observer and flickers the typed text.
    fn sync_search_input_with_state(&mut self, cx: &mut gpui::Context<Self>) {
        let query = self
            .active_repo()
            .map(|r| r.file_browser.search_query.clone())
            .unwrap_or_default();
        let input_text = self
            .file_browser_search_input
            .read_with(cx, |i: &TextInput, _cx| i.text().to_string());
        if !query.trim().is_empty() {
            self.file_search_open = true;
        }
        if input_text != query {
            self.file_browser_search_input
                .update(cx, |input: &mut TextInput, cx| {
                    input.set_text(query, cx);
                });
        }
    }

    pub(in super::super) fn set_active_context_menu_invoker(
        &mut self,
        next: Option<SharedString>,
        cx: &mut gpui::Context<Self>,
    ) {
        if self.active_context_menu_invoker == next {
            return;
        }
        self.active_context_menu_invoker = next;
        cx.notify();
    }

    pub(in super::super) fn set_selected_branch(
        &mut self,
        repo_id: RepoId,
        target: BranchMenuTarget,
        pin_key: Option<SharedString>,
        cx: &mut gpui::Context<Self>,
    ) {
        let next = Some(SelectedBranch { repo_id, target });
        let released_click = self.clear_sidebar_click_target();
        let released_item = self.item_selection.take().is_some();
        if self.selected_branch.as_ref() == next.as_ref()
            && self.selected_branch_pin_key == pin_key
            && !released_click
            && !released_item
        {
            return;
        }
        self.selected_branch = next;
        self.selected_branch_pin_key = pin_key;
        self.clicked_worktree = None;
        cx.notify();
    }

    /// Apply the single-click outcome shared by a rendered branch row and any
    /// action that promises to behave like one.
    pub(in super::super) fn select_branch_and_reveal_tip(
        &mut self,
        repo_id: RepoId,
        target: BranchMenuTarget,
        commit_id: CommitId,
        fallback_scope: Option<LogScope>,
        pin_key: Option<SharedString>,
        cx: &mut gpui::Context<Self>,
    ) {
        self.set_selected_branch(repo_id, target.clone(), pin_key, cx);
        self.reveal_branch_commit_in_history(repo_id, target, commit_id, fallback_scope, cx);
        cx.notify();
    }

    pub(in super::super) fn selected_branch(&self) -> Option<&SelectedBranch> {
        self.selected_branch.as_ref()
    }

    pub(in super::super) fn selected_branch_for_row(
        &self,
        pin_key: Option<&SharedString>,
    ) -> Option<&SelectedBranch> {
        self.selected_branch()
            .filter(|_| self.selected_branch_pin_key.as_ref() == pin_key)
    }

    pub(in crate::view) fn selected_worktree_and_tip(&self) -> (Option<PathBuf>, Option<CommitId>) {
        let Some(repo) = self.active_repo() else {
            return (None, None);
        };
        match history_primary_selection(repo) {
            Some(HistoryPrimarySelection::Worktree(path)) => (Some(path), None),
            Some(HistoryPrimarySelection::WorkingTree) => (Some(repo.spec.workdir.clone()), None),
            Some(HistoryPrimarySelection::Commit(commit)) => {
                let path = if repo.history_state.selected_commit.is_none() {
                    (!repo.is_bare()).then(|| repo.spec.workdir.clone())
                } else {
                    self.clicked_worktree
                        .as_ref()
                        .filter(|clicked| {
                            clicked.repo_id == repo.id && clicked.tip.as_ref() == Some(&commit)
                        })
                        .map(|clicked| clicked.path.clone())
                };
                (path, Some(commit))
            }
            None => (None, None),
        }
    }

    /// Remote branch tooltips date each tip from the ref metadata, which reads
    /// every ref's tip and so stays on demand: a remote row asks for it when
    /// the pointer enters, as a picker does when it opens.
    pub(in crate::view) fn request_ref_metadata(&self) {
        let Some(repo) = self.active_repo() else {
            return;
        };
        if matches!(repo.ref_metadata, Loadable::NotLoaded) {
            self.store
                .dispatch(Msg::LoadRefMetadata { repo_id: repo.id });
        }
    }

    /// The colour each of the active repository's branches owns in the log,
    /// known from the branch lists before any commit has loaded.
    pub(in crate::view) fn branch_lane_colors(
        &self,
        selection: &crate::view::lane_colors::LaneSelection,
    ) -> Arc<crate::view::lane_colors::BranchLaneColors> {
        let Some(repo) = self.active_repo_index.get(&self.state) else {
            return Arc::default();
        };
        selection.colors(&self.branch_lane_colors, repo)
    }

    pub(in super::super) fn active_repo_id(&self) -> Option<RepoId> {
        self.state.active_repo
    }

    pub(in super::super) fn active_repo(&self) -> Option<&RepoState> {
        self.active_repo_index.get(&self.state)
    }

    pub(in super::super) fn set_date_settings(
        &mut self,
        format: date_time::DateTimeFormat,
        timezone: date_time::Timezone,
        show_timezone: bool,
        cx: &mut gpui::Context<Self>,
    ) {
        if (self.date_time_format, self.timezone, self.show_timezone)
            != (format, timezone, show_timezone)
        {
            self.date_time_format = format;
            self.timezone = timezone;
            self.show_timezone = show_timezone;
            cx.notify();
        }
    }

    /// Read at render, not carried in the rows, so an activity time or head
    /// that moved alone repaints the row without rebuilding the list.
    pub(in super::super) fn listed_worktree(
        &self,
        path: &std::path::Path,
    ) -> Option<&gitcomet_core::domain::Worktree> {
        self.active_repo()?
            .worktrees
            .ready()?
            .iter()
            .find(|worktree| worktree.path == path)
    }

    pub(in crate::view) fn worktree_head(&self, path: &std::path::Path) -> Option<CommitId> {
        self.open_repo_for_workdir(path)
            .and_then(RepoState::head_commit_id)
            .or_else(|| self.listed_worktree(path)?.head.clone())
    }

    pub(in super::super) fn worktree_change_counts(
        &self,
        path: &std::path::Path,
    ) -> Option<(usize, usize, usize)> {
        let repo = self.active_repo()?;
        if path == repo.spec.workdir {
            return self.worktree_summary_cache.counts(repo);
        }
        let summary = sidebar_details::linked_worktree_summary(repo, path)?;
        Some((summary.added, summary.modified, summary.deleted))
    }

    pub(in crate::view) fn removing_worktree(&self, path: &std::path::Path) -> bool {
        self.notify_fingerprint
            .worktree_removals
            .iter()
            .any(|pending| pending == path)
    }

    pub(in super::super) fn open_repo_for_workdir(
        &self,
        workdir: &std::path::Path,
    ) -> Option<&RepoState> {
        self.state
            .repos
            .iter()
            .find(|r| r.spec.workdir == workdir && !r.is_backend_parked())
    }

    pub(in super::super) fn cached_path_display(&self, path: &std::path::Path) -> SharedString {
        let mut cache = self.path_display_cache.borrow_mut();
        path_display::cached_path_display(&mut cache, path)
    }

    #[cfg(test)]
    pub(in crate::view) fn collapsed_items_for_test(&self) -> BTreeSet<String> {
        self.sidebar_collapsed_items_by_repo
            .values()
            .flat_map(|items| items.iter().cloned())
            .collect()
    }

    #[cfg(test)]
    pub(in crate::view) fn pinned_branches_for_test(&self) -> BTreeSet<String> {
        self.sidebar_pinned_branches_by_repo
            .values()
            .flat_map(|items| items.iter().cloned())
            .collect()
    }

    /// The branch list's content height as last laid out.
    #[cfg(test)]
    pub(in crate::view) fn branch_list_content_height_for_test(&self) -> Option<Pixels> {
        let handle = self.branches_scroll.0.borrow();
        handle.last_item_size.map(|size| size.contents.height)
    }

    #[cfg(test)]
    pub(in crate::view) fn list_scroll_for_test(&self) -> gpui::ScrollHandle {
        if self.collapsed_popover_section == Some(CollapsedSidebarSection::Files) {
            self.file_browser_scroll.0.borrow().base_handle.clone()
        } else {
            self.branches_scroll.0.borrow().base_handle.clone()
        }
    }

    /// Set the pane's mirror of the filter text directly. The real path writes
    /// it from the filter input's subscription, which a headless test has no
    /// way to drive.
    #[cfg(test)]
    pub(in crate::view) fn set_branch_filter_query_for_test(&mut self, query: &str) {
        self.branch_filter_query = query.to_string();
        self.sidebar_presentation_cache = SidebarPresentationCache::default();
    }

    /// Seed the collapse set for the active repo. The real path restores it from
    /// the saved session, which the test harness constructs without.
    #[cfg(test)]
    pub(in crate::view) fn set_collapsed_keys_for_test(&mut self, keys: &[&str]) {
        let Some(repo) = self.active_repo() else {
            return;
        };
        let repo_path = branch_sidebar::layout_path(repo).to_owned();
        self.sidebar_collapsed_items_by_repo.insert(
            repo_path,
            keys.iter().map(|key| (*key).to_string()).collect(),
        );
        self.sidebar_presentation_cache = SidebarPresentationCache::default();
    }

    fn sync_shared_sidebar_preferences(&mut self, next: &AppState, cx: &mut gpui::Context<Self>) {
        let mut changed = false;
        let mut synced_folds = FxHashSet::default();
        for repo in &next.repos {
            let Some(snapshot) = &repo.shared_preferences else {
                continue;
            };
            if self
                .state
                .repos
                .iter()
                .find(|old| old.id == repo.id)
                .and_then(|old| old.shared_preferences.as_ref())
                .is_some_and(|old| old.revision == snapshot.revision && old.key == snapshot.key)
            {
                continue;
            }
            self.sidebar_pinned_branches_by_repo.insert(
                repo.spec.workdir.clone(),
                snapshot.preferences.pinned_items.clone(),
            );
            changed = true;
            // Install each layout once. A newly opened tab can still have
            // the previous snapshot while a local fold is being saved.
            if !synced_folds.insert(&snapshot.key)
                || self
                    .state
                    .repos
                    .iter()
                    .filter_map(|old| old.shared_preferences.as_ref())
                    .any(|old| old.key == snapshot.key && old.revision >= snapshot.revision)
            {
                continue;
            }
            let items = self
                .sidebar_collapsed_items_by_repo
                .entry(branch_sidebar::layout_path(repo).to_owned())
                .or_default();
            items.retain(|key| branch_sidebar::is_top_level_collapse_key(key));
            items.extend(snapshot.preferences.collapsed_items.iter().cloned());
        }
        if changed {
            self.sidebar_presentation_cache.invalidate_tree();
            self.sync_popover_pinned_branches(cx);
        }
    }

    fn publish_sidebar_collapse_changes(&self, repo_id: RepoId, before: &BTreeSet<String>) {
        let Some(repo) = self.state.repos.iter().find(|repo| repo.id == repo_id) else {
            return;
        };
        let empty = BTreeSet::new();
        let after = self
            .sidebar_collapsed_items_by_repo
            .get(branch_sidebar::layout_path(repo))
            .unwrap_or(&empty);
        let persistent = |key: &&String| !branch_sidebar::is_top_level_collapse_key(key);
        let added = after
            .difference(before)
            .filter(persistent)
            .cloned()
            .collect::<BTreeSet<_>>();
        let removed = before
            .difference(after)
            .filter(persistent)
            .cloned()
            .collect::<BTreeSet<_>>();
        if !added.is_empty() || !removed.is_empty() {
            self.store.dispatch(Msg::UpdateRepositoryPreference {
                repo_id,
                update: gitcomet_state::model::RepositoryPreferenceUpdate::CollapseItems {
                    added,
                    removed,
                },
            });
        }
    }

    #[cfg(test)]
    pub(in super::super) fn saved_sidebar_pinned_branches(
        &self,
    ) -> BTreeMap<std::path::PathBuf, BTreeSet<String>> {
        self.sidebar_pinned_branches_by_repo
            .iter()
            .filter(|&(_repo, items)| !items.is_empty())
            .map(|(repo, items)| (repo.clone(), items.clone()))
            .collect()
    }

    pub(in crate::view) fn toggle_sidebar_pin(
        &mut self,
        repo_id: RepoId,
        key: String,
        cx: &mut gpui::Context<Self>,
    ) {
        let Some(repo) = self.state.repos.iter().find(|r| r.id == repo_id) else {
            return;
        };
        let repo_path = repo.spec.workdir.clone();

        let items = self
            .sidebar_pinned_branches_by_repo
            .entry(repo_path.clone())
            .or_default();
        use gitcomet_state::model::RepositoryPreferenceUpdate;
        let update = if let Some(saved) = branch_sidebar::legacy_pin_for_key(repo, items, &key) {
            items.remove(&saved);
            items.remove(&key);
            RepositoryPreferenceUpdate::RemovePins(BTreeSet::from([saved, key]))
        } else {
            let pinned = items.insert(key.clone());
            if !pinned {
                items.remove(&key);
            }
            RepositoryPreferenceUpdate::Pin { key, pinned }
        };
        if items.is_empty() {
            self.sidebar_pinned_branches_by_repo.remove(&repo_path);
        }

        self.sidebar_presentation_cache.invalidate_tree();
        self.store
            .dispatch(Msg::UpdateRepositoryPreference { repo_id, update });
        self.sync_popover_pinned_branches(cx);
        cx.notify();
    }

    /// Drop the pins the section is actually showing, leaving the other
    /// section's pins alone.
    ///
    /// Scoped to the rendered rows, not every key in the section: the menu
    /// labels itself with `PopoverHost::pinned_branch_count`, which skips a
    /// pin the branch filter excludes and one whose branch is gone. Retaining
    /// by section alone would delete pins the user cannot see under a count
    /// that never mentioned them.
    pub(in super::super) fn unpin_all_branches(
        &mut self,
        repo_id: RepoId,
        section: BranchSection,
        cx: &mut gpui::Context<Self>,
    ) {
        let filter = self.branch_filter_query.clone();
        self.unpin_branches_matching(repo_id, section, &filter, cx);
    }

    pub(in crate::view) fn unpin_branches_matching(
        &mut self,
        repo_id: RepoId,
        section: BranchSection,
        filter: &str,
        cx: &mut gpui::Context<Self>,
    ) {
        let Some(repo) = self.state.repos.iter().find(|r| r.id == repo_id) else {
            return;
        };
        let repo_path = repo.spec.workdir.clone();
        let Some(items) = self.sidebar_pinned_branches_by_repo.get_mut(&repo_path) else {
            return;
        };

        let before = items.clone();
        let aliases = branch_sidebar::legacy_remote_pins(repo, items);
        for row in branch_sidebar::matching_pinned_roots(
            repo,
            items,
            &crate::view::sidebar_search::SidebarSearch::new(filter, self.branch_search_options),
        ) {
            if let Some((candidate, key)) = branch_sidebar::pinned_row_storage_key(&row)
                && candidate == section
            {
                items.remove(&key);
                if let Some(saved) = aliases.get(&key) {
                    items.remove(saved);
                }
            }
        }
        if *items == before {
            return;
        }
        let removed = before.difference(items).cloned().collect();
        if items.is_empty() {
            self.sidebar_pinned_branches_by_repo.remove(&repo_path);
        }

        self.sidebar_presentation_cache.invalidate_tree();
        self.store.dispatch(Msg::UpdateRepositoryPreference {
            repo_id,
            update: gitcomet_state::model::RepositoryPreferenceUpdate::RemovePins(removed),
        });
        self.sync_popover_pinned_branches(cx);
        cx.notify();
    }

    /// Mirror the branch filter into the popover host.
    ///
    /// The branch tree is filtered before the group tree is built, so a group
    /// row shows only its matching members. Menus acting on "the branches in
    /// this group" have to see the same filter, or they act on branches that
    /// are not on screen.
    fn sync_popover_branch_filter(&self, cx: &mut gpui::Context<Self>) {
        let query = self.branch_filter_query.clone();
        let options = self.branch_search_options;
        let root_view = self.root_view.clone();
        cx.defer(move |cx| {
            let _ = root_view.request(RootRequest::MirrorBranchFilter { query, options }, None, cx);
        });
    }

    /// Mirror the pinned set into the popover host so the branch context menu
    /// can label its pin entry. Deferred because this runs inside the sidebar
    /// pane's own update, and the toggle itself may have been dispatched from
    /// the popover host (which is then mid-update too).
    fn sync_popover_pinned_branches(&self, cx: &mut gpui::Context<Self>) {
        let pinned = self.sidebar_pinned_branches_by_repo.clone();
        let root_view = self.root_view.clone();
        cx.defer(move |cx| {
            let _ = root_view.request(RootRequest::MirrorPinnedBranches(pinned), None, cx);
        });
    }

    pub(in super::super) fn toggle_active_repo_collapse_key(
        &mut self,
        collapse_key: SharedString,
        cx: &mut gpui::Context<Self>,
    ) {
        self.apply_active_repo_collapse_key(collapse_key, None, cx);
    }

    /// Drive a collapse key to an explicit state instead of flipping it.
    pub(in super::super) fn set_active_repo_collapse_key(
        &mut self,
        collapse_key: SharedString,
        collapsed: bool,
        cx: &mut gpui::Context<Self>,
    ) {
        self.apply_active_repo_collapse_key(collapse_key, Some(collapsed), cx);
    }

    /// Shared body of the two above: `None` flips the key, `Some` drives it.
    fn apply_active_repo_collapse_key(
        &mut self,
        collapse_key: SharedString,
        target: Option<bool>,
        cx: &mut gpui::Context<Self>,
    ) {
        let key = collapse_key.trim();
        if key.is_empty() {
            return;
        }
        self.change_sidebar_folds(
            Some(key),
            |items| match target {
                Some(collapsed) => branch_sidebar::set_collapse_state(items, key, collapsed),
                None => branch_sidebar::toggle_collapse_state(items, key),
            },
            cx,
        );
    }

    fn change_sidebar_folds(
        &mut self,
        single_key: Option<&str>,
        change: impl Fn(&mut BTreeSet<String>),
        cx: &mut gpui::Context<Self>,
    ) {
        let Some(repo) = self.active_repo() else {
            return;
        };
        let filtered = !self.branch_filter_query.trim().is_empty()
            && single_key.is_none_or(|key| {
                key != FILE_BROWSER_UNSAVED_SECTION_KEY
                    && !branch_sidebar::is_top_level_collapse_key(key)
            });
        if !filtered || single_key.is_none() {
            let repo_path = branch_sidebar::layout_path(repo).to_owned();
            let repo_id = repo.id;
            let submodules = branch_sidebar::submodules_section_storage_key();
            let retry_submodules =
                single_key.is_some_and(|key| {
                    key == submodules || key == branch_sidebar::section_fold_storage_key(submodules)
                }) && matches!(repo.submodules, Loadable::NotLoaded | Loadable::Error(_));
            let items = self
                .sidebar_collapsed_items_by_repo
                .entry(repo_path.clone())
                .or_default();
            let before = items.clone();
            change(items);
            let retry_submodules = retry_submodules
                && single_key.is_some_and(|key| !branch_sidebar::is_collapsed(items, key));
            if items.is_empty() {
                self.sidebar_collapsed_items_by_repo.remove(&repo_path);
            }
            self.sidebar_presentation_cache.invalidate_tree();
            self.publish_sidebar_collapse_changes(repo_id, &before);
            if retry_submodules {
                self.store.dispatch(Msg::LoadSubmodules { repo_id });
            }
            self.dispatch_sidebar_data_request_if_needed(cx);
        }
        if filtered {
            self.sidebar_presentation_cache.change_search_folds(change);
            self.branch_search_cursor = None;
        }
        // Explicit expansion changes retain the offset; only data refreshes
        // restore a content anchor. GPUI still clamps a shortened list.
        self.sticky_context = None;
        self.pending_sidebar_navigation = None;
        self.sidebar_scroll_animation = None;
        self.branches_scroll.0.borrow_mut().deferred_scroll_to_item = None;
        cx.notify();
    }

    /// Collapse or expand a branch group together with every group beneath it.
    ///
    /// Branch collapse state is view-owned rather than a store message, so this
    /// is the recursive sibling of [`Self::toggle_active_repo_collapse_key`]
    /// rather than a `Msg`.
    pub(in super::super) fn set_branch_group_collapsed_recursive(
        &mut self,
        section: BranchSection,
        remote: Option<String>,
        path: String,
        collapsed: bool,
        cx: &mut gpui::Context<Self>,
    ) {
        let Some(repo) = self.active_repo() else {
            return;
        };
        let path = path.trim();
        if path.is_empty() && (section != BranchSection::Remote || remote.is_none()) {
            return;
        }

        let group_paths = match section {
            BranchSection::Local => {
                let names = match &repo.branches {
                    Loadable::Ready(branches) => branches,
                    _ => return,
                };
                branch_sidebar::group_paths_at_or_below(
                    path,
                    names.iter().map(|branch| branch.name.as_str()),
                )
            }
            BranchSection::Remote => {
                let Some(remote) = remote.as_deref() else {
                    return;
                };
                let names = match &repo.remote_branches {
                    Loadable::Ready(branches) => branches,
                    _ => return,
                };
                branch_sidebar::group_paths_at_or_below(
                    path,
                    names
                        .iter()
                        .filter(|candidate| candidate.remote == remote)
                        .map(|branch| branch.name.as_str()),
                )
            }
        };

        self.change_sidebar_folds(
            None,
            |items| {
                if path.is_empty() {
                    let key = branch_sidebar::remote_header_storage_key(remote.as_deref().unwrap());
                    branch_sidebar::set_collapse_state(items, &key, collapsed);
                }
                for group_path in &group_paths {
                    let key = match section {
                        BranchSection::Local => branch_sidebar::local_group_storage_key(group_path),
                        BranchSection::Remote => branch_sidebar::remote_group_storage_key(
                            remote.as_deref().unwrap_or_default(),
                            group_path,
                        ),
                    };
                    branch_sidebar::set_collapse_state(items, &key, collapsed);
                }
            },
            cx,
        );
    }

    pub(in crate::view) fn set_expanded_branches_visible(
        &mut self,
        visible: bool,
        cx: &mut gpui::Context<Self>,
    ) {
        self.expanded_branches_visible = visible;
        if !visible {
            self.sidebar_scroll_animation = None;
            self.pending_sidebar_navigation = None;
        }
        self.dispatch_sidebar_data_request_if_needed(cx);
    }

    fn dispatch_sidebar_data_request_if_needed(&mut self, cx: &mut gpui::Context<Self>) {
        let next = self
            .active_repo()
            .map(|repo| (repo.id, repo.load_epoch, self.sidebar_data_needs(repo)));
        // A tab switch can cancel reads even between two snapshots of the
        // same tab, so the epoch counts as well.
        if self.last_sidebar_request == next {
            return;
        }
        self.last_sidebar_request = next;

        // The store keeps one request per repository, so the window sends
        // what all of its sidebar panes need together. Deferred: the window
        // reads every pane, and this one may be inside the window's update.
        let root = self.root_view.clone();
        let store = Arc::clone(&self.store);
        cx.defer(move |cx| {
            let sent = root.update(cx, |root, cx| root.dispatch_sidebar_data_request(cx));
            if sent.is_err()
                && let Some((repo_id, _, request)) = next
            {
                store.dispatch(Msg::EnsureSidebarData { repo_id, request });
            }
        });
    }

    /// What this pane's branch list needs loaded for `repo`. A pane without
    /// a branch list (Files or File History on its own) needs nothing.
    fn sidebar_data_needs(&self, repo: &RepoState) -> SidebarDataRequest {
        if !self.dock.tabs.branches {
            return SidebarDataRequest::default();
        }
        if !matches!(repo.open, Loadable::Ready(())) || self.awaiting_section_overrides(repo) {
            // Wait for this repository's saved folds and section overrides.
            // Worktree badges are independent of section visibility.
            return SidebarDataRequest {
                worktrees: true,
                ..Default::default()
            };
        }
        let empty = BTreeSet::new();
        let collapsed = self
            .sidebar_collapsed_items_by_repo
            .get(branch_sidebar::layout_path(repo))
            .unwrap_or(&empty);
        sidebar_presentation::sidebar_data_request(
            collapsed,
            self.expanded_branches_visible && self.sidebar_mode() == SidebarMode::Branches,
            &self.branch_filter_query,
            self.collapsed_popover_section
                .as_ref()
                .and_then(CollapsedSidebarSection::storage_key),
            |section, key| {
                !self.sidebar_preferences.hidden_sections.contains(key)
                    && !self.section_overridden(section)
            },
        )
    }

    /// What this pane last asked for, for the window to combine with its
    /// other panes' requests.
    pub(in crate::view) fn sidebar_data_request(
        &self,
    ) -> Option<(RepoId, RepoLoadEpoch, SidebarDataRequest)> {
        self.last_sidebar_request
    }

    pub(in super::super) fn branch_sidebar_presentation_cached(
        &mut self,
    ) -> Option<SidebarPresentation> {
        let repo = self.active_repo_index.get(&self.state);
        if let Some(repo) = repo {
            self.open_details.prune(repo, &self.state.repos);
        }
        let presentation = sidebar_presentation::build_sidebar_presentation_with_details(
            &mut self.sidebar_presentation_cache,
            self.state.as_ref(),
            &self.sidebar_collapsed_items_by_repo,
            &self.sidebar_pinned_branches_by_repo,
            &self.sidebar_preferences,
            &self.branch_filter_query,
            self.branch_search_options,
            self.collapsed_popover_section
                .as_ref()
                .and_then(CollapsedSidebarSection::storage_key),
            self.contributions
                .as_ref()
                .map(contributions::SidebarContributions::sections),
            repo.and_then(|repo| self.open_details.input(repo)),
        )?;
        if self.collapsed_popover_section.is_none()
            && let Some(cursor) = &mut self.keyboard_row
            && !cursor.restore(&presentation.row_keys)
        {
            self.keyboard_row = None;
        }
        if let Some(cursor) = &mut self.branch_search_cursor
            && !cursor.restore(&presentation)
        {
            self.branch_search_cursor = None;
        }
        self.update_sticky_context(&presentation);
        Some(presentation)
    }

    /// Shows Branches or Files (`None`) or contributed tab `index`.
    /// Deferred: a tab is clicked inside this pane's update, and the root
    /// updates this pane again as the selection changes.
    fn select_routed_tab(
        &self,
        index: Option<usize>,
        window: &mut Window,
        cx: &mut gpui::Context<Self>,
    ) {
        let root = self.root_view.clone();
        window.defer(cx, move |window, cx| {
            let _ = root.update(cx, |root, cx| {
                root.select_routed_view(
                    crate::view::repository_views::RoutedArea::Sidebar,
                    index,
                    window,
                    cx,
                )
            });
        });
    }

    /// The window's routing of contributed tabs for the active repository.
    pub(in crate::view) fn set_extension_tabs(
        &mut self,
        tabs: Option<SidebarExtensionTabs>,
        cx: &mut gpui::Context<Self>,
    ) {
        let same = match (&self.extension_tabs, &tabs) {
            (Some(current), Some(next)) => current.same(next),
            (None, None) => true,
            _ => false,
        };
        if !same {
            let was_showing = self
                .extension_tabs
                .as_ref()
                .is_some_and(|tabs| tabs.showing().is_some());
            if !was_showing && tabs.as_ref().is_some_and(|tabs| tabs.showing().is_some()) {
                self.file_history_selected = false;
            }
            self.extension_tabs = tabs;
            cx.emit(SidebarHeaderChanged);
            cx.notify();
        }
    }

    pub(in crate::view) fn file_history_pane(
        &self,
    ) -> Option<&Entity<panes::file_history::FileHistoryPaneView>> {
        self.file_history.as_ref().map(|(pane, _)| pane)
    }

    fn visible_file_history(
        &self,
        cx: &gpui::App,
    ) -> Option<&Entity<panes::file_history::FileHistoryPaneView>> {
        self.file_history_pane().filter(|pane| {
            pane.read(cx)
                .target
                .as_ref()
                .is_some_and(|(repo, _)| Some(*repo) == self.active_repo_id())
        })
    }

    fn file_history_shown(&self, cx: &gpui::App) -> bool {
        self.dock_shows_history(cx)
    }

    /// The window's one file history, made on first use. The main pane keeps
    /// it; a pane the layout gives the File History tab shares it.
    pub(in crate::view) fn ensure_file_history(
        &mut self,
        store: Arc<AppStore>,
        ui_model: Entity<AppUiModel>,
        window: &mut Window,
        cx: &mut gpui::Context<Self>,
    ) -> Entity<panes::file_history::FileHistoryPaneView> {
        if let Some(pane) = self.file_history_pane() {
            return pane.clone();
        }
        let init = panes::file_history::FileHistoryPaneInit {
            root_view: self.root_view.clone(),
        };
        let pane = cx.new(|cx| {
            panes::file_history::FileHistoryPaneView::new(store, ui_model, init, window, cx)
        });
        self.share_file_history(&pane, cx);
        pane
    }

    /// Shows `pane` under this pane's File History tab.
    pub(in crate::view) fn share_file_history(
        &mut self,
        pane: &Entity<panes::file_history::FileHistoryPaneView>,
        cx: &mut gpui::Context<Self>,
    ) {
        if self.file_history_pane() == Some(pane) {
            return;
        }
        let subscription = cx.observe(pane, |_, _, cx| {
            cx.emit(SidebarHeaderChanged);
            cx.notify();
        });
        self.file_history = Some((pane.clone(), subscription));
        cx.emit(SidebarHeaderChanged);
        cx.notify();
    }

    /// Selects the history tab and leaves a contributed tab.
    pub(in crate::view) fn show_file_history(
        &mut self,
        window: &mut Window,
        cx: &mut gpui::Context<Self>,
    ) {
        self.file_history_selected = true;
        if self
            .extension_tabs
            .as_ref()
            .is_some_and(|tabs| tabs.showing().is_some())
        {
            self.select_routed_tab(None, window, cx);
        }
        cx.emit(SidebarHeaderChanged);
        cx.notify();
    }

    pub(in super::super) fn sidebar(
        &mut self,
        window: &mut Window,
        cx: &mut gpui::Context<Self>,
    ) -> gpui::Div {
        self.sync_contributed_rows(cx);
        let theme = AppTheme::current(cx);

        self.apply_pending_file_browser_reveal(cx);
        let tab_bar = self.dock.header.then(|| self.render_tab_bar(theme, cx));
        let mode = self.sidebar_mode();
        let contributed = self
            .extension_tabs
            .as_ref()
            .filter(|tabs| self.dock.extension_tabs && tabs.showing().is_some())
            .and_then(|tabs| tabs.view.clone());
        let history = self
            .visible_file_history(cx)
            .filter(|_| self.dock_shows_history(cx));
        let branches = history.is_none() && contributed.is_none() && mode == SidebarMode::Branches;
        let content = match (history, contributed, mode) {
            (Some(pane), _, _) => div()
                .flex_1()
                .min_h(px(0.0))
                .debug_selector(|| "sidebar_file_history_content".to_string())
                .child(pane.clone())
                .into_any_element(),
            (None, Some(view), _) => div()
                .flex_1()
                .min_h(px(0.0))
                .debug_selector(|| "sidebar_extension_tab_content".to_string())
                .child(view)
                .into_any_element(),
            _ if !self.dock.tabs.branches && !self.dock.tabs.files => {
                components::empty_state(theme, "File history", "No file history is open.")
                    .into_any_element()
            }
            (None, None, SidebarMode::Branches) => self.render_branches_content(theme, window, cx),
            (None, None, SidebarMode::Files) => self.render_file_browser_content(theme, cx),
        };

        // `size_full`, not just `h_full`: mounted as a cached view this is laid
        // out as a root against the pane's bounds, where an auto width would
        // shrink to the content instead of stretching like a flex child does.
        div()
            .flex()
            .flex_col()
            .size_full()
            .min_h(px(0.0))
            .track_focus(&self.sidebar_focus)
            .capture_any_mouse_down(cx.listener(Self::focus_sidebar_on_press))
            .on_key_down(cx.listener(Self::on_sidebar_key_down))
            .when(branches, |pane| {
                pane.on_key_down(cx.listener(Self::on_branch_key_down))
            })
            .children(tab_bar)
            .child(content)
    }

    /// Render a single sidebar section as popover content, shown next to the
    /// collapsed rail without expanding the sidebar. Files reuses the file
    /// browser; branch sections render a scoped slice of the branch list.
    pub(in super::super) fn render_collapsed_popover(
        &mut self,
        section: CollapsedSidebarSection,
        window: &mut Window,
        cx: &mut gpui::Context<Self>,
    ) -> AnyElement {
        let theme = AppTheme::current(cx);
        let ui_scale_percent = ui_scale::current(cx).percent;
        let ui_scale = ui_scale::UiScale::current(cx);
        let scaled_px = ui_scale::scaler(ui_scale_percent);

        // Every section has the same header menu the expanded sidebar hangs off
        // its section row or tab strip (add a worktree, stash, Files settings,
        // ...). The rail popover shows only the section's rows, so without this
        // button — and the right-click on the panel behind it — those actions
        // would be out of reach while the sidebar is collapsed.
        let section_menu = self
            .active_repo_id()
            .and_then(|repo_id| self.section_header_menu(&section, repo_id));
        let section_menu_active = section_menu
            .as_ref()
            .is_some_and(|(invoker, _)| self.active_context_menu_invoker.as_ref() == Some(invoker));

        let title = div()
            .flex_none()
            .flex()
            .flex_row()
            .items_center()
            .pl(scaled_px(10.0))
            .pr(scaled_px(6.0))
            .pt(scaled_px(8.0))
            .pb(scaled_px(6.0))
            .child(
                div()
                    .flex_1()
                    .min_w(px(0.0))
                    .text_size(theme.ui_text(12.0))
                    .font_weight(FontWeight::BOLD)
                    .text_color(theme.colors.foreground.primary)
                    .child(self.collapsed_section_title(&section)),
            )
            .child(self.render_search_toggle(
                "collapsed_popover_search_toggle",
                components::control_height(ui_scale::UiScale::current(cx)),
                cx,
            ))
            .child(self.render_section_locator(section.clone(), cx))
            .when(
                section == CollapsedSidebarSection::Builtin(SidebarSection::Worktrees),
                |header| {
                    header.child(self.worktree_sort_button(
                        theme,
                        components::control_height(ui_scale),
                        cx,
                    ))
                },
            )
            .when_some(section_menu.clone(), |header, (invoker, kind)| {
                header.child(
                    crate::view::rows::sidebar::branch_rows::more_actions_button(
                        "collapsed_popover_section_menu",
                        theme,
                        ui_scale_percent,
                        section_menu_active,
                    )
                    .on_click(theme, cx, move |this, e, window, cx| {
                        this.open_popover_at(
                            kind.clone().invoked_by(invoker.clone()),
                            e.position(),
                            window,
                            cx,
                        );
                    })
                    .w(components::control_height(ui_scale))
                    .h(components::control_height(ui_scale))
                    .gitcomet_tooltip(
                        theme,
                        crate::view::rows::sidebar::branch_rows::MORE_ACTIONS_TOOLTIP.into(),
                    )
                    .debug_selector(|| "collapsed_popover_section_menu".to_string()),
                )
            });

        self.apply_pending_file_browser_reveal(cx);
        let content = if section == CollapsedSidebarSection::Files {
            self.render_file_browser_content(theme, cx)
        } else {
            self.render_branches_content(theme, window, cx)
        };
        div()
            .id("collapsed_sidebar_popover_content")
            .debug_selector(|| "collapsed_sidebar_popover_content".to_string())
            .flex()
            .flex_col()
            .size_full()
            .min_h(px(0.0))
            .text_color(theme.colors.foreground.primary)
            .track_focus(&self.sidebar_focus)
            .capture_any_mouse_down(cx.listener(Self::focus_sidebar_on_press))
            .on_key_down(cx.listener(Self::on_sidebar_key_down))
            .child(title)
            .child(div().flex_none().h(px(1.0)).bg(theme.colors.stroke.subtle))
            .child(content)
            .into_any_element()
    }

    #[cfg(test)]
    fn build_collapsed_popover_presentation(
        &mut self,
        section: CollapsedSidebarSection,
    ) -> Option<SidebarPresentation> {
        sidebar_presentation::build_sidebar_presentation_scoped(
            &mut self.sidebar_presentation_cache,
            self.state.as_ref(),
            &self.sidebar_collapsed_items_by_repo,
            &self.sidebar_pinned_branches_by_repo,
            &self.sidebar_preferences,
            &self.branch_filter_query,
            self.branch_search_options,
            section.storage_key(),
            self.contributions
                .as_ref()
                .map(contributions::SidebarContributions::sections),
        )
    }

    /// The branch sections share one visibility request. Only the file
    /// browser and a failed submodule read need an explicit load on open.
    pub(in super::super) fn ensure_collapsed_section_data(
        &mut self,
        section: &CollapsedSidebarSection,
        cx: &mut gpui::Context<Self>,
    ) {
        self.set_collapsed_popover_section(Some(section.clone()), cx);
        let Some(repo) = self.active_repo() else {
            return;
        };
        let repo_id = repo.id;
        match section {
            CollapsedSidebarSection::Builtin(SidebarSection::Submodules)
                if matches!(repo.submodules, Loadable::Error(_)) =>
            {
                self.store.dispatch(Msg::LoadSubmodules { repo_id });
            }
            CollapsedSidebarSection::Files if repo.file_browser.needs_load() => {
                let source = repo.file_browser.source.clone();
                self.store
                    .dispatch(Msg::LoadFileBrowser { repo_id, source });
            }
            _ => {}
        }
    }

    /// Scroll to the checked-out local branch, opening every group that hides
    /// it, and then select its tip exactly as a single click on its row would.
    pub(in super::super) fn locate_active_local_branch(&mut self, cx: &mut gpui::Context<Self>) {
        let Some((repo_id, repo_path, branch_name, commit_id)) =
            self.active_repo().and_then(|repo| {
                let (branch_name, commit_id) = active_local_branch_target(repo)?;
                Some((
                    repo.id,
                    branch_sidebar::layout_path(repo).to_owned(),
                    branch_name.to_string(),
                    commit_id.clone(),
                ))
            })
        else {
            return;
        };

        if !self.branch_filter_query.is_empty() {
            self.clear_branch_filter(cx);
        }

        let before = self
            .sidebar_collapsed_items_by_repo
            .get(&repo_path)
            .cloned()
            .unwrap_or_default();
        let collapse_changed = {
            let collapsed_items = self
                .sidebar_collapsed_items_by_repo
                .entry(repo_path.clone())
                .or_default();
            expand_local_branch_path(collapsed_items, &branch_name)
        };
        if self
            .sidebar_collapsed_items_by_repo
            .get(&repo_path)
            .is_some_and(BTreeSet::is_empty)
        {
            self.sidebar_collapsed_items_by_repo.remove(&repo_path);
        }

        self.sidebar_presentation_cache = SidebarPresentationCache::default();
        if collapse_changed {
            self.publish_sidebar_collapse_changes(repo_id, &before);
            self.dispatch_sidebar_data_request_if_needed(cx);
        }

        let row_ix = self
            .branch_sidebar_presentation_cached()
            .and_then(|presentation| local_branch_home_row_index(&presentation.rows, &branch_name));
        self.select_branch_and_reveal_tip(
            repo_id,
            BranchMenuTarget::local(branch_name),
            commit_id,
            Some(LogScope::FullReachable),
            None,
            cx,
        );
        if row_ix.is_some() {
            self.pending_sidebar_navigation = self
                .selected_branch
                .as_ref()
                .map(|selected| sticky::NavigationTarget::Branch(selected.target.clone()));
        }
        cx.notify();
    }

    /// Scroll the file explorer to the file the main pane has open, expanding
    /// the folders on the way to it.
    ///
    /// Switches to the Files tab first when the sidebar is showing Branches —
    /// the action is reachable from the menu, the palette and a shortcut, where
    /// the user cannot be assumed to be looking at the tree already.
    pub(in super::super) fn locate_open_file(&mut self, cx: &mut gpui::Context<Self>) {
        let Some(repo_id) = self.active_repo_id() else {
            return;
        };
        let Some(path) = self
            .active_repo()
            .and_then(|repo| repo.open_file_path())
            .map(std::path::Path::to_path_buf)
        else {
            return;
        };

        self.file_history_selected = false;
        let files_visible = self
            .collapsed_popover_section
            .as_ref()
            .map_or(self.sidebar_mode() == SidebarMode::Files, |section| {
                *section == CollapsedSidebarSection::Files
            });
        if !files_visible {
            self.store.dispatch(Msg::SetSidebarMode {
                mode: SidebarMode::Files,
            });
        }
        self.store.dispatch(Msg::RevealFileBrowserPath {
            repo_id,
            path: path.clone(),
        });
        // The reducer clears the stored query, but the filter input keeps its
        // text — and its `cx.observe` subscription re-dispatches that text on
        // the next notify (the caret blink is enough), refiltering the tree and
        // leaving the reveal permanently unresolved. Clear the input too, so the
        // two agree before that can happen.
        self.file_browser_search_input
            .update(cx, |input: &mut TextInput, cx| {
                if !input.text().is_empty() {
                    input.set_text("", cx);
                }
            });
        // The reducer runs on the store's worker thread, so the expanded set and
        // the row list this scroll indexes into only exist a frame later.
        self.pending_file_browser_reveal = Some(path);
        self.pending_file_browser_reveal_at = Some(std::time::Instant::now());
        cx.notify();
    }

    /// Consume a queued reveal once the store snapshot carrying it has arrived.
    ///
    /// Runs from render rather than a timer: the row list is derived from the
    /// snapshot, so the first frame that can compute the right index is exactly
    /// the first frame that has it.
    fn apply_pending_file_browser_reveal(&mut self, cx: &mut gpui::Context<Self>) {
        let Some(path) = self.pending_file_browser_reveal.clone() else {
            return;
        };
        // A reveal is an answer to something the user just did. If it has not
        // resolved shortly after — they went back to Branches, or typed into the
        // filter again — it is stale, and firing it later would scroll the tree
        // out from under them unasked.
        //
        // Expired on the clock rather than on a frame count: this runs only from
        // `sidebar()`, so collapsing the sidebar stops the frames entirely and a
        // counter would freeze mid-life and fire whenever it was next expanded.
        if self
            .pending_file_browser_reveal_at
            .is_some_and(|at| at.elapsed() > FILE_BROWSER_REVEAL_MAX_WAIT)
        {
            self.pending_file_browser_reveal = None;
            self.pending_file_browser_reveal_at = None;
            return;
        }
        if self.collapsed_popover_section.is_none() && self.sidebar_mode() != SidebarMode::Files {
            return;
        }
        let Some(repo) = self.active_repo() else {
            return;
        };
        // Still filtered, or the entries have not landed: wait for the frame
        // that has them rather than scrolling to a row that will move.
        if !repo.file_browser.search_query.is_empty() {
            return;
        }
        // Rows for a browse point that has moved on are about to be replaced.
        if repo.file_browser.stale {
            return;
        }
        let Loadable::Ready(entries) = &repo.file_browser.entries else {
            return;
        };
        let Some(entry_index) = entries
            .iter()
            .position(|entry| entry.path.as_path() == path.as_path())
        else {
            // The file is not in this tree at all (browsing a commit that never
            // had it). Drop the request rather than retrying every frame.
            self.pending_file_browser_reveal = None;
            self.pending_file_browser_reveal_at = None;
            return;
        };
        let rows = self.file_browser_visible_rows(cx);
        // Matched on the tree entry, not on any row that mentions the path: the
        // pinned section can be showing this very file, and scrolling to *that*
        // row would leave the tree exactly where it was.
        let Some(row_ix) = rows
            .iter()
            .position(|row| row.entry_index() == Some(entry_index))
        else {
            return;
        };
        self.pending_file_browser_reveal = None;
        self.pending_file_browser_reveal_at = None;
        self.file_browser_scroll
            .scroll_to_item(row_ix, gpui::ScrollStrategy::Center);
        cx.notify();
    }

    /// The accent banner above the branch list, shown only while the history is
    /// focused.
    ///
    /// The sidebar is where focus is switched on, one ref at a time, so it is
    /// also where the way out belongs: the banner says how much of the
    /// repository is currently in view and clears the whole set in one click.
    fn render_focus_banner(
        &mut self,
        theme: AppTheme,
        cx: &mut gpui::Context<Self>,
    ) -> Option<gpui::Div> {
        let ui_scale_percent = ui_scale::current(cx).percent;
        let scaled_px = ui_scale::scaler(ui_scale_percent);
        let repo = self.active_repo()?;
        let repo_id = repo.id;
        if repo.history_state.history_focus.is_empty() {
            return None;
        }
        // Both sides count every focusable ref -- local and remote branches
        // and tags -- so the count never reads "3/2".
        let count = crate::view::history_focus::history_focus_count(repo);
        let accent = theme.colors.accent;
        let store = self.store.clone();

        Some(
            div().px(scaled_px(8.0)).pb(scaled_px(6.0)).child(
                div()
                    .id("branch_sidebar_focus_banner")
                    .debug_selector(|| "branch_sidebar_focus_banner".to_string())
                    .flex()
                    .flex_row()
                    .items_center()
                    .gap(scaled_px(6.0))
                    .px(scaled_px(8.0))
                    .py(scaled_px(4.0))
                    .rounded(px(theme.radii.control))
                    .border_1()
                    .border_color(accent.foreground)
                    .bg(accent.subtle_background)
                    .text_size(theme.ui_text(12.0))
                    .font_weight(FontWeight::MEDIUM)
                    .text_color(accent.foreground)
                    .child(
                        div()
                            .flex_1()
                            .min_w(px(0.0))
                            .whitespace_nowrap()
                            .overflow_hidden()
                            .debug_selector(|| "branch_sidebar_focus_banner_count".to_string())
                            .child(format!("Focusing {}/{}", count.focused, count.total)),
                    )
                    .child(
                        components::Button::new("branch_sidebar_focus_banner_stop", "Stop focus")
                            .borderless()
                            .on_click(theme, cx, move |_this, _e, _w, _cx| {
                                store.dispatch(HistoryFilterMsg::SetFocus {
                                    repo_id,
                                    focus: gitcomet_core::domain::HistoryFocusSet::default(),
                                });
                            }),
                    ),
            ),
        )
    }

    fn render_branch_filter_bar(
        &mut self,
        theme: AppTheme,
        cx: &mut gpui::Context<Self>,
    ) -> gpui::Stateful<gpui::Div> {
        self.render_sidebar_search(false, theme, cx)
    }

    pub(in crate::view) fn set_extension_branch_search(
        &mut self,
        query: String,
        options: TextSearchOptions,
        cx: &mut gpui::Context<Self>,
    ) {
        self.branch_search_options = options;
        self.branch_search_cursor = None;
        self.branch_filter_query = query.clone();
        self.branch_filter_input
            .update(cx, |input, cx| input.set_text(query, cx));
        self.branch_search_open = !self.branch_filter_query.is_empty();
        self.sidebar_presentation_cache = SidebarPresentationCache::default();
        self.sticky_context = None;
        self.sync_popover_branch_filter(cx);
        self.dispatch_sidebar_data_request_if_needed(cx);
        cx.notify();
    }

    fn clear_branch_filter(&mut self, cx: &mut gpui::Context<Self>) {
        self.branch_filter_input.update(cx, |input, cx| {
            input.set_text("", cx);
        });
        self.sticky_context = None;
        self.pending_sidebar_navigation = None;
        self.sidebar_scroll_animation = None;
        self.branch_search_cursor = None;
        self.branch_filter_query.clear();
        self.sync_popover_branch_filter(cx);
        self.dispatch_sidebar_data_request_if_needed(cx);
        cx.notify();
    }

    fn render_branches_content(
        &mut self,
        theme: AppTheme,
        window: &mut Window,
        cx: &mut gpui::Context<Self>,
    ) -> AnyElement {
        let ui_scale_percent = ui_scale::current(cx).percent;

        let filter_bar = self
            .branch_search_open
            .then(|| self.render_branch_filter_bar(theme, cx));
        let focus_banner = self.render_focus_banner(theme, cx);
        let Some(presentation) = self.branch_sidebar_presentation_cached() else {
            return div()
                .flex()
                .flex_col()
                .h_full()
                .min_h(px(0.0))
                .children(filter_bar)
                .child(components::empty_state(
                    theme,
                    "Branches",
                    "No repository selected.",
                ))
                .into_any();
        };

        // Snapped like the list's own layout, so every row top is a device pixel.
        let metrics = sidebar_sticky::RowMetrics {
            line: f32::from(window.pixel_snap(sidebar_list_row_height(theme, ui_scale_percent))),
            section: f32::from(window.pixel_snap(sidebar_section_height(theme, ui_scale_percent))),
            section_gap: f32::from(
                window.pixel_snap(ui_scale::design_px_from_percent(10.0, ui_scale_percent)),
            ),
            details_line: f32::from(
                window.pixel_snap(sidebar_details_line_height(ui_scale_percent)),
            ),
            details_gap: f32::from(window.pixel_snap(sidebar_details_gap(ui_scale_percent))),
        };
        let tops = self.sidebar_row_tops(&presentation, metrics);
        let list = variable_height_list(
            "branch_sidebar",
            tops.offsets(),
            &self.branches_scroll,
            cx.processor(Self::render_branch_sidebar_rows),
        )
        .h_full()
        .min_h(px(0.0))
        .when(self.collapsed_popover_section.is_none(), |list| {
            list.with_decoration(sticky::StickyRows { view: cx.entity() })
        });
        let list = restrict_scroll_to_vertical_axis(list);
        let view = cx.entity();
        let list = div()
            .relative()
            .h_full()
            .min_h(px(0.0))
            .child(
                gpui::canvas(
                    move |bounds, window, cx| {
                        // Scroll before the list renders this frame's rows.
                        view.update(cx, |this, cx| {
                            this.prepare_sidebar_scroll(bounds, window, cx)
                        });
                    },
                    |_, _, _, _| {},
                )
                .absolute()
                .size_full(),
            )
            .child(list);
        // Rows use the full pane width; the scrollbar overlays them (its track
        // is transparent, only the thumb paints while scrolling/hovering).
        let list = div().flex_1().min_h(px(0.0)).child(list);
        let panel_body: AnyElement = div()
            .id("branch_sidebar_scroll_container")
            .debug_selector(|| "branch_sidebar_scroll_container".to_string())
            .on_scroll_wheel(cx.listener(|this, _: &gpui::ScrollWheelEvent, _, cx| {
                if this.sidebar_scroll_animation.take().is_some() {
                    cx.notify();
                }
            }))
            .on_mouse_down_all({
                let view = cx.entity();
                move |event, phase, hitbox, _, cx| {
                    if phase == gpui::DispatchPhase::Capture
                        && hitbox.bounds.contains(&event.position)
                    {
                        view.update(cx, |this, _| {
                            this.sidebar_scroll_animation = None;
                        });
                    }
                }
            })
            .min_h(px(0.0))
            .relative()
            .flex()
            .flex_col()
            .flex_1()
            .h_full()
            .when_some(self.sidebar_click_target_bounds(), |panel, bounds| {
                panel.on_mouse_move_all({
                    let view = cx.entity();
                    move |event, phase, _, _, cx| {
                        if phase == gpui::DispatchPhase::Capture
                            && !bounds.contains(&event.position)
                        {
                            view.update(cx, |this, cx| {
                                if this.clear_sidebar_click_target() {
                                    cx.notify();
                                }
                            });
                        }
                    }
                })
            })
            .child(list.into_any_element())
            .child(
                components::Scrollbar::new(
                    "branch_sidebar_scrollbar",
                    self.branches_scroll.clone(),
                )
                .auto_hide()
                .focus_on_press(self.sidebar_focus.clone())
                .render(theme),
            )
            .into_any_element();

        div()
            .flex()
            .flex_col()
            .h_full()
            .min_h(px(0.0))
            .children(filter_bar)
            .children(focus_banner)
            .child(
                div()
                    .id("sidebar_branches_body")
                    .debug_selector(|| "sidebar_branches_body".to_string())
                    .flex()
                    .flex_col()
                    .flex_1()
                    .min_h(px(0.0))
                    .child(panel_body),
            )
            .into_any()
    }

    pub(in super::super) fn open_popover_at(
        &mut self,
        kind: impl Into<PopoverRequest>,
        anchor: Point<Pixels>,
        window: &mut Window,
        cx: &mut gpui::Context<Self>,
    ) {
        let kind: PopoverRequest = kind.into();
        let _ = self
            .root_view
            .request(RootRequest::OpenPopoverAt(kind, anchor), Some(window), cx);
    }

    pub(in super::super) fn rebuild_diff_cache(&mut self, cx: &mut gpui::Context<Self>) {
        let _ = self
            .root_view
            .request(RootRequest::RebuildDiffCache, None, cx);
    }

    pub(in crate::view) fn explain_working_tree_required(&self, cx: &mut gpui::Context<Self>) {
        let _ = self.root_view.request(
            RootRequest::Toast(
                components::ToastKind::Warning,
                gitcomet_core::domain::WORKING_TREE_REQUIRED_MESSAGE.to_owned(),
            ),
            None,
            cx,
        );
    }

    /// Focus a worktree in the log: its uncommitted-changes row when it has
    /// changes, otherwise the commit its HEAD points at.
    ///
    /// An open tab knows the current HEAD even while the worktree listing
    /// still shows the branch's previous tip.
    pub(in super::super) fn reveal_worktree_in_history(
        &mut self,
        repo_id: RepoId,
        path: std::path::PathBuf,
        is_current: bool,
        cx: &mut gpui::Context<Self>,
    ) {
        let head = self.worktree_head(&path);
        self.selected_branch = None;
        self.selected_branch_pin_key = None;
        self.item_selection = None;
        self.clicked_worktree = Some(ClickedWorktree {
            repo_id,
            path: path.clone(),
            tip: head.clone(),
        });
        let root_view = self.root_view.clone();
        cx.defer(move |cx| {
            let _ = root_view.request(
                RootRequest::RevealWorktreeInHistory {
                    repo_id,
                    path,
                    is_current,
                    head,
                },
                None,
                cx,
            );
        });
    }

    /// Select a tag's commit in the history, or say that no branch reaches it.
    pub(in super::super) fn reveal_tag_commit(
        &mut self,
        repo_id: RepoId,
        name: SharedString,
        target: CommitId,
        cx: &mut gpui::Context<Self>,
    ) {
        self.item_selection = Some(details::ItemSelection::Tag {
            name: name.clone(),
            target: target.clone(),
        });
        self.selected_branch = None;
        self.selected_branch_pin_key = None;
        self.clicked_worktree = None;
        cx.notify();
        let root_view = self.root_view.clone();
        cx.defer(move |cx| {
            let _ = root_view.update(cx, |root, cx| {
                root.main_pane.update(cx, |pane, cx| {
                    pane.reveal_history_tag(repo_id, target, name, cx);
                });
            });
        });
    }

    /// Select a stash's commit in the history.
    pub(in super::super) fn reveal_ref_commit(
        &mut self,
        repo_id: RepoId,
        target: CommitId,
        cx: &mut gpui::Context<Self>,
    ) {
        if self.item_selection.take().is_some() {
            cx.notify();
        }
        let root_view = self.root_view.clone();
        cx.defer(move |cx| {
            let _ = root_view.update(cx, |root, cx| {
                root.main_pane.update(cx, |pane, cx| {
                    pane.reveal_history_commit(repo_id, target, Some(LogScope::AllBranches), cx);
                });
            });
        });
    }

    /// Select `commit_id` in the log, as a tag row's click does.
    pub(in crate::view) fn reveal_commit_in_history(
        &mut self,
        repo_id: RepoId,
        commit_id: CommitId,
        cx: &mut gpui::Context<Self>,
    ) {
        let root_view = self.root_view.clone();
        cx.defer(move |cx| {
            let _ = root_view.update(cx, |root, cx| {
                root.main_pane.update(cx, |pane, cx| {
                    pane.reveal_history_commit(repo_id, commit_id, None, cx);
                });
            });
        });
    }

    pub(in super::super) fn reveal_branch_commit_in_history(
        &mut self,
        repo_id: RepoId,
        target: BranchMenuTarget,
        commit_id: CommitId,
        fallback_scope: Option<LogScope>,
        cx: &mut gpui::Context<Self>,
    ) {
        let root_view = self.root_view.clone();
        cx.defer(move |cx| {
            let _ = root_view.request(
                RootRequest::RevealBranchCommitInHistory {
                    repo_id,
                    target,
                    commit_id,
                    fallback_scope,
                },
                None,
                cx,
            );
        });
    }
}

impl Render for SidebarPaneView {
    fn render(&mut self, window: &mut Window, cx: &mut gpui::Context<Self>) -> impl IntoElement {
        if self
            .explorer_name_edit
            .as_ref()
            .is_some_and(|edit| Some(edit.repo_id) != self.active_repo_id())
        {
            self.explorer_name_edit = None;
        }
        if self.explorer_name_edit.is_some() {
            let height = ui_scale::UiScale::current(cx)
                .px(sidebar_list_row_height_px(AppTheme::current(cx)));
            self.explorer_name_input.update(cx, |input, cx| {
                input.set_line_height(Some(height - px(4.0)), cx)
            });
            if self
                .explorer_name_edit
                .as_ref()
                .is_some_and(|edit| edit.reveal)
                && let Some(index) = self
                    .file_browser_visible_rows(cx)
                    .iter()
                    .position(|row| matches!(row, FileBrowserVisibleRow::NameEntry { .. }))
            {
                // The rail popover shows the same list, so one scroll serves both.
                self.file_browser_scroll
                    .scroll_to_item(index, gpui::ScrollStrategy::Nearest);
                if let Some(edit) = &mut self.explorer_name_edit {
                    edit.reveal = false;
                }
            }
        }
        // A drop elsewhere (or cancellation) removes the preview and refreshes
        // the window. Clear transient targeting while that frame is rendered.
        if !cx.has_active_drag()
            || self
                .explorer_drag_repo
                .is_some_and(|id| self.active_repo_id() != Some(id))
        {
            self.explorer_drag_repo = None;
            self.explorer_drop_row = None;
            self.explorer_drop_target = None;
            self.explorer_hover_task = None;
            self.explorer_scroll_task = None;
        }
        #[cfg(any(test, feature = "benchmarks"))]
        {
            self.render_count += 1;
            self.rendered_rows = 0;
        }
        match self.collapsed_popover_section.clone() {
            Some(section) => self.render_collapsed_popover(section, window, cx),
            None => self.sidebar(window, cx).into_any_element(),
        }
    }
}

fn repo_uses_annex(repo: &RepoState) -> bool {
    matches!(&repo.large_file_support, Loadable::Ready(support) if support.annex.in_use())
}

fn open_repo_workdirs_fingerprint(state: &AppState) -> (usize, u64) {
    let mut workdirs = state
        .repos
        .iter()
        .map(|repo| repo.spec.workdir.as_path())
        .collect::<Vec<_>>();
    workdirs.sort_unstable_by(|left, right| left.as_os_str().cmp(right.as_os_str()));

    let mut hasher = FxHasher::default();
    workdirs.len().hash(&mut hasher);
    for workdir in workdirs {
        workdir.hash(&mut hasher);
    }

    (state.repos.len(), hasher.finish())
}

fn file_search_matchers(query: &str, options: TextSearchOptions) -> Vec<TextSearchMatcher> {
    file_search_query_lines(query)
        .map(|line| TextSearchMatcher::new(line, options))
        .collect()
}

fn file_search_query_lines(query: &str) -> impl Iterator<Item = &str> {
    query.lines().map(str::trim).filter(|line| !line.is_empty())
}

/// Whether `query` actually filters the file tree.
///
/// Not the same as "non-empty": the search input is multiline and stores what
/// was typed verbatim, so a lone space or newline is a query that yields no
/// matchers and leaves the tree unfiltered. Anything deciding behaviour on
/// "is the tree filtered right now" has to ask this rather than the raw string,
/// or it disagrees with what is on screen.
pub(in crate::view) fn file_browser_search_is_active(query: &str) -> bool {
    file_search_query_lines(query).next().is_some()
}

fn file_search_matches(matchers: &[TextSearchMatcher], haystack: &str) -> bool {
    !matchers
        .iter()
        .any(|matcher| matcher.regex_error().is_some())
        && (matchers.is_empty() || matchers.iter().any(|matcher| matcher.is_match(haystack)))
}

/// The row-invariant half of an unsaved-edits row, so the builder below stays
/// under a readable argument count.
struct UnsavedFileRowCtx {
    theme: AppTheme,
    row_style: components::InteractiveRowStyle,
    open_row_bg: gpui::Rgba,
    repo_id: RepoId,
    ix: usize,
    is_open: bool,
    tooltip_host: WeakEntity<TooltipHost>,
}

/// One row of the pinned unsaved-edits section: pen, path, discard.
///
/// Clicking the row opens the file, the way a tree row does — the section is a
/// shortcut to those files, not a separate kind of thing. The discard button is
/// on the row rather than behind a menu because getting rid of a stray buffer is
/// the whole reason the section is worth looking at, and it takes effect
/// immediately: it is only ever shown for a file that has something to discard,
/// and the alternative is one Ctrl+S away.
#[allow(clippy::too_many_arguments)]
fn unsaved_file_row(
    ctx: UnsavedFileRowCtx,
    path: Arc<PathBuf>,
    left_pad: Pixels,
    row_height: Pixels,
    icon_slot_px: Pixels,
    open: gitcomet_extension_api::HostedAction,
    cx: &mut gpui::Context<SidebarPaneView>,
) -> AnyElement {
    let UnsavedFileRowCtx {
        theme,
        row_style,
        open_row_bg,
        repo_id,
        ix,
        is_open,
        tooltip_host,
    } = ctx;
    let ui_scale_percent = crate::ui_scale::current(cx).percent;
    let scaled_px = crate::ui_scale::scaler(ui_scale_percent);
    let icon_px = scaled_px(12.0);
    // The full repo-relative path, not just the file name: two `mod.rs` under
    // different folders are indistinguishable here, and this row is the only
    // place they appear side by side.
    let label = path.display().to_string();

    div()
        .id(ElementId::Name(format!("file_browser_row_{ix}").into()))
        .debug_selector(move || format!("file_browser_unsaved_{ix}"))
        .flex()
        .flex_row()
        .items_center()
        .h(row_height)
        .w_full()
        .pl(left_pad)
        .pr_2()
        .gap(scaled_px(4.0))
        .interactive_row(
            row_style,
            components::InteractiveRowState::default().selected(is_open, open_row_bg),
        )
        // Straight into the editor, not the read-only view: every row in this
        // section has unsaved text, and the read-only view would show the file
        // on disk instead of what the user was in the middle of writing.
        .on_activate(
            false,
            controls::ControlActivation::Composite,
            cx.listener(move |this, _e: &gpui::ClickEvent, _window, cx| {
                this.show_repository_canvas(cx);
                open.invoke(cx);
            }),
        )
        .child(
            div()
                .w(icon_slot_px)
                .flex_none()
                .flex()
                .items_center()
                .justify_center()
                .child(super::super::icons::svg_icon(
                    "icons/pencil.svg",
                    theme.colors.status.warning.foreground,
                    icon_px,
                )),
        )
        .child(
            div().flex_1().min_w(px(0.0)).child(
                components::TruncatedText::path(label, theme.ui_text(14.0))
                    .id(("file_browser_unsaved_path", ix))
                    // The folders recede; the file name keeps the row's colour.
                    .text_color(theme.colors.foreground.secondary)
                    .path_leaf_color(file_browser_row_label_color(theme, is_open))
                    .full_text_tooltip(tooltip_host)
                    .render(cx),
            ),
        )
        .child(
            components::Button::new(SharedString::from(format!("unsaved_discard_{ix}")), "")
                .borderless()
                .start_slot(super::super::icons::svg_icon(
                    "icons/undo.svg",
                    theme.colors.foreground.secondary,
                    icon_px,
                ))
                .on_click(theme, cx, {
                    let path = Arc::clone(&path);
                    move |this, _e, _window, cx| {
                        let path = Arc::clone(&path);
                        let path = path.to_path_buf();
                        let _ = this.root_view.request(
                            RootRequest::DiscardFileEdits { repo_id, path },
                            None,
                            cx,
                        );
                    }
                })
                .w(icon_slot_px)
                .h(icon_slot_px)
                .debug_selector(move || format!("file_browser_unsaved_discard_{ix}"))
                .gitcomet_tooltip(
                    theme,
                    "Throw away the unsaved changes and reload this file from disk".into(),
                ),
        )
        .into_any_element()
}

fn file_search_highlight_ranges(
    matchers: &[TextSearchMatcher],
    name: &str,
) -> Vec<std::ops::Range<usize>> {
    const MAX_NAME_HIGHLIGHTS: usize = 16;
    if matchers
        .iter()
        .any(|matcher| matcher.regex_error().is_some())
    {
        return Vec::new();
    }
    let mut ranges = Vec::new();
    let mut buf = Vec::new();
    for matcher in matchers {
        matcher.find_ranges_into(name, &mut buf, MAX_NAME_HIGHLIGHTS);
        ranges.extend(buf.iter().cloned());
    }
    ranges.sort_by_key(|range| (range.start, range.end));
    let mut merged: Vec<std::ops::Range<usize>> = Vec::with_capacity(ranges.len());
    for range in ranges {
        if let Some(last) = merged.last_mut()
            && range.start <= last.end
        {
            last.end = last.end.max(range.end);
        } else {
            merged.push(range);
        }
    }
    merged
}

#[cfg(test)]
mod file_search_tests;

#[cfg(test)]
mod tests;

#[cfg(test)]
mod long_list_tests;

mod search;
mod sticky;

#[cfg(test)]
mod details_tests;
#[cfg(test)]
mod keyboard_tests;
#[cfg(test)]
mod row_fit_tests;
#[cfg(test)]
mod stash_row_tests;
#[cfg(test)]
mod sticky_tests;
#[cfg(test)]
mod tag_row_tests;

#[cfg(feature = "benchmarks")]
mod sticky_benchmark;
#[cfg(feature = "benchmarks")]
pub use sticky_benchmark::{SidebarStickyFrameFixture, SidebarStickyGeometry};

#[cfg(test)]
mod explorer_drag_tests;

#[cfg(test)]
mod explorer_settings_tests;

mod file_browser_view;
#[cfg(test)]
mod repository_preferences_tests;

#[cfg(test)]
mod hidden_sections_tests;

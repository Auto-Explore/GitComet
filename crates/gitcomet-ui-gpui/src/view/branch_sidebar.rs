use super::*;
use gitcomet_core::domain::SubmoduleStatus;
pub(super) use gitcomet_state::model::StashKey;
use rustc_hash::{FxHashMap, FxHasher};
use smallvec::SmallVec;
use std::{
    cmp::Ordering,
    collections::{BTreeMap, BTreeSet},
    hash::{Hash, Hasher},
    num::NonZeroU32,
};

mod group_members;
pub(in crate::view) mod section_order;
pub(in crate::view) mod worktree_sort;
use super::preferences::SidebarPreferences;
pub(in crate::view) use group_members::{
    for_each_group_member, group_focus_state, group_focus_targets,
};

const PINNED_LOCAL_SECTION_KEY: &str = "section:pinned/local";
const PINNED_REMOTE_SECTION_KEY: &str = "section:pinned/remote";
const LOCAL_SECTION_KEY: &str = "section:branches/local";
const REMOTE_SECTION_KEY: &str = "section:branches/remote";
const PIN_LOCAL_PREFIX: &str = "local:";
const PIN_REMOTE_PREFIX: &str = "remote:";
const WORKTREES_SECTION_KEY: &str = "section:worktrees";
const SUBMODULES_SECTION_KEY: &str = "section:submodules";
const ANNEX_SECTION_KEY: &str = "section:annex";
const STASH_SECTION_KEY: &str = "section:stash";
const SHELF_SECTION_KEY: &str = "section:shelf";
const TAGS_SECTION_KEY: &str = "section:tags";
pub(in crate::view) const EXTENSION_SECTION_KEY_PREFIX: &str = "section:extension:";
const EXPANDED_DEFAULT_SECTION_PREFIX: &str = "expanded:";
const FOLDED_SECTION_PREFIX: &str = "folded:";
const REMOTE_HEADER_GROUP_PREFIX: &str = "group:remote-header:";
const LOCAL_GROUP_PREFIX: &str = "group:local:";
const REMOTE_GROUP_PREFIX: &str = "group:remote:";

/// How tall the sidebar list draws a row; the list turns it into pixels.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub(super) enum RowHeight {
    Line,
    Section,
    SectionGap,
    /// The card shown when every section is hidden: a title and an action.
    Card,
    /// An item's details: this many detail lines and the gap under them.
    Details {
        lines: u8,
    },
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub(super) enum BranchSection {
    Local,
    Remote,
}

/// A built-in section of the branch list.
#[derive(Clone, Copy, Debug, Eq, Hash, PartialEq)]
pub(super) enum SidebarSection {
    Worktrees,
    Local,
    Remote,
    Submodules,
    Annex,
    Stashes,
    Shelf,
    Tags,
}

impl SidebarSection {
    pub(super) const COUNT: usize = 8;

    /// The branch list's order. Worktrees come first: they are where the
    /// work happens.
    pub(super) const DEFAULT_ORDER: [Self; Self::COUNT] = [
        Self::Worktrees,
        Self::Local,
        Self::Remote,
        Self::Submodules,
        Self::Annex,
        Self::Stashes,
        Self::Shelf,
        Self::Tags,
    ];

    /// The key of the section's header, which names it in saved folds and
    /// in the hidden set.
    pub(super) const fn storage_key(self) -> &'static str {
        match self {
            Self::Worktrees => WORKTREES_SECTION_KEY,
            Self::Local => LOCAL_SECTION_KEY,
            Self::Remote => REMOTE_SECTION_KEY,
            Self::Submodules => SUBMODULES_SECTION_KEY,
            Self::Annex => ANNEX_SECTION_KEY,
            Self::Stashes => STASH_SECTION_KEY,
            Self::Shelf => SHELF_SECTION_KEY,
            Self::Tags => TAGS_SECTION_KEY,
        }
    }

    /// The section whose header has `key`, if it is a built-in one.
    pub(super) fn for_storage_key(key: &str) -> Option<Self> {
        Self::DEFAULT_ORDER
            .into_iter()
            .find(|section| section.storage_key() == key)
    }

    /// The section as the extension API names it.
    pub(super) const fn builtin(self) -> gitcomet_extension_api::BuiltinSection {
        use gitcomet_extension_api::BuiltinSection;
        match self {
            Self::Worktrees => BuiltinSection::Worktrees,
            Self::Local => BuiltinSection::LocalBranches,
            Self::Remote => BuiltinSection::RemoteBranches,
            Self::Submodules => BuiltinSection::Submodules,
            Self::Annex => BuiltinSection::Annex,
            Self::Stashes => BuiltinSection::Stashes,
            Self::Shelf => BuiltinSection::Shelf,
            Self::Tags => BuiltinSection::Tags,
        }
    }
}

#[derive(Clone, Debug, Eq, Hash, Ord, PartialEq, PartialOrd)]
pub(super) enum BranchMenuTarget {
    Local {
        name: SharedString,
    },
    Remote {
        remote: SharedString,
        branch: SharedString,
    },
}

impl BranchMenuTarget {
    pub(super) fn local(name: impl Into<SharedString>) -> Self {
        Self::Local { name: name.into() }
    }

    pub(super) fn remote(remote: impl Into<SharedString>, branch: impl Into<SharedString>) -> Self {
        Self::Remote {
            remote: remote.into(),
            branch: branch.into(),
        }
    }

    pub(super) const fn section(&self) -> BranchSection {
        match self {
            Self::Local { .. } => BranchSection::Local,
            Self::Remote { .. } => BranchSection::Remote,
        }
    }

    pub(super) fn branch_name(&self) -> &str {
        match self {
            Self::Local { name } => name,
            Self::Remote { branch, .. } => branch,
        }
    }

    pub(super) fn display_name(&self) -> String {
        match self {
            Self::Local { name } => name.to_string(),
            Self::Remote { remote, branch } => format!("{remote}/{branch}"),
        }
    }

    /// Slashes inside a remote name would otherwise run into the branch path.
    pub(super) fn label(&self) -> String {
        match self {
            Self::Remote { remote, branch } if remote.contains('/') => {
                format!("{remote} / {branch}")
            }
            _ => self.display_name(),
        }
    }

    /// Tree labels show the leaf. Reuse the cached full name on pinned
    /// and compact rows unless the remote name needs a visible boundary.
    pub(super) fn row_label(&self, name: &SharedString, full: bool) -> SharedString {
        if !full {
            return SharedString::new(branch_sidebar_branch_label(name));
        }
        match self {
            Self::Remote { remote, .. } if remote.contains('/') => self.label().into(),
            _ => name.clone(),
        }
    }

    /// A colon cannot occur in either ref component, unlike a slash.
    pub(super) fn key(&self) -> String {
        match self {
            Self::Local { name } => format!("{PIN_LOCAL_PREFIX}{name}"),
            Self::Remote { remote, branch } => format!("{PIN_REMOTE_PREFIX}{remote}:{branch}"),
        }
    }

    pub(super) fn history_focus(&self) -> gitcomet_core::domain::HistoryFocus {
        match self {
            Self::Local { name } => gitcomet_core::domain::HistoryFocus::local_branch(name),
            Self::Remote { remote, branch } => {
                gitcomet_core::domain::HistoryFocus::remote_branch(remote, branch)
            }
        }
    }

    pub(super) fn remote_parts(&self) -> Option<(&str, &str)> {
        match self {
            Self::Remote { remote, branch } => Some((remote, branch)),
            Self::Local { .. } => None,
        }
    }
}

type BranchSidebarDepth = u16;

/// Pin spelling used before remote pins stored their slash boundary.
#[cfg(test)]
pub(super) fn branch_pin_storage_key(section: BranchSection, name: &str) -> String {
    match section {
        BranchSection::Local => format!("{PIN_LOCAL_PREFIX}{name}"),
        BranchSection::Remote => format!("{PIN_REMOTE_PREFIX}{name}"),
    }
}

#[cfg(test)]
fn pinned_branch_renders(
    repo: &RepoState,
    key: &str,
    section: BranchSection,
    raw_filter: &str,
) -> bool {
    pinned_root_rows(repo, &BTreeSet::from([key.to_owned()]), raw_filter)
        .iter()
        .filter_map(pinned_row_storage_key)
        .any(|(candidate, _)| candidate == section)
}

/// Older sessions stored `remote:remote/name`. Only honor a flat pin if
/// exactly one loaded ref has that spelling. Resolve all such pins in one
/// pass and retain the saved keys so Unpin removes them from preferences.
pub(super) fn legacy_remote_pins(
    repo: &RepoState,
    pins: &BTreeSet<String>,
) -> FxHashMap<String, String> {
    let mut matches = FxHashMap::default();
    let has_flat_pins = pins.iter().any(|key| {
        key.strip_prefix(PIN_REMOTE_PREFIX)
            .is_some_and(|name| !name.contains(':'))
    });
    if has_flat_pins && let Some(branches) = repo.remote_branches.ready() {
        let mut key = String::new();
        for branch in branches.iter() {
            key.clear();
            key.push_str(PIN_REMOTE_PREFIX);
            key.push_str(&branch.remote);
            key.push('/');
            key.push_str(&branch.name);
            if let Some(saved) = pins.get(&key) {
                matches
                    .entry(saved)
                    .and_modify(|candidate| *candidate = None)
                    .or_insert(Some(branch));
            }
        }
    }
    matches
        .into_iter()
        .filter_map(|(saved, branch)| {
            let branch = branch?;
            let key = BranchMenuTarget::remote(&branch.remote, &branch.name).key();
            Some((key, saved.clone()))
        })
        .collect()
}

/// Avoid walking remote refs on menu open unless there is a matching old pin.
pub(super) fn legacy_pin_for_key(
    repo: &RepoState,
    pins: &BTreeSet<String>,
    key: &str,
) -> Option<String> {
    let (remote, branch) = key.strip_prefix(PIN_REMOTE_PREFIX)?.split_once(':')?;
    if !pins.contains(&format!("{PIN_REMOTE_PREFIX}{remote}/{branch}")) {
        return None;
    }
    legacy_remote_pins(repo, pins).remove(key)
}

/// Parse a stored pin key back into its section and branch name. Unknown
/// prefixes yield `None` so stale keys are ignored rather than mis-rendered.
fn parse_branch_pin_key(key: &str) -> Option<(BranchSection, &str)> {
    if let Some(name) = key.strip_prefix(PIN_LOCAL_PREFIX) {
        Some((BranchSection::Local, name))
    } else {
        key.strip_prefix(PIN_REMOTE_PREFIX)
            .map(|name| (BranchSection::Remote, name))
    }
}

/// Group pins reuse the canonical group key. The remote/path boundary is
/// unambiguous even for remote names containing slashes (`:` is not a ref-name
/// character). Existing branch pin keys continue to load unchanged.
fn parse_group_pin_key(key: &str) -> Option<(BranchSection, Option<&str>, &str)> {
    if let Some(path) = key.strip_prefix(LOCAL_GROUP_PREFIX) {
        return (!path.is_empty()).then_some((BranchSection::Local, None, path));
    }
    let (remote, path) = key.strip_prefix(REMOTE_GROUP_PREFIX)?.split_once(':')?;
    (!remote.is_empty() && !path.is_empty()).then_some((BranchSection::Remote, Some(remote), path))
}

pub(super) fn pinned_row_storage_key(row: &BranchSidebarRow) -> Option<(BranchSection, String)> {
    match row {
        BranchSidebarRow::Branch {
            section,
            target,
            depth: 0,
            ..
        } => Some((*section, target.key())),
        BranchSidebarRow::GroupHeader {
            section,
            collapse_key,
            depth: 0,
            ..
        } => Some((*section, collapse_key.to_string())),
        _ => None,
    }
}

/// Use the same Git directory as the preference store, including its
/// canonicalization. Before discovery only the checkout path is known.
pub(super) fn layout_path(repo: &RepoState) -> &std::path::Path {
    use gitcomet_state::model::RepositoryKey;
    match repo.shared_preferences.as_ref().map(|prefs| &prefs.key) {
        Some(RepositoryKey::CommonDir(path) | RepositoryKey::Worktree(path)) => path,
        None => repo.common_dir.as_deref().unwrap_or(&repo.spec.workdir),
    }
}

pub(super) const fn local_section_storage_key() -> &'static str {
    LOCAL_SECTION_KEY
}

pub(super) const fn remote_section_storage_key() -> &'static str {
    REMOTE_SECTION_KEY
}

pub(super) const fn submodules_section_storage_key() -> &'static str {
    SUBMODULES_SECTION_KEY
}

pub(super) const fn stash_section_storage_key() -> &'static str {
    STASH_SECTION_KEY
}

pub(super) const fn tags_section_storage_key() -> &'static str {
    TAGS_SECTION_KEY
}

pub(super) fn remote_header_storage_key(name: &str) -> String {
    let mut key = String::with_capacity(REMOTE_HEADER_GROUP_PREFIX.len() + name.len());
    key.push_str(REMOTE_HEADER_GROUP_PREFIX);
    key.push_str(name);
    key
}

pub(super) fn local_group_storage_key(path: &str) -> String {
    let mut key = String::with_capacity(LOCAL_GROUP_PREFIX.len() + path.len());
    key.push_str(LOCAL_GROUP_PREFIX);
    key.push_str(path);
    key
}

pub(super) fn remote_group_storage_key(remote: &str, path: &str) -> String {
    let mut key = String::with_capacity(REMOTE_GROUP_PREFIX.len() + remote.len() + 1 + path.len());
    key.push_str(REMOTE_GROUP_PREFIX);
    key.push_str(remote);
    key.push(':');
    key.push_str(path);
    key
}

pub(super) fn stash_row_key(key: &StashKey) -> String {
    format!(
        "stash:{}:{:?}:{}:{}",
        key.id.0, key.created_at, key.older_copies, key.message
    )
}

#[derive(Clone, Debug, Eq, PartialEq)]
pub(super) enum BranchSidebarRow {
    /// An extension section's header. It folds like a built-in section's.
    ContributionHeader {
        section: usize,
        title: SharedString,
        collapsed: bool,
        collapse_key: SharedString,
        count: Option<usize>,
    },
    ContributionItem {
        section: usize,
        /// The section's group the row is in, if any.
        group: Option<usize>,
        row: usize,
        label: SharedString,
        /// The label and the row's other text, which search matches.
        search_text: SharedString,
        key: SharedString,
    },
    /// A contributed section's collapsible line over some of its rows.
    ContributionGroup {
        section: usize,
        group: usize,
        label: SharedString,
        collapsed: bool,
        collapse_key: SharedString,
    },
    /// What an empty contributed section says instead of rows.
    ContributionCaption {
        section: usize,
        text: SharedString,
    },
    SectionHeader {
        section: BranchSection,
        collapsed: bool,
        collapse_key: SharedString,
        /// Items in the section once loaded; folders do not count.
        count: Option<usize>,
    },
    SectionSpacer,
    /// Every section is hidden: the card that leads to Settings, which
    /// brings them back. [`RowHeight::Card`] tall.
    AllSectionsHidden,
    Placeholder {
        section: BranchSection,
        message: SharedString,
    },
    RemoteHeader {
        name: SharedString,
        count: usize,
        collapsed: bool,
        collapse_key: SharedString,
        hidden_in_history: bool,
    },
    GroupHeader {
        label: SharedString,
        count: usize,
        /// The group's full slash path with no trailing separator (`feat`,
        /// `feat/sub`), which `label` alone cannot give: it is only the last
        /// segment. Everything acting on the group's members needs the whole
        /// path to match branch names against.
        path: SharedString,
        /// The owning remote for a `Remote` group, `None` for a local one. Also
        /// absent from `label`, and needed to tell `origin/feat` apart from
        /// `upstream/feat`.
        remote: Option<SharedString>,
        section: BranchSection,
        depth: BranchSidebarDepth,
        collapsed: bool,
        collapse_key: SharedString,
    },
    Branch {
        name: SharedString,
        target: BranchMenuTarget,
        section: BranchSection,
        depth: BranchSidebarDepth,
        muted: bool,
        divergence_ahead: Option<NonZeroU32>,
        divergence_behind: Option<NonZeroU32>,
        /// Whether the branch tracks an upstream, and whether that is gone.
        upstream: SidebarUpstream,
        is_head: bool,
        is_upstream: bool,
        committed_at: Option<i64>,
    },
    WorktreesHeader {
        collapsed: bool,
        collapse_key: SharedString,
        count: Option<usize>,
    },
    WorktreePlaceholder {
        message: SharedString,
    },
    WorktreeItem {
        path: std::path::PathBuf,
        branch: Option<SharedString>,
        detached: bool,
        is_active: bool,
    },
    SubmodulesHeader {
        collapsed: bool,
        collapse_key: SharedString,
        count: Option<usize>,
    },
    SubmodulePlaceholder {
        message: SharedString,
        can_load: bool,
    },
    SubmoduleItem {
        path: std::path::PathBuf,
        status: SubmoduleStatus,
        recorded_head: CommitId,
        checked_out_head: Option<CommitId>,
        /// The branch it has checked out; `None` when detached or not loaded.
        branch: Option<SharedString>,
        nested: bool,
        sync: Option<gitcomet_core::domain::SubmoduleSync>,
    },
    /// git-annex: the repositories and special remotes content can live in.
    AnnexHeader {
        collapsed: bool,
        collapse_key: SharedString,
        count: Option<usize>,
        /// e.g. "numcopies 2" or "adjusted (unlocked)".
        summary: Option<SharedString>,
    },
    AnnexPlaceholder {
        message: SharedString,
        /// This clone has not run `git annex init` yet.
        can_init: bool,
        /// Files were left stale by an interrupted command; offer a restage.
        can_restage: bool,
    },
    AnnexRepositoryItem {
        uuid: SharedString,
        name: SharedString,
        /// Type and trust, e.g. "directory · untrusted".
        detail: SharedString,
        here: bool,
        untrusted: bool,
    },
    StashHeader {
        collapsed: bool,
        collapse_key: SharedString,
        count: Option<usize>,
    },
    StashPlaceholder {
        message: SharedString,
    },
    ShelfHeader {
        collapsed: bool,
        collapse_key: SharedString,
        count: Option<usize>,
    },
    ShelfPlaceholder {
        message: SharedString,
    },
    ShelfItem {
        id: gitcomet_core::shelf::ShelfId,
        title: SharedString,
        /// The branch it was shelved from; `None` on a detached HEAD.
        branch: Option<SharedString>,
        files: usize,
        time: std::time::SystemTime,
    },
    StashItem {
        stash: StashTarget,
        /// The message's one-line name, without git's "On main:" prefix.
        title: SharedString,
        /// The branch the stash was made on; `None` on a detached HEAD.
        branch: Option<SharedString>,
    },
    TagsHeader {
        collapsed: bool,
        collapse_key: SharedString,
        count: Option<usize>,
    },
    TagPlaceholder {
        message: SharedString,
    },
    TagItem {
        name: SharedString,
        target: CommitId,
        created: Option<std::time::SystemTime>,
    },
    /// The details open under the item row just before it.
    ItemDetails {
        lines: std::rc::Rc<[super::sidebar_details::DetailLine]>,
    },
}

impl BranchSidebarRow {
    /// Whether a branch-list row is something a search finds, rather than a
    /// heading grouping what it found.
    pub(super) fn searchable(&self) -> bool {
        matches!(
            self,
            Self::Branch { .. }
                | Self::ContributionItem { .. }
                | Self::WorktreeItem { .. }
                | Self::SubmoduleItem { .. }
                | Self::AnnexRepositoryItem { .. }
                | Self::StashItem { .. }
                | Self::ShelfItem { .. }
                | Self::TagItem { .. }
        )
    }

    pub(super) fn collapse(&mut self) {
        if let Self::SectionHeader { collapsed, .. }
        | Self::WorktreesHeader { collapsed, .. }
        | Self::SubmodulesHeader { collapsed, .. }
        | Self::AnnexHeader { collapsed, .. }
        | Self::StashHeader { collapsed, .. }
        | Self::ShelfHeader { collapsed, .. }
        | Self::TagsHeader { collapsed, .. }
        | Self::ContributionHeader { collapsed, .. }
        | Self::GroupHeader { collapsed, .. }
        | Self::RemoteHeader { collapsed, .. }
        | Self::ContributionGroup { collapsed, .. } = self
        {
            *collapsed = true;
        }
    }

    pub(super) fn height(&self) -> RowHeight {
        match self {
            Self::SectionHeader { .. }
            | Self::WorktreesHeader { .. }
            | Self::SubmodulesHeader { .. }
            | Self::AnnexHeader { .. }
            | Self::StashHeader { .. }
            | Self::ShelfHeader { .. }
            | Self::TagsHeader { .. }
            | Self::ContributionHeader { .. } => RowHeight::Section,
            Self::SectionSpacer => RowHeight::SectionGap,
            Self::AllSectionsHidden => RowHeight::Card,
            Self::ItemDetails { lines } => RowHeight::Details {
                lines: u8::try_from(lines.len()).unwrap_or(u8::MAX),
            },
            _ => RowHeight::Line,
        }
    }

    /// A section header with its item count dropped; any other row as it is.
    pub(super) fn without_count(mut self) -> Self {
        if let Self::SectionHeader { count, .. }
        | Self::WorktreesHeader { count, .. }
        | Self::SubmodulesHeader { count, .. }
        | Self::AnnexHeader { count, .. }
        | Self::StashHeader { count, .. }
        | Self::ShelfHeader { count, .. }
        | Self::TagsHeader { count, .. }
        | Self::ContributionHeader { count, .. } = &mut self
        {
            *count = None;
        }
        self
    }
}

#[derive(Clone, Copy, Default)]
struct SlashTreeLeafMeta {
    marks: SidebarSyncMarks,
    committed_at: Option<i64>,
    is_head: bool,
}

#[derive(Default)]
struct SlashTree<'a> {
    count: usize,
    is_leaf: bool,
    leaf_meta_index: Option<NonZeroU32>,
    children: BTreeMap<&'a str, SlashTree<'a>>,
}

impl<'a> SlashTree<'a> {
    fn insert(&mut self, name: &'a str) {
        self.insert_with_leaf_meta_index(name, None);
    }

    /// Pinned groups and the main tree use the same one-based metadata index.
    fn insert_local(
        &mut self,
        branch: &'a Branch,
        head: Option<&str>,
        metadata: &mut Vec<SlashTreeLeafMeta>,
    ) {
        metadata.push(SlashTreeLeafMeta {
            marks: branch_sidebar_sync_marks(branch),
            committed_at: branch.committed_at,
            is_head: head == Some(branch.name.as_str()),
        });
        let index = u32::try_from(metadata.len())
            .ok()
            .and_then(NonZeroU32::new)
            .expect("branch sidebar local leaf meta index overflow");
        self.insert_with_leaf_meta_index(&branch.name, Some(index));
    }

    fn insert_with_leaf_meta_index(&mut self, name: &'a str, leaf_meta_index: Option<NonZeroU32>) {
        let mut node = self;
        let bytes = name.as_bytes();
        let mut segment_start = 0;
        while segment_start < bytes.len() {
            while segment_start < bytes.len() && bytes[segment_start] == b'/' {
                segment_start += 1;
            }
            if segment_start >= bytes.len() {
                break;
            }

            let mut segment_end = segment_start;
            while segment_end < bytes.len() && bytes[segment_end] != b'/' {
                segment_end += 1;
            }

            node = node
                .children
                .entry(&name[segment_start..segment_end])
                .or_default();
            node.count += 1;
            segment_start = segment_end;
        }
        node.is_leaf = true;
        node.leaf_meta_index = leaf_meta_index;
    }
}

struct RemoteBranchGroup<'a> {
    name: &'a str,
    branches: Vec<&'a str>,
}

/// What a worktree's tooltip lines need to know about it.
#[derive(Clone, Copy, Debug)]
pub(in crate::view) struct TooltipWorktree<'a> {
    pub(in crate::view) path: &'a std::path::Path,
    /// Its directory is gone from disk, or lost its `.git` link.
    pub(in crate::view) missing: bool,
    /// Uncommitted changes as (added, modified, deleted).
    pub(in crate::view) changes: Option<(usize, usize, usize)>,
}

/// The branch a sidebar branch tooltip describes.
#[derive(Clone, Copy, Debug)]
pub(in crate::view) enum TooltipBranch<'a> {
    Local {
        branch: Option<&'a Branch>,
        is_head: bool,
        worktree: Option<TooltipWorktree<'a>>,
    },
    Remote {
        remote: Option<&'a gitcomet_core::domain::RemoteBranch>,
        /// The tip's committer date, Unix seconds, once ref metadata loaded.
        committed_at: Option<i64>,
        is_upstream: bool,
    },
}

/// A branch row's tooltip, styled like the log's branch hover: the full name
/// in bold beside a branch icon in the same colour, then when its tip was
/// committed and the commit. A local branch adds whether it is current, its
/// upstream, push and pull state, and the worktree it is checked out in with
/// that worktree's changes; a remote one its remote and whether it is the
/// current branch's upstream.
pub(in crate::view) fn branch_sidebar_branch_tooltip(
    theme: AppTheme,
    full_name: &str,
    kind: TooltipBranch<'_>,
    now: std::time::SystemTime,
) -> gitcomet_ui_kit::tooltip::RichTooltip {
    use gitcomet_ui_kit::tooltip::{RichTooltip, TooltipTone};
    let muted = theme.colors.foreground.secondary;
    let age = |committed_at: Option<i64>| {
        committed_at.map(|secs| date_time::format_relative_time(secs, now))
    };
    // The icon takes the name's colour, as it does on the row.
    let mut tooltip = RichTooltip::default()
        .icon("icons/git_branch.svg", theme.colors.foreground.emphasis)
        .text(full_name.to_owned(), TooltipTone::Title);
    match kind {
        TooltipBranch::Local {
            branch,
            is_head,
            worktree,
        } => {
            if is_head {
                tooltip = tooltip.text(" · current branch", TooltipTone::Muted);
            }
            if let Some(branch) = branch {
                // When the branch last moved, right under its name.
                tooltip = commit_age_tooltip_line(
                    theme,
                    tooltip,
                    age(branch.committed_at),
                    Some(branch.target.as_ref()),
                );
                tooltip = branch_sync_tooltip_lines(theme, tooltip, branch);
            }
            if let Some(worktree) = worktree {
                tooltip = tooltip
                    .line()
                    .icon("icons/git_worktree.svg", muted)
                    .text("Checked out in ", TooltipTone::Muted)
                    .text(worktree.path.display().to_string(), TooltipTone::Normal);
                if worktree.missing {
                    tooltip = missing_worktree_tooltip_lines(theme, tooltip);
                }
                if let Some(changes) = worktree.changes {
                    tooltip = changes_tooltip_line(theme, tooltip, changes);
                }
            }
        }
        TooltipBranch::Remote {
            remote,
            committed_at,
            is_upstream,
        } => {
            tooltip = commit_age_tooltip_line(
                theme,
                tooltip,
                age(committed_at),
                remote.map(|remote| remote.target.as_ref()),
            );
            if let Some(remote) = remote {
                tooltip = tooltip
                    .line()
                    .icon("icons/cloud.svg", muted)
                    .text("Remote ", TooltipTone::Muted)
                    .text(remote.remote.clone(), TooltipTone::Normal);
            }
            if is_upstream {
                tooltip = tooltip
                    .line()
                    .icon("icons/cloud.svg", muted)
                    .text("Upstream of the current branch", TooltipTone::Muted);
            }
        }
    }
    tooltip
}

/// The warning a worktree whose directory is gone carries in its tooltips.
pub(in crate::view) fn missing_worktree_tooltip_lines(
    theme: AppTheme,
    tooltip: gitcomet_ui_kit::tooltip::RichTooltip,
) -> gitcomet_ui_kit::tooltip::RichTooltip {
    use gitcomet_ui_kit::tooltip::TooltipTone;
    let warning = theme.colors.status.warning.foreground;
    tooltip
        .line()
        .icon("icons/warning.svg", warning)
        .text(
            "This directory is missing or is no longer a Git worktree.",
            TooltipTone::Color(warning),
        )
        .line()
        .text(
            "Remove the worktree to clear it from Git.",
            TooltipTone::Muted,
        )
}

pub(in crate::view) fn worktree_change_kinds(
    theme: AppTheme,
    (added, modified, deleted): (usize, usize, usize),
) -> impl Iterator<Item = (&'static str, gpui::Rgba, usize, &'static str)> {
    [
        (
            "icons/pencil.svg",
            theme.colors.sidebar.warning,
            modified,
            "modified",
        ),
        (
            "icons/plus.svg",
            theme.colors.sidebar.success,
            added,
            "added",
        ),
        (
            "icons/minus.svg",
            theme.colors.sidebar.danger,
            deleted,
            "deleted",
        ),
    ]
    .into_iter()
    .filter(|(_, _, count, _)| *count != 0)
}

pub(in crate::view) fn changes_tooltip_line(
    theme: AppTheme,
    mut tooltip: gitcomet_ui_kit::tooltip::RichTooltip,
    changes: (usize, usize, usize),
) -> gitcomet_ui_kit::tooltip::RichTooltip {
    use gitcomet_ui_kit::tooltip::TooltipTone;
    for (ix, (icon, color, count, what)) in worktree_change_kinds(theme, changes).enumerate() {
        tooltip = if ix == 0 {
            tooltip.line()
        } else {
            tooltip.text("  ", TooltipTone::Muted)
        };
        tooltip = tooltip
            .icon(icon, color)
            .text(format!("{count} {what}"), TooltipTone::Color(color));
    }
    tooltip
}

/// Abbreviated commit ids in tooltips, as the log shows them.
pub(in crate::view) const TOOLTIP_SHORT_SHA_LEN: usize = 7;

/// A tooltip line saying how long ago something last changed, in plain text
/// beside a clock so it reads at a glance, with its commit's short id muted.
/// Shared by the branch and worktree rows' tooltips.
pub(in crate::view) fn commit_age_tooltip_line(
    theme: AppTheme,
    tooltip: gitcomet_ui_kit::tooltip::RichTooltip,
    age: Option<String>,
    commit: Option<&str>,
) -> gitcomet_ui_kit::tooltip::RichTooltip {
    use gitcomet_ui_kit::tooltip::TooltipTone;
    let short = commit.map(|id| id.chars().take(TOOLTIP_SHORT_SHA_LEN).collect::<String>());
    match (age, short) {
        (Some(age), short) => {
            let tooltip = tooltip
                .line()
                .icon("icons/clock.svg", theme.colors.foreground.primary)
                .text(age, TooltipTone::Normal);
            match short {
                Some(short) => tooltip.text(format!(" · {short}"), TooltipTone::Muted),
                None => tooltip,
            }
        }
        (None, Some(short)) => tooltip
            .line()
            .icon("icons/git_commit.svg", theme.colors.foreground.secondary)
            .text(short, TooltipTone::Muted),
        (None, None) => tooltip,
    }
}

/// A local branch's upstream and push and pull state as tooltip lines, shared
/// by the branch and worktree rows' tooltips.
pub(in crate::view) fn branch_sync_tooltip_lines(
    theme: AppTheme,
    mut tooltip: gitcomet_ui_kit::tooltip::RichTooltip,
    branch: &Branch,
) -> gitcomet_ui_kit::tooltip::RichTooltip {
    use crate::view::caches::HistoryBranchSync;
    use gitcomet_ui_kit::tooltip::TooltipTone;
    let muted = theme.colors.foreground.secondary;
    let sync = HistoryBranchSync::of(branch);
    let upstream_name = branch
        .upstream
        .as_ref()
        .map(|upstream| format!("{}/{}", upstream.remote, upstream.branch));
    tooltip = match (&upstream_name, sync) {
        (_, HistoryBranchSync::UpstreamGone) => tooltip
            .line()
            .icon("icons/cloud_off.svg", muted)
            .text("Its remote branch was deleted", TooltipTone::Muted),
        (Some(upstream), _) => tooltip
            .line()
            .icon("icons/cloud.svg", muted)
            .text("Tracks ", TooltipTone::Muted)
            .text(upstream.clone(), TooltipTone::Normal),
        (None, _) => tooltip
            .line()
            .icon(gitcomet_ui_kit::icons::NO_UPSTREAM_ICON_PATH, muted)
            .text("No upstream", TooltipTone::Muted),
    };
    let commits = |count: usize| {
        if count == 1 {
            "1 commit".to_owned()
        } else {
            format!("{count} commits")
        }
    };
    let ahead_color = theme.colors.status.success.foreground;
    let behind_color = theme.colors.status.warning.foreground;
    match sync {
        HistoryBranchSync::Tracking { ahead, behind } => {
            if ahead > 0 {
                tooltip = tooltip
                    .line()
                    .icon("icons/arrow_up.svg", ahead_color)
                    .text(commits(ahead), TooltipTone::Color(ahead_color))
                    .text(" to push", TooltipTone::Muted);
            }
            if behind > 0 {
                tooltip = tooltip
                    .line()
                    .icon("icons/arrow_down.svg", behind_color)
                    .text(commits(behind), TooltipTone::Color(behind_color))
                    .text(" to pull", TooltipTone::Muted);
            }
        }
        HistoryBranchSync::Unpushed { commits: count } => {
            tooltip = tooltip
                .line()
                .icon("icons/arrow_up.svg", muted)
                .text(commits(count), TooltipTone::Normal)
                .text(" only on this computer", TooltipTone::Muted);
        }
        HistoryBranchSync::Settled | HistoryBranchSync::UpstreamGone => {}
    }
    tooltip
}

pub(in crate::view) fn branch_sidebar_branch_label(full_name: &str) -> &str {
    full_name
        .rsplit_once('/')
        .map_or(full_name, |(_, label)| label)
}

#[cfg(any(test, feature = "benchmarks"))]
pub(in crate::view) fn branch_sidebar_worktree_label(
    branch: Option<&str>,
    detached: bool,
    path_display: &str,
) -> SharedString {
    const SEPARATOR: &str = "  ";
    const DETACHED_LABEL: &str = "(detached)";

    match branch {
        Some(branch) => {
            let mut label =
                String::with_capacity(branch.len() + SEPARATOR.len() + path_display.len());
            label.push_str(branch);
            label.push_str(SEPARATOR);
            label.push_str(path_display);
            label.into()
        }
        None if detached => {
            let mut label =
                String::with_capacity(DETACHED_LABEL.len() + SEPARATOR.len() + path_display.len());
            label.push_str(DETACHED_LABEL);
            label.push_str(SEPARATOR);
            label.push_str(path_display);
            label.into()
        }
        None => SharedString::new(path_display),
    }
}

pub(in crate::view) fn branch_sidebar_divergence_label(count: NonZeroU32) -> SharedString {
    count.get().to_string().into()
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub(in crate::view) struct BranchSidebarSourceFingerprint(u64);

#[derive(Clone, Debug, Eq, PartialEq)]
pub(in crate::view) struct BranchSidebarSourceFingerprintParts {
    annex_refs_hidden: bool,
    annex_rev: u64,
    annex_reuse_identity: fingerprint::LoadableArcIdentity,
    annex_hash: u64,
    local_revs: (u64, u64),
    local_hash: u64,
    local_reuse_key: u64,
    remote_revs: (u64, u64, u64, u64),
    remote_hash: u64,
    remote_reuse_key: u64,
    history_hidden_remotes: BTreeSet<String>,
    worktree_rev: u64,
    worktree_hash: u64,
    worktree_reuse_identity: fingerprint::LoadableArcIdentity,
    submodule_rev: u64,
    submodule_hash: u64,
    submodule_reuse_identity: fingerprint::LoadableArcIdentity,
    stash_rev: u64,
    stash_hash: u64,
    stash_reuse_identity: fingerprint::LoadableArcIdentity,
    shelf_hash: u64,
    tags_rev: u64,
    tags_hash: u64,
    tags_reuse_identity: fingerprint::LoadableArcIdentity,
}

impl BranchSidebarSourceFingerprintParts {
    fn for_repo(repo: &RepoState, reuse: Option<&Self>) -> Self {
        let annex_refs_hidden = repo.annex_refs_hidden;
        let annex_rev = repo.large_file_support_rev;
        let annex_reuse_identity = fingerprint::loadable_arc_identity(&repo.large_file_support);
        let local_revs = (repo.head_branch_rev, repo.branches_rev);
        let local_reuse_key = branch_sidebar_local_reuse_key(repo);
        let remote_revs = (
            repo.head_branch_rev,
            repo.branches_rev,
            repo.remotes_rev,
            repo.remote_branches_rev,
        );
        let remote_reuse_key = branch_sidebar_remote_reuse_key(repo);
        let worktree_rev = repo.worktrees_rev;
        let worktree_reuse_identity = fingerprint::loadable_arc_identity(&repo.worktrees);
        let submodule_rev = repo.submodules_rev;
        let submodule_reuse_identity = fingerprint::loadable_arc_identity(&repo.submodules);
        let stash_rev = repo.stashes_rev;
        let stash_reuse_identity = fingerprint::loadable_arc_identity(&repo.stashes);
        let tags_rev = repo.tags_rev;
        let tags_reuse_identity = fingerprint::loadable_arc_identity(&repo.tags);

        Self {
            annex_refs_hidden,
            annex_rev,
            annex_reuse_identity,
            annex_hash: reuse
                .filter(|parts| {
                    parts.annex_refs_hidden == annex_refs_hidden
                        && parts.annex_rev == annex_rev
                        && parts.annex_reuse_identity == annex_reuse_identity
                })
                .map_or_else(
                    || branch_sidebar_annex_source_hash(repo),
                    |parts| parts.annex_hash,
                ),
            local_revs,
            local_reuse_key,
            local_hash: reuse
                .filter(|parts| {
                    parts.local_revs == local_revs || parts.local_reuse_key == local_reuse_key
                })
                .map_or_else(
                    || branch_sidebar_local_source_hash(repo),
                    |parts| parts.local_hash,
                ),
            remote_revs,
            remote_reuse_key,
            history_hidden_remotes: repo.history_hidden_remotes().clone(),
            remote_hash: reuse
                .filter(|parts| {
                    parts.remote_revs == remote_revs || parts.remote_reuse_key == remote_reuse_key
                })
                .map_or_else(
                    || branch_sidebar_remote_source_hash(repo),
                    |parts| parts.remote_hash,
                ),
            worktree_rev,
            worktree_reuse_identity,
            worktree_hash: reuse
                .filter(|parts| {
                    parts.worktree_rev == worktree_rev
                        || parts.worktree_reuse_identity == worktree_reuse_identity
                })
                .map_or_else(
                    || branch_sidebar_worktree_source_hash(repo),
                    |parts| parts.worktree_hash,
                ),
            submodule_rev,
            submodule_reuse_identity,
            submodule_hash: reuse
                .filter(|parts| {
                    parts.submodule_rev == submodule_rev
                        || parts.submodule_reuse_identity == submodule_reuse_identity
                })
                .map_or_else(
                    || branch_sidebar_submodule_source_hash(repo),
                    |parts| parts.submodule_hash,
                ),
            stash_rev,
            stash_reuse_identity,
            stash_hash: reuse
                .filter(|parts| {
                    parts.stash_rev == stash_rev
                        || parts.stash_reuse_identity == stash_reuse_identity
                })
                .map_or_else(
                    || branch_sidebar_stash_source_hash(repo),
                    |parts| parts.stash_hash,
                ),
            shelf_hash: branch_sidebar_shelf_source_hash(repo),
            tags_rev,
            tags_reuse_identity,
            tags_hash: reuse
                .filter(|parts| {
                    parts.tags_rev == tags_rev || parts.tags_reuse_identity == tags_reuse_identity
                })
                .map_or_else(
                    || branch_sidebar_tags_source_hash(repo),
                    |parts| parts.tags_hash,
                ),
        }
    }

    fn fingerprint(&self) -> BranchSidebarSourceFingerprint {
        let mut hasher = FxHasher::default();
        0u8.hash(&mut hasher);
        self.local_hash.hash(&mut hasher);
        1u8.hash(&mut hasher);
        self.remote_hash.hash(&mut hasher);
        2u8.hash(&mut hasher);
        self.worktree_hash.hash(&mut hasher);
        3u8.hash(&mut hasher);
        self.submodule_hash.hash(&mut hasher);
        4u8.hash(&mut hasher);
        self.stash_hash.hash(&mut hasher);
        8u8.hash(&mut hasher);
        self.shelf_hash.hash(&mut hasher);
        5u8.hash(&mut hasher);
        self.annex_hash.hash(&mut hasher);
        7u8.hash(&mut hasher);
        self.tags_hash.hash(&mut hasher);
        6u8.hash(&mut hasher);
        self.history_hidden_remotes.hash(&mut hasher);
        BranchSidebarSourceFingerprint(hasher.finish())
    }
}

pub(in crate::view) fn branch_sidebar_source_fingerprint(
    repo: &RepoState,
    reuse: Option<&BranchSidebarSourceFingerprintParts>,
) -> (
    BranchSidebarSourceFingerprint,
    BranchSidebarSourceFingerprintParts,
) {
    let parts = BranchSidebarSourceFingerprintParts::for_repo(repo, reuse);
    (parts.fingerprint(), parts)
}

#[inline]
pub(in crate::view) fn branch_sidebar_source_matches_cached(
    repo: &RepoState,
    cached: &BranchSidebarSourceFingerprintParts,
) -> bool {
    if cached.annex_refs_hidden != repo.annex_refs_hidden
        || cached.annex_rev != repo.large_file_support_rev
        || cached.annex_reuse_identity
            != fingerprint::loadable_arc_identity(&repo.large_file_support)
    {
        return false;
    }
    let local_revs = (repo.head_branch_rev, repo.branches_rev);
    if cached.local_revs != local_revs
        && cached.local_reuse_key != branch_sidebar_local_reuse_key(repo)
    {
        return false;
    }

    let remote_revs = (
        repo.head_branch_rev,
        repo.branches_rev,
        repo.remotes_rev,
        repo.remote_branches_rev,
    );
    if cached.remote_revs != remote_revs
        && cached.remote_reuse_key != branch_sidebar_remote_reuse_key(repo)
    {
        return false;
    }
    if cached.history_hidden_remotes != *repo.history_hidden_remotes() {
        return false;
    }

    let worktree_rev = repo.worktrees_rev;
    if cached.worktree_rev != worktree_rev
        && cached.worktree_reuse_identity != fingerprint::loadable_arc_identity(&repo.worktrees)
    {
        return false;
    }

    let submodule_rev = repo.submodules_rev;
    if cached.submodule_rev != submodule_rev
        && cached.submodule_reuse_identity != fingerprint::loadable_arc_identity(&repo.submodules)
    {
        return false;
    }

    if cached.tags_rev != repo.tags_rev
        && cached.tags_reuse_identity != fingerprint::loadable_arc_identity(&repo.tags)
    {
        return false;
    }

    if cached.shelf_hash != branch_sidebar_shelf_source_hash(repo) {
        return false;
    }

    let stash_rev = repo.stashes_rev;
    cached.stash_rev == stash_rev
        || cached.stash_reuse_identity == fingerprint::loadable_arc_identity(&repo.stashes)
}

fn hash_branch_sidebar_local_source<H: Hasher>(repo: &RepoState, hasher: &mut H) {
    fingerprint::hash_loadable_kind(&repo.head_branch, hasher);
    if let Loadable::Ready(head_branch) = &repo.head_branch {
        head_branch.hash(hasher);
    }

    fingerprint::hash_loadable_kind(&repo.branches, hasher);
    if let Loadable::Ready(branches) = &repo.branches {
        for branch in branches.iter() {
            branch.name.hash(hasher);
            branch.committed_at.hash(hasher);
            match branch.divergence {
                Some(divergence) => {
                    true.hash(hasher);
                    divergence.ahead.hash(hasher);
                    divergence.behind.hash(hasher);
                }
                None => false.hash(hasher),
            }
            // The row's push/pull marks also read these.
            branch.upstream.is_some().hash(hasher);
            branch.publication.hash(hasher);
        }
    }
}

fn branch_sidebar_local_source_hash(repo: &RepoState) -> u64 {
    let mut hasher = FxHasher::default();
    hash_branch_sidebar_local_source(repo, &mut hasher);
    hasher.finish()
}

fn branch_sidebar_head_reuse_key(repo: &RepoState) -> u64 {
    let mut hasher = FxHasher::default();
    fingerprint::hash_loadable_kind(&repo.head_branch, &mut hasher);
    if let Loadable::Ready(head_branch) = &repo.head_branch {
        head_branch.hash(&mut hasher);
    }
    hasher.finish()
}

// Branch/ref collections are treated as immutable Arc snapshots in the store, so
// their pointer identities are a valid no-change signal for cache-source reuse.
fn branch_sidebar_local_reuse_key(repo: &RepoState) -> u64 {
    let mut hasher = FxHasher::default();
    branch_sidebar_head_reuse_key(repo).hash(&mut hasher);
    fingerprint::hash_loadable_arc(&repo.branches, &mut hasher);
    hasher.finish()
}

fn hash_branch_sidebar_remote_source<H: Hasher>(repo: &RepoState, hasher: &mut H) {
    fingerprint::hash_loadable_kind(&repo.head_branch, hasher);
    if let Loadable::Ready(head_branch) = &repo.head_branch {
        head_branch.hash(hasher);
    }

    fingerprint::hash_loadable_kind(&repo.branches, hasher);
    if let Loadable::Ready(branches) = &repo.branches {
        for branch in branches.iter() {
            branch.name.hash(hasher);
            match &branch.upstream {
                Some(upstream) => {
                    true.hash(hasher);
                    upstream.remote.hash(hasher);
                    upstream.branch.hash(hasher);
                }
                None => false.hash(hasher),
            }
        }
    }

    fingerprint::hash_loadable_kind(&repo.remotes, hasher);
    if let Loadable::Ready(remotes) = &repo.remotes {
        for remote in remotes.iter() {
            remote.name.hash(hasher);
        }
    }

    fingerprint::hash_loadable_kind(&repo.remote_branches, hasher);
    if let Loadable::Ready(remote_branches) = &repo.remote_branches {
        for branch in remote_branches.iter() {
            branch.remote.hash(hasher);
            branch.name.hash(hasher);
        }
    }
}

fn branch_sidebar_remote_source_hash(repo: &RepoState) -> u64 {
    let mut hasher = FxHasher::default();
    hash_branch_sidebar_remote_source(repo, &mut hasher);
    hasher.finish()
}

fn branch_sidebar_remote_reuse_key(repo: &RepoState) -> u64 {
    let mut hasher = FxHasher::default();
    branch_sidebar_head_reuse_key(repo).hash(&mut hasher);
    fingerprint::hash_loadable_arc(&repo.branches, &mut hasher);
    fingerprint::hash_loadable_arc(&repo.remotes, &mut hasher);
    fingerprint::hash_loadable_arc(&repo.remote_branches, &mut hasher);
    hasher.finish()
}

fn hash_branch_sidebar_worktree_source<H: Hasher>(repo: &RepoState, hasher: &mut H) {
    repo.spec.workdir.hash(hasher);
    fingerprint::hash_loadable_kind(&repo.worktrees, hasher);
    if let Loadable::Ready(worktrees) = &repo.worktrees {
        for worktree in worktrees.iter() {
            worktree.path.hash(hasher);
            worktree.branch.hash(hasher);
            worktree.detached.hash(hasher);
            worktree.missing.hash(hasher);
        }
    }
}

fn branch_sidebar_worktree_source_hash(repo: &RepoState) -> u64 {
    let mut hasher = FxHasher::default();
    hash_branch_sidebar_worktree_source(repo, &mut hasher);
    hasher.finish()
}

fn branch_sidebar_annex_source_hash(repo: &RepoState) -> u64 {
    let mut hasher = FxHasher::default();
    repo.annex_refs_hidden.hash(&mut hasher);
    fingerprint::hash_loadable_kind(&repo.large_file_support, &mut hasher);
    if let Loadable::Ready(support) = &repo.large_file_support {
        support.annex.hash(&mut hasher);
    }
    hasher.finish()
}

fn hash_branch_sidebar_submodule_source<H: Hasher>(repo: &RepoState, hasher: &mut H) {
    fingerprint::hash_loadable_kind(&repo.submodules, hasher);
    if let Loadable::Ready(submodules) = &repo.submodules {
        for submodule in submodules.iter() {
            submodule.path.hash(hasher);
            submodule.recorded_head.hash(hasher);
            submodule.checked_out_head.hash(hasher);
            submodule.branch.hash(hasher);
            submodule.nested.hash(hasher);
            submodule.sync.hash(hasher);
            match submodule.status {
                SubmoduleStatus::UpToDate => 0u8.hash(hasher),
                SubmoduleStatus::NotInitialized => 1u8.hash(hasher),
                SubmoduleStatus::HeadMismatch => 2u8.hash(hasher),
                SubmoduleStatus::MergeConflict => 3u8.hash(hasher),
                SubmoduleStatus::MissingMapping => 4u8.hash(hasher),
                SubmoduleStatus::Unknown(value) => {
                    5u8.hash(hasher);
                    value.hash(hasher);
                }
            }
        }
    }
}

fn branch_sidebar_submodule_source_hash(repo: &RepoState) -> u64 {
    let mut hasher = FxHasher::default();
    hash_branch_sidebar_submodule_source(repo, &mut hasher);
    hasher.finish()
}

fn hash_branch_sidebar_stash_source<H: Hasher>(repo: &RepoState, hasher: &mut H) {
    fingerprint::hash_loadable_kind(&repo.stashes, hasher);
    for stash in repo.stash_targets() {
        stash.hash(hasher);
    }
}

fn branch_sidebar_stash_source_hash(repo: &RepoState) -> u64 {
    let mut hasher = FxHasher::default();
    hash_branch_sidebar_stash_source(repo, &mut hasher);
    hasher.finish()
}

/// Computed on every check: a shelf holds a handful of entries.
fn branch_sidebar_shelf_source_hash(repo: &RepoState) -> u64 {
    let mut hasher = FxHasher::default();
    fingerprint::hash_loadable_kind(&repo.shelf.entries, &mut hasher);
    if let Loadable::Ready(entries) = &repo.shelf.entries {
        for entry in entries.iter() {
            entry.id.hash(&mut hasher);
            entry.name.hash(&mut hasher);
            entry.branch.hash(&mut hasher);
            entry.files.len().hash(&mut hasher);
        }
    }
    hasher.finish()
}

fn hash_branch_sidebar_tags_source<H: Hasher>(repo: &RepoState, hasher: &mut H) {
    fingerprint::hash_loadable_kind(&repo.tags, hasher);
    if let Loadable::Ready(tags) = &repo.tags {
        for tag in tags.iter() {
            tag.name.hash(hasher);
            tag.target.hash(hasher);
            tag.created.hash(hasher);
        }
    }
}

fn branch_sidebar_tags_source_hash(repo: &RepoState) -> u64 {
    let mut hasher = FxHasher::default();
    hash_branch_sidebar_tags_source(repo, &mut hasher);
    hasher.finish()
}

/// Appends bytes that order `name` as a version: digit runs by value, the
/// rest as text. Splitting two names into runs on every comparison took
/// 35 ms for 39,000 tags.
/// shortcut: `v1.0.0-rc1` sorts above `v1.0.0`; upgrade if users report it.
fn push_tag_sort_key(name: &str, key: &mut Vec<u8>) {
    let mut rest = name.as_bytes();
    // A leading number sorts where its first digit would among text.
    if rest.first().is_some_and(u8::is_ascii_digit) {
        key.push(b'0');
    }
    while let Some(first) = rest.first() {
        let digit = first.is_ascii_digit();
        let end = rest
            .iter()
            .position(|byte| byte.is_ascii_digit() != digit)
            .unwrap_or(rest.len());
        let (run, tail) = rest.split_at(end);
        rest = tail;
        if !digit {
            key.extend_from_slice(run);
            continue;
        }
        let zeros = run.iter().take_while(|&&byte| byte == b'0').count();
        let value = &run[zeros..];
        // The length first, so the longer number is the larger. Its leading
        // zero byte is below any text, so text that ends here sorts first.
        key.extend_from_slice(&u32::try_from(value.len()).unwrap_or(u32::MAX).to_be_bytes());
        key.extend_from_slice(value);
    }
}

/// Tag rows in display order, kept for as long as the tag list is the same
/// allocation. Every rebuild lists every tag, and ordering 39,000 names takes
/// about 8 ms.
#[derive(Default)]
pub(super) struct SortedTagRows(Option<(Arc<Vec<Tag>>, Vec<BranchSidebarRow>)>);

impl SortedTagRows {
    fn rows(&mut self, tags: &Arc<Vec<Tag>>) -> &[BranchSidebarRow] {
        // Holding the list keeps its address from being reused by another one.
        let (_, rows) = match self.0.take() {
            Some(kept) if Arc::ptr_eq(&kept.0, tags) => self.0.insert(kept),
            _ => {
                let mut keys = Vec::new();
                let mut ends = Vec::with_capacity(tags.len());
                for tag in tags.iter() {
                    push_tag_sort_key(&tag.name, &mut keys);
                    ends.push(keys.len());
                }
                let key = |ix: usize| {
                    let start = ix.checked_sub(1).map_or(0, |before| ends[before]);
                    &keys[start..ends[ix]]
                };
                let mut order: Vec<usize> = (0..tags.len()).collect();
                // Newest first; names that order alike keep the list's order.
                order.sort_by(|&a, &b| key(b).cmp(key(a)));
                let rows = order
                    .into_iter()
                    .map(|ix| BranchSidebarRow::TagItem {
                        name: tags[ix].name.clone().into(),
                        target: tags[ix].target.clone(),
                        created: tags[ix].created,
                    })
                    .collect();
                self.0.insert((Arc::clone(tags), rows))
            }
        };
        rows
    }
}

fn cmp_ascii_case_insensitive(left: &[u8], right: &[u8]) -> Ordering {
    for (&left, &right) in left.iter().zip(right.iter()) {
        let ordering = left.to_ascii_lowercase().cmp(&right.to_ascii_lowercase());
        if ordering != Ordering::Equal {
            return ordering;
        }
    }

    left.len().cmp(&right.len())
}

fn cmp_case_insensitive(left: &str, right: &str) -> Ordering {
    if left.is_ascii() && right.is_ascii() {
        cmp_ascii_case_insensitive(left.as_bytes(), right.as_bytes())
    } else {
        left.chars()
            .flat_map(char::to_lowercase)
            .cmp(right.chars().flat_map(char::to_lowercase))
    }
}

fn cmp_case_insensitive_then_case_sensitive(left: &str, right: &str) -> Ordering {
    cmp_case_insensitive(left, right).then_with(|| left.cmp(right))
}

fn branch_sidebar_depth(depth: usize) -> BranchSidebarDepth {
    u16::try_from(depth).unwrap_or(u16::MAX)
}

/// A local branch's relation to a remote branch, which decides how its push
/// and pull marks read.
#[derive(Clone, Copy, Debug, Default, Eq, PartialEq)]
pub(in crate::view) enum SidebarUpstream {
    /// Counts are relative to the branch's live upstream.
    Tracked,
    /// With no upstream, the ahead count covers commits on no remote branch.
    /// Also used when nothing was measured, as in a repository with no remote.
    #[default]
    Untracked,
    /// No upstream, and every commit is on some remote: a disconnected cloud
    /// takes the ahead count's place.
    Unlinked,
    /// Its upstream's remote branch was deleted.
    Gone,
}

/// A local branch's ahead and behind counts, and how they read.
pub(in crate::view) type SidebarSyncMarks =
    (Option<NonZeroU32>, Option<NonZeroU32>, SidebarUpstream);

/// A local branch's push and pull marks, as the log's branch chips show them:
/// a branch never pushed counts the commits on no remote.
pub(in crate::view) fn branch_sidebar_sync_marks(branch: &Branch) -> SidebarSyncMarks {
    use crate::view::caches::HistoryBranchSync;
    match HistoryBranchSync::of(branch) {
        HistoryBranchSync::Tracking { ahead, behind } => (
            branch_sidebar_divergence_count(ahead),
            branch_sidebar_divergence_count(behind),
            SidebarUpstream::Tracked,
        ),
        HistoryBranchSync::Unpushed { commits } => (
            branch_sidebar_divergence_count(commits),
            None,
            SidebarUpstream::Untracked,
        ),
        HistoryBranchSync::UpstreamGone => (None, None, SidebarUpstream::Gone),
        HistoryBranchSync::Settled if branch.upstream.is_some() => {
            (None, None, SidebarUpstream::Tracked)
        }
        // Measured, and nothing is on no remote.
        HistoryBranchSync::Settled
            if matches!(
                branch.publication,
                gitcomet_core::domain::BranchPublication::Unpushed { .. }
            ) =>
        {
            (None, None, SidebarUpstream::Unlinked)
        }
        HistoryBranchSync::Settled => (None, None, SidebarUpstream::Untracked),
    }
}

pub(in crate::view) fn branch_sidebar_divergence_count(count: usize) -> Option<NonZeroU32> {
    if count == 0 {
        None
    } else {
        Some(NonZeroU32::new(u32::try_from(count).unwrap_or(u32::MAX)).unwrap())
    }
}

fn defaults_to_collapsed(collapse_key: &str) -> bool {
    matches!(
        collapse_key,
        WORKTREES_SECTION_KEY | SUBMODULES_SECTION_KEY | STASH_SECTION_KEY | TAGS_SECTION_KEY
    )
}

pub(super) fn expanded_default_section_storage_key(collapse_key: &str) -> Option<String> {
    defaults_to_collapsed(collapse_key)
        .then(|| format!("{EXPANDED_DEFAULT_SECTION_PREFIX}{collapse_key}"))
}

/// Key for a top-level section folded in the expanded sidebar. The section's
/// own key belongs to the minimized rail and is never saved; this one is.
pub(super) fn section_fold_storage_key(section_key: &str) -> String {
    format!("{FOLDED_SECTION_PREFIX}{section_key}")
}

pub(super) fn is_section_folded(collapsed_items: &BTreeSet<String>, section_key: &str) -> bool {
    !collapsed_items.is_empty()
        && collapsed_items.contains(section_fold_storage_key(section_key).as_str())
}

/// Opens a top-level section for a navigation into it: clears its fold and
/// drives the rail's key open. Returns whether anything changed.
pub(super) fn unfold_section(collapsed_items: &mut BTreeSet<String>, section_key: &str) -> bool {
    let folded = collapsed_items.remove(section_fold_storage_key(section_key).as_str());
    let rail_closed = is_collapsed(collapsed_items, section_key);
    set_collapse_state(collapsed_items, section_key, false);
    folded || rail_closed
}

pub(super) fn any_section_folded(collapsed_items: &BTreeSet<String>) -> bool {
    collapsed_items
        .range::<str, _>((
            std::ops::Bound::Included(FOLDED_SECTION_PREFIX),
            std::ops::Bound::Unbounded,
        ))
        .next()
        .is_some_and(|key| key.starts_with(FOLDED_SECTION_PREFIX))
}

/// How `sidebar_rows` decides which top-level sections are closed.
#[derive(Clone, Copy)]
enum SectionFolds {
    /// The expanded sidebar: a section closes by its saved fold key.
    Saved,
    /// The minimized rail's flyout: every section stays open.
    Open,
    /// The rail's own unsaved keys, for tests and benchmarks.
    #[cfg(any(test, feature = "benchmarks"))]
    RailKeys,
}

impl SectionFolds {
    fn closes(self, collapsed_items: &BTreeSet<String>, section_key: &str) -> bool {
        match self {
            Self::Saved => is_section_folded(collapsed_items, section_key),
            Self::Open => false,
            #[cfg(any(test, feature = "benchmarks"))]
            Self::RailKeys => is_collapsed(collapsed_items, section_key),
        }
    }
}

/// A loaded list's item count, for its section header.
fn loaded_count<T>(list: &Loadable<Arc<Vec<T>>>) -> Option<usize> {
    match list {
        Loadable::Ready(items) => Some(items.len()),
        _ => None,
    }
}

pub(super) fn is_collapsed(collapsed_items: &BTreeSet<String>, collapse_key: &str) -> bool {
    if collapsed_items.is_empty() {
        return defaults_to_collapsed(collapse_key);
    }

    if let Some(expanded_key) = expanded_default_section_storage_key(collapse_key) {
        return !collapsed_items.contains(expanded_key.as_str());
    }

    collapsed_items.contains(collapse_key)
}

/// Every group path at or below `path`, derived from the branch names in the
/// section — `path` itself, plus one entry per intermediate directory of each
/// member branch.
///
/// Membership is tested against `"{path}/"`, never the bare `path`, so a
/// sibling group whose name merely starts with the same characters
/// (`features/` against `feat/`) is not swept in.
///
/// The trailing segment of a branch name is the branch, not a group, so it is
/// dropped: `feat/a/b` under `feat` contributes `feat` and `feat/a`.
pub(super) fn group_paths_at_or_below<'a>(
    path: &str,
    branch_names: impl Iterator<Item = &'a str>,
) -> BTreeSet<String> {
    let mut out = BTreeSet::new();
    // Always present, so the invoked group toggles even when its membership
    // cannot be resolved.
    if !path.is_empty() {
        out.insert(path.to_string());
    }

    let needle = if path.is_empty() {
        String::new()
    } else {
        format!("{path}/")
    };
    for name in branch_names {
        let Some(rest) = name.strip_prefix(needle.as_str()) else {
            continue;
        };
        let mut accumulated = path.to_string();
        let mut segments: Vec<&str> = rest.split('/').collect();
        segments.pop();
        for segment in segments {
            if !accumulated.is_empty() {
                accumulated.push('/');
            }
            accumulated.push_str(segment);
            out.insert(accumulated.clone());
        }
    }
    out
}

/// Drive a collapse key to an explicit state, rather than flipping it.
///
/// Routes through the same `expanded:` inversion `toggle_collapse_state` uses:
/// sections that default to collapsed store the *expanded* key instead, so a
/// naive insert/remove would set the wrong one. Group and pinned keys are not
/// in that set today, but going through here keeps them correct if they ever
/// join it.
pub(super) fn set_collapse_state(
    collapsed_items: &mut BTreeSet<String>,
    collapse_key: &str,
    collapsed: bool,
) {
    if is_collapsed(collapsed_items, collapse_key) == collapsed {
        return;
    }
    toggle_collapse_state(collapsed_items, collapse_key);
}

pub(super) fn toggle_collapse_state(collapsed_items: &mut BTreeSet<String>, collapse_key: &str) {
    if let Some(expanded_key) = expanded_default_section_storage_key(collapse_key) {
        if !collapsed_items.insert(expanded_key.clone()) {
            collapsed_items.remove(expanded_key.as_str());
        }
        collapsed_items.remove(collapse_key);
        return;
    }

    if !collapsed_items.insert(collapse_key.to_string()) {
        collapsed_items.remove(collapse_key);
    }
}

#[cfg(any(test, feature = "benchmarks"))]
pub(super) fn branch_sidebar_rows(
    repo: &RepoState,
    collapsed_items: &BTreeSet<String>,
    pinned_branches: &BTreeSet<String>,
    branch_filter: &str,
) -> Vec<BranchSidebarRow> {
    let mut rows = pinned_rows(
        repo,
        pinned_branches,
        &branch_filter.trim().to_ascii_lowercase(),
        Some(collapsed_items),
    );
    rows.extend(sidebar_rows(
        repo,
        collapsed_items,
        &SidebarPreferences::default(),
        branch_filter,
        SectionFolds::RailKeys,
        &mut SortedTagRows::default(),
    ));
    rows
}

/// Base tree of the expanded sidebar, its sections in the user's order: a
/// folded section keeps only its header, and a hidden one has no rows at all.
/// The shared presentation adds pins and search results.
pub(super) fn expanded_sidebar_rows(
    repo: &RepoState,
    collapsed_items: &BTreeSet<String>,
    sidebar: &SidebarPreferences,
    branch_filter: &str,
    tag_rows: &mut SortedTagRows,
) -> Vec<BranchSidebarRow> {
    sidebar_rows(
        repo,
        collapsed_items,
        sidebar,
        branch_filter,
        SectionFolds::Saved,
        tag_rows,
    )
}

/// Base tree for the minimized rail's flyout, which shows one section's rows
/// whether or not the expanded sidebar has it folded.
pub(super) fn flyout_sidebar_rows(
    repo: &RepoState,
    collapsed_items: &BTreeSet<String>,
    sidebar: &SidebarPreferences,
    tag_rows: &mut SortedTagRows,
) -> Vec<BranchSidebarRow> {
    sidebar_rows(
        repo,
        collapsed_items,
        sidebar,
        "",
        SectionFolds::Open,
        tag_rows,
    )
}

pub(super) fn is_top_level_collapse_key(key: &str) -> bool {
    key.starts_with(EXTENSION_SECTION_KEY_PREFIX)
        || matches!(
            key.strip_prefix(EXPANDED_DEFAULT_SECTION_PREFIX)
                .unwrap_or(key),
            PINNED_LOCAL_SECTION_KEY
                | PINNED_REMOTE_SECTION_KEY
                | LOCAL_SECTION_KEY
                | REMOTE_SECTION_KEY
                | WORKTREES_SECTION_KEY
                | SUBMODULES_SECTION_KEY
                | ANNEX_SECTION_KEY
                | STASH_SECTION_KEY
                | SHELF_SECTION_KEY
                | TAGS_SECTION_KEY
        )
}

/// Only expanded sections contribute item rows to the capacity estimate.
fn visible_count<T>(list: &Loadable<Arc<Vec<T>>>, collapsed: bool) -> usize {
    if collapsed {
        0
    } else {
        loaded_count(list).unwrap_or_default()
    }
}

/// What every section's rows are built from.
struct SectionRowsInput<'a> {
    repo: &'a RepoState,
    collapsed_items: &'a BTreeSet<String>,
    hidden_sections: &'a BTreeSet<String>,
    /// The lowercased branch filter. It narrows only the Local/Remote (and
    /// pinned) branch sections, and a live query force-expands them so
    /// matches are always visible.
    filter: String,
    folds: SectionFolds,
    head: Option<&'a str>,
    upstream: Option<(&'a str, &'a str)>,
}

impl SectionRowsInput<'_> {
    fn filtering(&self) -> bool {
        !self.filter.is_empty()
    }

    /// A hidden section builds like a closed one, and then has no header
    /// either; not even a search opens it.
    fn hidden(&self, section: SidebarSection) -> bool {
        self.hidden_sections.contains(section.storage_key())
    }

    fn collapsed(&self, section: SidebarSection) -> bool {
        let closes = || {
            self.folds
                .closes(self.collapsed_items, section.storage_key())
        };
        self.hidden(section)
            || match section {
                SidebarSection::Local | SidebarSection::Remote => !self.filtering() && closes(),
                SidebarSection::Worktrees
                | SidebarSection::Submodules
                | SidebarSection::Annex
                | SidebarSection::Stashes
                | SidebarSection::Shelf
                | SidebarSection::Tags => closes(),
            }
    }
}

fn sidebar_rows(
    repo: &RepoState,
    collapsed_items: &BTreeSet<String>,
    sidebar: &SidebarPreferences,
    branch_filter: &str,
    folds: SectionFolds,
    tag_rows: &mut SortedTagRows,
) -> Vec<BranchSidebarRow> {
    let input = SectionRowsInput {
        repo,
        collapsed_items,
        hidden_sections: &sidebar.hidden_sections,
        filter: branch_filter.trim().to_ascii_lowercase(),
        folds,
        head: match &repo.head_branch {
            Loadable::Ready(head) => Some(head.as_str()),
            _ => None,
        },
        upstream: head_upstream(repo),
    };
    let visible_rows = visible_count(&repo.branches, input.collapsed(SidebarSection::Local))
        + visible_count(
            &repo.remote_branches,
            input.collapsed(SidebarSection::Remote),
        )
        + visible_count(&repo.worktrees, input.collapsed(SidebarSection::Worktrees))
        + visible_count(
            &repo.submodules,
            input.collapsed(SidebarSection::Submodules),
        )
        + visible_count(&repo.stashes, input.collapsed(SidebarSection::Stashes));
    let approx_rows = 16 + visible_rows + visible_rows / 8;
    let mut rows = Vec::with_capacity(approx_rows);
    for section in sidebar.section_order.sections() {
        match section {
            SidebarSection::Worktrees => push_worktree_section_rows(&input, &mut rows),
            SidebarSection::Local => push_local_section_rows(&input, &mut rows),
            SidebarSection::Remote => push_remote_section_rows(&input, &mut rows),
            SidebarSection::Submodules => push_submodule_section_rows(&input, &mut rows),
            SidebarSection::Annex => push_annex_section_rows(&input, &mut rows),
            SidebarSection::Stashes => push_stash_section_rows(&input, &mut rows),
            SidebarSection::Shelf => push_shelf_section_rows(&input, &mut rows),
            SidebarSection::Tags => push_tag_section_rows(&input, tag_rows, &mut rows),
        }
    }
    rows
}

fn push_worktree_section_rows(input: &SectionRowsInput<'_>, rows: &mut Vec<BranchSidebarRow>) {
    let repo = input.repo;
    let collapsed = input.collapsed(SidebarSection::Worktrees);
    if !input.hidden(SidebarSection::Worktrees) {
        rows.push(BranchSidebarRow::WorktreesHeader {
            collapsed,
            collapse_key: SidebarSection::Worktrees.storage_key().into(),
            count: loaded_count(&repo.worktrees),
        });
    }

    if !collapsed {
        match &repo.worktrees {
            Loadable::Ready(worktrees) => {
                for worktree in worktrees.iter() {
                    rows.push(BranchSidebarRow::WorktreeItem {
                        path: worktree.path.clone(),
                        branch: worktree
                            .branch
                            .as_ref()
                            .map(|branch| SharedString::new(branch.as_str())),
                        detached: worktree.detached,
                        is_active: worktree.path == repo.spec.workdir,
                    });
                }
            }
            Loadable::Loading | Loadable::NotLoaded => {
                rows.push(BranchSidebarRow::WorktreePlaceholder {
                    message: "Loading".into(),
                })
            }
            Loadable::Error(error) => rows.push(BranchSidebarRow::WorktreePlaceholder {
                message: error.clone().into(),
            }),
        }
    }

    rows.push(BranchSidebarRow::SectionSpacer);
}

fn push_local_section_rows(input: &SectionRowsInput<'_>, rows: &mut Vec<BranchSidebarRow>) {
    let repo = input.repo;
    let head = input.head;
    let collapsed = input.collapsed(SidebarSection::Local);
    if !input.hidden(SidebarSection::Local) {
        rows.push(BranchSidebarRow::SectionHeader {
            section: BranchSection::Local,
            collapsed,
            collapse_key: SidebarSection::Local.storage_key().into(),
            count: shown_branch_count(repo, &repo.branches, |branch| {
                head != Some(branch.name.as_str()) && repo.hides_annex_ref(&branch.name)
            }),
        });
    }

    if !collapsed {
        match &repo.branches {
            Loadable::Ready(branches) => {
                let mut tree = SlashTree::default();
                let mut local_leaf_meta = Vec::with_capacity(branches.len());
                for branch in branches.iter() {
                    if !matches_branch_filter(&branch.name, &input.filter) {
                        continue;
                    }
                    if head != Some(branch.name.as_str()) && repo.hides_annex_ref(&branch.name) {
                        continue;
                    }
                    tree.insert_local(branch, head, &mut local_leaf_meta);
                }

                let mut name_prefix = String::new();
                let mut group_path_prefix = String::new();
                push_slash_tree_rows(
                    &tree,
                    rows,
                    Some(local_leaf_meta.as_slice()),
                    input.upstream,
                    0,
                    false,
                    BranchSection::Local,
                    &mut name_prefix,
                    &mut group_path_prefix,
                    None,
                    input.collapsed_items,
                );
            }
            Loadable::Loading => rows.push(BranchSidebarRow::Placeholder {
                section: BranchSection::Local,
                message: "Loading".into(),
            }),
            Loadable::NotLoaded => rows.push(BranchSidebarRow::Placeholder {
                section: BranchSection::Local,
                message: "Not loaded".into(),
            }),
            Loadable::Error(error) => rows.push(BranchSidebarRow::Placeholder {
                section: BranchSection::Local,
                message: error.clone().into(),
            }),
        }
    }

    rows.push(BranchSidebarRow::SectionSpacer);
}

fn push_remote_section_rows(input: &SectionRowsInput<'_>, rows: &mut Vec<BranchSidebarRow>) {
    let repo = input.repo;
    let filtering = input.filtering();
    let collapsed = input.collapsed(SidebarSection::Remote);
    if !input.hidden(SidebarSection::Remote) {
        rows.push(BranchSidebarRow::SectionHeader {
            section: BranchSection::Remote,
            collapsed,
            collapse_key: SidebarSection::Remote.storage_key().into(),
            count: shown_branch_count(repo, &repo.remote_branches, |branch| {
                repo.hides_annex_ref(&branch.name)
            }),
        });
    }

    if !collapsed {
        let known_remote_count = match &repo.remotes {
            Loadable::Ready(remotes) => remotes.len(),
            _ => 0,
        };
        let mut remotes = Vec::with_capacity(known_remote_count.max(1));
        let mut remote_indexes =
            FxHashMap::with_capacity_and_hasher(known_remote_count.max(1), Default::default());
        let mut remote_names_need_sort = false;
        let mut remote_section_is_loading_or_error = false;
        match &repo.remote_branches {
            Loadable::Ready(branches) => {
                for branch in branches.iter() {
                    if !matches_remote_branch_filter(
                        branch.remote.as_str(),
                        branch.name.as_str(),
                        &input.filter,
                    ) {
                        continue;
                    }
                    if repo.hides_annex_ref(&branch.name) {
                        continue;
                    }
                    let inserted = push_remote_group_branch(
                        &mut remotes,
                        &mut remote_indexes,
                        branch.remote.as_str(),
                        branch.name.as_str(),
                    );
                    if inserted {
                        remote_names_need_sort |=
                            slash_tree_label_needs_sort(branch.remote.as_str());
                    }
                }
            }
            Loadable::Loading => {
                rows.push(BranchSidebarRow::Placeholder {
                    section: BranchSection::Remote,
                    message: "Loading".into(),
                });
                remote_section_is_loading_or_error = true;
            }
            Loadable::Error(error) => {
                rows.push(BranchSidebarRow::Placeholder {
                    section: BranchSection::Remote,
                    message: error.clone().into(),
                });
                remote_section_is_loading_or_error = true;
            }
            Loadable::NotLoaded => {}
        }

        if !remote_section_is_loading_or_error {
            // Empty remote groups only make sense in the unfiltered view; while
            // filtering, a group is shown only if it has a matching branch.
            if !filtering && let Loadable::Ready(known) = &repo.remotes {
                for remote in known.iter() {
                    remote_names_need_sort |= slash_tree_label_needs_sort(remote.name.as_str());
                    ensure_remote_group(&mut remotes, &mut remote_indexes, remote.name.as_str());
                }
            }

            if remote_names_need_sort {
                remotes.sort_unstable_by(|left, right| {
                    cmp_case_insensitive_then_case_sensitive(left.name, right.name)
                });
            } else {
                remotes.sort_unstable_by(|left, right| left.name.cmp(right.name));
            }

            let hidden_in_history = repo.history_hidden_remotes();
            for remote in remotes {
                push_remote_branch_sidebar_rows(
                    remote.name,
                    remote.branches,
                    rows,
                    input.upstream,
                    input.collapsed_items,
                    hidden_in_history.contains(remote.name),
                );
            }
        }
    }

    rows.push(BranchSidebarRow::SectionSpacer);
}

fn push_submodule_section_rows(input: &SectionRowsInput<'_>, rows: &mut Vec<BranchSidebarRow>) {
    let repo = input.repo;
    let collapsed = input.collapsed(SidebarSection::Submodules);
    if !input.hidden(SidebarSection::Submodules) {
        rows.push(BranchSidebarRow::SubmodulesHeader {
            collapsed,
            collapse_key: SidebarSection::Submodules.storage_key().into(),
            count: loaded_count(&repo.submodules),
        });
    }

    if !collapsed {
        match &repo.submodules {
            Loadable::Ready(submodules) => {
                for submodule in submodules.iter() {
                    rows.push(BranchSidebarRow::SubmoduleItem {
                        path: submodule.path.clone(),
                        status: submodule.status,
                        recorded_head: submodule.recorded_head.clone(),
                        checked_out_head: submodule.checked_out_head.clone(),
                        branch: submodule.branch.as_deref().map(SharedString::new),
                        nested: submodule.nested,
                        sync: submodule.sync,
                    });
                }
            }
            Loadable::Loading => rows.push(BranchSidebarRow::SubmodulePlaceholder {
                message: "Loading".into(),
                can_load: false,
            }),
            Loadable::NotLoaded => rows.push(BranchSidebarRow::SubmodulePlaceholder {
                message: "Not loaded".into(),
                can_load: true,
            }),
            Loadable::Error(error) => rows.push(BranchSidebarRow::SubmodulePlaceholder {
                message: error.clone().into(),
                can_load: true,
            }),
        }
    }

    rows.push(BranchSidebarRow::SectionSpacer);
}

fn push_stash_section_rows(input: &SectionRowsInput<'_>, rows: &mut Vec<BranchSidebarRow>) {
    let repo = input.repo;
    let collapsed = input.collapsed(SidebarSection::Stashes);
    if !input.hidden(SidebarSection::Stashes) {
        rows.push(BranchSidebarRow::StashHeader {
            collapsed,
            collapse_key: SidebarSection::Stashes.storage_key().into(),
            count: loaded_count(&repo.stashes),
        });
    }

    if !collapsed {
        match &repo.stashes {
            Loadable::Ready(_) => {
                for stash in repo.stash_targets() {
                    let parsed = gitcomet_core::domain::StashMessage::parse(&stash.key.message);
                    rows.push(BranchSidebarRow::StashItem {
                        title: parsed.title().into(),
                        branch: parsed.branch.map(|branch| branch.to_owned().into()),
                        stash,
                    });
                }
            }
            Loadable::Loading => rows.push(BranchSidebarRow::StashPlaceholder {
                message: "Loading".into(),
            }),
            Loadable::NotLoaded => rows.push(BranchSidebarRow::StashPlaceholder {
                message: "Loading".into(),
            }),
            Loadable::Error(error) => rows.push(BranchSidebarRow::StashPlaceholder {
                message: error.clone().into(),
            }),
        }
    }

    rows.push(BranchSidebarRow::SectionSpacer);
}

/// Whether the Shelf section shows: once something is on the shelf, or its
/// folder could not be read. A bare repository has no working folder to
/// shelve from.
pub(in crate::view) fn shelf_in_use(repo: &RepoState) -> bool {
    !repo.is_bare()
        && match &repo.shelf.entries {
            Loadable::Ready(entries) => !entries.is_empty(),
            Loadable::Error(_) => true,
            Loadable::Loading | Loadable::NotLoaded => false,
        }
}

/// The shelf's entries, newest first.
fn push_shelf_section_rows(input: &SectionRowsInput<'_>, rows: &mut Vec<BranchSidebarRow>) {
    let repo = input.repo;
    if !shelf_in_use(repo) {
        return;
    }
    let collapsed = input.collapsed(SidebarSection::Shelf);
    if !input.hidden(SidebarSection::Shelf) {
        rows.push(BranchSidebarRow::ShelfHeader {
            collapsed,
            collapse_key: SidebarSection::Shelf.storage_key().into(),
            count: loaded_count(&repo.shelf.entries),
        });
    }

    if !collapsed {
        match &repo.shelf.entries {
            Loadable::Ready(entries) => {
                for entry in entries.iter() {
                    rows.push(BranchSidebarRow::ShelfItem {
                        id: entry.id.clone(),
                        title: entry.name.clone().into(),
                        branch: entry.branch.clone().map(Into::into),
                        files: entry.files.len(),
                        time: entry.system_time(),
                    });
                }
            }
            Loadable::Error(error) => rows.push(BranchSidebarRow::ShelfPlaceholder {
                message: error.clone().into(),
            }),
            Loadable::Loading | Loadable::NotLoaded => {}
        }
    }

    rows.push(BranchSidebarRow::SectionSpacer);
}

fn push_tag_section_rows(
    input: &SectionRowsInput<'_>,
    tag_rows: &mut SortedTagRows,
    rows: &mut Vec<BranchSidebarRow>,
) {
    let repo = input.repo;
    let collapsed = input.collapsed(SidebarSection::Tags);
    if !input.hidden(SidebarSection::Tags) {
        rows.push(BranchSidebarRow::TagsHeader {
            collapsed,
            collapse_key: SidebarSection::Tags.storage_key().into(),
            count: loaded_count(&repo.tags),
        });
    }
    if !collapsed {
        match &repo.tags {
            Loadable::Ready(tags) => rows.extend_from_slice(tag_rows.rows(tags)),
            Loadable::Loading | Loadable::NotLoaded => {
                rows.push(BranchSidebarRow::TagPlaceholder {
                    message: "Loading".into(),
                })
            }
            Loadable::Error(error) => rows.push(BranchSidebarRow::TagPlaceholder {
                message: error.clone().into(),
            }),
        }
    }

    rows.push(BranchSidebarRow::SectionSpacer);
}

#[allow(clippy::too_many_arguments)]
fn push_slash_tree_rows(
    tree: &SlashTree<'_>,
    out: &mut Vec<BranchSidebarRow>,
    local_leaf_meta: Option<&[SlashTreeLeafMeta]>,
    upstream: Option<(&str, &str)>,
    depth: usize,
    muted: bool,
    section: BranchSection,
    name_prefix: &mut String,
    group_path_prefix: &mut String,
    remote_name: Option<&str>,
    collapsed_items: &BTreeSet<String>,
) {
    if let Some((label, node)) = tree.children.first_key_value()
        && tree.children.len() == 1
    {
        push_slash_tree_child_rows(
            label,
            node,
            out,
            local_leaf_meta,
            upstream,
            depth,
            muted,
            section,
            name_prefix,
            group_path_prefix,
            remote_name,
            collapsed_items,
        );
        return;
    }

    let mut has_group = false;
    let mut has_leaf = false;
    let mut needs_sort = false;
    for (label, node) in tree.children.iter() {
        has_group |= !node.children.is_empty();
        has_leaf |= node.children.is_empty();
        needs_sort |= slash_tree_label_needs_sort(label);
    }

    if !needs_sort {
        if has_group && has_leaf {
            for (label, node) in tree.children.iter() {
                if node.children.is_empty() {
                    continue;
                }
                push_slash_tree_child_rows(
                    label,
                    node,
                    out,
                    local_leaf_meta,
                    upstream,
                    depth,
                    muted,
                    section,
                    name_prefix,
                    group_path_prefix,
                    remote_name,
                    collapsed_items,
                );
            }
            for (label, node) in tree.children.iter() {
                if !node.children.is_empty() {
                    continue;
                }
                push_slash_tree_child_rows(
                    label,
                    node,
                    out,
                    local_leaf_meta,
                    upstream,
                    depth,
                    muted,
                    section,
                    name_prefix,
                    group_path_prefix,
                    remote_name,
                    collapsed_items,
                );
            }
        } else {
            for (label, node) in tree.children.iter() {
                push_slash_tree_child_rows(
                    label,
                    node,
                    out,
                    local_leaf_meta,
                    upstream,
                    depth,
                    muted,
                    section,
                    name_prefix,
                    group_path_prefix,
                    remote_name,
                    collapsed_items,
                );
            }
        }
        return;
    }

    let mut children: SmallVec<[(&str, &SlashTree<'_>); 8]> = tree
        .children
        .iter()
        .map(|(label, node)| (*label, node))
        .collect();
    children.sort_unstable_by(|(left_label, left_node), (right_label, right_node)| {
        let left_is_group = !left_node.children.is_empty();
        let right_is_group = !right_node.children.is_empty();
        right_is_group
            .cmp(&left_is_group)
            .then_with(|| cmp_case_insensitive_then_case_sensitive(left_label, right_label))
    });
    for (label, node) in children {
        push_slash_tree_child_rows(
            label,
            node,
            out,
            local_leaf_meta,
            upstream,
            depth,
            muted,
            section,
            name_prefix,
            group_path_prefix,
            remote_name,
            collapsed_items,
        );
    }
}

fn slash_tree_label_needs_sort(label: &str) -> bool {
    !label.is_ascii()
        || label
            .as_bytes()
            .iter()
            .any(|byte| byte.is_ascii_uppercase())
}

fn slash_tree_segments(name: &str) -> SmallVec<[&str; 8]> {
    let bytes = name.as_bytes();
    let mut segment_start = 0;
    let mut segments = SmallVec::new();
    while segment_start < bytes.len() {
        while segment_start < bytes.len() && bytes[segment_start] == b'/' {
            segment_start += 1;
        }
        if segment_start >= bytes.len() {
            break;
        }

        let mut segment_end = segment_start;
        while segment_end < bytes.len() && bytes[segment_end] != b'/' {
            segment_end += 1;
        }
        segments.push(&name[segment_start..segment_end]);
        segment_start = segment_end;
    }
    segments
}

fn remote_branch_linear_chain<'a>(
    branches: &[&'a str],
) -> Option<(SmallVec<[&'a str; 8]>, Vec<&'a str>)> {
    let first = *branches.first()?;
    let first_segments = slash_tree_segments(first);
    if first_segments.len() <= 1 {
        return None;
    }

    let chain_len = first_segments.len() - 1;
    let chain_segments: SmallVec<[&'a str; 8]> =
        first_segments[..chain_len].iter().copied().collect();
    let mut leaf_labels = Vec::with_capacity(branches.len());
    leaf_labels.push(first_segments[chain_len]);

    for branch in branches.iter().copied().skip(1) {
        let leaf = slash_tree_leaf_after_chain(branch, chain_segments.as_slice())?;
        leaf_labels.push(leaf);
    }

    Some((chain_segments, leaf_labels))
}

fn slash_tree_leaf_after_chain<'a>(name: &'a str, chain_segments: &[&str]) -> Option<&'a str> {
    let bytes = name.as_bytes();
    let mut segment_start = 0;

    for expected in chain_segments {
        while segment_start < bytes.len() && bytes[segment_start] == b'/' {
            segment_start += 1;
        }
        if segment_start >= bytes.len() {
            return None;
        }

        let mut segment_end = segment_start;
        while segment_end < bytes.len() && bytes[segment_end] != b'/' {
            segment_end += 1;
        }
        if &name[segment_start..segment_end] != *expected {
            return None;
        }
        segment_start = segment_end;
    }

    while segment_start < bytes.len() && bytes[segment_start] == b'/' {
        segment_start += 1;
    }
    if segment_start >= bytes.len() {
        return None;
    }

    let leaf_start = segment_start;
    while segment_start < bytes.len() && bytes[segment_start] != b'/' {
        segment_start += 1;
    }
    let leaf_end = segment_start;
    while segment_start < bytes.len() {
        if bytes[segment_start] != b'/' {
            return None;
        }
        segment_start += 1;
        if segment_start < bytes.len() && bytes[segment_start] != b'/' {
            return None;
        }
    }

    Some(&name[leaf_start..leaf_end])
}

/// Keep the remote and branch separate even when both contain slashes.
fn head_upstream(repo: &RepoState) -> Option<(&str, &str)> {
    let upstream = repo.current_local_branch()?.upstream.as_ref()?;
    Some((&upstream.remote, &upstream.branch))
}

fn push_remote_group_branch<'a>(
    remotes: &mut Vec<RemoteBranchGroup<'a>>,
    remote_indexes: &mut FxHashMap<&'a str, usize>,
    remote: &'a str,
    branch: &'a str,
) -> bool {
    if let Some(&index) = remote_indexes.get(remote) {
        remotes[index].branches.push(branch);
        return false;
    }

    remote_indexes.insert(remote, remotes.len());
    remotes.push(RemoteBranchGroup {
        name: remote,
        branches: vec![branch],
    });
    true
}

fn ensure_remote_group<'a>(
    remotes: &mut Vec<RemoteBranchGroup<'a>>,
    remote_indexes: &mut FxHashMap<&'a str, usize>,
    remote: &'a str,
) {
    if remote_indexes.contains_key(remote) {
        return;
    }

    remote_indexes.insert(remote, remotes.len());
    remotes.push(RemoteBranchGroup {
        name: remote,
        branches: Vec::new(),
    });
}

/// A branch section's item count: the loaded branches, less the ones `hidden`.
fn shown_branch_count<T>(
    repo: &RepoState,
    branches: &Loadable<Arc<Vec<T>>>,
    hidden: impl Fn(&T) -> bool,
) -> Option<usize> {
    let Loadable::Ready(branches) = branches else {
        return None;
    };
    // Nothing is hidden unless annex refs are, so the common case counts nothing.
    Some(if repo.annex_refs_hidden {
        branches.iter().filter(|branch| !hidden(branch)).count()
    } else {
        branches.len()
    })
}

/// Only repositories that use git-annex get the section.
fn push_annex_section_rows(input: &SectionRowsInput<'_>, rows: &mut Vec<BranchSidebarRow>) {
    if input.hidden(SidebarSection::Annex) {
        return;
    }
    let repo = input.repo;
    let collapsed = input.collapsed(SidebarSection::Annex);
    let Loadable::Ready(support) = &repo.large_file_support else {
        return;
    };
    let annex = &support.annex;
    if !annex.in_use() {
        return;
    }
    let summary = match (repo.annex_adjusted_branch(), annex.numcopies) {
        (Some((_, mode)), _) => Some(format!("adjusted ({mode})").into()),
        (None, Some(copies)) => Some(format!("numcopies {copies}").into()),
        (None, None) => None,
    };
    rows.push(BranchSidebarRow::AnnexHeader {
        collapsed,
        collapse_key: SidebarSection::Annex.storage_key().into(),
        count: annex.initialized().then(|| {
            annex
                .repositories
                .iter()
                .filter(|repository| !repository.is_builtin())
                .count()
        }),
        summary,
    });
    if collapsed {
        rows.push(BranchSidebarRow::SectionSpacer);
        return;
    }
    if !annex.initialized() {
        rows.push(BranchSidebarRow::AnnexPlaceholder {
            message: "Not initialized in this clone".into(),
            can_init: true,
            can_restage: false,
        });
    } else {
        if annex.restage_pending {
            rows.push(BranchSidebarRow::AnnexPlaceholder {
                message: "Some annexed files need a refresh".into(),
                can_init: false,
                can_restage: true,
            });
        }
        let visible: Vec<_> = annex
            .repositories
            .iter()
            .filter(|repository| !repository.is_builtin())
            .collect();
        if visible.is_empty() {
            rows.push(BranchSidebarRow::AnnexPlaceholder {
                message: "Repositories unknown (is git-annex installed?)".into(),
                can_init: false,
                can_restage: false,
            });
        }
        for repository in visible {
            let kind = repository
                .special_type
                .as_deref()
                .unwrap_or(if repository.here {
                    "this clone"
                } else {
                    "git repository"
                });
            rows.push(BranchSidebarRow::AnnexRepositoryItem {
                uuid: repository.uuid.clone().into(),
                name: repository.display_description().into(),
                detail: format!("{kind} · {}", repository.trust.label()).into(),
                here: repository.here,
                untrusted: repository.trust == gitcomet_core::large_files::AnnexTrust::Untrusted,
            });
        }
    }
    rows.push(BranchSidebarRow::SectionSpacer);
}

fn push_remote_branch_sidebar_rows(
    remote: &str,
    branches: Vec<&str>,
    out: &mut Vec<BranchSidebarRow>,
    upstream: Option<(&str, &str)>,
    collapsed_items: &BTreeSet<String>,
    hidden_in_history: bool,
) {
    let remote_collapse_key = remote_header_storage_key(remote);
    let remote_is_collapsed = is_collapsed(collapsed_items, &remote_collapse_key);
    out.push(BranchSidebarRow::RemoteHeader {
        name: SharedString::new(remote),
        count: branches.len(),
        collapsed: remote_is_collapsed,
        collapse_key: remote_collapse_key.into(),
        hidden_in_history,
    });
    if branches.is_empty() || remote_is_collapsed {
        return;
    }

    if let Some((chain_segments, mut leaf_labels)) = remote_branch_linear_chain(branches.as_slice())
    {
        push_remote_linear_chain_rows(
            remote,
            chain_segments.as_slice(),
            &mut leaf_labels,
            out,
            upstream,
            collapsed_items,
        );
        return;
    }

    let mut tree = SlashTree::default();
    // `push_slash_tree_rows()` sorts each fanout level, so sorting the flat
    // branch list here would only duplicate work.
    for branch in branches {
        tree.insert(branch);
    }

    let mut name_prefix = String::with_capacity(remote.len() + 1);
    name_prefix.push_str(remote);
    name_prefix.push('/');
    let mut group_path_prefix = String::new();
    push_slash_tree_rows(
        &tree,
        out,
        None,
        upstream,
        1,
        true,
        BranchSection::Remote,
        &mut name_prefix,
        &mut group_path_prefix,
        Some(remote),
        collapsed_items,
    );
}

fn push_remote_linear_chain_rows(
    remote: &str,
    chain_segments: &[&str],
    leaf_labels: &mut Vec<&str>,
    out: &mut Vec<BranchSidebarRow>,
    upstream: Option<(&str, &str)>,
    collapsed_items: &BTreeSet<String>,
) {
    let mut name_prefix = String::with_capacity(
        remote.len()
            + 1
            + chain_segments
                .iter()
                .map(|segment| segment.len() + 1)
                .sum::<usize>(),
    );
    name_prefix.push_str(remote);
    name_prefix.push('/');
    let mut group_path_prefix = String::new();
    let mut depth = 1;

    for segment in chain_segments.iter().copied() {
        group_path_prefix.push_str(segment);
        let collapse_key = remote_group_storage_key(remote, group_path_prefix.as_str());
        let group_collapsed = is_collapsed(collapsed_items, &collapse_key);
        let mut group_label = String::with_capacity(segment.len() + 1);
        group_label.push_str(segment);
        group_label.push('/');
        out.push(BranchSidebarRow::GroupHeader {
            label: group_label.into(),
            count: leaf_labels.len(),
            path: group_path_prefix.as_str().into(),
            remote: Some(remote.into()),
            section: BranchSection::Remote,
            depth: branch_sidebar_depth(depth),
            collapsed: group_collapsed,
            collapse_key: collapse_key.into(),
        });
        if group_collapsed {
            return;
        }

        name_prefix.push_str(segment);
        name_prefix.push('/');
        group_path_prefix.push('/');
        depth += 1;
    }

    if leaf_labels.len() > 1 {
        if leaf_labels.iter().copied().any(slash_tree_label_needs_sort) {
            leaf_labels.sort_unstable_by(|left, right| {
                cmp_case_insensitive_then_case_sensitive(left, right)
            });
        } else {
            leaf_labels.sort_unstable();
        }
        leaf_labels.dedup();
    }

    for label in leaf_labels.iter().copied() {
        push_branch_sidebar_branch_row(
            out,
            label,
            &mut name_prefix,
            None,
            None,
            upstream,
            BranchSection::Remote,
            Some(remote),
            depth,
            true,
        );
    }
}

#[allow(clippy::too_many_arguments)]
fn push_slash_tree_child_rows(
    label: &str,
    node: &SlashTree<'_>,
    out: &mut Vec<BranchSidebarRow>,
    local_leaf_meta: Option<&[SlashTreeLeafMeta]>,
    upstream: Option<(&str, &str)>,
    depth: usize,
    muted: bool,
    section: BranchSection,
    name_prefix: &mut String,
    group_path_prefix: &mut String,
    remote_name: Option<&str>,
    collapsed_items: &BTreeSet<String>,
) {
    if node.children.is_empty() {
        if node.is_leaf {
            push_branch_sidebar_branch_row(
                out,
                label,
                name_prefix,
                node.leaf_meta_index,
                local_leaf_meta,
                upstream,
                section,
                remote_name,
                depth,
                muted,
            );
        }
        return;
    }

    let group_path_mark = group_path_prefix.len();
    group_path_prefix.push_str(label);
    let collapse_key = match section {
        BranchSection::Local => local_group_storage_key(group_path_prefix.as_str()),
        BranchSection::Remote => {
            remote_group_storage_key(remote_name.unwrap_or_default(), group_path_prefix.as_str())
        }
    };
    let group_collapsed = is_collapsed(collapsed_items, &collapse_key);
    let mut group_label = String::with_capacity(label.len() + 1);
    group_label.push_str(label);
    group_label.push('/');
    out.push(BranchSidebarRow::GroupHeader {
        label: group_label.into(),
        count: node.count,
        path: group_path_prefix.as_str().into(),
        remote: remote_name.map(SharedString::from),
        section,
        depth: branch_sidebar_depth(depth),
        collapsed: group_collapsed,
        collapse_key: collapse_key.into(),
    });
    if group_collapsed {
        group_path_prefix.truncate(group_path_mark);
        return;
    }

    if node.is_leaf {
        push_branch_sidebar_branch_row(
            out,
            label,
            name_prefix,
            node.leaf_meta_index,
            local_leaf_meta,
            upstream,
            section,
            remote_name,
            depth + 1,
            muted,
        );
    }

    let name_prefix_mark = name_prefix.len();
    name_prefix.push_str(label);
    name_prefix.push('/');
    group_path_prefix.push('/');

    push_slash_tree_rows(
        node,
        out,
        local_leaf_meta,
        upstream,
        depth + 1,
        muted,
        section,
        name_prefix,
        group_path_prefix,
        remote_name,
        collapsed_items,
    );

    name_prefix.truncate(name_prefix_mark);
    group_path_prefix.truncate(group_path_mark);
}

/// Case-insensitive substring match of a branch name against the sidebar filter.
/// `filter` is expected to be already trimmed and lowercased; an empty filter
/// matches everything.
fn matches_branch_filter(name: &str, filter: &str) -> bool {
    ascii_folded_contains(name.bytes(), filter)
}

/// Matches a remote branch against the filter using its full `remote/name` form,
/// so a query can hit either the remote or the branch portion.
fn matches_remote_branch_filter(remote: &str, branch: &str, filter: &str) -> bool {
    ascii_folded_contains(
        remote
            .bytes()
            .chain(std::iter::once(b'/'))
            .chain(branch.bytes()),
        filter,
    )
}

/// Whether `filter`, already ASCII-lowercased, occurs in `haystack` once its
/// ASCII letters are lowercased. It reads the bytes where they are: a filter
/// keystroke asks this of every branch, and a lowercased copy of each name
/// was an allocation per branch.
fn ascii_folded_contains(mut haystack: impl Iterator<Item = u8> + Clone, filter: &str) -> bool {
    loop {
        let mut at = haystack.clone();
        if filter.bytes().all(|wanted| {
            at.next()
                .is_some_and(|byte| byte.to_ascii_lowercase() == wanted)
        }) {
            return true;
        }
        if haystack.next().is_none() {
            return false;
        }
    }
}

/// Unfiltered pins in local-then-remote order. Missing or ambiguous refs are
/// skipped, matching the section-scoped pin lists in rail popovers.
pub(super) fn expanded_pinned_rows(
    repo: &RepoState,
    pins: &BTreeSet<String>,
    collapsed_items: &BTreeSet<String>,
) -> Vec<BranchSidebarRow> {
    pinned_rows(repo, pins, "", Some(collapsed_items))
}

/// Visible explicit roots under the same matcher used by the sidebar. Expand
/// groups before filtering, so a matching descendant keeps its root available.
pub(super) fn matching_pinned_roots(
    repo: &RepoState,
    pins: &BTreeSet<String>,
    search: &super::sidebar_search::SidebarSearch,
) -> Vec<BranchSidebarRow> {
    search
        .project(&expanded_pinned_rows(repo, pins, &BTreeSet::new()))
        .into_iter()
        .filter(|row| {
            matches!(
                row,
                BranchSidebarRow::Branch { depth: 0, .. }
                    | BranchSidebarRow::GroupHeader { depth: 0, .. }
            )
        })
        .collect()
}

/// Only explicitly pinned roots, for counts and bulk unpin. Descendants do
/// not count as extra pins, and closed groups still participate.
#[cfg(test)]
pub(super) fn pinned_root_rows(
    repo: &RepoState,
    pins: &BTreeSet<String>,
    filter: &str,
) -> Vec<BranchSidebarRow> {
    pinned_rows(repo, pins, &filter.trim().to_ascii_lowercase(), None)
}

fn pinned_rows(
    repo: &RepoState,
    pins: &BTreeSet<String>,
    filter: &str,
    collapsed_items: Option<&BTreeSet<String>>,
) -> Vec<BranchSidebarRow> {
    let head = match &repo.head_branch {
        Loadable::Ready(head) => Some(head.as_str()),
        _ => None,
    };
    let mut pins = std::borrow::Cow::Borrowed(pins);
    for (key, saved) in legacy_remote_pins(repo, &pins) {
        pins.to_mut().remove(&saved);
        pins.to_mut().insert(key);
    }
    let (mut local, remote) = build_pinned_branch_rows(repo, head, &pins, filter, collapsed_items);
    local.extend(remote);
    local
}

/// Build separate local and remote pin lists in persisted (sorted) order.
fn build_pinned_branch_rows(
    repo: &RepoState,
    head: Option<&str>,
    pinned_branches: &BTreeSet<String>,
    filter: &str,
    collapsed_items: Option<&BTreeSet<String>>,
) -> (Vec<BranchSidebarRow>, Vec<BranchSidebarRow>) {
    if pinned_branches.is_empty() {
        return (Vec::new(), Vec::new());
    }

    let upstream = head_upstream(repo);

    // Index only the sections the pins use, once per section.
    let local_index: FxHashMap<&str, _> = match &repo.branches {
        Loadable::Ready(branches)
            if pinned_branches.iter().any(|key| {
                key.starts_with(PIN_LOCAL_PREFIX) || key.starts_with(LOCAL_GROUP_PREFIX)
            }) =>
        {
            branches.iter().map(|b| (b.name.as_str(), b)).collect()
        }
        _ => FxHashMap::default(),
    };
    let remote_index: rustc_hash::FxHashSet<_> = match &repo.remote_branches {
        Loadable::Ready(branches)
            if pinned_branches
                .iter()
                .any(|key| key.starts_with(PIN_REMOTE_PREFIX)) =>
        {
            branches
                .iter()
                .map(|b| (b.remote.as_str(), b.name.as_str()))
                .collect()
        }
        _ => rustc_hash::FxHashSet::default(),
    };
    let mut local_rows: Vec<BranchSidebarRow> = Vec::new();
    let mut remote_rows: Vec<BranchSidebarRow> = Vec::new();

    // Build each pinned section/remote's tree once, then look up pinned
    // subtrees by path. No per-pin scans of the repository and no flattened
    // copies of unrelated worktree/stash rows. Presentation caching keeps
    // this work out of scrolling and repainting.
    let mut local_tree = SlashTree::default();
    let mut local_meta = Vec::new();
    if pinned_branches
        .iter()
        .any(|key| key.starts_with(LOCAL_GROUP_PREFIX))
    {
        for branch in local_index.values() {
            if !matches_branch_filter(&branch.name, filter) {
                continue;
            }
            local_tree.insert_local(branch, head, &mut local_meta);
        }
    }
    let mut remote_trees: FxHashMap<&str, SlashTree<'_>> = pinned_branches
        .iter()
        .filter_map(|key| parse_group_pin_key(key).and_then(|(_, remote, _)| remote))
        .map(|remote| (remote, SlashTree::default()))
        .collect();
    if !remote_trees.is_empty()
        && let Loadable::Ready(branches) = &repo.remote_branches
    {
        for branch in branches.iter() {
            if let Some(tree) = remote_trees.get_mut(branch.remote.as_str())
                && matches_remote_branch_filter(&branch.remote, &branch.name, filter)
            {
                tree.insert(&branch.name);
            }
        }
    }

    for key in pinned_branches.iter() {
        if let Some((section, remote, path)) = parse_group_pin_key(key) {
            let (tree, out, meta) = match section {
                BranchSection::Local => (&local_tree, &mut local_rows, Some(local_meta.as_slice())),
                BranchSection::Remote => {
                    let Some(tree) = remote.and_then(|remote| remote_trees.get(remote)) else {
                        continue;
                    };
                    (tree, &mut remote_rows, None)
                }
            };
            let Some(node) = path
                .split('/')
                .try_fold(tree, |node, label| node.children.get(label))
            else {
                continue;
            };
            if node.children.is_empty() {
                continue;
            }
            let label: SharedString = match remote {
                Some(remote) => format!("{remote}/{path}/").into(),
                None => format!("{path}/").into(),
            };
            let Some(collapsed_items) = collapsed_items else {
                out.push(BranchSidebarRow::GroupHeader {
                    label,
                    count: node.count,
                    path: path.into(),
                    remote: remote.map(SharedString::from),
                    section,
                    depth: 0,
                    collapsed: false,
                    collapse_key: key.clone().into(),
                });
                continue;
            };
            let (parent, leaf) = path.rsplit_once('/').map_or(("", path), |(parent, leaf)| {
                (&path[..parent.len() + 1], leaf)
            });
            let mut name_prefix = remote.map_or_else(String::new, |remote| format!("{remote}/"));
            name_prefix.push_str(parent);
            let root_ix = out.len();
            push_slash_tree_child_rows(
                leaf,
                node,
                out,
                meta,
                upstream,
                0,
                section == BranchSection::Remote,
                section,
                &mut name_prefix,
                &mut parent.to_owned(),
                remote,
                collapsed_items,
            );
            if let BranchSidebarRow::GroupHeader {
                label: root_label, ..
            } = &mut out[root_ix]
            {
                *root_label = label;
            }
            continue;
        }
        let Some((section, name)) = parse_branch_pin_key(key) else {
            continue;
        };
        match section {
            BranchSection::Local => {
                if !matches_branch_filter(name, filter) {
                    continue;
                }
                let Some(branch) = local_index.get(name) else {
                    continue;
                };
                let (divergence_ahead, divergence_behind, upstream) =
                    branch_sidebar_sync_marks(branch);
                local_rows.push(BranchSidebarRow::Branch {
                    name: SharedString::new(name),
                    target: BranchMenuTarget::local(name),
                    section: BranchSection::Local,
                    depth: 0,
                    muted: false,
                    divergence_ahead,
                    divergence_behind,
                    upstream,
                    is_head: head == Some(name),
                    is_upstream: false,
                    committed_at: branch.committed_at,
                });
            }
            BranchSection::Remote => {
                let Some((remote, name)) = name.split_once(':') else {
                    continue;
                };
                if !remote_index.contains(&(remote, name))
                    || !matches_remote_branch_filter(remote, name, filter)
                {
                    continue;
                }
                let target = BranchMenuTarget::remote(remote, name);
                remote_rows.push(BranchSidebarRow::Branch {
                    name: target.display_name().into(),
                    target,
                    section: BranchSection::Remote,
                    depth: 0,
                    muted: false,
                    divergence_ahead: None,
                    divergence_behind: None,
                    upstream: SidebarUpstream::Untracked,
                    is_head: false,
                    is_upstream: upstream == Some((remote, name)),
                    committed_at: None,
                });
            }
        }
    }

    (local_rows, remote_rows)
}

#[allow(clippy::too_many_arguments)]
fn push_branch_sidebar_branch_row(
    out: &mut Vec<BranchSidebarRow>,
    label: &str,
    name_prefix: &mut String,
    leaf_meta_index: Option<NonZeroU32>,
    local_leaf_meta: Option<&[SlashTreeLeafMeta]>,
    upstream: Option<(&str, &str)>,
    section: BranchSection,
    remote: Option<&str>,
    depth: usize,
    muted: bool,
) {
    name_prefix.push_str(label);
    let leaf_meta = leaf_meta_index
        .and_then(|index| {
            local_leaf_meta.and_then(|meta| meta.get(index.get().saturating_sub(1) as usize))
        })
        .copied()
        .unwrap_or_default();
    let full_name = name_prefix.as_str();
    let name = SharedString::new(full_name);
    let target = match remote {
        Some(remote) => BranchMenuTarget::remote(
            remote,
            full_name
                .strip_prefix(remote)
                .and_then(|name| name.strip_prefix('/'))
                .unwrap_or(full_name),
        ),
        None => BranchMenuTarget::local(&name),
    };
    let is_upstream = upstream.is_some() && target.remote_parts() == upstream;
    name_prefix.truncate(name_prefix.len() - label.len());
    let (divergence_ahead, divergence_behind, upstream) = leaf_meta.marks;
    out.push(BranchSidebarRow::Branch {
        name,
        target,
        section,
        depth: branch_sidebar_depth(depth),
        muted,
        divergence_ahead,
        divergence_behind,
        upstream,
        is_head: leaf_meta.is_head,
        is_upstream,
        committed_at: leaf_meta.committed_at,
    });
}

#[cfg(test)]
mod tests;

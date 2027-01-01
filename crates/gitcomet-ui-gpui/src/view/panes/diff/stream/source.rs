use super::SectionAction;
use super::targets::{
    ListInputs, StreamEntry, StreamList, default_stream_list, stream_entries, stream_list,
};
use crate::view::hosted::environment::DiffPaneEnvironment;
use crate::view::hosted::file_list::{FileListView, StreamedListRevision};
use crate::view::pane_store::DiffBinding;
use crate::view::panes::diff::file_editor::editable_path;
use crate::view::panes::diff::input::DiffPaneInput;
use crate::view::panes::diff::services::{DiffCommand, DiffCommands, DiffPopoverAnchor};
use crate::view::{StatusSection, StatusSectionEntries};
use gitcomet_core::domain::{CommitId, DiffArea, DiffTarget, FileStatusKind};
use gitcomet_extension_api::{
    ChangeSource, DiffFile, DiffFileDecorProvider, DiffHeaderItem, DiffHeaderProvider,
    DiffPaneEvent, DiffPaneEventHandler, DiffPaneOptions, DiffPanePolicy, HostedMenuItem,
    RepositoryHandle,
};
use gitcomet_state::diff_session::{DiffStreamMsg, DiffViewId, StreamOwner};
use gitcomet_state::model::{
    AppState, DiffSelectionMode, Loadable, RepoId, RepoState, StreamScope,
};
use gitcomet_state::msg::{ChangedPaths, Msg};
use gitcomet_state::store::AppStore;
use gpui::{App, Pixels, Point, SharedString, WeakEntity, Window};
use std::hash::{Hash, Hasher};
use std::path::{Path, PathBuf};
use std::rc::Rc;
use std::sync::Arc;

#[derive(Clone, Debug, PartialEq)]
pub(super) struct StreamKey {
    repo_id: RepoId,
    lifetime: u64,
    walk: Walk,
}

#[derive(Clone, Debug, PartialEq)]
enum Walk {
    Selection {
        scope: StreamScope,
        list: StreamList,
    },
    HostedList {
        list: DiffViewId,
        source: ChangeSource,
        base: Option<CommitId>,
    },
}

impl Hash for StreamKey {
    fn hash<H: Hasher>(&self, state: &mut H) {
        self.repo_id.hash(state);
        self.lifetime.hash(state);
        match &self.walk {
            Walk::Selection { scope, list } => {
                scope.hash(state);
                list.hash(state);
            }
            Walk::HostedList { list, base, .. } => {
                list.hash(state);
                base.hash(state);
            }
        }
    }
}

#[derive(Clone, Copy, PartialEq)]
pub(super) enum WalkedList {
    Selection(StreamList),
    HostedList(DiffViewId),
}

#[derive(Clone, PartialEq)]
pub(super) enum ListMemo {
    Selection(ListInputs),
    HostedList(StreamedListRevision),
}

#[derive(Clone, Copy, PartialEq)]
pub(in crate::view) enum ShownWhen {
    TheSelectionHasAStreamScope,
    TheStreamModeIsOn,
}

impl ShownWhen {
    pub(in crate::view) fn holds_in(self, state: &AppState) -> bool {
        if state.diff_selection_mode != DiffSelectionMode::Stream {
            return false;
        }
        match self {
            Self::TheStreamModeIsOn => true,
            Self::TheSelectionHasAStreamScope => state
                .active_repo
                .and_then(|id| state.repos.iter().find(|repo| repo.id == id))
                .is_some_and(|repo| repo.diff_state.stream_scope.is_some()),
        }
    }
}

pub(super) struct ChangedList {
    pub memo: ListMemo,
    pub entries: Vec<StreamEntry>,
}

#[derive(Clone, Copy, PartialEq)]
pub(super) struct WorktreeRevisions {
    worktree_change: u64,
    local_write: u64,
    diff_base: u64,
}

pub(in crate::view) type FileViewed = Rc<dyn Fn(&DiffTarget, &mut App)>;

/// What a hosted pane's owner is asked and told about its stacked files.
pub(in crate::view) struct HostedOwner {
    pub pane: WeakEntity<crate::view::hosted::diff_pane::DiffPaneView>,
    pub file_viewed: FileViewed,
    pub file_decor: Option<DiffFileDecorProvider>,
    pub header: Option<DiffHeaderProvider>,
    pub on_event: Option<DiffPaneEventHandler>,
}

/// Each host control and each button id at its first place.
fn first_places(items: Vec<DiffHeaderItem>) -> Vec<DiffHeaderItem> {
    let (mut view_controls, mut stage_toggle) = (false, false);
    let mut buttons: Vec<SharedString> = Vec::new();
    items
        .into_iter()
        .filter(|item| match item {
            DiffHeaderItem::ViewControls => !std::mem::replace(&mut view_controls, true),
            DiffHeaderItem::StageToggle => !std::mem::replace(&mut stage_toggle, true),
            DiffHeaderItem::Button(button) => {
                let first = !buttons.contains(&button.id);
                if first {
                    buttons.push(button.id.clone());
                }
                first
            }
        })
        .collect()
}

struct HostedPane {
    store: std::sync::Weak<AppStore>,
    repository: RepositoryHandle,
    policy: DiffPanePolicy,
    list: Option<WeakEntity<FileListView>>,
    selected: Option<DiffTarget>,
    request: u64,
    owner: HostedOwner,
}

/// A section's session to close, and the file whose decoration it held.
pub(super) struct Closed {
    pub view: DiffViewId,
    pub released: Option<DiffTarget>,
}

enum Home {
    Selection {
        store: Arc<AppStore>,
        store_policy: DiffPanePolicy,
    },
    HostedPane(Box<HostedPane>),
}

type ToggleStageAt = Rc<dyn Fn(Point<Pixels>, &mut App)>;

pub(super) struct StageToggle {
    pub area: DiffArea,
    pub path: PathBuf,
    pub repo_lifetime: u64,
    pub toggle_at: ToggleStageAt,
}

pub(in crate::view) struct StreamSource {
    home: Home,
    commands: DiffCommands,
    state: Arc<AppState>,
    key: Option<StreamKey>,
}

impl StreamSource {
    pub(in crate::view) fn selection(
        store: Arc<AppStore>,
        environment: &DiffPaneEnvironment,
        state: Arc<AppState>,
    ) -> Self {
        Self {
            home: Home::Selection {
                store,
                store_policy: environment.services.store.policy,
            },
            commands: environment.services.commands.clone(),
            state,
            key: None,
        }
    }

    pub(in crate::view) fn hosted_pane(
        store: std::sync::Weak<AppStore>,
        environment: &DiffPaneEnvironment,
        state: Arc<AppState>,
        repository: RepositoryHandle,
        policy: DiffPanePolicy,
        owner: HostedOwner,
    ) -> Self {
        Self {
            home: Home::HostedPane(Box::new(HostedPane {
                store,
                repository,
                policy,
                list: None,
                selected: None,
                request: 0,
                owner,
            })),
            commands: environment.services.commands.clone(),
            state,
            key: None,
        }
    }

    pub(in crate::view) fn shown_when(&self) -> ShownWhen {
        match &self.home {
            Home::Selection { .. } => ShownWhen::TheSelectionHasAStreamScope,
            Home::HostedPane(_) => ShownWhen::TheStreamModeIsOn,
        }
    }

    pub(in crate::view) fn shows(&self) -> bool {
        self.shown_when().holds_in(&self.state)
            && match &self.home {
                Home::Selection { .. } => true,
                Home::HostedPane(pane) => pane.list.is_some(),
            }
    }

    pub(in crate::view) fn follow_hosted_list(&mut self, list: Option<WeakEntity<FileListView>>) {
        if let Home::HostedPane(pane) = &mut self.home {
            pane.list = list;
        }
    }

    pub(in crate::view) fn set_hosted_policy(&mut self, policy: DiffPanePolicy) {
        if let Home::HostedPane(pane) = &mut self.home {
            pane.policy = policy;
        }
    }

    pub(super) fn set_state(&mut self, state: Arc<AppState>) {
        self.state = state;
    }

    pub(super) fn key(&self) -> Option<&StreamKey> {
        self.key.as_ref()
    }

    pub(super) fn current_key(&self, cx: &App) -> Option<StreamKey> {
        if !self.shows() {
            return None;
        }
        if let Home::HostedPane(pane) = &self.home {
            let repo = crate::view::extension_host::repo_for(&self.state, &pane.repository)?;
            let list = pane.list.as_ref()?.upgrade()?;
            let (list, source, base) = list.read(cx).streamed_walk();
            return Some(StreamKey {
                repo_id: repo.id,
                lifetime: repo.lifetime(),
                walk: Walk::HostedList { list, source, base },
            });
        }
        let repo = self
            .state
            .active_repo
            .and_then(|id| self.state.repos.iter().find(|repo| repo.id == id))?;
        let scope = repo.diff_state.stream_scope.clone()?;
        let view = self
            .commands
            .navigation
            .as_ref()
            .map(|navigation| navigation.change_tracking(cx))
            .unwrap_or_default();
        let list_already_walked_in_this_scope = self
            .key
            .as_ref()
            .filter(|key| key.repo_id == repo.id && key.lifetime == repo.lifetime())
            .and_then(|key| match &key.walk {
                Walk::Selection {
                    scope: walked,
                    list,
                } if *walked == scope => Some(*list),
                Walk::Selection { .. } | Walk::HostedList { .. } => None,
            });
        let list = repo
            .diff_state
            .diff_target
            .as_ref()
            .and_then(|selected| stream_list(repo, &scope, selected, view))
            .or(list_already_walked_in_this_scope)
            .unwrap_or_else(|| default_stream_list(&scope, view));
        Some(StreamKey {
            repo_id: repo.id,
            lifetime: repo.lifetime(),
            walk: Walk::Selection { scope, list },
        })
    }

    fn selection_walk(&self) -> Option<(&StreamKey, &StreamScope, StreamList)> {
        let key = self.key.as_ref()?;
        match &key.walk {
            Walk::Selection { scope, list } => Some((key, scope, *list)),
            Walk::HostedList { .. } => None,
        }
    }

    fn hosted_list<'a>(&self, cx: &'a App) -> Option<&'a FileListView> {
        let Home::HostedPane(pane) = &self.home else {
            return None;
        };
        Some(pane.list.as_ref()?.upgrade()?.read(cx))
    }

    pub(super) fn switch_to(
        &mut self,
        key: Option<StreamKey>,
        sections_of_the_stream_left: Vec<Closed>,
        cx: &mut App,
    ) {
        self.open_close(Vec::new(), sections_of_the_stream_left, cx);
        self.key = key;
    }

    fn repo(&self) -> Option<&RepoState> {
        let key = self.key.as_ref()?;
        self.state.repos.iter().find(|repo| repo.id == key.repo_id)
    }

    pub(super) fn binding(&self, view: DiffViewId) -> Option<DiffBinding> {
        let key = self.key.as_ref()?;
        Some(DiffBinding {
            repo_id: key.repo_id,
            lifetime: key.lifetime,
            view,
        })
    }

    pub(super) fn session_input(&self, binding: DiffBinding) -> DiffPaneInput {
        DiffPaneInput::session(self.state.clone(), binding)
    }

    pub(super) fn suspended_for_editor(&self) -> bool {
        let Some((key, ..)) = self.selection_walk() else {
            return false;
        };
        self.state.diff_selection_mode == DiffSelectionMode::Stream
            && self.state.active_repo == Some(key.repo_id)
            && self
                .repo()
                .is_some_and(|repo| repo.lifetime() == key.lifetime && repo.diff_state.edit_mode)
    }

    pub(super) fn editor_return_target(&self) -> Option<&DiffTarget> {
        self.selection_walk()?;
        Some(&self.repo()?.diff_state.edit_return_view.as_ref()?.target)
    }

    pub(super) fn title(&self, file_count: usize) -> SharedString {
        if matches!(self.home, Home::HostedPane(_)) {
            return SharedString::default();
        }
        let list = match self.selection_walk().map(|(_, _, list)| list) {
            Some(StreamList::Status(StatusSection::Staged)) => "Staged",
            Some(StreamList::Status(StatusSection::Untracked)) => "Untracked",
            Some(StreamList::Status(StatusSection::Unstaged | StatusSection::CombinedUnstaged)) => {
                "Unstaged"
            }
            Some(StreamList::Files { range: true }) => "Commit range",
            Some(StreamList::Files { range: false }) => "Commit",
            None => return "Changes".into(),
        };
        let files = match file_count {
            1 => "1 file".to_string(),
            count => format!("{count} files"),
        };
        format!("{list} · {files}").into()
    }

    pub(super) fn walked_list(&self) -> Option<WalkedList> {
        self.key.as_ref().map(|key| match &key.walk {
            Walk::Selection { list, .. } => WalkedList::Selection(*list),
            Walk::HostedList { list, .. } => WalkedList::HostedList(*list),
        })
    }

    pub(super) fn worktree_revisions(&self) -> Option<WorktreeRevisions> {
        let key = self.key.as_ref()?;
        let repo = self.repo()?;
        let the_repositorys_own = WorktreeRevisions {
            worktree_change: repo.worktree_change_rev,
            local_write: repo.local_worktree_write_rev,
            diff_base: repo.diff_base_rev,
        };
        match &key.walk {
            Walk::Selection {
                scope: StreamScope::Worktree { .. } | StreamScope::Range { to: None, .. },
                ..
            }
            | Walk::HostedList {
                source: ChangeSource::Worktree { .. } | ChangeSource::Comparison { to: None, .. },
                ..
            } => Some(the_repositorys_own),
            Walk::HostedList {
                source: ChangeSource::LinkedWorktree { .. },
                ..
            } => Some(WorktreeRevisions {
                worktree_change: repo.worktree_dirty_rev,
                local_write: 0,
                diff_base: 0,
            }),
            Walk::Selection { .. } | Walk::HostedList { .. } => None,
        }
    }

    fn walks_a_linked_worktree(&self) -> bool {
        matches!(
            self.key.as_ref().map(|key| &key.walk),
            Some(Walk::HostedList {
                source: ChangeSource::LinkedWorktree { .. },
                ..
            })
        )
    }

    pub(super) fn worktree_paths_changed(
        &self,
        seen: WorktreeRevisions,
        now: WorktreeRevisions,
    ) -> ChangedPaths {
        let own_write_or_index_change_names_no_path =
            (seen.local_write, seen.diff_base) != (now.local_write, now.diff_base);
        if own_write_or_index_change_names_no_path || self.walks_a_linked_worktree() {
            return ChangedPaths::Unknown;
        }
        let Some(repo) = self.repo() else {
            return ChangedPaths::Unknown;
        };
        match repo
            .worktree_paths_changed_since(seen.worktree_change)
            .paths()
        {
            Some(paths) => ChangedPaths::Known(paths.into()),
            None => ChangedPaths::Unknown,
        }
    }

    pub(super) fn list_changed_since(
        &self,
        listed: Option<&ListMemo>,
        cx: &App,
    ) -> Option<ChangedList> {
        let repo = self.repo()?;
        let Some((key, scope, list)) = self.selection_walk() else {
            return self.hosted_list_changed_since(listed, cx);
        };
        let status_is_refreshing =
            matches!(list, StreamList::Status(_)) && !matches!(repo.status, Loadable::Ready(_));
        if status_is_refreshing {
            return None;
        }
        let order = self
            .commands
            .navigation
            .as_ref()
            .and_then(|navigation| match list {
                StreamList::Status(section) => navigation.status_order(key.repo_id, section, cx),
                StreamList::Files { range } => navigation.file_order(key.repo_id, range, cx),
            });
        let memo = ListMemo::Selection(ListInputs::read(repo, scope, order.clone()));
        if listed == Some(&memo) {
            return None;
        }
        let entries = stream_entries(repo, scope, list, order)?;
        Some(ChangedList { memo, entries })
    }

    fn hosted_list_changed_since(
        &self,
        listed: Option<&ListMemo>,
        cx: &App,
    ) -> Option<ChangedList> {
        let list = self.hosted_list(cx)?;
        let memo = ListMemo::HostedList(list.streamed_revision()?);
        if listed == Some(&memo) {
            return None;
        }
        let entries = list
            .streamed_files()
            .into_iter()
            .map(|(change, target)| StreamEntry::of_change(&change, target, false))
            .collect();
        Some(ChangedList { memo, entries })
    }

    pub(super) fn selected(&self) -> Option<&DiffTarget> {
        match &self.home {
            Home::Selection { .. } => self.repo()?.diff_state.diff_target.as_ref(),
            Home::HostedPane(pane) => pane.selected.as_ref(),
        }
    }

    pub(super) fn request(&self) -> Option<u64> {
        match &self.home {
            Home::Selection { .. } => self
                .repo()
                .map(|repo| repo.diff_state.selection_request_rev),
            Home::HostedPane(pane) => self.key.as_ref().map(|_| pane.request),
        }
    }

    pub(in crate::view) fn select(&mut self, target: &DiffTarget) {
        match &mut self.home {
            Home::Selection { store, .. } => {
                if let Some(key) = &self.key {
                    store.dispatch(Msg::SelectDiff {
                        repo_id: key.repo_id,
                        target: target.clone(),
                    });
                }
            }
            Home::HostedPane(pane) => {
                pane.selected = Some(target.clone());
                pane.request = pane.request.wrapping_add(1);
            }
        }
    }

    pub(super) fn step_to(&mut self, target: &DiffTarget, cx: &mut App) {
        self.select(target);
        self.tell_the_hosted_panes_owner(target, cx);
    }

    fn tell_the_hosted_panes_owner(&self, target: &DiffTarget, cx: &mut App) {
        if let Home::HostedPane(pane) = &self.home {
            let (file_viewed, target) = (pane.owner.file_viewed.clone(), target.clone());
            cx.defer(move |cx| file_viewed(&target, cx));
        }
    }

    pub(super) fn viewed(&mut self, target: &DiffTarget, cx: &mut App) -> bool {
        let (Some(key), Some(request)) = (&self.key, self.request()) else {
            return false;
        };
        match &mut self.home {
            Home::Selection { store, .. } => store.dispatch(DiffStreamMsg::Viewed {
                repo_id: key.repo_id,
                lifetime: key.lifetime,
                target: target.clone(),
                request,
            }),
            Home::HostedPane(pane) => {
                pane.selected = Some(target.clone());
                self.tell_the_hosted_panes_owner(target, cx);
            }
        }
        true
    }

    pub(super) fn follow_in_list(&self, position_in_drawn_order: usize, file: &Path, cx: &mut App) {
        if let Home::HostedPane(pane) = &self.home {
            if let Some(list) = pane.list.clone() {
                let file = file.to_path_buf();
                cx.defer(move |cx| {
                    let _ = list.update(cx, |list, cx| list.follow_streamed_file(&file, cx));
                });
            }
            return;
        }
        let Some((key, _, list)) = self.selection_walk() else {
            return;
        };
        let command = match list {
            StreamList::Status(section) => DiffCommand::FollowStreamFile {
                repo: key.repo_id,
                section,
                path: file.to_path_buf(),
            },
            StreamList::Files { range } => DiffCommand::RevealCommitFile {
                position: position_in_drawn_order,
                range,
            },
        };
        self.commands.defer(command, cx);
    }

    /// Opens and closes sections' sessions, and tells the owner of each
    /// file whose decoration a closed section let go of.
    pub(super) fn open_close(
        &self,
        open: Vec<(DiffViewId, DiffTarget)>,
        closed: Vec<Closed>,
        cx: &mut App,
    ) {
        let mut close = Vec::with_capacity(closed.len());
        for Closed { view, released } in closed {
            close.push(view);
            if let Some(file) = released {
                self.released(file, cx);
            }
        }
        let Some(key) = &self.key else {
            return;
        };
        if open.is_empty() && close.is_empty() {
            return;
        }
        let (store, owner) = match &self.home {
            Home::Selection { store, .. } => (Some(store.clone()), StreamOwner::Selection),
            Home::HostedPane(pane) => (pane.store.upgrade(), StreamOwner::HostedPane),
        };
        let Some(store) = store else {
            return;
        };
        store.dispatch(DiffStreamMsg::Window {
            repo_id: key.repo_id,
            lifetime: key.lifetime,
            owner,
            open,
            close,
        });
    }

    /// What `target`'s heading holds after its path: the owner's list, or
    /// the host's own controls where no owner gives one.
    pub(super) fn header_items(&self, target: &DiffTarget, cx: &App) -> Vec<DiffHeaderItem> {
        let owned = match &self.home {
            Home::Selection { .. } => None,
            Home::HostedPane(pane) => pane.owner.header.as_ref(),
        };
        match owned {
            Some(header) => first_places(header(target, cx)),
            None => vec![DiffHeaderItem::ViewControls, DiffHeaderItem::StageToggle],
        }
    }

    /// The owner's decoration for a stacked file; a selection stream's
    /// files have none.
    pub(super) fn file_decor(&self) -> Option<DiffFileDecorProvider> {
        match &self.home {
            Home::Selection { .. } => None,
            Home::HostedPane(pane) => pane.owner.file_decor.clone(),
        }
    }

    /// Tells the owner a section let go of `file`'s decoration.
    pub(super) fn released(&self, file: DiffTarget, cx: &mut App) {
        if let Home::HostedPane(pane) = &self.home
            && let Some(handler) = pane.owner.on_event.clone()
        {
            cx.defer(move |cx| handler(DiffPaneEvent::FileReleased(DiffFile::Target(file)), cx));
        }
    }

    /// A section's options: its policy, and the owner's events for a
    /// hosted pane's files, so each sends its own change stops.
    pub(super) fn section_options(&self) -> DiffPaneOptions {
        DiffPaneOptions {
            policy: self.section_policy(),
            on_event: match &self.home {
                Home::Selection { .. } => None,
                Home::HostedPane(pane) => pane.owner.on_event.clone(),
            },
            ..DiffPaneOptions::default()
        }
    }

    pub(super) fn emptied(&self) {
        let Home::Selection { store, .. } = &self.home else {
            return;
        };
        let Some((key, _, list)) = self.selection_walk() else {
            return;
        };
        if let StreamList::Status(section) = list
            && let Some(repo) = self.repo()
            && StatusSectionEntries::from_repo(repo, section).is_some_and(|files| files.len() == 0)
        {
            store.dispatch(DiffStreamMsg::Empty {
                repo_id: key.repo_id,
                lifetime: key.lifetime,
                request: repo.diff_state.selection_request_rev,
                status_rev: repo.status_rev,
            });
        }
    }

    fn owner_policy(&self) -> DiffPanePolicy {
        match &self.home {
            Home::Selection { store_policy, .. } => *store_policy,
            Home::HostedPane(pane) => {
                let mut policy = pane.policy;
                if self.walks_a_linked_worktree() {
                    policy.allow_stage = false;
                    policy.allow_edit = false;
                }
                policy
            }
        }
    }

    pub(super) fn section_policy(&self) -> DiffPanePolicy {
        let mut policy = match &self.home {
            Home::Selection { .. } => DiffPanePolicy::default(),
            Home::HostedPane(_) => self.owner_policy(),
        };
        policy.close_button = false;
        policy.escape_clears_target = false;
        policy.search = false;
        policy.header_divider = false;
        policy
    }

    pub(super) fn can_edit(
        &self,
        entry: &StreamEntry,
        shows_as_picture: impl FnOnce(&Path) -> bool,
    ) -> bool {
        let Home::Selection { store_policy, .. } = &self.home else {
            return false;
        };
        self.repo().is_some_and(|repo| {
            editable_path(
                store_policy.allow_edit,
                repo,
                &entry.target,
                entry.kind == FileStatusKind::Deleted,
                shows_as_picture,
            )
            .is_some()
        })
    }

    pub(super) fn edit_action(&self, entry: &StreamEntry) -> Option<SectionAction> {
        let Home::Selection { store, .. } = &self.home else {
            return None;
        };
        let repo_id = self.key.as_ref()?.repo_id;
        let store = store.clone();
        let (target, file) = (entry.target.clone(), entry.key.clone());
        Some(Rc::new(move |_: &mut App| {
            store.dispatch(Msg::SelectDiff {
                repo_id,
                target: target.clone(),
            });
            store.dispatch(Msg::OpenFileEditor {
                repo_id,
                path: file.clone(),
            });
        }))
    }

    pub(super) fn stage_toggle(&self, entry: &StreamEntry) -> Option<StageToggle> {
        let DiffTarget::WorkingTree {
            path,
            area,
            worktree: None,
            ..
        } = &entry.target
        else {
            return None;
        };
        let repo = self.repo()?;
        if !self.owner_policy().allow_stage || repo.is_bare() || entry.selection_target().is_none()
        {
            return None;
        }
        let (repo_id, area) = (repo.id, *area);
        let commands = self.commands.clone();
        let staged_path = path.clone();
        Some(StageToggle {
            area,
            path: path.clone(),
            repo_lifetime: repo.lifetime(),
            toggle_at: Rc::new(move |anchor, cx| {
                commands.defer(
                    DiffCommand::ToggleStageFile {
                        repo: repo_id,
                        area,
                        path: staged_path.clone(),
                        anchor,
                    },
                    cx,
                );
            }),
        })
    }

    pub(super) fn conflict_card_action(&self, file: &Path) -> Option<SectionAction> {
        let Home::Selection { store, .. } = &self.home else {
            return None;
        };
        let store = store.clone();
        let repo_id = self.key.as_ref()?.repo_id;
        let file = file.to_path_buf();
        Some(Rc::new(move |_: &mut App| {
            store.dispatch(Msg::SelectConflictDiff {
                repo_id,
                path: file.clone(),
            });
        }))
    }

    pub(super) fn submodule_card_action(&self, target: &DiffTarget) -> Option<SectionAction> {
        let Home::Selection { store, .. } = &self.home else {
            return None;
        };
        let store = store.clone();
        let repo_id = self.key.as_ref()?.repo_id;
        let target = target.clone();
        Some(Rc::new(move |_: &mut App| {
            store.dispatch(Msg::SelectDiff {
                repo_id,
                target: target.clone(),
            });
        }))
    }

    pub(super) fn absolute_path(&self, entry: &StreamEntry) -> Option<PathBuf> {
        crate::view::file_paths::absolute_diff_path(&self.repo()?.spec.workdir, &entry.target)
    }

    /// Opens `entry`'s file menu with `view_items` after its own entries.
    pub(super) fn open_file_menu(
        &self,
        entry: &StreamEntry,
        view_items: Vec<HostedMenuItem>,
        anchor: Point<Pixels>,
        window: &mut Window,
        cx: &mut App,
    ) {
        if let Home::HostedPane(hosted) = &self.home {
            if let Some(pane) = hosted.owner.pane.upgrade()
                && let Some(renderer) = pane.read(cx).renderer().cloned()
            {
                renderer.update(cx, |pane, cx| {
                    if let Some(menu) = pane.file_path_menu(&entry.target) {
                        let menu = menu.with_extension_items(view_items);
                        pane.open_popover_at(menu, anchor, window, cx);
                    }
                });
            }
            return;
        }
        let Some((key, _, list)) = self.selection_walk() else {
            return;
        };
        let request = match list {
            StreamList::Status(section) => {
                crate::view::rows::status::status_file_menu(key.repo_id, section, &entry.key)
            }
            StreamList::Files { .. } => crate::view::rows::sidebar::change_file_menu(
                key.repo_id,
                &entry.target,
                entry.kind,
                entry.is_submodule,
            ),
        };
        self.commands.defer(
            DiffCommand::OpenPopover {
                request: Box::new(
                    request
                        .for_diff_file(&entry.target)
                        .with_extension_items(view_items),
                ),
                anchor: DiffPopoverAnchor::Point(anchor),
                pane: None,
                window: window.window_handle(),
            },
            cx,
        );
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use gitcomet_extension_api::{DiffHeaderButton, HostedAction};

    #[test]
    fn a_repeated_host_control_or_button_id_keeps_its_first_place() {
        let button = |id: &'static str| {
            let run = HostedAction::new(id, |_| {});
            DiffHeaderItem::Button(DiffHeaderButton::new(id, "icons/check.svg", run))
        };
        let kept = first_places(vec![
            button("a"),
            DiffHeaderItem::ViewControls,
            button("a"),
            DiffHeaderItem::StageToggle,
            DiffHeaderItem::ViewControls,
            button("b"),
            DiffHeaderItem::StageToggle,
        ]);
        let names: Vec<&str> = kept
            .iter()
            .map(|item| match item {
                DiffHeaderItem::Button(button) => button.id.as_ref(),
                DiffHeaderItem::ViewControls => "view",
                DiffHeaderItem::StageToggle => "stage",
            })
            .collect();
        assert_eq!(names, ["a", "view", "stage", "b"]);
    }
}

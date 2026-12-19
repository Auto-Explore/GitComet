use super::SectionAction;
use super::targets::{
    ListInputs, StreamEntry, StreamList, default_stream_list, stream_entries, stream_list,
};
use crate::view::hosted::environment::DiffPaneEnvironment;
use crate::view::pane_store::DiffBinding;
use crate::view::panes::diff::file_editor::editable_path;
use crate::view::panes::diff::input::DiffPaneInput;
use crate::view::panes::diff::services::{DiffCommand, DiffCommands, DiffPopoverAnchor};
use crate::view::{StatusSection, StatusSectionEntries};
use gitcomet_core::domain::{DiffArea, DiffTarget, FileStatusKind};
use gitcomet_extension_api::DiffPanePolicy;
use gitcomet_state::diff_session::{DiffStreamMsg, DiffViewId, StreamOwner};
use gitcomet_state::model::{
    AppState, DiffSelectionMode, Loadable, RepoId, RepoState, StreamScope,
};
use gitcomet_state::msg::{ChangedPaths, Msg};
use gitcomet_state::store::AppStore;
use gpui::{App, Pixels, Point, SharedString, Window};
use std::path::{Path, PathBuf};
use std::rc::Rc;
use std::sync::Arc;

#[derive(Clone, Debug, Hash, PartialEq)]
pub(super) struct StreamKey {
    repo_id: RepoId,
    lifetime: u64,
    scope: StreamScope,
    list: StreamList,
}

#[derive(Clone, Copy, PartialEq)]
pub(super) struct WalkedList(StreamList);

#[derive(Clone, PartialEq)]
pub(super) struct ListMemo(ListInputs);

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

type ToggleStageAt = Rc<dyn Fn(Point<Pixels>, &mut App)>;

pub(super) struct StageToggle {
    pub area: DiffArea,
    pub path: PathBuf,
    pub repo_lifetime: u64,
    pub toggle_at: ToggleStageAt,
}

pub(in crate::view) struct StreamSource {
    store: Arc<AppStore>,
    commands: DiffCommands,
    store_policy: DiffPanePolicy,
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
            store,
            commands: environment.services.commands.clone(),
            store_policy: environment.services.store.policy,
            state,
            key: None,
        }
    }

    pub(in crate::view) fn shows(state: &AppState) -> bool {
        state.diff_selection_mode == DiffSelectionMode::Stream
            && state
                .active_repo
                .and_then(|id| state.repos.iter().find(|repo| repo.id == id))
                .is_some_and(|repo| repo.diff_state.stream_scope.is_some())
    }

    pub(super) fn set_state(&mut self, state: Arc<AppState>) {
        self.state = state;
    }

    pub(super) fn key(&self) -> Option<&StreamKey> {
        self.key.as_ref()
    }

    pub(super) fn current_key(&self, cx: &App) -> Option<StreamKey> {
        if !Self::shows(&self.state) {
            return None;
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
            .filter(|key| {
                key.repo_id == repo.id && key.lifetime == repo.lifetime() && key.scope == scope
            })
            .map(|key| key.list);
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
            scope,
            list,
        })
    }

    pub(super) fn switch_to(
        &mut self,
        key: Option<StreamKey>,
        sessions_of_the_stream_left: Vec<DiffViewId>,
    ) {
        self.open_close(Vec::new(), sessions_of_the_stream_left);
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
        let Some(key) = &self.key else {
            return false;
        };
        self.state.diff_selection_mode == DiffSelectionMode::Stream
            && self.state.active_repo == Some(key.repo_id)
            && self
                .repo()
                .is_some_and(|repo| repo.lifetime() == key.lifetime && repo.diff_state.edit_mode)
    }

    pub(super) fn file_the_editor_returns_to(&self) -> Option<PathBuf> {
        self.repo()
            .and_then(|repo| repo.diff_state.edit_return_view.as_ref())
            .and_then(|view| view.target.file_path())
            .map(PathBuf::from)
    }

    pub(super) fn title(&self, file_count: usize) -> SharedString {
        let list = match self.key.as_ref().map(|key| key.list) {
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
        self.key.as_ref().map(|key| WalkedList(key.list))
    }

    pub(super) fn worktree_revisions(&self) -> Option<WorktreeRevisions> {
        let key = self.key.as_ref()?;
        let repo = self.repo()?;
        matches!(
            key.scope,
            StreamScope::Worktree { .. } | StreamScope::Range { to: None, .. }
        )
        .then_some(WorktreeRevisions {
            worktree_change: repo.worktree_change_rev,
            local_write: repo.local_worktree_write_rev,
            diff_base: repo.diff_base_rev,
        })
    }

    pub(super) fn worktree_paths_changed(
        &self,
        seen: WorktreeRevisions,
        now: WorktreeRevisions,
    ) -> ChangedPaths {
        let own_write_or_index_change_names_no_path =
            (seen.local_write, seen.diff_base) != (now.local_write, now.diff_base);
        if own_write_or_index_change_names_no_path {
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
        let key = self.key.as_ref()?;
        let repo = self.repo()?;
        let status_is_refreshing =
            matches!(key.list, StreamList::Status(_)) && !matches!(repo.status, Loadable::Ready(_));
        if status_is_refreshing {
            return None;
        }
        let order = self
            .commands
            .navigation
            .as_ref()
            .and_then(|navigation| match key.list {
                StreamList::Status(section) => navigation.status_order(key.repo_id, section, cx),
                StreamList::Files { range } => navigation.file_order(key.repo_id, range, cx),
            });
        let memo = ListMemo(ListInputs::read(repo, &key.scope, order.clone()));
        if listed == Some(&memo) {
            return None;
        }
        let entries = stream_entries(repo, &key.scope, key.list, order)?;
        Some(ChangedList { memo, entries })
    }

    pub(super) fn selected(&self) -> Option<&DiffTarget> {
        self.repo()?.diff_state.diff_target.as_ref()
    }

    pub(super) fn request(&self) -> Option<u64> {
        self.repo()
            .map(|repo| repo.diff_state.selection_request_rev)
    }

    pub(super) fn select(&self, target: &DiffTarget) {
        let Some(key) = &self.key else {
            return;
        };
        self.store.dispatch(Msg::SelectDiff {
            repo_id: key.repo_id,
            target: target.clone(),
        });
    }

    pub(super) fn viewed(&self, target: &DiffTarget) -> bool {
        let (Some(key), Some(request)) = (&self.key, self.request()) else {
            return false;
        };
        self.store.dispatch(DiffStreamMsg::Viewed {
            repo_id: key.repo_id,
            lifetime: key.lifetime,
            target: target.clone(),
            request,
        });
        true
    }

    pub(super) fn follow_in_list(&self, position_in_drawn_order: usize, file: &Path, cx: &mut App) {
        let Some(key) = &self.key else {
            return;
        };
        let command = match key.list {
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

    pub(super) fn open_close(&self, open: Vec<(DiffViewId, DiffTarget)>, close: Vec<DiffViewId>) {
        let Some(key) = &self.key else {
            return;
        };
        if open.is_empty() && close.is_empty() {
            return;
        }
        self.store.dispatch(DiffStreamMsg::Window {
            repo_id: key.repo_id,
            lifetime: key.lifetime,
            owner: StreamOwner::Selection,
            open,
            close,
        });
    }

    pub(super) fn emptied(&self) {
        let Some(key) = &self.key else {
            return;
        };
        if let StreamList::Status(section) = key.list
            && let Some(repo) = self.repo()
            && StatusSectionEntries::from_repo(repo, section).is_some_and(|files| files.len() == 0)
        {
            self.store.dispatch(DiffStreamMsg::Empty {
                repo_id: key.repo_id,
                lifetime: key.lifetime,
                request: repo.diff_state.selection_request_rev,
                status_rev: repo.status_rev,
            });
        }
    }

    pub(super) fn section_policy(&self) -> DiffPanePolicy {
        let mut policy = DiffPanePolicy::default();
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
        self.repo().is_some_and(|repo| {
            editable_path(
                self.store_policy.allow_edit,
                repo,
                &entry.target,
                entry.kind == FileStatusKind::Deleted,
                shows_as_picture,
            )
            .is_some()
        })
    }

    pub(super) fn edit_action(&self, entry: &StreamEntry) -> Option<SectionAction> {
        let repo_id = self.key.as_ref()?.repo_id;
        let store = self.store.clone();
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
        if !self.store_policy.allow_stage || repo.is_bare() || entry.selection_target().is_none() {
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

    pub(super) fn conflict_card_action(&self, file: &Path) -> SectionAction {
        let store = self.store.clone();
        let repo_id = self.key.as_ref().map(|key| key.repo_id);
        let file = file.to_path_buf();
        Rc::new(move |_: &mut App| {
            if let Some(repo_id) = repo_id {
                store.dispatch(Msg::SelectConflictDiff {
                    repo_id,
                    path: file.clone(),
                });
            }
        })
    }

    pub(super) fn submodule_card_action(&self, target: &DiffTarget) -> SectionAction {
        let store = self.store.clone();
        let repo_id = self.key.as_ref().map(|key| key.repo_id);
        let target = target.clone();
        Rc::new(move |_: &mut App| {
            if let Some(repo_id) = repo_id {
                store.dispatch(Msg::SelectDiff {
                    repo_id,
                    target: target.clone(),
                });
            }
        })
    }

    pub(super) fn open_file_menu(
        &self,
        entry: &StreamEntry,
        anchor: Point<Pixels>,
        window: &Window,
        cx: &mut App,
    ) {
        let Some(key) = &self.key else {
            return;
        };
        let request = match key.list {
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
                request: Box::new(request),
                anchor: DiffPopoverAnchor::Point(anchor),
                pane: None,
                window: window.window_handle(),
            },
            cx,
        );
    }
}

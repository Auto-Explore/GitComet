//! What popovers, panes and bars ask their window's root view to do. They send
//! a `RootRequest` value through their weak root handle instead of calling
//! root methods, so the requests they share are named once here.

use super::{
    Bounds, BranchMenuTarget, ChangeTrackingView, ErrorReport, FilesystemUnsavedEditsChoice,
    GitCometView, Instant, Msg, Pixels, Point, PopoverKind, PopoverRequest, REFRESH_CLICK_THROTTLE,
    RepoId, SharedString, TerminalShutdownAction, TerminalShutdownPrompt, UnsavedFileEditsAction,
    WeakEntity, Window, components,
};
use gitcomet_core::domain::{CommitId, LogScope};
use gitcomet_core::filesystem::{ConflictChoice, Operation, Request};
use gitcomet_core::git_operation::GitOperationId;
use gpui::AsEntityId as _;
use std::collections::{BTreeMap, BTreeSet};
use std::path::PathBuf;

/// A request to the root view of a window from one of its popovers, panes or bars.
pub(in crate::view) enum RootRequest {
    PromptOpenRepo,
    PromptInitRepo,
    LocateOpenFileInExplorer,
    OpenInExternalEditor(PathBuf),
    OpenReflogPanel(RepoId),
    CheckForUpdates,
    RunExtensionCommand {
        id: String,
        repo: Option<RepoId>,
    },
    RunRefMenuItem {
        id: String,
        repo_id: RepoId,
        target: gitcomet_extension_api::RefMenuTarget,
    },
    PerformCloseAction(TerminalShutdownAction),
    ShowRepositoryCanvas,
    OpenRepoPath(PathBuf),
    /// The leave-behind prompt's answer: commit `repo_id`, stashing `shelve`
    /// first.
    CommitPastSubmoduleGuard {
        repo_id: RepoId,
        push_after_commit: bool,
        shelve: Option<gitcomet_state::model::SubmoduleShelve>,
    },
    /// The checklist's answer: commit only `selection` in `repo_id` with
    /// `message`.
    CommitSelected {
        repo_id: RepoId,
        push_after: bool,
        message: String,
        selection: std::sync::Arc<gitcomet_core::stash::CommitSelection>,
    },
    CloseRepoGroup(std::sync::Arc<super::RepoGroupClose>),
    CloseRepos {
        repo_ids: Vec<RepoId>,
        activate_after: Option<RepoId>,
    },
    MoveRepoToWorkspace {
        repo_id: RepoId,
        path: PathBuf,
        target: Option<gitcomet_state::session::WorkspaceId>,
    },
    SetChangeTrackingView(ChangeTrackingView),
    OpenPopoverCentered(PopoverRequest),
    OpenPopoverAt(PopoverRequest, Point<Pixels>),
    OpenPopoverForBounds(PopoverRequest, Bounds<Pixels>),
    /// For a view that holds no store handle of its own.
    Dispatch(Box<Msg>),
    ToggleSidebar,
    ToggleDetails,
    ToggleDocumentPicker(Bounds<Pixels>),
    ToggleShortcutHelp,
    NavigateBack,
    NavigateForward,
    /// List the places Back (or Forward) leads to, at `at`.
    OpenNavigationMenu {
        forward: bool,
        at: Point<Pixels>,
    },
    /// Go to a place that list showed.
    NavigateTo {
        forward: bool,
        row: super::nav_timeline::NavigationRow,
    },
    CancelFilesystemOperations,
    FocusDiffPanel,
    FocusDiffPanelInWindow,
    FocusHistoryPanel,
    SelectAdjacentCommit(i8),
    RebuildDiffCache,
    DiscardFileEdits {
        repo_id: RepoId,
        path: PathBuf,
    },
    RevealWorktreeInHistory {
        repo_id: RepoId,
        path: PathBuf,
        is_current: bool,
        head: Option<CommitId>,
    },
    RevealBranchCommitInHistory {
        repo_id: RepoId,
        target: BranchMenuTarget,
        commit_id: CommitId,
        fallback_scope: Option<LogScope>,
    },
    /// What the sidebar shows, for the menus that act on it.
    MirrorBranchFilter {
        query: String,
        options: gitcomet_core::text_search::TextSearchOptions,
    },
    MirrorPinnedBranches(BTreeMap<PathBuf, BTreeSet<String>>),
    OpenHostedMenu {
        id: u64,
        items: Vec<gitcomet_extension_api::HostedMenuItem>,
        invoker: SharedString,
        anchor: Point<Pixels>,
    },
    OpenFileHistory {
        repo_id: RepoId,
        path: PathBuf,
    },
    TrashWorktreeFiles {
        worktree: PathBuf,
        sources: Vec<PathBuf>,
    },
    ResolveDeletePermanently {
        prompt_id: u64,
        confirmed: bool,
    },
    ReviewLocalChanges(RepoId),
    ReportError(ErrorReport),
    ResolveFilesystemConflict {
        prompt_id: u64,
        choice: ConflictChoice,
        apply_to_all: bool,
    },
    ResolveFilesystemUnsavedEdits {
        prompt_id: u64,
        choice: FilesystemUnsavedEditsChoice,
    },
    SetActiveContextMenuInvoker {
        window: gpui::WindowId,
        next: Option<SharedString>,
    },
    MinimizeHookActivity {
        repo_id: RepoId,
        active_chains: Vec<(RepoId, GitOperationId)>,
    },
    ResumeHookActivityAutoOpen(RepoId),
    ClearPendingUnsavedFileEditsPrompt,
    SyncTitlebarMenus {
        app_menu_open: bool,
        repo_picker_open: bool,
    },
    /// Whether the next force-delete prompt for a branch opens centered.
    SetForceDeleteBranchCentered(bool),
    ScheduleWorkspacePersist,
    /// The popover closed; these say what the closing dismissed.
    PopoverClosed {
        dismissing_unsaved_prompt: bool,
        dismissing_hook_activity: bool,
        dismissed_filesystem_prompt: Option<u64>,
    },
    FilesystemDialogDisplaced(u64),
    #[cfg(any(target_os = "linux", target_os = "freebsd"))]
    InstallLinuxDesktopIntegration,
    Toast(components::ToastKind, String),
    /// A button on a toast that asks the user something.
    PromptToast(super::toast_host::PromptToastAction),
    RefreshActiveRepo,
    CopyCommitSha(CommitId),
    ClearPendingTerminalShutdownPrompt,
    ConfirmTerminalShutdown(TerminalShutdownPrompt),
    ResolveUnsavedFileEdits {
        action: UnsavedFileEditsAction,
        save: bool,
    },
}

impl RootRequest {
    pub(in crate::view) fn open_centered(popover: impl Into<PopoverRequest>) -> Self {
        Self::OpenPopoverCentered(popover.into())
    }

    pub(in crate::view) fn dispatch(msg: Msg) -> Self {
        Self::Dispatch(Box::new(msg))
    }
}

/// Sends requests to a root view through a weak handle.
pub(in crate::view) trait RootRequests {
    /// Let the current pane and root updates finish before using this window.
    fn defer_window_request(&self, request: RootRequest, window: &Window, cx: &mut gpui::App);

    /// Runs `request` on the root now; false when the root is gone.
    /// Requests that act on the window need `window`.
    fn request(
        &self,
        request: RootRequest,
        window: Option<&mut Window>,
        cx: &mut gpui::App,
    ) -> bool;
}

impl RootRequests for Option<WeakEntity<GitCometView>> {
    fn defer_window_request(&self, request: RootRequest, window: &Window, cx: &mut gpui::App) {
        if let Some(root) = self {
            root.defer_window_request(request, window, cx);
        }
    }

    fn request(
        &self,
        request: RootRequest,
        window: Option<&mut Window>,
        cx: &mut gpui::App,
    ) -> bool {
        self.as_ref()
            .is_some_and(|root| root.request(request, window, cx))
    }
}

impl RootRequests for WeakEntity<GitCometView> {
    fn defer_window_request(&self, request: RootRequest, window: &Window, cx: &mut gpui::App) {
        let root = self.clone();
        let handle = window.window_handle();
        // A pop-out hosts the menu in its own window, but dispatches through
        // the main view. Only keep IDs across the deferred update.
        let origin = window
            .root::<super::pop_out::PopOutView>()
            .flatten()
            .map_or_else(|| root.entity_id(), |view| view.entity_id());
        cx.defer(move |cx| {
            let _ = handle.update(cx, |current, window, cx| {
                if current.entity_id() == origin {
                    root.request(request, Some(window), cx);
                }
            });
        });
    }

    fn request(
        &self,
        request: RootRequest,
        window: Option<&mut Window>,
        cx: &mut gpui::App,
    ) -> bool {
        self.update(cx, |root, cx| root.handle_root_request(request, window, cx))
            .is_ok()
    }
}

impl GitCometView {
    fn handle_root_request(
        &mut self,
        request: RootRequest,
        window: Option<&mut Window>,
        cx: &mut gpui::Context<Self>,
    ) {
        let Some(request) = self.handle_pane_request(request, cx) else {
            return;
        };
        match request {
            RootRequest::LocateOpenFileInExplorer => self.locate_open_file_in_explorer(cx),
            RootRequest::OpenInExternalEditor(path) => {
                self.open_path_in_external_code_editor(path, cx)
            }
            RootRequest::OpenReflogPanel(repo_id) => self.open_reflog_panel(repo_id, cx),
            RootRequest::CheckForUpdates => self.check_for_updates_manually(cx),
            RootRequest::RunExtensionCommand { id, repo: None } => {
                self.run_extension_command(&id, cx);
            }
            RootRequest::RunExtensionCommand { id, repo } => {
                self.run_extension_command_for(&id, repo, cx);
            }
            RootRequest::RunRefMenuItem {
                id,
                repo_id,
                target,
            } => {
                self.run_ref_menu_item(&id, repo_id, target, cx);
            }
            RootRequest::ShowRepositoryCanvas => self.show_repository_canvas(cx),
            RootRequest::OpenRepoPath(path) => self.open_repo_path(path, cx),
            RootRequest::CloseRepoGroup(group) => self.request_close_repo_group(group, cx),
            RootRequest::CloseRepos {
                repo_ids,
                activate_after,
            } => self.request_close_repos(repo_ids, activate_after, cx),
            RootRequest::MoveRepoToWorkspace {
                repo_id,
                path,
                target,
            } => self.request_move_repo_to_workspace(repo_id, path, target, cx),
            RootRequest::SetChangeTrackingView(view) => self.set_change_tracking_view(view, cx),
            RootRequest::ReportError(report) => self.report_error(report, cx),
            RootRequest::SetActiveContextMenuInvoker { window, next } => {
                if window == self.window_handle.window_id() {
                    self.set_active_context_menu_invoker(next, cx);
                } else if window == self.diff_window(cx).window_id() {
                    self.diff_renderer.update(cx, |pane, cx| {
                        pane.set_active_context_menu_invoker(next, cx)
                    });
                }
            }
            RootRequest::MinimizeHookActivity {
                repo_id,
                active_chains,
            } => self.minimize_hook_activity_repo(repo_id, active_chains, cx),
            RootRequest::ResumeHookActivityAutoOpen(repo_id) => {
                self.resume_hook_activity_auto_open(repo_id, cx)
            }
            RootRequest::ClearPendingUnsavedFileEditsPrompt => {
                self.clear_pending_unsaved_file_edits_prompt(cx)
            }
            RootRequest::SyncTitlebarMenus {
                app_menu_open,
                repo_picker_open,
            } => self.title_bar.update(cx, |title_bar, cx| {
                title_bar.set_app_menu_open(app_menu_open, cx);
                title_bar.set_repo_picker_open(repo_picker_open, cx);
            }),
            RootRequest::SetForceDeleteBranchCentered(centered) => {
                self.pending_force_delete_branch_centered = centered;
            }
            RootRequest::ScheduleWorkspacePersist => self.schedule_workspace_persist(cx),
            RootRequest::PopoverClosed {
                dismissing_unsaved_prompt,
                dismissing_hook_activity,
                dismissed_filesystem_prompt,
            } => {
                if dismissing_unsaved_prompt {
                    self.clear_pending_unsaved_file_edits_prompt(cx);
                }
                if dismissing_hook_activity {
                    self.set_hook_activity_dialog_repo(None, cx);
                }
                // Esc and the scrim cancel; buttons resolved before closing.
                if let Some(prompt_id) = dismissed_filesystem_prompt {
                    self.filesystem_dialog_dismissed(prompt_id, cx);
                }
                self.set_history_refs_hover_item_menu_open(false, cx);
                // A file-operation dialog may be waiting for this one to close.
                self.notify_if_filesystem_dialog_queued(cx);
            }
            RootRequest::FilesystemDialogDisplaced(prompt_id) => {
                self.filesystem_dialog_displaced(prompt_id, cx)
            }
            #[cfg(any(target_os = "linux", target_os = "freebsd"))]
            RootRequest::InstallLinuxDesktopIntegration => {
                self.install_linux_desktop_integration(cx)
            }
            RootRequest::Toast(kind, message) => self.push_toast(kind, message, cx),
            RootRequest::PromptToast(action) => self.handle_prompt_toast_action(action, cx),
            RootRequest::RefreshActiveRepo => {
                self.refresh_active_repo(Instant::now(), REFRESH_CLICK_THROTTLE);
                self.push_toast(
                    components::ToastKind::Success,
                    "Refreshing repository…".into(),
                    cx,
                );
            }
            RootRequest::Dispatch(msg) => self.store.dispatch(*msg),
            RootRequest::CopyCommitSha(commit_id) => self.copy_commit_sha(commit_id, cx),
            RootRequest::ClearPendingTerminalShutdownPrompt => {
                self.clear_pending_terminal_shutdown_prompt(cx)
            }
            RootRequest::ResolveUnsavedFileEdits { action, save } => {
                self.resolve_unsaved_file_edits(action, save, cx)
            }
            windowed => {
                let Some(window) = window else {
                    debug_assert!(false, "this root request needs its window");
                    return;
                };
                self.handle_windowed_root_request(windowed, window, cx);
            }
        }
    }

    /// What panes and bars ask of the root's layout and of their sibling
    /// panes. Returns any other request.
    fn handle_pane_request(
        &mut self,
        request: RootRequest,
        cx: &mut gpui::Context<Self>,
    ) -> Option<RootRequest> {
        match request {
            RootRequest::ToggleSidebar => self.set_sidebar_collapsed(!self.sidebar_collapsed, cx),
            RootRequest::ToggleDetails => self.set_details_collapsed(!self.details_collapsed, cx),
            RootRequest::NavigateBack => self.dispatch_global_nav(false, cx),
            RootRequest::NavigateForward => self.dispatch_global_nav(true, cx),
            RootRequest::SelectAdjacentCommit(direction) => {
                self.select_adjacent_commit(direction, cx)
            }
            RootRequest::CancelFilesystemOperations => self.cancel_filesystem_operations(cx),
            RootRequest::RebuildDiffCache => self.diff_renderer.update(cx, |pane, cx| {
                pane.rebuild_diff_cache(cx);
                cx.notify();
            }),
            RootRequest::DiscardFileEdits { repo_id, path } => {
                self.diff_renderer.update(cx, |pane, cx| {
                    pane.discard_file_edits_for(repo_id, &path, cx)
                })
            }
            RootRequest::RevealWorktreeInHistory {
                repo_id,
                path,
                is_current,
                head,
            } => self.main_pane.update(cx, |pane, cx| {
                pane.reveal_history_worktree(repo_id, path, is_current, head, cx)
            }),
            RootRequest::RevealBranchCommitInHistory {
                repo_id,
                target,
                commit_id,
                fallback_scope,
            } => self.main_pane.update(cx, |pane, cx| {
                pane.reveal_history_branch_commit(repo_id, target, commit_id, fallback_scope, cx)
            }),
            RootRequest::CommitPastSubmoduleGuard {
                repo_id,
                push_after_commit,
                shelve,
            } => {
                self.details_pane.update(cx, |pane, cx| {
                    let _ =
                        pane.commit_past_submodule_guard(repo_id, push_after_commit, shelve, cx);
                });
            }
            RootRequest::CommitSelected {
                repo_id,
                push_after,
                message,
                selection,
            } => {
                self.details_pane.update(cx, |pane, cx| {
                    let _ = pane.commit_selected(repo_id, push_after, message, selection, cx);
                });
            }
            RootRequest::MirrorBranchFilter { query, options } => self
                .popover_host
                .update(cx, |host, cx| host.set_branch_search(query, options, cx)),
            RootRequest::MirrorPinnedBranches(pinned) => self
                .popover_host
                .update(cx, |host, cx| host.set_pinned_branches(pinned, cx)),
            other => return Some(other),
        }
        None
    }

    fn handle_windowed_root_request(
        &mut self,
        request: RootRequest,
        window: &mut Window,
        cx: &mut gpui::Context<Self>,
    ) {
        match request {
            RootRequest::PromptOpenRepo => self.prompt_open_repo(window, cx),
            RootRequest::PromptInitRepo => self.prompt_init_repo(window, cx),
            RootRequest::PerformCloseAction(action) => {
                self.perform_close_action(action, window, cx)
            }
            RootRequest::OpenPopoverCentered(kind) => self.open_popover_centered(kind, window, cx),
            RootRequest::OpenPopoverAt(kind, anchor) => {
                self.open_popover_at(kind, anchor, window, cx)
            }
            RootRequest::OpenNavigationMenu { forward, at } => {
                self.open_navigation_menu(forward, at, window, cx)
            }
            RootRequest::NavigateTo { forward, row } => {
                self.navigate_to_row(forward, row, window, cx)
            }
            RootRequest::OpenPopoverForBounds(kind, bounds) => {
                self.open_popover_for_bounds(kind, bounds, window, cx)
            }
            RootRequest::OpenHostedMenu {
                id,
                items,
                invoker,
                anchor,
            } => {
                self.popover_host
                    .update(cx, |host, _| host.set_hosted_menu(id, items));
                let menu = PopoverKind::Hosted { id, menu: true }.invoked_by(invoker);
                self.open_popover_at(menu, anchor, window, cx);
            }
            RootRequest::ToggleDocumentPicker(bounds) => {
                self.toggle_document_picker(bounds, window, cx)
            }
            RootRequest::ToggleShortcutHelp => self.toggle_shortcut_help(window, cx),
            RootRequest::FocusDiffPanel => self.focus_diff_panel(window, cx),
            RootRequest::FocusDiffPanelInWindow => self.focus_diff_panel_in_window(window, cx),
            RootRequest::FocusHistoryPanel => {
                let history = self.main_pane.read(cx).history_view.clone();
                let handle = history.read(cx).history_panel_focus_handle.clone();
                window.focus(&handle, cx);
            }
            RootRequest::OpenFileHistory { repo_id, path } => {
                self.open_file_history(repo_id, path, window, cx)
            }
            RootRequest::TrashWorktreeFiles { worktree, sources } => {
                let request = Request::new(Operation::TrashWorktreeFiles { worktree, sources });
                self.submit_filesystem_operation(request, None, window, cx);
            }
            RootRequest::ResolveDeletePermanently {
                prompt_id,
                confirmed,
            } => self.resolve_delete_permanently(prompt_id, confirmed, window, cx),
            RootRequest::ReviewLocalChanges(repo_id) => {
                self.review_local_changes(repo_id, window, cx)
            }
            RootRequest::ResolveFilesystemConflict {
                prompt_id,
                choice,
                apply_to_all,
            } => self.resolve_filesystem_conflict(prompt_id, choice, apply_to_all, window, cx),
            RootRequest::ResolveFilesystemUnsavedEdits { prompt_id, choice } => {
                self.resolve_filesystem_unsaved_edits(prompt_id, choice, window, cx)
            }
            RootRequest::ConfirmTerminalShutdown(prompt) => {
                self.confirm_terminal_shutdown(prompt, window, cx)
            }
            other => self.handle_root_request(other, None, cx),
        }
    }
}

/// Opens an extension's `items` as a menu at `anchor` once the caller's
/// update ends, the control `invoker` names showing its menu open.
pub(in crate::view) fn open_hosted_menu_deferred(
    root_view: WeakEntity<GitCometView>,
    items: Vec<gitcomet_extension_api::HostedMenuItem>,
    invoker: SharedString,
    anchor: Point<Pixels>,
    window: &Window,
    cx: &mut gpui::App,
) {
    let id = super::extension_host::next_dialog_id();
    root_view.defer_window_request(
        RootRequest::OpenHostedMenu {
            id,
            items,
            invoker,
            anchor,
        },
        window,
        cx,
    );
}

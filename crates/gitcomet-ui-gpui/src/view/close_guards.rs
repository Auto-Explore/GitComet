//! The close guards, in the order a close meets them: running deletes
//! (`close_deletes`), unsaved editor buffers, running terminal commands,
//! running Git operations, then extension guards. Each stage either lets the
//! close through or takes it over with a prompt; resolving a prompt resumes
//! at the next stage, so no guard asks twice and none is skipped. The delete
//! guard's answer is kept until the close completes or a later prompt is
//! dismissed, because resolving a prompt re-runs the close from the top.

use super::close_deletes::CloseDeletesAction;
use super::*;

/// How long a save-and-close waits for the dispatched writes to land. A timeout
/// is not a save: it restores those recovery copies and asks the user again.
const UNSAVED_FILE_EDITS_FLUSH_TIMEOUT: std::time::Duration = std::time::Duration::from_secs(5);
const UNSAVED_FILE_EDITS_FLUSH_POLL: std::time::Duration = std::time::Duration::from_millis(25);

/// Re-run whatever the unsaved-edits or delete prompt interrupted.
pub(super) fn retry_close_action(action: UnsavedFileEditsAction, cx: &mut gpui::App) {
    match action {
        UnsavedFileEditsAction::CloseWindow(window_id) => {
            crate::app::close_window_by_id_or_warn(cx, window_id)
        }
        UnsavedFileEditsAction::DeleteWorkspace { workspace_id, .. } => {
            crate::app::delete_workspace(cx, workspace_id)
        }
        UnsavedFileEditsAction::QuitApp => crate::app::quit_app_or_warn(cx),
        UnsavedFileEditsAction::MoveRepo {
            window_id,
            repo_id,
            path,
            target_workspace,
        } => crate::app::request_move_repository_to_workspace_by_id(
            cx,
            window_id,
            repo_id,
            path,
            target_workspace,
        ),
    }
}

impl GitCometView {
    pub(crate) fn request_close_window_or_warn(
        &mut self,
        window_id: gpui::WindowId,
        cx: &mut gpui::Context<Self>,
    ) -> bool {
        self.flush_workspace_environment(cx);
        if self.request_close_deletes(CloseDeletesAction::CloseWindow(window_id), cx)
            || self.request_unsaved_file_edits_prompt(
                UnsavedFileEditsAction::CloseWindow(window_id),
                cx,
            )
        {
            return true;
        }
        self.request_terminal_shutdown_action(TerminalShutdownAction::CloseWindow, cx)
            || self.request_late_close_guards(&TerminalShutdownAction::CloseWindow, cx)
    }

    /// The close guards, for deleting this window's workspace. Nothing is
    /// flushed: the layout is about to be forgotten.
    pub(crate) fn request_delete_workspace_or_warn(
        &mut self,
        window_id: gpui::WindowId,
        workspace_id: gitcomet_state::session::WorkspaceId,
        cx: &mut gpui::Context<Self>,
    ) -> bool {
        let deletes = CloseDeletesAction::DeleteWorkspace {
            window_id,
            workspace_id,
        };
        if self.request_close_deletes(deletes, cx)
            || self.request_unsaved_file_edits_prompt(
                UnsavedFileEditsAction::DeleteWorkspace {
                    window_id,
                    workspace_id,
                },
                cx,
            )
        {
            return true;
        }
        let action = TerminalShutdownAction::DeleteWorkspace { workspace_id };
        self.request_terminal_shutdown_action(action.clone(), cx)
            || self.request_late_close_guards(&action, cx)
    }

    /// [`Self::request_unsaved_file_edits_prompt`] for a quit, callable from
    /// the app-level shutdown path (which cannot name the action enum).
    pub(crate) fn request_quit_unsaved_file_edits_prompt(
        &mut self,
        cx: &mut gpui::Context<Self>,
    ) -> bool {
        self.flush_workspace_environment(cx);
        self.request_unsaved_file_edits_prompt(UnsavedFileEditsAction::QuitApp, cx)
    }

    /// Queue the unsaved-edits dialog if the editor is holding writes that
    /// closing would throw away. Returns whether it took over the action.
    ///
    /// Resolving it re-runs the original request rather than closing directly,
    /// so a window with both unsaved edits and a running command still gets the
    /// terminal warning afterwards.
    pub(in crate::view) fn request_unsaved_file_edits_prompt(
        &mut self,
        action: UnsavedFileEditsAction,
        cx: &mut gpui::Context<Self>,
    ) -> bool {
        if self.wait_for_conflict_save(|id| action.moving_repo().is_none_or(|repo| id == repo), cx)
        {
            return true;
        }
        if let Some(repo) = action.moving_repo()
            && let Some((_, path)) = self
                .ui_model
                .read(cx)
                .documents
                .unsaved_resolutions(cx)
                .into_iter()
                .find(|(id, _)| *id == repo)
        {
            self.push_toast(
                components::ToastKind::Warning,
                format!(
                    "Save the conflict edits in {} before moving this repository.",
                    path.display()
                ),
                cx,
            );
            return true;
        }
        if self.pending_unsaved_file_edits_flush.is_some() {
            // Closing the window or quitting supersedes a pending move. Keep
            // the requested action until the existing receipts have drained.
            let pending = self.pending_file_edits_action.as_ref();
            if !matches!(pending, Some(UnsavedFileEditsAction::QuitApp))
                && (action.moving_repo().is_none()
                    || pending.is_none_or(|pending| pending.moving_repo().is_some()))
            {
                self.pending_file_edits_action = Some(action);
            }
            return true;
        }
        // Explorer operations, native transfers and Documents saves share the
        // filesystem queue with editor saves; let them land first.
        if self.filesystem_writes_pending(cx) {
            self.retry_once_file_edit_writes_drain(action, cx);
            return true;
        }
        // `pending_*_prompt` is `take()`n by `Render` when it opens the popover,
        // so it is `None` for as long as the dialog is actually on screen. Ask
        // the popover host whether the dialog is up rather than mirroring that
        // into a bool: a mirror only stays true, and every way the popover can
        // go away without being closed — `open_popover` replacing it, say —
        // would leave it stuck and the window permanently unclosable.
        if self.pending_unsaved_file_edits_prompt.is_some()
            || self.unsaved_file_edits_dialog_open(cx)
        {
            return true;
        }
        // With auto-save on, a buffer inside its 800 ms quiet period is not an
        // unsaved edit — it is a write that has not fired yet, so the user is
        // asked nothing. But flushing only *dispatches* the write, and returning
        // `false` here let the caller quit out from under it: the store never
        // reduced the message and the edits were lost. Take over the close and
        // let it through once the write has actually drained. If encoding
        // fails, no write was dispatched and the dirty buffer needs the
        // Save/Discard prompt below.
        let moving_repo = action.moving_repo();
        let writes_pending = self
            .ui_model
            .read(cx)
            .documents
            .clone()
            .flush(moving_repo, cx);
        if writes_pending {
            self.retry_once_file_edit_writes_drain(action, cx);
            return true;
        }
        let files = self.unsaved_file_edit_labels_for(moving_repo, cx);
        if files.is_empty() {
            return false;
        }
        self.cancel_navigation();
        self.sync_timeline_navigation(cx);
        self.pending_unsaved_file_edits_prompt = Some(UnsavedFileEditsPrompt {
            action,
            files,
            waiting_for_writes: false,
        });
        cx.notify();
        true
    }

    /// Whether the unsaved-edits dialog is the popover currently on screen.
    fn unsaved_file_edits_dialog_open(&self, cx: &gpui::App) -> bool {
        self.popover_host
            .read(cx)
            .showing_unsaved_file_edits_prompt()
    }

    /// Whether a close confirmation is on screen or waits for the next render.
    /// Other prompts stay queued meanwhile, so none replaces it.
    pub(in crate::view) fn close_confirmation_open_or_queued(&self, cx: &gpui::App) -> bool {
        self.pending_unsaved_file_edits_prompt.is_some()
            || self.pending_close_guard_prompt.is_some()
            || self.pending_terminal_shutdown_prompt.is_some()
            || self.close_deletes_asking(cx)
            || self.popover_host.read(cx).showing_close_confirmation()
    }

    pub(in crate::view) fn clear_pending_unsaved_file_edits_prompt(
        &mut self,
        cx: &mut gpui::Context<Self>,
    ) {
        self.pending_unsaved_file_edits_prompt = None;
        cx.notify();
    }

    /// Save or discard the unsaved buffers, then retry what the user asked for.
    ///
    /// Discarding lets close and quit proceed immediately; moves still wait for
    /// dispatched writes. Saving must also wait for the store's command executor
    /// so the app cannot exit with files still unwritten.
    /// Each save has a completion receipt, including ones already dispatched
    /// before the prompt. The wait is bounded: a
    /// wedged command brings this dialog back instead of trapping the user.
    pub(in crate::view) fn resolve_unsaved_file_edits(
        &mut self,
        action: UnsavedFileEditsAction,
        save: bool,
        cx: &mut gpui::Context<Self>,
    ) {
        self.pending_unsaved_file_edits_prompt = None;
        let moving_repo = action.moving_repo();
        let saved = self
            .ui_model
            .read(cx)
            .documents
            .clone()
            .resolve(moving_repo, None, save, cx);

        if !saved {
            return;
        }

        if !save {
            // Ordering note: the caller's `close_popover` defers a clear of
            // `pending_unsaved_file_edits_prompt`, and it runs *after* this
            // retry. If the retry finds edits still outstanding and queues a
            // fresh prompt, that clear would silently swallow it and the close
            // would do nothing — so the retry is deferred behind the clear.
            cx.defer(move |cx| cx.defer(move |cx| retry_close_action(action, cx)));
            return;
        }
        self.retry_once_file_edit_writes_drain(action, cx);
    }

    fn unsaved_file_edit_labels_for(
        &self,
        moving_repo: Option<RepoId>,
        cx: &gpui::App,
    ) -> Vec<SharedString> {
        let mut repository_files = Vec::new();
        let mut detached_files = Vec::new();
        for (identity, repository) in self.ui_model.read(cx).documents.unsaved_documents() {
            if moving_repo.is_some_and(|moving| repository != Some(moving)) {
                continue;
            }
            let repo = repository.and_then(|id| self.state.repos.iter().find(|repo| repo.id == id));
            let label = if let Some(repo) = repo {
                let path = identity
                    .0
                    .strip_prefix(&repo.spec.workdir)
                    .unwrap_or(&identity.0);
                if moving_repo.is_none() && self.state.repos.len() > 1 {
                    format!(
                        "{} — {}",
                        repo.spec
                            .workdir
                            .file_name()
                            .unwrap_or_default()
                            .to_string_lossy(),
                        path.display()
                    )
                } else {
                    path.display().to_string()
                }
            } else {
                identity.0.display().to_string()
            };
            if repository.is_some() {
                repository_files.push(label.into());
            } else {
                detached_files.push(label.into());
            }
        }
        repository_files.sort();
        repository_files.dedup();
        repository_files.extend(detached_files);
        repository_files
    }

    /// Filesystem work outside the editor that closing must not cut short.
    fn filesystem_writes_pending(&self, cx: &gpui::App) -> bool {
        self.file_operations.has_pending()
            || !self.state.filesystem.pending.is_empty()
            || !self.ui_model.read(cx).documents.saves_drained(None)
    }

    fn wait_for_conflict_save(
        &mut self,
        closing: impl Fn(RepoId) -> bool,
        cx: &mut gpui::Context<Self>,
    ) -> bool {
        if !self
            .ui_model
            .read(cx)
            .documents
            .conflict_save_pending(cx, closing)
        {
            return false;
        }
        self.push_toast(
            components::ToastKind::Warning,
            "Wait for the conflict save to finish.".into(),
            cx,
        );
        true
    }

    /// Wait for receipts from the exact editor writes, rather than assuming an
    /// idle store has already processed their queued messages.
    fn retry_once_file_edit_writes_drain(
        &mut self,
        action: UnsavedFileEditsAction,
        cx: &mut gpui::Context<Self>,
    ) {
        self.pending_file_edits_action = Some(action);
        self.pending_unsaved_file_edits_flush = Some(cx.spawn(async move |view, cx| {
            let mut deadline = cx.background_executor().now() + UNSAVED_FILE_EDITS_FLUSH_TIMEOUT;
            loop {
                cx.background_executor()
                    .timer(UNSAVED_FILE_EDITS_FLUSH_POLL)
                    .await;
                let timed_out = cx.background_executor().now() >= deadline;
                let Ok(pending) = view.update(cx, |this, cx| this.filesystem_writes_pending(cx))
                else {
                    return;
                };
                if !pending {
                    let _ = view.update(cx, |this, cx| {
                        this.pending_unsaved_file_edits_flush = None;
                        let action = this
                            .pending_file_edits_action
                            .take()
                            .expect("pending save action");
                        // A close supersedes a move, also while the close is
                        // put off and has yet to reach this guard.
                        if action.moving_repo().is_some()
                            && super::close_deletes::is_closing(this.window_handle.window_id(), cx)
                        {
                            return;
                        }
                        // Failed saves stay dirty. Re-entering the guard
                        // prompts for those instead of detaching.
                        cx.defer(move |cx| retry_close_action(action, cx));
                    });
                    return;
                }
                if !timed_out {
                    continue;
                }
                // A timeout is not a save: ask again about what is still
                // unwritten. With nothing to list, keep waiting.
                let prompted = view.update(cx, |this, cx| {
                    let moving_repo = this
                        .pending_file_edits_action
                        .as_ref()
                        .expect("pending save action")
                        .moving_repo();
                    let mut files = this.unsaved_file_edit_labels_for(moving_repo, cx);
                    let waiting_for_writes = files.is_empty();
                    if waiting_for_writes && let Some(repo_id) = moving_repo {
                        let workdir = this
                            .state
                            .repos
                            .iter()
                            .find(|repo| repo.id == repo_id)
                            .map(|repo| &repo.spec.workdir);
                        files = this
                            .ui_model
                            .read(cx)
                            .documents
                            .pending_paths(repo_id)
                            .into_iter()
                            .map(|path| {
                                workdir
                                    .and_then(|workdir| path.strip_prefix(workdir).ok())
                                    .unwrap_or(&path)
                                    .display()
                                    .to_string()
                                    .into()
                            })
                            .collect();
                        files.sort();
                        files.dedup();
                    }
                    if files.is_empty() {
                        return false;
                    }
                    this.pending_unsaved_file_edits_flush = None;
                    let action = this
                        .pending_file_edits_action
                        .take()
                        .expect("pending save action");
                    this.pending_unsaved_file_edits_prompt = Some(UnsavedFileEditsPrompt {
                        action,
                        files,
                        waiting_for_writes,
                    });
                    cx.notify();
                    true
                });
                if !matches!(prompted, Ok(false)) {
                    return;
                }
                deadline = cx.background_executor().now() + UNSAVED_FILE_EDITS_FLUSH_TIMEOUT;
            }
        }));
    }
}

/// A Git operation still running in `repo` that a close would interrupt:
/// fetches, pulls (worktree pulls included), pushes, commits, and submodule
/// clones. A window's repository clone is checked by the caller. Editor
/// writes are the unsaved-edits guard's, so they are not counted twice.
fn running_git_operation(repo: &RepoState) -> Option<&'static str> {
    if repo.push_in_flight > 0 {
        Some("a push")
    } else if repo.pull_in_flight > 0 {
        Some("a fetch or pull")
    } else if repo.commit_in_flight > 0 {
        Some("a commit")
    } else if repo.submodule_add_in_flight.is_some() {
        Some("a submodule clone")
    } else {
        None
    }
}

impl RepoGroupClose {
    fn matches(&self, state: &gitcomet_state::model::AppState) -> bool {
        let Some(group) = state
            .repo_tab_groups()
            .into_iter()
            .find(|group| group.common_dir() == Some(self.key.as_ref()))
        else {
            return false;
        };
        if group.tabs().count() != self.tabs.len() {
            return false;
        }
        let tabs: rustc_hash::FxHashMap<_, _> = self.tabs.iter().map(|tab| (tab.id, tab)).collect();
        group.tabs().all(|repo| {
            tabs.get(&repo.id).is_some_and(|tab| {
                tab.lifetime == repo.lifetime_id() && tab.workdir == repo.spec.workdir
            })
        })
    }
}

impl GitCometView {
    pub(in crate::view) fn group_close_still_valid(
        &mut self,
        action: &TerminalShutdownAction,
        cx: &mut gpui::Context<Self>,
    ) -> bool {
        let TerminalShutdownAction::CloseRepos {
            approved_group: Some(group),
            ..
        } = action
        else {
            return true;
        };
        if group.matches(&self.store.snapshot()) {
            return true;
        }
        self.push_toast(
            components::ToastKind::Warning,
            "The group changed. Review the open tabs and try again.".into(),
            cx,
        );
        false
    }

    pub(in crate::view) fn request_close_repo_group(
        &mut self,
        group: Arc<RepoGroupClose>,
        cx: &mut gpui::Context<Self>,
    ) {
        let action = TerminalShutdownAction::CloseRepos {
            repo_ids: group.tabs.iter().map(|tab| tab.id).collect(),
            activate_after: None,
            approved_group: Some(group),
        };
        if self.group_close_still_valid(&action, cx) {
            self.request_repo_close_action(action, cx);
        }
    }

    /// Closes repository tabs through every guard: running terminal
    /// commands, running Git operations, then extension guards. Every way to
    /// close a tab (its button, Cmd+W, the tab menu) comes through here.
    pub(crate) fn request_close_repos(
        &mut self,
        repo_ids: Vec<RepoId>,
        activate_after: Option<RepoId>,
        cx: &mut gpui::Context<Self>,
    ) {
        let action = match repo_ids.as_slice() {
            [repo_id] if activate_after.is_none() => {
                TerminalShutdownAction::CloseRepo { repo_id: *repo_id }
            }
            _ => TerminalShutdownAction::CloseRepos {
                repo_ids,
                activate_after,
                approved_group: None,
            },
        };
        self.request_repo_close_action(action, cx);
    }

    fn request_repo_close_action(
        &mut self,
        action: TerminalShutdownAction,
        cx: &mut gpui::Context<Self>,
    ) {
        if self.request_terminal_shutdown_action(action.clone(), cx)
            || self.request_late_close_guards(&action, cx)
        {
            return;
        }
        match action {
            TerminalShutdownAction::CloseRepo { repo_id } => {
                self.store.dispatch(Msg::CloseRepo { repo_id });
            }
            TerminalShutdownAction::CloseRepos {
                repo_ids,
                activate_after,
                ..
            } => {
                self.store.dispatch(Msg::CloseRepos {
                    repo_ids,
                    activate_after,
                });
            }
            _ => {}
        }
        cx.notify();
    }

    /// The guards after the terminal's. Queues their confirmation and returns
    /// `true` when any has something to say.
    pub(in crate::view) fn request_late_close_guards(
        &mut self,
        action: &TerminalShutdownAction,
        cx: &mut gpui::Context<Self>,
    ) -> bool {
        match action {
            TerminalShutdownAction::CloseRepo { repo_id }
                if self.wait_for_conflict_save(|id| id == *repo_id, cx) =>
            {
                return true;
            }
            TerminalShutdownAction::CloseRepos { repo_ids, .. }
                if self.wait_for_conflict_save(|id| repo_ids.contains(&id), cx) =>
            {
                return true;
            }
            _ => {}
        }
        // Only deduplicate the same action. A different request must run its
        // own guards and, when needed, replace the confirmation.
        if self
            .pending_close_guard_prompt
            .as_ref()
            .map(|prompt| &prompt.action)
            .or_else(|| self.popover_host.read(cx).close_guard_action())
            == Some(action)
        {
            return true;
        }
        let mut reasons = self.late_close_guard_reasons(action, cx);
        if matches!(action, TerminalShutdownAction::QuitApp) {
            reasons.extend(super::settings_window::close_guards::quit_reasons(cx));
            // A quit closes every window; the others' reasons count too.
            let this = cx.entity_id();
            for view in self
                .pending_quit_other_views
                .iter()
                .filter_map(|v| v.upgrade())
            {
                if view.entity_id() == this {
                    continue;
                }
                for reason in view.read(cx).quit_close_guard_reasons(cx) {
                    if !reasons.contains(&reason) {
                        reasons.push(reason);
                    }
                }
            }
        }
        if reasons.is_empty() {
            return false;
        }
        self.pending_close_guard_prompt = Some(CloseGuardPrompt {
            action: action.clone(),
            reasons,
        });
        cx.notify();
        true
    }

    /// Why closing for `action` needs confirming, from running Git
    /// operations and then extension guards. Empty when it does not.
    pub(in crate::view) fn late_close_guard_reasons(
        &self,
        action: &TerminalShutdownAction,
        cx: &App,
    ) -> Vec<SharedString> {
        use gitcomet_extension_api::CloseScope;
        let latest;
        let (scope, repos): (CloseScope, Vec<&RepoState>) = match action {
            TerminalShutdownAction::CloseRepo { repo_id } => (
                CloseScope::Repository,
                self.state
                    .repos
                    .iter()
                    .filter(|repo| repo.id == *repo_id)
                    .collect(),
            ),
            TerminalShutdownAction::CloseRepos { repo_ids, .. } => {
                latest = self.store.snapshot();
                let repos = latest
                    .repos
                    .iter()
                    .filter(|repo| repo_ids.contains(&repo.id))
                    .collect();
                (CloseScope::Repository, repos)
            }
            TerminalShutdownAction::CloseWindow
            | TerminalShutdownAction::DeleteWorkspace { .. } => {
                (CloseScope::Window, self.state.repos.iter().collect())
            }
            TerminalShutdownAction::QuitApp => {
                (CloseScope::Application, self.state.repos.iter().collect())
            }
            TerminalShutdownAction::MoveRepo { .. }
            | TerminalShutdownAction::CloseTerminalForRepo { .. }
            | TerminalShutdownAction::CloseTerminalTab { .. } => return Vec::new(),
        };
        let mut reasons: Vec<SharedString> = repos
            .iter()
            .filter_map(|repo| {
                running_git_operation(repo).map(|operation| {
                    let name = repo
                        .spec
                        .workdir
                        .file_name()
                        .map(|name| name.to_string_lossy().into_owned())
                        .unwrap_or_else(|| repo.spec.workdir.display().to_string());
                    SharedString::from(format!("{name} is still running {operation}."))
                })
            })
            .collect();
        if matches!(scope, CloseScope::Application | CloseScope::Window)
            && self.state.clone.as_ref().is_some_and(|operation| {
                matches!(
                    operation.status,
                    gitcomet_state::model::CloneOpStatus::Running
                )
            })
        {
            reasons.push("A repository clone is still running.".into());
        }
        for (id, path) in self.ui_model.read(cx).documents.unsaved_resolutions(cx) {
            if repos.iter().any(|repo| repo.id == id) {
                reasons.push(
                    format!(
                        "Closing will discard unsaved conflict edits in {}.",
                        path.display()
                    )
                    .into(),
                );
            }
        }
        for reason in self.extension_close_reasons(scope, &repos, cx) {
            if !reasons.contains(&reason) {
                reasons.push(reason);
            }
        }
        reasons
    }

    fn extension_close_reasons(
        &self,
        scope: gitcomet_extension_api::CloseScope,
        repos: &[&RepoState],
        cx: &App,
    ) -> Vec<SharedString> {
        use gitcomet_extension_api::{CloseDecision, CloseRequest, CloseScope};
        let Some(window) = self.extension_window.as_ref() else {
            return Vec::new();
        };
        let Some(registry) = super::extension_host::registry(cx) else {
            return Vec::new();
        };
        if registry.close_guards().is_empty() {
            return Vec::new();
        }
        let host = window.host();
        let window_id = self.window_handle.window_id();
        let requests: Vec<CloseRequest> = match scope {
            CloseScope::Repository => repos
                .iter()
                .map(|repo| CloseRequest {
                    scope,
                    window: host.clone(),
                    repository: Some(super::extension_host::repository_handle(window_id, repo)),
                })
                .collect(),
            // Window and Application: one request for the whole window.
            _ => vec![CloseRequest {
                scope,
                window: host.clone(),
                repository: None,
            }],
        };
        let mut reasons: Vec<SharedString> = Vec::new();
        for request in &requests {
            for (_, guard) in registry.close_guards() {
                super::perf::extension_dispatch();
                if let CloseDecision::Confirm { reason } = guard(request, cx)
                    && !reasons.contains(&reason)
                {
                    reasons.push(reason);
                }
            }
        }
        reasons
    }

    /// The late guards' reasons for quitting, for the app-level quit that
    /// gathers them from every window.
    pub(crate) fn quit_close_guard_reasons(&self, cx: &App) -> Vec<SharedString> {
        self.late_close_guard_reasons(&TerminalShutdownAction::QuitApp, cx)
    }

    /// Asks before quitting for reasons gathered from every window.
    pub(crate) fn request_quit_close_guards(
        &mut self,
        reasons: Vec<SharedString>,
        cx: &mut gpui::Context<Self>,
    ) {
        self.pending_close_guard_prompt = Some(CloseGuardPrompt {
            action: TerminalShutdownAction::QuitApp,
            reasons,
        });
        cx.notify();
    }
}

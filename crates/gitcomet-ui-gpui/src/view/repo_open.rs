use super::*;

pub(super) fn submodule_can_open(status: gitcomet_core::domain::SubmoduleStatus) -> bool {
    use gitcomet_core::domain::SubmoduleStatus;
    !matches!(
        status,
        SubmoduleStatus::NotInitialized
            | SubmoduleStatus::MergeConflict
            | SubmoduleStatus::MissingMapping
    )
}

/// What waits for a repository that is still being opened.
#[derive(Default)]
pub(super) struct AfterOpening {
    pub(super) submodule: Option<PendingSubmoduleNavigation>,
    pub(super) template_offer: Option<AwaitedRepository>,
}

/// A repository that was asked to open.
pub(super) struct AwaitedRepository {
    workdir: std::path::PathBuf,
    failure_revision: u64,
}

pub(super) enum Awaited {
    Opening,
    Open(RepoId),
    /// It failed to open, or the user went to another one.
    Gone,
}

impl AwaitedRepository {
    pub(super) fn new(workdir: std::path::PathBuf, store: &AppStore) -> Self {
        Self {
            workdir,
            failure_revision: store.snapshot().repo_open_failure_revision,
        }
    }

    pub(super) fn progress(&self, state: &AppState, switched: bool) -> Awaited {
        let active = state
            .repos
            .iter()
            .find(|repo| Some(repo.id) == state.active_repo && repo.spec.workdir == self.workdir);
        let Some(repo) = active else {
            let failed = state
                .repo_open_failures
                .get(&self.workdir)
                .is_some_and(|revision| *revision > self.failure_revision);
            return if switched || failed {
                Awaited::Gone
            } else {
                Awaited::Opening
            };
        };
        match repo.open {
            Loadable::NotLoaded | Loadable::Loading => Awaited::Opening,
            Loadable::Ready(()) => Awaited::Open(repo.id),
            Loadable::Error(_) => Awaited::Gone,
        }
    }
}

/// A submodule can have only one pending destination. Both entry paths
/// yield to a newer navigation while the repository opens.
pub(super) struct PendingSubmoduleNavigation {
    repository: AwaitedRepository,
    destination: SubmoduleDestination,
    navigation_epoch: u64,
}

enum SubmoduleDestination {
    Log {
        commit: CommitId,
        focus: Option<gpui::FocusHandle>,
    },
    Diff(DiffTarget),
}

impl GitCometView {
    pub(super) fn open_submodule_log(
        &mut self,
        path: std::path::PathBuf,
        commit: CommitId,
        window: &mut Window,
        cx: &mut gpui::Context<Self>,
    ) {
        self.open_submodule(
            path,
            SubmoduleDestination::Log {
                commit,
                focus: window.focused(cx),
            },
            cx,
        );
    }

    pub(super) fn open_submodule_diff(
        &mut self,
        path: std::path::PathBuf,
        target: DiffTarget,
        cx: &mut gpui::Context<Self>,
    ) {
        self.open_submodule(path, SubmoduleDestination::Diff(target), cx);
    }

    fn open_submodule(
        &mut self,
        path: std::path::PathBuf,
        destination: SubmoduleDestination,
        cx: &mut gpui::Context<Self>,
    ) {
        let path = normalize_bootstrap_repo_path(path);
        if let gitcomet_extension_api::GateDecision::Deny { reason } =
            extension_host::entry_decision(&path, gitcomet_extension_api::EntryOrigin::Chooser, cx)
        {
            self.show_repository_entry_denial(reason, cx);
            return;
        }
        let repository = AwaitedRepository::new(path.clone(), &self.store);
        self.activate_or_open_repo_path(path, cx);
        self.after_opening.submodule = Some(PendingSubmoduleNavigation {
            repository,
            destination,
            navigation_epoch: self.store.navigation_input_epoch(),
        });
        // An already active child won't produce another tab-change event.
        self.reveal_submodule_when_ready(false, cx);
    }

    pub(super) fn follow_opening_repository(
        &mut self,
        switched: bool,
        cx: &mut gpui::Context<Self>,
    ) {
        self.reveal_submodule_when_ready(switched, cx);
        self.sync_template_offer(switched, cx);
    }

    fn reveal_submodule_when_ready(&mut self, switched: bool, cx: &mut gpui::Context<Self>) {
        let Some(target) = self.after_opening.submodule.take() else {
            return;
        };
        if self.store.navigation_input_epoch() != target.navigation_epoch {
            return;
        }
        let repo_id = match target.repository.progress(&self.state, switched) {
            Awaited::Open(repo_id) => repo_id,
            Awaited::Opening => {
                self.after_opening.submodule = Some(target);
                return;
            }
            Awaited::Gone => return,
        };
        let (commit, focus) = match target.destination {
            SubmoduleDestination::Diff(diff) => {
                let target = normalize_bootstrap_diff_target(&target.repository.workdir, diff);
                let shown = self
                    .active_repo()
                    .and_then(|repo| repo.diff_state.diff_target.as_ref());
                if shown != Some(&target) {
                    self.store.dispatch(Msg::SelectDiff { repo_id, target });
                }
                return;
            }
            SubmoduleDestination::Log { commit, focus } => (commit, focus),
        };
        let root = cx.weak_entity();
        let handle = self.window_handle;
        cx.defer(move |cx| {
            let _ = handle.update(cx, |_, window, cx| {
                let _ = root.update(cx, |root, cx| {
                    if root.active_repo_id() == Some(repo_id)
                        && root.store.navigation_input_epoch() == target.navigation_epoch
                    {
                        root.finish_submodule_log(repo_id, commit, focus, window, cx);
                    }
                });
            });
        });
    }

    fn finish_submodule_log(
        &mut self,
        repo_id: RepoId,
        commit: CommitId,
        initial_focus: Option<gpui::FocusHandle>,
        window: &mut Window,
        cx: &mut gpui::Context<Self>,
    ) {
        let keep_focus = window.focused(cx).filter(|focus| {
            Some(focus) != initial_focus.as_ref()
                && !self.repository_view_focus.contains_focused(window, cx)
                && !self.canvas_overlay_focus.contains_focused(window, cx)
        });
        self.show_history_view(window, cx);
        let unborn = gitcomet_core::domain::is_uncommitted_commit_id(commit.as_ref());
        if !unborn {
            self.main_pane.update(cx, |pane, cx| {
                pane.reveal_history_commit(
                    repo_id,
                    commit,
                    Some(gitcomet_core::domain::LogScope::AllBranches),
                    cx,
                );
            });
        }
        if let Some(focus) = keep_focus {
            window.focus(&focus, cx);
        } else {
            self.navigate_review(
                review_navigation::ReviewNavigation::Graph { close_diff: unborn },
                window,
                cx,
            );
        }
    }
}

fn initialize_repository_command(path: &std::path::Path) -> std::process::Command {
    let mut command = gitcomet_core::process::git_command();
    command.arg("-C").arg(path).args(["init", "--quiet"]);
    command
}

fn interpret_initialize_repository_output(
    success: bool,
    status: &str,
    stdout: &[u8],
    stderr: &[u8],
) -> Result<(), String> {
    if success {
        return Ok(());
    }

    let stderr = String::from_utf8_lossy(stderr).trim().to_string();
    let stdout = String::from_utf8_lossy(stdout).trim().to_string();
    let detail = if !stderr.is_empty() { stderr } else { stdout };
    if detail.is_empty() {
        Err(format!("Git init failed with {status}."))
    } else {
        Err(format!("Git init failed: {detail}"))
    }
}

fn initialize_repository(path: &std::path::Path) -> Result<(), String> {
    let output = initialize_repository_command(path)
        .output()
        .map_err(|err| format!("Could not start Git: {err}"))?;

    interpret_initialize_repository_output(
        output.status.success(),
        &output.status.to_string(),
        &output.stdout,
        &output.stderr,
    )
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
enum RepoTabDirection {
    Previous,
    Next,
}

fn adjacent_repo_tab_id(
    repo_ids: &[RepoId],
    active_repo: Option<RepoId>,
    direction: RepoTabDirection,
) -> Option<RepoId> {
    if repo_ids.is_empty() {
        return None;
    }

    let Some(active_ix) = active_repo.and_then(|repo_id| {
        repo_ids
            .iter()
            .position(|candidate_repo_id| *candidate_repo_id == repo_id)
    }) else {
        return repo_ids.first().copied();
    };

    if repo_ids.len() == 1 {
        return None;
    }

    let next_ix = match direction {
        RepoTabDirection::Previous => {
            if active_ix == 0 {
                repo_ids.len() - 1
            } else {
                active_ix - 1
            }
        }
        RepoTabDirection::Next => (active_ix + 1) % repo_ids.len(),
    };
    repo_ids.get(next_ix).copied()
}

impl GitCometView {
    /// Keyboard/menu entry point for the repository switcher: it toggles, and
    /// anchors to the same titlebar chevron the mouse uses. Only the command
    /// palette opens the picker centred, via
    /// [`Self::open_repository_switcher_centered`].
    pub(crate) fn toggle_repository_switcher(
        &mut self,
        window: &mut Window,
        cx: &mut gpui::Context<Self>,
    ) {
        self.toggle_repo_picker(RepoPickerScope::All, window, cx);
    }

    /// Command-palette entry point: the palette itself is centred, so the
    /// picker that replaces it is too.
    pub(crate) fn open_repository_switcher_centered(
        &mut self,
        window: &mut Window,
        cx: &mut gpui::Context<Self>,
    ) {
        self.open_popover_centered(
            PopoverKind::RepoPicker {
                scope: RepoPickerScope::All,
            },
            window,
            cx,
        );
    }

    /// Open Workspace: the same picker, listing only workspaces.
    pub(crate) fn toggle_workspace_picker(
        &mut self,
        window: &mut Window,
        cx: &mut gpui::Context<Self>,
    ) {
        self.toggle_repo_picker(RepoPickerScope::WorkspacesOnly, window, cx);
    }

    pub(crate) fn open_workspace_picker_centered(
        &mut self,
        window: &mut Window,
        cx: &mut gpui::Context<Self>,
    ) {
        self.open_popover_centered(
            PopoverKind::RepoPicker {
                scope: RepoPickerScope::WorkspacesOnly,
            },
            window,
            cx,
        );
    }

    fn toggle_repo_picker(
        &mut self,
        scope: RepoPickerScope,
        window: &mut Window,
        cx: &mut gpui::Context<Self>,
    ) {
        let kind = PopoverKind::RepoPicker { scope };
        if self.popover_host.read(cx).is_kind_open(&kind) {
            self.popover_host.update(cx, |host, cx| {
                host.close_popover_and_restore_focus(window, cx)
            });
            return;
        }

        // The chevron has no painted bounds in a window that has not drawn it
        // (a new window, or Home without a workspace), so fall back to the
        // centred placement there.
        let Some(anchor) = self.title_bar.read(cx).repo_picker_toggle_bounds() else {
            self.open_popover_centered(kind, window, cx);
            return;
        };
        self.open_popover_for_bounds(kind, anchor, window, cx);
    }

    pub(crate) fn show_open_repo_panel_fallback(
        &mut self,
        window: Option<&mut Window>,
        show_notice: bool,
        cx: &mut gpui::Context<Self>,
    ) {
        self.open_repo_panel = true;
        self.open_repo_input
            .update(cx, |input, cx| input.set_text("", cx));
        if let Some(window) = window {
            let focus = self
                .open_repo_input
                .read_with(cx, |input, _| input.focus_handle());
            window.focus(&focus, cx);
        }
        if show_notice {
            self.push_toast(
                components::ToastKind::Warning,
                "Native folder picker unavailable. Enter a repository path manually.".to_string(),
                cx,
            );
        }
        cx.notify();
    }

    pub(crate) fn activate_repo_path(
        &mut self,
        path: &std::path::Path,
        cx: &mut gpui::Context<Self>,
    ) -> bool {
        let Some(repo_id) = self.repo_id_for_path(path) else {
            return false;
        };
        self.activate_repo(repo_id, cx)
    }

    /// Shows the repository canvas with `repo_id` active. Whether anything
    /// changed: the document viewer left, or another repository was chosen.
    pub(in crate::view) fn activate_repo(
        &mut self,
        repo_id: RepoId,
        cx: &mut gpui::Context<Self>,
    ) -> bool {
        let was_document = self.documents_active;
        self.show_repository_canvas(cx);
        if self.state.active_repo == Some(repo_id) {
            return was_document;
        }

        self.store.dispatch(Msg::SetActiveRepo { repo_id });
        cx.notify();
        true
    }

    /// Select a repository known to belong to this window, even if its saved
    /// tabs have not reached the view snapshot yet. `OpenRepo` is idempotent at
    /// the store: queued behind `RestoreSession` it selects the restored tab,
    /// and after restoration it selects the already-open repository.
    pub(crate) fn activate_or_open_repo_path(
        &mut self,
        path: std::path::PathBuf,
        cx: &mut gpui::Context<Self>,
    ) {
        if self.repo_id_for_path(&path).is_some() {
            self.activate_repo_path(&path, cx);
            return;
        }

        // The worker can finish restoration before its snapshot reaches the
        // view. Select that ready tab directly: OpenRepo would refresh its
        // log/HEAD/divergence again, despite the just-completed initial load.
        let snapshot = self.store.snapshot();
        if let Some(repo) = snapshot
            .repos
            .iter()
            .find(|repo| repo.spec.workdir == path && matches!(repo.open, Loadable::Ready(_)))
        {
            self.show_repository_canvas(cx);
            if snapshot.active_repo != Some(repo.id) {
                self.store.dispatch(Msg::SetActiveRepo { repo_id: repo.id });
            }
            cx.notify();
            return;
        }

        if self
            .pending_repo_open_reservations
            .get(&path)
            .is_some_and(|pending| !pending.persist_in_workspace)
        {
            // Select the queued drop without treating its unvalidated path as
            // a normal open before the view catches up.
            self.store.dispatch(Msg::OpenRepoFromExternalDrop(path));
            cx.notify();
        } else {
            self.open_repo_path_locally(path, cx);
        }
    }

    pub(crate) fn close_active_repo_tab(&mut self, cx: &mut gpui::Context<Self>) -> bool {
        let Some(repo_id) = self.active_repo_id() else {
            return false;
        };

        self.request_close_repos(vec![repo_id], None, cx);
        true
    }

    pub(crate) fn request_move_repo_to_workspace(
        &mut self,
        repo_id: RepoId,
        path: std::path::PathBuf,
        target_workspace: Option<gitcomet_state::session::WorkspaceId>,
        cx: &mut gpui::Context<Self>,
    ) {
        if crate::app::repository_move_target_is_noop(
            cx,
            self.window_handle.window_id(),
            target_workspace,
        ) {
            return;
        }
        if !self.prepare_repo_move(repo_id, &path, target_workspace, cx) {
            return;
        }

        let action = TerminalShutdownAction::MoveRepo {
            repo_id,
            path: path.clone(),
            target_workspace,
        };
        if self.request_terminal_shutdown_action(action, cx) {
            return;
        }
        crate::app::move_repository_to_workspace_from_view(
            cx,
            self.window_handle.window_id(),
            repo_id,
            path,
            target_workspace,
        );
    }

    /// Also checked at the deferred transfer boundary: validation or editor
    /// saves may still be pending after a menu or terminal dialog was opened.
    pub(crate) fn prepare_repo_move(
        &mut self,
        repo_id: RepoId,
        path: &std::path::Path,
        target_workspace: Option<session::WorkspaceId>,
        cx: &mut gpui::Context<Self>,
    ) -> bool {
        if !self.store.snapshot().repos.iter().any(|repo| {
            repo.id == repo_id
                && repo.spec.workdir == path
                && !repo.is_provisional_external_drop_open()
        }) {
            return false;
        }
        !self.request_unsaved_file_edits_prompt(
            UnsavedFileEditsAction::MoveRepo {
                window_id: self.window_handle.window_id(),
                repo_id,
                path: path.to_path_buf(),
                target_workspace,
            },
            cx,
        )
    }

    pub(crate) fn detach_repo_for_move(&mut self, repo_id: RepoId, cx: &mut gpui::Context<Self>) {
        self.store.dispatch(Msg::MoveRepoOut { repo_id });
        cx.notify();
    }

    pub(crate) fn activate_previous_repo_tab(&mut self, cx: &mut gpui::Context<Self>) -> bool {
        self.activate_repo_tab_in_direction(RepoTabDirection::Previous, cx)
    }

    pub(crate) fn activate_next_repo_tab(&mut self, cx: &mut gpui::Context<Self>) -> bool {
        self.activate_repo_tab_in_direction(RepoTabDirection::Next, cx)
    }

    fn repo_id_for_path(&self, path: &std::path::Path) -> Option<RepoId> {
        self.state
            .repos
            .iter()
            .find(|repo| repo.spec.workdir == path)
            .map(|repo| repo.id)
    }

    fn activate_repo_tab_in_direction(
        &mut self,
        direction: RepoTabDirection,
        cx: &mut gpui::Context<Self>,
    ) -> bool {
        let repo_ids = self.state.repo_tab_order();
        let Some(next_repo_id) = adjacent_repo_tab_id(&repo_ids, self.state.active_repo, direction)
        else {
            return false;
        };
        self.activate_repo(next_repo_id, cx)
    }

    pub(crate) fn open_repo_path(
        &mut self,
        path: std::path::PathBuf,
        cx: &mut gpui::Context<Self>,
    ) {
        crate::app::open_repository_from_view(cx, self.window_handle.window_id(), path);
        self.open_repo_panel = false;
        cx.notify();
    }

    pub(crate) fn open_repo_path_locally(
        &mut self,
        path: std::path::PathBuf,
        cx: &mut gpui::Context<Self>,
    ) {
        self.show_repository_canvas(cx);
        self.reserve_pending_repo_open(&path, true, cx);
        if self.store.snapshot().git_runtime.is_available() {
            self.store.dispatch(Msg::OpenRepo(path));
        } else {
            self.queue_repo_open_until_git_recovers(path);
        }
        self.open_repo_panel = false;
        cx.notify();
    }

    pub(crate) fn open_dropped_repo_locally(
        &mut self,
        path: std::path::PathBuf,
        cx: &mut gpui::Context<Self>,
    ) {
        self.reserve_pending_repo_open(&path, false, cx);
        self.store.dispatch(Msg::OpenRepoFromExternalDrop(path));
        cx.notify();
    }

    /// Publish ownership before the store reduces the open. Normal opens also
    /// reserve durable membership so a move can safely detach its source.
    fn reserve_pending_repo_open(
        &mut self,
        path: &std::path::Path,
        persist_in_workspace: bool,
        cx: &mut gpui::Context<Self>,
    ) {
        let failure_revision = self.store.snapshot().repo_open_failure_revision;
        self.pending_repo_open_reservations
            .entry(path.to_path_buf())
            .or_insert(PendingRepoOpen {
                failure_revision,
                persist_in_workspace,
            });
        if persist_in_workspace {
            self.pending_repo_open_active = Some(path.to_path_buf());
        }
        self.sync_workspace_and_registry(cx);
    }

    /// The last window outlives its deleted workspace: it forgets it and
    /// returns to Home instead of closing.
    pub(crate) fn reset_to_home_after_workspace_delete(&mut self, cx: &mut gpui::Context<Self>) {
        crate::workspaces::discard_workspace_for_window(cx, self.window_handle.window_id());
        // The window no longer claims the deleted id, in its syncs or the
        // window registry. A stale snapshot that still lists repositories can
        // briefly create an anonymous workspace; it goes once they close.
        self.set_workspace_id(None, cx);
        self.pending_repo_open_reservations.clear();
        self.pending_repo_open_active = None;
        let repo_ids: Vec<RepoId> = self
            .store
            .snapshot()
            .repos
            .iter()
            .map(|repo| repo.id)
            .collect();
        if !repo_ids.is_empty() {
            self.store.dispatch(Msg::CloseRepos {
                repo_ids,
                activate_after: None,
            });
        }
        self.workspace_changed(cx);
        cx.notify();
    }

    /// Take `workspace` as this (empty) window's workspace. The window keeps
    /// its own placement; layout, repositories, colour and theme come along.
    pub(crate) fn adopt_workspace(
        &mut self,
        workspace: session::Workspace,
        cx: &mut gpui::Context<Self>,
    ) {
        let layout = workspace.layout.clone();
        self.repositories.side_panels.update(cx, |panels, _| {
            panels.restore(layout.side_panels);
        });
        let scale = self.ui_scale();
        if let Some(width) = layout.sidebar_width {
            self.set_sidebar_width_from_pixels(scale.px(width as f32));
        }
        if let Some(width) = layout.details_width {
            self.set_details_width_from_pixels(scale.px(width as f32));
        }
        self.details_pane.update(cx, |pane, _cx| {
            if let Some(height) = layout.change_tracking_height {
                pane.set_change_tracking_height_from_pixels(Some(scale.px(height as f32)));
            }
            if let Some(height) = layout.untracked_height {
                pane.set_untracked_height_from_pixels(Some(scale.px(height as f32)));
            }
        });
        self.main_pane.update(cx, |pane, cx| {
            pane.restore_diff_placement(
                layout
                    .diff_placement
                    .as_deref()
                    .and_then(DiffPlacement::from_key)
                    .unwrap_or_default(),
                ui_scale::design_units_from_stored(layout.history_split_height),
                layout.external_diff_window,
                cx,
            )
        });
        self.set_sidebar_collapsed(layout.sidebar_collapsed, cx);
        self.clamp_pane_widths_to_window();

        self.set_workspace_id(Some(workspace.id), cx);
        self.persisted_workspace_repo_paths
            .clone_from(&workspace.repositories);
        self.persisted_workspace_active_repository
            .clone_from(&workspace.active_repository);
        let mut workspace = workspace;
        let (allowed, denials) = super::extension_host::filter_entries(
            std::mem::take(&mut workspace.repositories),
            gitcomet_extension_api::EntryOrigin::WorkspaceRestore,
            cx,
        );
        workspace.repositories = allowed;
        if workspace
            .active_repository
            .as_ref()
            .is_some_and(|active| !workspace.repositories.contains(active))
        {
            workspace.active_repository = None;
        }
        for reason in denials {
            self.push_toast(components::ToastKind::Warning, reason.to_string(), cx);
        }
        if !workspace.repositories.is_empty() {
            // Pending bootstrap keeps the saved membership through snapshots
            // taken before the store has reduced the restore.
            self.startup_repo_bootstrap_pending = true;
            if self.state.git_runtime.is_available() {
                self.store.dispatch(Msg::RestoreSession {
                    open_repos: workspace.repositories,
                    active_repo: workspace.active_repository,
                });
            } else {
                self.deferred_repo_bootstrap = Some(DeferredRepoBootstrap::RestoreSession {
                    open_repos: workspace.repositories,
                    active_repo: workspace.active_repository,
                });
            }
        }
        self.sync_workspace_and_registry(cx);
        self.workspace_changed(cx);
    }

    fn queue_repo_open_until_git_recovers(&mut self, path: std::path::PathBuf) {
        let push_unique = |paths: &mut Vec<std::path::PathBuf>, path: std::path::PathBuf| {
            if !paths.contains(&path) {
                paths.push(path);
            }
        };
        match self.deferred_repo_bootstrap.as_mut() {
            Some(DeferredRepoBootstrap::RestoreSession {
                open_repos,
                active_repo,
            }) => {
                push_unique(open_repos, path.clone());
                *active_repo = Some(path);
            }
            Some(DeferredRepoBootstrap::OpenRepos(paths)) => push_unique(paths, path),
            None => {
                self.deferred_repo_bootstrap = Some(DeferredRepoBootstrap::OpenRepos(vec![path]));
            }
        }
        self.startup_repo_bootstrap_pending = true;
    }

    #[cfg(target_os = "macos")]
    pub(crate) fn apply_patch_from_file(
        &mut self,
        patch: std::path::PathBuf,
        cx: &mut gpui::Context<Self>,
    ) {
        if self.active_repo().is_some_and(RepoState::is_bare) {
            self.push_toast(
                components::ToastKind::Warning,
                gitcomet_core::domain::WORKING_TREE_REQUIRED_MESSAGE.into(),
                cx,
            );
            return;
        }
        let Some(repo_id) = self.state.active_repo else {
            return;
        };
        self.store.dispatch(Msg::ApplyPatch { repo_id, patch });
        cx.notify();
    }

    pub(crate) fn prompt_open_repo(&mut self, window: &mut Window, cx: &mut gpui::Context<Self>) {
        let view = cx.weak_entity();

        let rx = cx.prompt_for_paths(gpui::PathPromptOptions {
            files: false,
            directories: true,
            multiple: false,
            prompt: Some("Open Git Repository".into()),
            directory: None,
        });

        window
            .spawn(cx, async move |cx| {
                let result = rx.await;
                let paths = match result {
                    Ok(Ok(Some(paths))) => paths,
                    Ok(Ok(None)) => return,
                    Ok(Err(_)) | Err(_) => {
                        let _ = view.update(cx, |this, cx| {
                            this.show_open_repo_panel_fallback(None, false, cx);
                        });
                        return;
                    }
                };

                let Some(path) = paths.into_iter().next() else {
                    return;
                };

                // Let the backend decide whether the path is a repository.
                // Frontend checks are brittle across bare repos/worktrees/submodules.
                let _ = view.update(cx, |this, cx| this.open_repo_path(path, cx));
            })
            .detach();
    }

    pub(crate) fn prompt_init_repo(&mut self, window: &mut Window, cx: &mut gpui::Context<Self>) {
        let view = cx.weak_entity();
        let rx = cx.prompt_for_paths(gpui::PathPromptOptions {
            files: false,
            directories: true,
            multiple: false,
            prompt: Some("Initialize Git Repository".into()),
            directory: None,
        });

        window
            .spawn(cx, async move |cx| {
                let result = rx.await;
                let paths = match result {
                    Ok(Ok(Some(paths))) => paths,
                    Ok(Ok(None)) => return,
                    Ok(Err(err)) => {
                        let _ = view.update(cx, |this, cx| {
                            this.push_toast(
                                components::ToastKind::Error,
                                format!("Could not open the folder picker: {err}"),
                                cx,
                            );
                        });
                        return;
                    }
                    Err(err) => {
                        let _ = view.update(cx, |this, cx| {
                            this.push_toast(
                                components::ToastKind::Error,
                                format!("Could not open the folder picker: {err}"),
                                cx,
                            );
                        });
                        return;
                    }
                };

                let Some(path) = paths.into_iter().next() else {
                    return;
                };
                let init_path = path.clone();
                let result = smol::unblock(move || initialize_repository(&init_path)).await;

                let _ = view.update(cx, |this, cx| match result {
                    Ok(()) => {
                        this.push_toast(
                            components::ToastKind::Success,
                            format!("Initialized repository at {}", path.display()),
                            cx,
                        );
                        this.offer_templates_when_open(&path, cx);
                        this.open_repo_path(path, cx);
                    }
                    Err(message) => {
                        this.push_toast(components::ToastKind::Error, message, cx);
                    }
                });
            })
            .detach();
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn initialize_repository_command_targets_selected_folder() {
        let path = std::path::Path::new("/tmp/gitcomet-init-wrapper-test");
        let command = initialize_repository_command(path);
        let args: Vec<_> = command.get_args().map(std::ffi::OsStr::to_owned).collect();

        assert_eq!(
            args,
            vec![
                // Every command from `git_command()` carries the ext guard
                // and never starts git's automatic maintenance.
                std::ffi::OsString::from("-c"),
                std::ffi::OsString::from("protocol.ext.allow=never"),
                std::ffi::OsString::from("-c"),
                std::ffi::OsString::from("maintenance.auto=false"),
                std::ffi::OsString::from("-C"),
                path.as_os_str().to_owned(),
                std::ffi::OsString::from("init"),
                std::ffi::OsString::from("--quiet"),
            ]
        );
    }

    #[test]
    fn initialize_repository_output_accepts_success() {
        assert_eq!(
            interpret_initialize_repository_output(true, "exit status: 0", b"", b""),
            Ok(())
        );
    }

    #[test]
    fn initialize_repository_output_surfaces_git_error() {
        assert_eq!(
            interpret_initialize_repository_output(
                false,
                "exit status: 128",
                b"ignored stdout",
                b"fatal: cannot initialize repository\n",
            ),
            Err("Git init failed: fatal: cannot initialize repository".to_string())
        );
    }

    #[test]
    fn initialize_repository_output_reports_status_without_git_detail() {
        assert_eq!(
            interpret_initialize_repository_output(false, "exit status: 1", b"", b""),
            Err("Git init failed with exit status: 1.".to_string())
        );
    }

    #[test]
    fn adjacent_repo_tab_id_wraps_left_from_first_repo() {
        let repo_ids = [RepoId(1), RepoId(2), RepoId(3)];

        let target = adjacent_repo_tab_id(&repo_ids, Some(RepoId(1)), RepoTabDirection::Previous);

        assert_eq!(target, Some(RepoId(3)));
    }

    #[test]
    fn adjacent_repo_tab_id_wraps_right_from_last_repo() {
        let repo_ids = [RepoId(1), RepoId(2), RepoId(3)];

        let target = adjacent_repo_tab_id(&repo_ids, Some(RepoId(3)), RepoTabDirection::Next);

        assert_eq!(target, Some(RepoId(1)));
    }

    #[test]
    fn adjacent_repo_tab_id_defaults_to_first_when_no_repo_is_active() {
        let repo_ids = [RepoId(4), RepoId(5)];

        let target = adjacent_repo_tab_id(&repo_ids, None, RepoTabDirection::Next);

        assert_eq!(target, Some(RepoId(4)));
    }

    #[test]
    fn adjacent_repo_tab_id_noops_for_single_active_repo() {
        let repo_ids = [RepoId(9)];

        let target = adjacent_repo_tab_id(&repo_ids, Some(RepoId(9)), RepoTabDirection::Next);

        assert_eq!(target, None);
    }
}

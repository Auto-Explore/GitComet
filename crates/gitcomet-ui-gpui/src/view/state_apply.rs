use super::extension_panels::repo_key;
use super::*;
use gitcomet_state::model::AuthPromptState;

pub(super) fn hook_completion_notice(
    operation: &GitHookOperation,
) -> (components::ToastKind, String) {
    let failed_hook = operation
        .hooks
        .iter()
        .rev()
        .find(|hook| hook.status == GitHookRunStatus::Failed)
        .map(|hook| hook.name.as_str());
    match operation.status {
        GitHookOperationStatus::Succeeded => (
            components::ToastKind::Success,
            if operation.has_hooks() {
                format!("{}: Git hooks passed", operation.label)
            } else {
                format!("{} completed", operation.label)
            },
        ),
        GitHookOperationStatus::SucceededWithHookFailure => {
            let hook = failed_hook.unwrap_or("post-operation");
            let message = if operation.label == "Commit" && hook == "post-commit" {
                "Commit created, but post-commit hook failed".to_string()
            } else {
                format!("{} completed, but {hook} hook failed", operation.label)
            };
            (components::ToastKind::Warning, message)
        }
        GitHookOperationStatus::Failed => {
            let message = match failed_hook {
                Some("pre-commit") if operation.label == "Commit" => {
                    "Commit blocked by pre-commit hook".to_string()
                }
                Some(hook) => format!("{} failed in {hook} hook", operation.label),
                None => format!("{} failed", operation.label),
            };
            (components::ToastKind::Error, message)
        }
        GitHookOperationStatus::Cancelled => (
            components::ToastKind::Warning,
            format!(
                "{} stopped; repository state was refreshed",
                operation.label
            ),
        ),
        GitHookOperationStatus::TimedOut => (
            components::ToastKind::Error,
            if operation.has_hooks() {
                format!("{} timed out while running Git hooks", operation.label)
            } else {
                format!("{} timed out", operation.label)
            },
        ),
        GitHookOperationStatus::Running | GitHookOperationStatus::Cancelling => {
            (components::ToastKind::Success, String::new())
        }
    }
}

fn newly_failed_operations(
    previous_repos: &FxHashMap<RepoId, &RepoState>,
    next: &AppState,
) -> Vec<(RepoId, GitOperationId, std::time::SystemTime)> {
    next.repos
        .iter()
        .flat_map(|repo| {
            let previous_repo = previous_repos.get(&repo.id).copied();
            repo.feedback
                .hook_activity
                .iter()
                .filter(move |operation| {
                    let was_completed = previous_repo
                        .and_then(|previous| {
                            previous
                                .feedback
                                .hook_activity
                                .iter()
                                .find(|previous| previous.id == operation.id)
                        })
                        .is_some_and(|previous| !previous.status.is_active());
                    operation.is_reportable()
                        && !operation.handled_by_prompt
                        && !was_completed
                        && matches!(
                            operation.status,
                            GitHookOperationStatus::Failed
                                | GitHookOperationStatus::TimedOut
                                | GitHookOperationStatus::SucceededWithHookFailure
                        )
                        && !outer_failure_after_hooks(operation)
                })
                .map(|operation| (repo.id, operation.id, operation.time))
        })
        .collect()
}

fn outer_failure_after_hooks(operation: &GitHookOperation) -> bool {
    operation.status == GitHookOperationStatus::Failed
        && !operation
            .hooks
            .iter()
            .any(|hook| hook.status == GitHookRunStatus::Failed)
}

impl GitCometView {
    fn sync_repository_views(
        &mut self,
        previous_repos: &FxHashMap<RepoId, &RepoState>,
        cx: &mut gpui::Context<Self>,
    ) {
        let changed = self.state.repos.len() != previous_repos.len()
            || self.state.repos.iter().any(|repo| {
                previous_repos
                    .get(&repo.id)
                    .is_none_or(|old| old.lifetime() != repo.lifetime())
            });
        let open = changed.then(|| {
            self.state
                .repos
                .iter()
                .map(repo_key)
                .collect::<FxHashSet<_>>()
        });
        if let Some(extension_window) = self.extension_window.as_ref() {
            extension_window.set_state(&self.state, open.as_ref(), cx);
        }
        if let Some(open) = open {
            self.repositories
                .side_panels
                .update(cx, |panels, _| panels.retain_open(&open));
            self.retain_open_repository_views();
            self.retain_open_canvas_overlays(cx);
        }
        if self.repository_views.is_some() || self.canvas_overlays_registered() {
            self.sync_extension_navigation(cx);
        }
        if self.sidebar_tabs.is_some() {
            self.sync_sidebar_tabs(cx);
        }
    }

    pub(super) fn sync_workspace_and_registry(&mut self, cx: &mut gpui::Context<Self>) {
        let session_repos = session::snapshot_repos_from_state(self.state.as_ref());
        let session_repo_paths = session_repos
            .open_repos
            .iter()
            .map(|path| session::path_from_storage_key(path))
            .collect::<Vec<_>>();
        let session_active_repository = session_repos
            .active_repo_index
            .and_then(|index| session_repo_paths.get(index).cloned());
        let mut live_repo_paths: Vec<_> = self
            .state
            .repos
            .iter()
            .map(|repo| &repo.spec.workdir)
            .collect();
        let mut live_paths: FxHashSet<_> = live_repo_paths.iter().copied().collect();

        // Reservations read the latest store snapshot; the view can still be
        // behind it when a failed open is retried.
        self.pending_repo_open_reservations.retain(|path, pending| {
            !live_paths.contains(path)
                && self
                    .state
                    .repo_open_failures
                    .get(path)
                    .copied()
                    .unwrap_or_default()
                    <= pending.failure_revision
        });
        if !self.state.repo_open_failures.is_empty() {
            self.store.dispatch(Msg::AcknowledgeRepoOpenFailures {
                through_revision: self.state.repo_open_failure_revision,
            });
        }
        if self
            .pending_repo_open_active
            .as_ref()
            .is_some_and(|path| !self.pending_repo_open_reservations.contains_key(path))
        {
            self.pending_repo_open_active = self
                .pending_repo_open_reservations
                .iter()
                .find(|(_, pending)| pending.persist_in_workspace)
                .map(|(path, _)| path.clone());
        }

        // Use the same filtered snapshot as session persistence so provisional
        // external drops never become durable workspace members. A restored
        // repository may still be loading (or temporarily unavailable), so
        // retain its saved membership until bootstrap resolves.
        if !session_repo_paths.is_empty() || !self.startup_repo_bootstrap_pending {
            if session_repo_paths.is_empty() && !self.persisted_workspace_repo_paths.is_empty() {
                // Entering Home: the store records these as recent in the
                // background, so promote them here rather than race that write.
                let closed = self.persisted_workspace_repo_paths.clone();
                self.home.update(cx, |home, cx| {
                    home.enter(&closed, cx);
                    home.defer_search_focus(true, cx);
                });
            } else if !session_repo_paths.is_empty()
                && self.persisted_workspace_repo_paths.is_empty()
            {
                // Leaving Home: gpui keeps focus on an unmounted element, which
                // would then be a stale restore target for the palette.
                self.home
                    .update(cx, |home, cx| home.defer_search_focus(false, cx));
            }
            self.persisted_workspace_repo_paths = session_repo_paths;
            self.persisted_workspace_active_repository = session_active_repository;
        }

        let mut workspace_repo_paths = self.persisted_workspace_repo_paths.clone();
        if !self.pending_repo_open_reservations.is_empty() {
            let workspace_paths: FxHashSet<_> =
                self.persisted_workspace_repo_paths.iter().collect();
            for (path, pending) in &self.pending_repo_open_reservations {
                if pending.persist_in_workspace && !workspace_paths.contains(path) {
                    workspace_repo_paths.push(path.clone());
                }
                if live_paths.insert(path) {
                    live_repo_paths.push(path);
                }
            }
        }
        let synchronized_active_repository = self
            .pending_repo_open_active
            .clone()
            .or_else(|| self.persisted_workspace_active_repository.clone());

        // Saved bootstrap paths own their window before their tabs load too.
        for path in &workspace_repo_paths {
            if live_paths.insert(path) {
                live_repo_paths.push(path);
            }
        }
        let live_repo_paths: Vec<_> = live_repo_paths.into_iter().cloned().collect();
        let workspace_id = if self.view_mode == GitCometViewMode::Normal {
            crate::workspaces::sync_window(
                cx,
                self.window_handle.window_id(),
                self.workspace_id,
                workspace_repo_paths,
                synchronized_active_repository,
            )
        } else {
            None
        };
        self.set_workspace_id(workspace_id, cx);
        // Live routing includes provisional tabs; durable membership above does not.
        if self.repositories.registered_workdirs.as_ref() != live_repo_paths.as_slice() {
            self.repositories.registered_workdirs = live_repo_paths.into();
        }
        let view = cx.weak_entity();
        crate::app::sync_gitcomet_window_registry(
            cx,
            self.window_handle,
            view,
            self.diff_renderer.downgrade(),
            self.documents.downgrade(),
            self.view_mode,
            self.workspace_id,
            Arc::clone(&self.repositories.registered_workdirs),
        );
        self.sync_workspace_theme_override(cx);
        if let Some(placement) = self.window_placement.clone() {
            crate::workspaces::record_window_placement(
                cx,
                self.window_handle.window_id(),
                crate::workspaces::WorkspaceWindow::Main,
                placement,
            );
        }

        self.sync_native_window_title(cx);
    }

    pub(super) fn sync_native_window_title(&mut self, cx: &mut gpui::Context<Self>) {
        if self.view_mode != GitCometViewMode::Normal {
            return;
        }
        let title = crate::workspaces::with_workspace_for_window(
            cx,
            self.window_handle.window_id(),
            |workspace| {
                format!(
                    "{} — {}",
                    workspace.display_name(),
                    crate::view::product_name()
                )
            },
        )
        .unwrap_or_else(|| crate::view::product_name().to_string());
        if self.native_window_title != title {
            self.native_window_title.clone_from(&title);
            let window_handle = self.window_handle;
            cx.defer(move |cx| {
                let _ = window_handle.update(cx, |_root, window, _cx| {
                    window.set_window_title(&title);
                });
            });
        }
    }

    /// Store workers may finish before the window attaches. Report only the
    /// feedback still retained for this window, then acknowledge it just as a
    /// live update would; the populated repository/runtime state stays intact.
    pub(super) fn consume_initial_store_feedback(&mut self, cx: &mut gpui::Context<Self>) {
        let initial = Arc::clone(&self.state);
        let mut follow_up_msgs = Vec::new();
        self.consume_store_feedback(
            None,
            &FxHashMap::default(),
            &initial,
            &mut follow_up_msgs,
            cx,
        );
        // Later publications rebuild progress only when feedback changes, so
        // show what the store already reports. Compared with itself, none of
        // it counts as newly started.
        let current = initial.repos.iter().map(|repo| (repo.id, repo)).collect();
        let FeedbackProgress { hooks, operations } =
            self.sync_hook_activity(&current, &initial, cx);
        self.toast_host.update(cx, |host, cx| {
            host.sync_hook_progress(hooks, cx);
            host.sync_operation_progress(operations, cx);
        });
        self.sync_minimized_hook_activity_indicator(cx);
        for msg in follow_up_msgs {
            self.store.dispatch(msg);
        }
    }

    /// The hook and operation progress the toasts show for `next`, rebuilt
    /// from every repository's feedback. Minimized chains that ended are
    /// forgotten, and the newest operation the auto-open preference picks
    /// opens the hook activity workflow unless it was minimized or blocked.
    fn sync_hook_activity(
        &mut self,
        previous_repos: &FxHashMap<RepoId, &RepoState>,
        next: &AppState,
        cx: &mut gpui::Context<Self>,
    ) -> FeedbackProgress {
        let hooks = next
            .repos
            .iter()
            .flat_map(|repo| {
                repo.feedback
                    .hook_activity
                    .iter()
                    .filter(|operation| operation.is_reportable() && operation.status.is_active())
                    .cloned()
                    .map(move |operation| (repo.id, operation))
            })
            .collect::<Vec<_>>();

        let operations = next
            .repos
            .iter()
            .flat_map(|repo| {
                repo.feedback
                    .hook_activity
                    .iter()
                    .filter(|operation| {
                        operation.progress_lane
                            && (!operation.is_reportable() || operation.command.is_some())
                            && operation.status.is_active()
                    })
                    .map(move |operation| {
                        let name = repo.spec.workdir.file_name().map_or_else(
                            || repo.spec.workdir.display().to_string(),
                            |name| name.to_string_lossy().into_owned(),
                        );
                        super::operation_progress::OperationProgress::from_operation(
                            repo.id, &name, operation,
                        )
                    })
            })
            .collect::<Vec<_>>();

        let active_hook_chains = hooks
            .iter()
            .map(|(repo_id, operation)| (*repo_id, operation.id))
            .collect::<FxHashSet<_>>();
        self.minimized_hook_activity_chains
            .retain(|chain| active_hook_chains.contains(chain));

        let newly_started_hook_chains = hooks
            .iter()
            .filter(|(repo_id, operation)| {
                !previous_repos
                    .get(repo_id)
                    .and_then(|repo| {
                        repo.feedback
                            .hook_activity
                            .iter()
                            .find(|previous| previous.id == operation.id)
                    })
                    .is_some_and(|previous| previous.is_reportable() && previous.status.is_active())
            })
            .map(|(repo_id, operation)| (*repo_id, operation.id, operation.time))
            .collect::<Vec<_>>();

        let auto_open_candidates = match self.ui_model.read(cx).preferences.activity.auto_open {
            gitcomet_state::model::GitActivityAutoOpen::OnStart => newly_started_hook_chains,
            gitcomet_state::model::GitActivityAutoOpen::OnFailure => {
                newly_failed_operations(previous_repos, next)
            }
            gitcomet_state::model::GitActivityAutoOpen::Never => Vec::new(),
        };

        if !auto_open_candidates.is_empty() && !self.hook_activity_workflow_is_open(cx) {
            let another_overlay_is_open = self.hook_activity_auto_open_blocked(cx);
            if another_overlay_is_open {
                self.minimized_hook_activity_chains.extend(
                    auto_open_candidates
                        .iter()
                        .map(|(repo_id, operation_id, _)| (*repo_id, *operation_id)),
                );
            } else if let Some((repo_id, operation_id, _)) = auto_open_candidates
                .into_iter()
                .filter(|(repo_id, operation_id, _)| {
                    !self.minimized_hook_activity_repos.contains(repo_id)
                        && !self
                            .minimized_hook_activity_chains
                            .contains(&(*repo_id, *operation_id))
                })
                .max_by_key(|(_, _, time)| *time)
            {
                self.pending_hook_activity_open = Some((repo_id, operation_id));
            }
        }
        FeedbackProgress { hooks, operations }
    }

    fn show_command_results(
        &mut self,
        next_repo: &RepoState,
        entries: &[gitcomet_state::model::CommandLogEntry],
        error_reports: &mut Vec<ErrorReport>,
        cx: &mut gpui::Context<Self>,
    ) {
        for entry in entries {
            cx.emit(CommandResultShown {
                repo_id: next_repo.id,
                entry: entry.clone(),
            });
            if entry.git_flow_paused() || entry.git_flow_completed() {
                error_reports.retain(|report| {
                    !report.git_flow_pause || report.repo_id != Some(next_repo.id)
                });
                self.toast_host.update(cx, |host, cx| {
                    host.retain_errors(
                        |notice| !notice.git_flow_pause || notice.repo_id != Some(next_repo.id),
                        cx,
                    );
                });
            }
            if entry.source == gitcomet_state::model::CommandSource::Background
                || entry.command.starts_with("telemetry.")
                || entry.handled_by_prompt
            {
                continue;
            }

            if entry.failure_id == Some(gitcomet_core::error::GitFailureId::MergetoolNotConfigured)
            {
                self.push_toast(components::ToastKind::Warning, "Set merge.tool or merge.guitool in Git, or enter a command in Global Settings → Diff.".into(), cx);
                super::external_tools::open_settings(cx);
                continue;
            }

            if let Some(operation_id) = entry.hook_operation_id {
                let outer_failure_after_hooks = !entry.ok
                    && next_repo
                        .feedback
                        .hook_activity
                        .iter()
                        .find(|operation| operation.id == operation_id)
                        .is_some_and(outer_failure_after_hooks);
                if outer_failure_after_hooks {
                    error_reports.push(ErrorReport::command_failure(next_repo.id, entry));
                }
                continue;
            }

            if entry.ok {
                if entry.announce_success {
                    self.push_command_success(next_repo.id, entry, cx);
                }
            } else {
                error_reports.push(ErrorReport::command_failure(next_repo.id, entry));
            }
        }
    }

    fn consume_store_feedback(
        &mut self,
        previous_notifications_seq: Option<u64>,
        previous_repos: &FxHashMap<RepoId, &RepoState>,
        next: &AppState,
        follow_up_msgs: &mut Vec<Msg>,
        cx: &mut gpui::Context<Self>,
    ) {
        let window = self.window_handle.window_id();
        super::close_deletes::settle_worktree_removals(window, &next.worktree_removals, cx);
        follow_up_msgs.extend(settled_worktree_removals(next));
        let hook_activity_workflow_repo = self
            .hook_activity_workflow_repo_id(cx)
            .or_else(|| self.pending_hook_activity_open.map(|(repo_id, _)| repo_id));

        // Reported once each after the diff: some failures are recorded both
        // as a notification and as a diagnostic, and one event is one error.
        let mut error_reports: Vec<ErrorReport> = Vec::new();
        let new_notifications = next
            .notifications_after(previous_notifications_seq.unwrap_or_default())
            .to_vec();
        if !new_notifications.is_empty() {
            follow_up_msgs.push(Msg::AcknowledgeNotifications {
                through_seq: next.notifications_seq,
            });
        }
        for notification in new_notifications {
            let kind = match notification.kind {
                AppNotificationKind::Warning => components::ToastKind::Warning,
                AppNotificationKind::Info | AppNotificationKind::Success => {
                    components::ToastKind::Success
                }
                AppNotificationKind::Error => {
                    error_reports.push(ErrorReport::message(None, notification.message));
                    continue;
                }
            };
            self.push_toast(kind, notification.message, cx);
        }

        for next_repo in &next.repos {
            let feedback = &next_repo.feedback;
            // The numbering restarts with each lifetime of the repository.
            let previous_repo = previous_repos.get(&next_repo.id).copied();
            let (old_diagnostics_seq, old_command_log_seq) = previous_repo
                .filter(|r| r.lifetime() == next_repo.lifetime())
                .map_or((0, 0), |r| {
                    (r.feedback.diagnostics_seq, r.feedback.command_log_seq)
                });
            let new_diagnostics = feedback.diagnostics_after(old_diagnostics_seq);
            let new_command_entries = feedback.command_log_after(old_command_log_seq);
            if !new_diagnostics.is_empty() || !new_command_entries.is_empty() {
                follow_up_msgs.push(Msg::AcknowledgeRepoFeedback {
                    repo_id: next_repo.id,
                    lifetime: next_repo.lifetime(),
                    diagnostics_through_seq: feedback.diagnostics_seq,
                    command_log_through_seq: feedback.command_log_seq,
                });
            }

            let new_diag_messages = new_diagnostics
                .iter()
                .filter(|d| d.kind == DiagnosticKind::Error)
                .map(|d| d.message.clone())
                .collect::<Vec<_>>();
            for msg in new_diag_messages {
                error_reports.push(ErrorReport::message(Some(next_repo.id), msg));
            }

            self.show_command_results(next_repo, new_command_entries, &mut error_reports, cx);

            for operation in next_repo.feedback.hook_activity.iter().filter(|operation| {
                // Hook activity is retained history, not an unacknowledged
                // feedback buffer. Attachment must not replay old completions.
                previous_notifications_seq.is_some()
                    && operation.is_reportable()
                    && !operation.status.is_active()
                    && !operation.handled_by_prompt
            }) {
                let was_completed = previous_repo
                    .and_then(|repo| {
                        repo.feedback
                            .hook_activity
                            .iter()
                            .find(|previous| previous.id == operation.id)
                    })
                    .is_some_and(|previous| !previous.status.is_active());
                if was_completed {
                    continue;
                }
                if outer_failure_after_hooks(operation) {
                    // Git can fail after every hook passed (for example while
                    // signing the commit). The ordinary command log owns that
                    // error because it retains the real Git error detail.
                    continue;
                }
                if hook_activity_workflow_repo == Some(next_repo.id) {
                    // The final state and output are already visible in the
                    // Activity workflow; a second hook notification would
                    // duplicate the same result behind the dialog.
                    continue;
                }
                let (kind, message) = hook_completion_notice(operation);
                self.toast_host.update(cx, |host, cx| {
                    host.push_hook_activity_toast(kind, message, next_repo.id, operation.id, cx);
                });
            }

            if self.pending_pull_reconcile_prompt.is_none()
                && next.active_repo == Some(next_repo.id)
                && new_command_entries.iter().any(|entry| {
                    if entry.ok
                        || entry.handled_by_prompt
                        || entry.kind != gitcomet_state::model::CommandLogKind::Pull
                        || entry.failure_id == Some(gitcomet_core::error::GitFailureId::Timeout)
                    {
                        return false;
                    }

                    let stderr: &str = &entry.stderr;
                    stderr.contains("Need to specify how to reconcile divergent branches")
                        || stderr.contains(
                            "divergent branches and need to specify how to reconcile them",
                        )
                        || stderr.contains("Not possible to fast-forward")
                })
            {
                self.pending_pull_reconcile_prompt = Some(next_repo.id);
            }
        }
        let mut reported = FxHashSet::default();
        for report in error_reports {
            let scope = report.repo_id.filter(|_| report.git_flow_pause);
            if reported.insert((scope, report.message.clone())) {
                self.report_error(report, cx);
            }
        }
    }

    /// Clears the auth prompt's input once the store's prompt changed from
    /// `previous`, keeping what was typed while that prompt is validated.
    fn reset_auth_prompt_input(
        &mut self,
        previous: Option<&AuthPromptState>,
        cx: &mut gpui::Context<Self>,
    ) {
        let generation_changed = previous.map(|prompt| prompt.generation)
            != self
                .state
                .auth_prompt
                .as_ref()
                .map(|prompt| prompt.generation);
        let validating = self
            .state
            .auth_prompt
            .as_ref()
            .is_some_and(|prompt| prompt.status == AuthPromptStatus::Validating);
        self.auth_prompt_input_error = None;
        if !validating || generation_changed {
            self.auth_prompt_submitted_generation = None;
        }
        if generation_changed || !validating {
            self.auth_prompt_key = None;
            self.auth_prompt_secret_input
                .update(cx, |input, cx| input.set_text("", cx));
        }
    }

    fn sync_open_repositories(
        &mut self,
        previous: &FxHashMap<RepoId, &RepoState>,
        next: &AppState,
        cx: &mut gpui::Context<Self>,
    ) -> FxHashSet<RepoId> {
        repository_names::sync_open(next, previous, cx);
        let ids = next.repos.iter().map(|repo| repo.id).collect();
        note_opened_repos_for_activation(
            previous,
            next,
            &ids,
            &mut self.activation_refreshes.repos,
            Instant::now(),
        );
        ids
    }

    fn sync_pending_prompts(&mut self, previous: &AppState, cx: &mut gpui::Context<Self>) {
        if previous.auth_prompt != self.state.auth_prompt {
            self.reset_auth_prompt_input(previous.auth_prompt.as_ref(), cx);
        }
        if previous.branch_exists_prompt != self.state.branch_exists_prompt {
            self.pending_branch_exists_prompt = self.state.branch_exists_prompt.clone();
        }
        if previous.unpushed_submodules_prompt != self.state.unpushed_submodules_prompt {
            self.pending_submodule_prompts.unpushed = self.state.unpushed_submodules_prompt.clone();
        }
        if previous.linked_push_prompt != self.state.linked_push_prompt {
            self.pending_submodule_prompts.linked_push = self.state.linked_push_prompt.clone();
        }
        if previous.submodule_checkout_prompt != self.state.submodule_checkout_prompt {
            self.pending_submodule_prompts.checkout = self.state.submodule_checkout_prompt.clone();
        }
        if previous.submodule_trust_prompt != self.state.submodule_trust_prompt {
            // An open spinner fills in from state without opening a second
            // dialog after the first one closes.
            self.pending_submodule_prompts.trust =
                self.state.submodule_trust_prompt.clone().filter(|prompt| {
                    !self
                        .popover_host
                        .read(cx)
                        .is_kind_open(&PopoverKind::submodule(
                            prompt.repo_id,
                            SubmodulePopoverKind::TrustConfirm,
                        ))
                });
        }
        if previous.submodule_trust_check_pending != self.state.submodule_trust_check_pending {
            // A queued spinner can finish before the current dialog closes.
            self.pending_submodule_prompts.trust_check = self.state.submodule_trust_check_pending;
            if self.state.submodule_trust_check_pending.is_none()
                && let Some(prev) = previous.submodule_trust_check_pending.as_ref()
                && self.state.submodule_trust_prompt.is_none()
            {
                // The check resolved without a prompt (silent proceed or error),
                // so dismiss the spinner popover if it is still the one showing.
                self.close_submodule_trust_spinner(prev.repo_id, cx);
            }
        }
    }

    /// Home shows each open workspace's counts from here.
    fn publish_workspace_sync_badge(&self, cx: &mut gpui::Context<Self>) {
        let window_id = self.window_handle.window_id();
        if let Some(workspace) =
            crate::workspaces::with_workspace_for_window(cx, window_id, |workspace| workspace.id)
        {
            let badge = gitcomet_state::workspace_overview::sync_badge(&self.state);
            super::workspace_sync_badge::publish(cx, workspace, badge);
        }
    }

    pub(super) fn apply_state_snapshot(
        &mut self,
        next: Arc<AppState>,
        cx: &mut gpui::Context<Self>,
    ) -> bool {
        let previous = Arc::clone(&self.state);
        let previous_repos: FxHashMap<_, _> =
            previous.repos.iter().map(|repo| (repo.id, repo)).collect();
        let open_ids = self.sync_open_repositories(&previous_repos, &next, cx);
        let workspace_membership_changed = workspace_membership_changed(&previous, &next);
        let repo_open_failed =
            next.repo_open_failure_revision > self.state.repo_open_failure_revision;
        let git_runtime_changed = self.state.git_runtime != next.git_runtime;
        let prev_git_runtime_available = self.state.git_runtime.is_available();
        let prev_had_repos = !self.state.repos.is_empty();
        let prev_annex_rail = SidebarSection::Annex.is_available(self.active_repo());
        let merge_view_active = self
            .repositories
            .active
            .get(&next)
            .and_then(active_merge_view_target)
            .is_some();

        let next_submodule_add_progress = next
            .repos
            .iter()
            .filter_map(|repo| repo.submodule_add_in_flight.clone())
            .collect::<Vec<_>>();
        let next_maintenance_recommendations = next
            .repos
            .iter()
            .filter(|repo| repo.maintenance.recommended)
            .map(
                |repo| super::operation_progress::MaintenanceRecommendation {
                    repo_id: repo.id,
                    repo_name: repo.spec.workdir.file_name().map_or_else(
                        || repo.spec.workdir.display().to_string(),
                        |name| name.to_string_lossy().into_owned(),
                    ),
                },
            )
            .collect::<Vec<_>>();

        self.minimized_hook_activity_repos
            .retain(|repo_id| open_ids.contains(repo_id));
        // Hook and operation progress come from each repository's feedback
        // alone; most publications change none of it.
        let feedback_progress = feedback_changed(&previous_repos, &next)
            .then(|| self.sync_hook_activity(&previous_repos, &next, cx));
        self.sync_minimized_hook_activity_indicator(cx);

        let mut follow_up_msgs = Vec::new();
        self.consume_store_feedback(
            Some(previous.notifications_seq),
            &previous_repos,
            &next,
            &mut follow_up_msgs,
            cx,
        );

        let hook_activity_workflow_repo = self
            .hook_activity_workflow_repo_id(cx)
            .or_else(|| self.pending_hook_activity_open.map(|(repo_id, _)| repo_id));
        self.toast_host.update(cx, |host, cx| {
            host.sync_clone_progress(next.clone.as_ref(), cx);
            host.sync_submodule_add_progress(&next_submodule_add_progress, cx);
            if let Some(FeedbackProgress { hooks, operations }) = feedback_progress {
                host.sync_hook_progress(hooks, cx);
                host.sync_operation_progress(operations, cx);
            }
            host.sync_maintenance_recommendations(next_maintenance_recommendations, cx);
            host.set_hook_activity_dialog_repo(hook_activity_workflow_repo, cx);
        });

        #[cfg(target_os = "macos")]
        if self.view_mode == GitCometViewMode::Normal {
            let next_menu =
                crate::app::RepositoryMenuState::new(self.repositories.active.get(&next));
            if self.state.active_repo != next.active_repo
                || crate::app::RepositoryMenuState::new(self.active_repo()) != next_menu
            {
                cx.defer(crate::app::refresh_macos_app_menus);
            }
            for path in newly_opened_repo_paths(&previous_repos, next.as_ref()) {
                cx.add_recent_document(&path);
            }
            // Every publication lands here; re-read the session file (a read
            // and JSON parse on the UI thread) only after it was written.
            if let Some(loaded) = session::load_if_changed(&mut self.recent_repos_session_stamp)
                && self.recent_repos_menu_fingerprint != loaded.recent_repos
            {
                self.recent_repos_menu_fingerprint = loaded.recent_repos;
                cx.defer(crate::app::refresh_macos_app_menus);
            }
        }

        let repos_closed = previous_repos.keys().any(|id| !open_ids.contains(id));
        // Asking for the repository's canvas, as opening a file or commit
        // does, takes the main slot back from the document viewer or an overlay.
        let uncover = (self.documents_active || self.canvas_overlay_shown())
            && canvas_requested(&self.state, next.as_ref());
        self.state = next;
        self.publish_workspace_sync_badge(cx);
        if uncover {
            if self.documents_active {
                self.show_repository_canvas(cx);
            }
            self.hide_active_canvas_overlay(cx);
        }
        self.sync_repository_views(&previous_repos, cx);
        if !self.document_routing.pending.is_empty() {
            self.finish_document_routing(cx);
        }
        if repos_closed {
            // A closed repo's errors name what no longer exists.
            self.toast_host.update(cx, |host, cx| {
                host.retain_errors_of_open_repos(|repo_id| open_ids.contains(&repo_id), cx)
            });
        }
        if self.state.git_log_settings.verify_commit_signatures
            && matches!(
                self.state.signing_tools.gpg.availability,
                gitcomet_core::signing_tools::SigningToolAvailability::NotChecked
            )
            && !self.signing_tools_probe_in_flight
        {
            self.refresh_signing_tools(false, cx);
        }
        self.reconcile_large_file_tools_runtime();
        self.refresh_large_file_tools(cx);
        // Only an open palette shows enablement; `open` takes a fresh context.
        if self.command_palette_open {
            let context = self.command_palette_context(cx);
            self.command_palette.update(cx, |palette, cx| {
                palette.set_context(context, cx);
            });
        }
        let active_repo_id = self.state.active_repo;
        // The lookup only feeds the dialog's result row, and the dialog clears
        // its query when it opens — so copying it on every snapshot while the
        // dialog is closed would buy nothing.
        let commit_lookup = self
            .reveal_commit_open
            .then(|| {
                self.active_repo()
                    .map(|repo| repo.history_state.commit_lookup.clone())
            })
            .flatten();
        self.reveal_commit_dialog.update(cx, |dialog, cx| {
            dialog.sync_from_state(active_repo_id, commit_lookup.as_ref(), cx);
        });
        match (self.sidebar_collapsed_before_merge_view, merge_view_active) {
            (None, true) => {
                self.sidebar_collapsed_before_merge_view = Some(self.sidebar_collapsed);
                self.set_sidebar_collapsed(true, cx);
            }
            (Some(collapsed_before_merge_view), false) => {
                self.sidebar_collapsed_before_merge_view = None;
                self.set_sidebar_collapsed(collapsed_before_merge_view, cx);
            }
            _ => {}
        }
        self.sync_terminal_sessions_with_state(cx);
        self.sync_reflog_panels_with_state();
        let bootstrap_adopted_runtime = git_runtime_changed
            && self
                .startup_repo_runtime_adoption
                .take()
                .is_some_and(|runtime| runtime == self.state.git_runtime);
        if !prev_git_runtime_available
            && self.state.git_runtime.is_available()
            && !bootstrap_adopted_runtime
        {
            self.resume_after_git_runtime_recovery();
        }
        if git_runtime_changed {
            self.maybe_warn_outdated_git(cx);
        }
        for msg in follow_up_msgs {
            self.store.dispatch(msg);
        }
        if !self.state.repos.is_empty() || repo_open_failed {
            self.startup_repo_bootstrap_pending = false;
        }
        self.sync_pending_prompts(&previous, cx);
        if prev_had_repos && self.state.repos.is_empty() {
            self.popover_host
                .update(cx, |host, cx| host.close_popover_without_repositories(cx));
            self.open_repo_panel = false;
        }
        // The rail's git-annex icon comes and goes with the active repository.
        let annex_rail = SidebarSection::Annex.is_available(self.active_repo());
        if !annex_rail && self.collapsed_popover_is(SidebarSection::Annex) {
            self.close_sidebar_collapsed_popover(cx);
        }
        // Extensions' sections follow the active repository too.
        self.refresh_collapsed_rail(cx);
        self.sync_title_bar_repo_tab_actions(cx);
        self.drive_focused_mergetool_bootstrap();
        self.reveal_submodule_when_ready(previous.active_repo != self.state.active_repo, cx);

        if workspace_membership_changed {
            self.startup_work
                .syntax_warmups
                .retain(|id, _| open_ids.contains(id));
            self.sync_workspace_and_registry(cx);
        }
        self.warm_active_repository_syntax(cx);

        git_runtime_changed
            || prev_annex_rail != annex_rail
            || prompts_changed(&previous, &self.state)
    }
}

/// Whether a prompt the next render opens or shows as a toast came, went or
/// changed.
fn prompts_changed(previous: &AppState, next: &AppState) -> bool {
    use super::prompt_toasts::force_offer_toasts;
    previous.auth_prompt != next.auth_prompt
        || previous.branch_exists_prompt != next.branch_exists_prompt
        || force_offer_toasts(previous).ne(force_offer_toasts(next))
        || previous.unpushed_submodules_prompt != next.unpushed_submodules_prompt
        || previous.linked_push_prompt != next.linked_push_prompt
        || previous.submodule_checkout_prompt != next.submodule_checkout_prompt
}

/// What the toasts show of every repository's hook and operation activity.
struct FeedbackProgress {
    hooks: Vec<(RepoId, GitHookOperation)>,
    operations: Vec<super::operation_progress::OperationProgress>,
}

/// Whether any repository's feedback differs from `previous`: one opened or
/// closed, or one whose feedback logs were written. Writes copy the logs
/// (`RepoState::feedback_mut`), so an unchanged pointer is unchanged feedback.
fn feedback_changed(previous: &FxHashMap<RepoId, &RepoState>, next: &AppState) -> bool {
    previous.len() != next.repos.len()
        || next.repos.iter().any(|repo| {
            previous
                .get(&repo.id)
                .is_none_or(|old| !Arc::ptr_eq(&old.feedback, &repo.feedback))
        })
}

fn workspace_membership_changed(previous: &AppState, next: &AppState) -> bool {
    fn member(repo: &RepoState) -> (RepoId, &std::path::Path, bool) {
        (
            repo.id,
            &repo.spec.workdir,
            repo.is_provisional_external_drop_open(),
        )
    }
    previous.active_repo != next.active_repo
        || !Arc::ptr_eq(&previous.repo_open_failures, &next.repo_open_failures)
        || !previous
            .repos
            .iter()
            .map(member)
            .eq(next.repos.iter().map(member))
}

#[cfg(target_os = "macos")]
fn newly_opened_repo_paths(
    prev: &FxHashMap<RepoId, &RepoState>,
    next: &AppState,
) -> Vec<std::path::PathBuf> {
    next.repos
        .iter()
        .filter_map(|next_repo| {
            if !matches!(next_repo.open, Loadable::Ready(())) {
                return None;
            }
            let was_ready = prev
                .get(&next_repo.id)
                .is_some_and(|repo| matches!(repo.open, Loadable::Ready(())));
            (!was_ready).then(|| next_repo.spec.workdir.clone())
        })
        .collect()
}

/// Whether the user asked for the active repository's canvas between two
/// snapshots, the view already shown included; background changes never do.
fn canvas_requested(prev: &AppState, next: &AppState) -> bool {
    let Some(repo_id) = next.active_repo.filter(|id| prev.active_repo == Some(*id)) else {
        return false;
    };
    let requests = |state: &AppState| {
        state
            .repos
            .iter()
            .find(|repo| repo.id == repo_id)
            .map(|repo| repo.navigation.canvas_requests)
    };
    matches!((requests(prev), requests(next)), (Some(prev), Some(next)) if prev != next)
}

/// Settled removal records are read once and then dropped from the store.
fn settled_worktree_removals(state: &AppState) -> Option<Msg> {
    let settled: Vec<u64> = state
        .worktree_removals
        .records
        .iter()
        .filter(|record| record.status != gitcomet_state::model::WorktreeRemovalStatus::Running)
        .map(|record| record.id)
        .collect();
    (!settled.is_empty()).then_some(Msg::AcknowledgeWorktreeRemovals(settled))
}

#[cfg(test)]
mod tests {
    use super::*;
    use gitcomet_core::git_operation::{GitOperationId, HookExecutionId};
    #[cfg(target_os = "macos")]
    use std::path::PathBuf;
    use std::sync::Arc;
    use std::time::{Duration, SystemTime};

    fn completed_hook_operation(
        status: GitHookOperationStatus,
        hook_name: &str,
    ) -> GitHookOperation {
        GitHookOperation {
            id: GitOperationId(1),
            label: "Commit".to_string(),
            context: Some("Exercise hook reporting".to_string()),
            time: SystemTime::UNIX_EPOCH,
            duration: Some(Duration::from_millis(50)),
            status,
            handled_by_prompt: false,
            hooks: vec![gitcomet_state::model::GitHookRun {
                id: HookExecutionId {
                    sid: Arc::from("test-session"),
                    child_id: 1,
                },
                name: hook_name.to_string(),
                status: GitHookRunStatus::Failed,
                exit_code: Some(7),
                duration: Some(Duration::from_millis(20)),
            }],
            output: Default::default(),
            output_bytes: 0,
            output_truncated: false,
            latest_line: String::new(),
            command: None,
            command_started: false,
            transfer: None,
            progress_lane: false,
            progress: None,
        }
    }

    #[cfg(target_os = "macos")]
    fn repo_with_open_state(repo_id: RepoId, path: &str, ready: bool) -> RepoState {
        let mut repo = RepoState::new_opening(
            repo_id,
            gitcomet_core::domain::RepoSpec {
                workdir: PathBuf::from(path),
            },
        );
        if ready {
            repo.open = Loadable::Ready(());
            repo.repository_mode = Some(gitcomet_core::domain::RepositoryMode::WorkingTree);
        }
        repo
    }

    #[test]
    fn hook_completion_notice_distinguishes_blocking_and_ignored_failures() {
        let (kind, message) = hook_completion_notice(&completed_hook_operation(
            GitHookOperationStatus::Failed,
            "pre-commit",
        ));
        assert!(matches!(kind, components::ToastKind::Error));
        assert_eq!(message, "Commit blocked by pre-commit hook");

        let (kind, message) = hook_completion_notice(&completed_hook_operation(
            GitHookOperationStatus::SucceededWithHookFailure,
            "post-commit",
        ));
        assert!(matches!(kind, components::ToastKind::Warning));
        assert_eq!(message, "Commit created, but post-commit hook failed");
    }

    #[test]
    fn failed_annex_command_without_hooks_has_a_command_failure_notice() {
        let mut operation = completed_hook_operation(GitHookOperationStatus::Failed, "pre-commit");
        operation.hooks.clear();
        operation.command_started = true;
        operation.label = "annex sync".into();
        let (kind, message) = hook_completion_notice(&operation);
        assert!(matches!(kind, components::ToastKind::Error));
        assert_eq!(message, "annex sync failed");
    }

    #[test]
    fn outer_failure_after_passed_hooks_keeps_the_original_git_error_path() {
        let mut operation = completed_hook_operation(GitHookOperationStatus::Failed, "pre-commit");
        operation.hooks[0].status = GitHookRunStatus::Succeeded;
        operation.hooks[0].exit_code = Some(0);

        assert!(outer_failure_after_hooks(&operation));

        operation.hooks[0].status = GitHookRunStatus::Failed;
        operation.hooks[0].exit_code = Some(1);
        assert!(!outer_failure_after_hooks(&operation));
    }

    #[cfg(target_os = "macos")]
    #[test]
    fn newly_opened_repo_paths_returns_only_repos_that_become_ready() {
        let prev = AppState {
            repos: vec![
                repo_with_open_state(RepoId(1), "/tmp/repo-a", false),
                repo_with_open_state(RepoId(2), "/tmp/repo-b", true),
            ],
            ..AppState::test_default()
        };
        let next = AppState {
            repos: vec![
                repo_with_open_state(RepoId(1), "/tmp/repo-a", true),
                repo_with_open_state(RepoId(2), "/tmp/repo-b", true),
                repo_with_open_state(RepoId(3), "/tmp/repo-c", false),
            ],
            ..AppState::test_default()
        };

        assert_eq!(
            newly_opened_repo_paths(
                &prev.repos.iter().map(|repo| (repo.id, repo)).collect(),
                &next
            ),
            vec![PathBuf::from("/tmp/repo-a")]
        );
    }

    #[cfg(target_os = "macos")]
    #[test]
    fn newly_opened_repo_paths_includes_brand_new_ready_repos_and_ignores_loading_ones() {
        let prev = AppState::test_default();
        let next = AppState {
            repos: vec![
                repo_with_open_state(RepoId(10), "/tmp/repo-new", true),
                repo_with_open_state(RepoId(11), "/tmp/repo-loading", false),
            ],
            ..AppState::test_default()
        };

        assert_eq!(
            newly_opened_repo_paths(
                &prev.repos.iter().map(|repo| (repo.id, repo)).collect(),
                &next
            ),
            vec![PathBuf::from("/tmp/repo-new")]
        );
    }

    /// The removal toast's button follows its worktree's status, so the root
    /// has to render again when only that status changed.
    #[test]
    fn a_force_removal_offer_follows_its_worktree_status() {
        let path = std::path::PathBuf::from("/tmp/ws/feature");
        let mut repo = RepoState::new_opening(
            RepoId(1),
            gitcomet_core::domain::RepoSpec {
                workdir: "/tmp/ws/main".into(),
            },
        );
        repo.worktree_dirty = Loadable::Ready(Arc::new(vec![
            gitcomet_core::domain::WorktreeDirtySummary {
                path: path.clone(),
                modified: 1,
                ..Default::default()
            },
        ]));
        let mut stale_repo = repo.clone();
        Arc::make_mut(&mut stale_repo.worktree_status_unknown).insert(path.clone());
        let state = |repo: &RepoState, offered: bool| AppState {
            repos: vec![repo.clone()],
            force_remove_worktree_prompts: offered
                .then(|| gitcomet_state::model::ForceRemoveWorktreePrompt {
                    generation: 1,
                    repo_id: RepoId(1),
                    path: path.clone(),
                    delete_branch: None,
                    blocker: gitcomet_core::error::WorktreeRemovalBlocker::Changes,
                })
                .into_iter()
                .collect(),
            ..AppState::test_default()
        };

        assert!(prompts_changed(
            &state(&repo, true),
            &state(&stale_repo, true)
        ));
        assert!(prompts_changed(
            &state(&stale_repo, true),
            &state(&repo, true)
        ));
        assert!(prompts_changed(&state(&repo, false), &state(&repo, true)));
        assert!(!prompts_changed(&state(&repo, true), &state(&repo, true)));
        assert!(
            !prompts_changed(&state(&repo, false), &state(&stale_repo, false)),
            "no offer shows the status"
        );
    }
}

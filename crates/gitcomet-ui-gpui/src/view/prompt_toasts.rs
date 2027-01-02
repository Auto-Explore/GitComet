//! The questions the main window asks through its toast stack: credentials
//! and passphrases git waits for, special remotes to confirm, deletes git
//! refused that can be forced, and the previous session's crash report. Each
//! stays up until the user answers it.

use super::toast_host::{
    AnnexRemoteCheckToast, AuthPromptToast, ForceDeleteBranchToast, ForceRemoveWorktreeToast,
    PromptToast, PromptToastAction, StartupCrashReportToast,
};
use super::{GitCometView, GitCometViewMode, path_display, worktree_checkouts};
use gitcomet_state::model::{AppState, AuthPromptKind, AuthPromptStatus, Loadable, RepoId};
use gitcomet_state::msg::Msg;
use gpui::{App, Window};

impl GitCometView {
    /// Hands the toast host the questions that are open now.
    pub(super) fn sync_prompt_toasts(&mut self, window: &mut Window, cx: &mut gpui::Context<Self>) {
        // First: they scroll above the prompts that stay in view.
        let mut prompts = force_offer_toasts(&self.state).collect::<Vec<_>>();
        if let Some(report) = self.startup_crash_report_toast(cx) {
            prompts.push(PromptToast::StartupCrashReport(report));
        }
        if let Some(check) = self.annex_remote_check_toast() {
            prompts.push(PromptToast::AnnexRemoteCheck(check));
        }
        if let Some(notice) = self.nested_repos_toast() {
            prompts.push(PromptToast::NestedRepos(notice));
        }
        // Last, so it sits nearest the corner: git is waiting for it.
        if let Some(prompt) = self.auth_prompt_toast(window, cx) {
            prompts.push(PromptToast::Auth(prompt));
        }
        self.toast_host
            .update(cx, |host, cx| host.sync_prompts(prompts, cx));
    }

    pub(super) fn handle_prompt_toast_action(
        &mut self,
        action: PromptToastAction,
        cx: &mut gpui::Context<Self>,
    ) {
        match action {
            PromptToastAction::SubmitAuth => self.try_auth_prompt_submit(cx),
            PromptToastAction::CancelAuth => self.cancel_auth_prompt(cx),
            PromptToastAction::ConfirmAnnexRemote { repo_id, name, id } => {
                self.store.dispatch(Msg::RunLargeFileCommand {
                    repo_id,
                    command: gitcomet_core::large_files::LargeFileCommand::AnnexVerifyRemote {
                        name,
                        id,
                    },
                });
                cx.notify();
            }
            PromptToastAction::RejectAnnexRemote { repo_id, name } => {
                self.annex_remote_rejected = Some((repo_id, name));
                cx.notify();
            }
            PromptToastAction::RemoveAnnexRemote { repo_id, name } => {
                self.annex_remote_rejected = None;
                self.store.dispatch(Msg::RemoveRemote { repo_id, name });
                cx.notify();
            }
            PromptToastAction::KeepAnnexRemote => {
                self.annex_remote_rejected = None;
                cx.notify();
            }
            PromptToastAction::AnnexRemoteLater {
                repo_id,
                name,
                configuration,
            } => {
                self.annex_remote_later
                    .insert((repo_id, name, configuration));
                cx.notify();
            }
            PromptToastAction::ReportStartupCrash => self.report_startup_crash_report(cx),
            PromptToastAction::DismissStartupCrash => self.ignore_startup_crash_report(cx),
            PromptToastAction::ForceDeleteBranch(prompt) => {
                self.store.dispatch(Msg::AnswerForceDeleteBranchPrompt {
                    prompt,
                    force: true,
                });
            }
            PromptToastAction::DismissForceDeleteBranch(prompt) => {
                self.store.dispatch(Msg::AnswerForceDeleteBranchPrompt {
                    prompt,
                    force: false,
                });
            }
            PromptToastAction::ForceRemoveWorktree(prompt) => {
                self.store.dispatch(Msg::AnswerForceRemoveWorktreePrompt {
                    prompt,
                    force: true,
                });
            }
            PromptToastAction::DismissForceRemoveWorktree(prompt) => {
                self.store.dispatch(Msg::AnswerForceRemoveWorktreePrompt {
                    prompt,
                    force: false,
                });
            }
            PromptToastAction::NestedReposNotNow { repo_id, revision } => {
                self.answer_nested_repos(repo_id, revision);
                cx.notify();
            }
            PromptToastAction::NestedReposNeverAsk { repo_id, revision } => {
                self.never_offer_nested_repos(repo_id, revision);
                cx.notify();
            }
            // Routed through `handle_windowed_prompt_toast_action`.
            PromptToastAction::ChooseNestedRepos { .. } => {}
        }
    }

    /// Answers that open a dialog.
    pub(super) fn handle_windowed_prompt_toast_action(
        &mut self,
        action: PromptToastAction,
        window: &mut Window,
        cx: &mut gpui::Context<Self>,
    ) {
        match action {
            PromptToastAction::ChooseNestedRepos { repo_id } => {
                self.choose_nested_repos(repo_id, window, cx)
            }
            other => self.handle_prompt_toast_action(other, cx),
        }
    }

    fn startup_crash_report_toast(&self, cx: &App) -> Option<StartupCrashReportToast> {
        if self.view_mode != GitCometViewMode::Normal {
            return None;
        }
        let report = self.startup_crash_report.as_ref()?;
        Some(StartupCrashReportToast {
            summary: report.summary.clone(),
            can_report: self.can_report_startup_crash(cx),
        })
    }

    /// Readies the prompt's fields for the challenge git is waiting on, and
    /// gives the keyboard back once it is gone.
    fn auth_prompt_toast(
        &mut self,
        window: &mut Window,
        cx: &mut gpui::Context<Self>,
    ) -> Option<AuthPromptToast> {
        let Some(prompt) = self.state.auth_prompt.clone() else {
            self.auth_prompt_key = None;
            self.restore_focus_after_auth_prompt(window, cx);
            return None;
        };
        let prompt_key = prompt.generation;
        let is_new_prompt = self.auth_prompt_key != Some(prompt_key);
        if is_new_prompt {
            self.auth_prompt_key = Some(prompt_key);
            self.auth_prompt_username_input
                .update(cx, |input, cx| input.set_text("", cx));
            self.auth_prompt_secret_input
                .update(cx, |input, cx| input.set_text("", cx));
        }

        let is_validating = prompt.status == AuthPromptStatus::Validating
            || self.auth_prompt_submitted_generation == Some(prompt.generation);
        let lock = is_validating.then_some("Wait for authentication to finish.");
        self.auth_prompt_username_input
            .update(cx, |input, cx| input.set_edit_disabled_reason(lock, cx));
        let is_host_verification = prompt.kind == AuthPromptKind::HostVerification;
        self.auth_prompt_secret_input.update(cx, |input, cx| {
            input.set_masked(!is_host_verification, cx);
            input.set_edit_disabled_reason(lock, cx);
        });
        if is_new_prompt && !is_validating {
            let first_input = match prompt.kind {
                AuthPromptKind::UsernamePassword => Some(self.auth_prompt_username_input.clone()),
                AuthPromptKind::Passphrase => Some(self.auth_prompt_secret_input.clone()),
                AuthPromptKind::HostVerification => None,
            };
            if let Some(input) = first_input {
                self.focus_new_auth_prompt(&input, window, cx);
            }
        }

        let is_pin = prompt
            .challenge
            .as_ref()
            .is_some_and(|challenge| challenge.is_pin());
        let title = match prompt.kind {
            AuthPromptKind::UsernamePassword => "Repository authentication required",
            AuthPromptKind::Passphrase if is_pin => "Security key PIN required",
            AuthPromptKind::Passphrase => "Passphrase required",
            AuthPromptKind::HostVerification => "Host authenticity confirmation required",
        };
        let subtitle = if is_validating {
            "Checking authentication…"
        } else {
            match prompt.kind {
                AuthPromptKind::UsernamePassword => {
                    "Enter username and password, then confirm to continue."
                }
                AuthPromptKind::Passphrase if is_pin => {
                    "Enter your security key's PIN, then confirm to continue."
                }
                AuthPromptKind::Passphrase => {
                    "Enter your key passphrase, then confirm to continue."
                }
                AuthPromptKind::HostVerification => {
                    "Enter `yes` to trust this host key, or paste the shown fingerprint."
                }
            }
        };
        let error = self
            .auth_prompt_input_error
            .clone()
            .or_else(|| match &prompt.status {
                AuthPromptStatus::Rejected { message } => Some(message.clone()),
                AuthPromptStatus::AwaitingInput | AuthPromptStatus::Validating => None,
            });
        let details = prompt
            .output
            .clone()
            .or_else(|| {
                prompt
                    .challenge
                    .as_ref()
                    .map(|challenge| challenge.prompt.clone())
            })
            .unwrap_or_default();

        Some(AuthPromptToast {
            generation: prompt.generation,
            title,
            subtitle,
            username_input: (prompt.kind == AuthPromptKind::UsernamePassword)
                .then(|| self.auth_prompt_username_input.clone()),
            secret_input: self.auth_prompt_secret_input.clone(),
            tab_scope: self.auth_prompt_tab_scope.clone(),
            is_host_verification,
            is_validating,
            error,
            details,
        })
    }

    /// The first special remote of the active repository whose location the
    /// user has not confirmed, unless they put it off for this session.
    fn annex_remote_check_toast(&self) -> Option<AnnexRemoteCheckToast> {
        let repo = self.active_repo()?;
        let repo_id = repo.id;
        let Loadable::Ready(support) = &repo.large_file_support else {
            return None;
        };
        let check = support.annex.unverified_remotes.iter().find(|check| {
            !self.annex_remote_later.contains(&(
                repo_id,
                check.name.clone(),
                check.configuration.clone(),
            ))
        })?;
        let rejecting = self
            .annex_remote_rejected
            .as_ref()
            .is_some_and(|(rejected_repo, name)| *rejected_repo == repo_id && *name == check.name);
        Some(AnnexRemoteCheckToast {
            repo_id,
            name: check.name.clone(),
            id: check.id.clone(),
            configuration: check.configuration.clone(),
            rejecting,
        })
    }
}

/// One toast per delete git refused, whichever tab is active: each names its
/// repository. The root renders again when these change.
pub(super) fn force_offer_toasts(state: &AppState) -> impl Iterator<Item = PromptToast> + '_ {
    let repository = |repo_id: RepoId| {
        state
            .repos
            .iter()
            .find(|repo| repo.id == repo_id)
            .map(|repo| {
                let path = &repo.spec.workdir;
                if state.repos.iter().any(|other| {
                    other.id != repo_id && other.spec.workdir.file_name() == path.file_name()
                }) {
                    path_display::home_relative_display(path)
                } else {
                    path_display::repo_path_name(path)
                }
            })
            .unwrap_or_default()
    };
    let branches = state.force_delete_branch_prompts.iter().map(move |prompt| {
        PromptToast::ForceDeleteBranch(ForceDeleteBranchToast {
            prompt: prompt.clone(),
            repository: repository(prompt.repo_id),
        })
    });
    let worktrees = state
        .force_remove_worktree_prompts
        .iter()
        .map(move |prompt| {
            PromptToast::ForceRemoveWorktree(ForceRemoveWorktreeToast {
                prompt: prompt.clone(),
                repository: repository(prompt.repo_id),
                status_is_stale: worktree_checkouts::worktree_status_is_stale(
                    state,
                    prompt.repo_id,
                    &prompt.path,
                ),
            })
        });
    branches.chain(worktrees)
}

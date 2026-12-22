use super::{
    AppTheme, ConfirmDialog, DIALOG_440_WIDTH, Msg, Pixels, Point, PopoverHost, PopoverKind,
    PushRequest, RepoId, Window, components, dialog_cancel_button, push_request,
};
use crate::view::default_branch_push::{
    CommitSubmission, DefaultBranchPushPrompt, PushConfirmation,
};
use std::sync::Arc;

const CHANGED: &str = "The branch or destination changed. Open Push again to confirm.";

impl PopoverHost {
    pub(in crate::view) fn push_current_branch(
        &mut self,
        repo_id: RepoId,
        anchor: Option<Point<Pixels>>,
        window: &mut Window,
        cx: &mut gpui::Context<Self>,
    ) -> bool {
        let Some(repo) = self.active_repo().filter(|repo| repo.id == repo_id) else {
            return false;
        };
        match push_request(repo, &self.state.large_file_settings) {
            PushRequest::Push => self.submit_push(repo_id, Msg::Push { repo_id }, window, cx),
            PushRequest::SetUpstream { remote } => {
                let kind = PopoverKind::PushSetUpstreamPrompt {
                    repo_id,
                    remote: remote.to_owned(),
                    target: None,
                };
                match anchor {
                    Some(anchor) => self.open_popover_at(kind, anchor, window, cx),
                    None => self.open_popover_centered(kind, window, cx),
                }
                true
            }
            PushRequest::NoRemotes | PushRequest::NotReady => false,
        }
    }

    pub(super) fn submit_push(
        &mut self,
        repo_id: RepoId,
        message: Msg,
        window: &mut Window,
        cx: &mut gpui::Context<Self>,
    ) -> bool {
        if !matches!(
            message,
            Msg::Push { .. }
                | Msg::PushSetUpstream { .. }
                | Msg::PushWithTags { .. }
                | Msg::BranchOp {
                    op: gitcomet_state::msg::BranchOp::Push(_),
                    ..
                }
        ) {
            self.store.dispatch(message);
            return false;
        }
        let Some(live) = self.store.snapshot() else {
            return false;
        };
        let shown = self.state.repos.iter().find(|repo| repo.id == repo_id);
        let Some(repo) = live
            .repos
            .iter()
            .find(|repo| repo.id == repo_id)
            .filter(|repo| {
                live.active_repo == Some(repo_id)
                    && shown.is_some_and(|shown| {
                        shown.lifetime_id() == repo.lifetime_id()
                            && (matches!(message, Msg::BranchOp { .. })
                                || shown.head_branch.ready() == repo.head_branch.ready())
                    })
            })
        else {
            self.push_toast(components::ToastKind::Warning, CHANGED.into(), cx);
            return false;
        };
        let annex = matches!(message, Msg::Push { .. })
            && repo.annex_takes_over_pull_push(&live.large_file_settings);
        if !repo.default_branch_warning_enabled() || annex {
            self.store.dispatch(message);
            return false;
        }
        let Some(push) = PushConfirmation::for_push(repo, &message) else {
            if crate::view::head_is_detached(repo) && matches!(message, Msg::Push { .. }) {
                self.store.dispatch(message);
            } else {
                self.push_toast(components::ToastKind::Warning, CHANGED.into(), cx);
            }
            return false;
        };
        if !push.needs_confirmation(repo) {
            self.store.dispatch(push.message(repo_id, false));
            return false;
        }
        self.open_popover_centered(
            PopoverKind::DefaultBranchPushConfirm {
                repo_id,
                prompt: Arc::new(DefaultBranchPushPrompt::Push(push)),
            },
            window,
            cx,
        );
        true
    }

    fn confirm_push(
        &mut self,
        repo_id: RepoId,
        prompt: &DefaultBranchPushPrompt,
        cx: &mut gpui::Context<Self>,
    ) {
        let changed = match prompt {
            DefaultBranchPushPrompt::Push(push) => {
                if let Some(message) = self
                    .store
                    .snapshot()
                    .and_then(|state| push.confirmed_message(&state, repo_id))
                {
                    self.store.dispatch(message);
                    return;
                }
                CHANGED
            }
            DefaultBranchPushPrompt::Commit(submission) => {
                if self
                    .details_pane
                    .update(cx, |pane, cx| pane.confirm_commit_push(submission, cx))
                {
                    return;
                }
                "The commit or push destination changed. Review the commit and try again."
            }
        };
        self.push_toast(components::ToastKind::Warning, changed.into(), cx);
    }
}

fn commit_dialog(
    this: &PopoverHost,
    submission: &CommitSubmission,
    theme: AppTheme,
) -> (ConfirmDialog, String) {
    let plan = submission
        .request
        .push_plan
        .as_ref()
        .expect("commit and push plan");
    let mut warnings = plan.warnings();
    let title = match (warnings.next(), warnings.next()) {
        (Some((_, push)), None) => format!("Push to default branch ‘{}’?", push.destination.branch),
        _ => "Push to both default branches?".into(),
    };
    let mut dialog = ConfirmDialog::new(title, DIALOG_440_WIDTH);
    for (id, push) in plan.warnings() {
        let local = &push.local_branch;
        let destination = &push.destination;
        let prefix = match &plan.parent {
            None => "Repository",
            Some(parent) if parent.repo_id == id => "Parent",
            Some(_) => "Submodule",
        };
        let name = this.state.repo_name(id).unwrap_or_default();
        dialog = dialog.text(theme, format!(
            "{prefix} ‘{name}’ will push changes from ‘{local}’ to ‘{}/{}’, the default branch of ‘{}’.",
            destination.remote, destination.branch, destination.remote,
        ));
    }
    let label = if submission.request.amend {
        "Amend & Push"
    } else {
        "Commit & Push"
    };
    if submission.request.hooks.skipped() {
        dialog = dialog.note(theme, "Git hooks will be skipped.");
    }
    if plan.parent.is_some() {
        dialog = dialog.note(theme, "This commits in both repositories and pushes the submodule first. Cancel leaves both unchanged.");
    } else {
        dialog = dialog.note(
            theme,
            "Cancel leaves your staged changes and commit message in place.",
        );
    }
    (dialog, label.to_owned())
}

pub(super) fn panel(
    this: &PopoverHost,
    repo_id: RepoId,
    prompt: Arc<DefaultBranchPushPrompt>,
    cx: &mut gpui::Context<PopoverHost>,
) -> gpui::Div {
    let theme = AppTheme::current(cx);
    let (dialog, label) = match prompt.as_ref() {
        DefaultBranchPushPrompt::Push(push) => {
            let branch = push.branch();
            let label = if branch.chars().count() > 22 {
                "Push".to_owned()
            } else {
                format!("Push to {branch}")
            };
            let dialog = ConfirmDialog::new(
                format!("Push to default branch ‘{branch}’?"),
                DIALOG_440_WIDTH,
            )
            .text(theme, push.description());
            (dialog, label)
        }
        DefaultBranchPushPrompt::Commit(submission) => commit_dialog(this, submission, theme),
    };
    dialog.render(
        theme,
        dialog_cancel_button(
            "default_branch_push_cancel",
            "default_branch_push_cancel_hint",
            theme,
            cx,
        ),
        components::Button::new("default_branch_push_go", label)
            .style(components::ButtonStyle::Danger)
            .on_click(theme, cx, move |this, _event, window, cx| {
                this.close_popover_and_restore_focus(window, cx);
                this.confirm_push(repo_id, &prompt, cx);
            }),
        cx,
    )
}

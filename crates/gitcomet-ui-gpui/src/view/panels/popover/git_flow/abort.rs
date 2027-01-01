//! Confirming Abort of a paused Git Flow command, or discarding paused
//! state that can't be read.

use super::super::abort_wait::AbortOperation;
use super::super::{ConfirmDialog, DIALOG_420_WIDTH, PopoverHost, dialog_cancel_button};
use super::availability::{GitFlowPause, git_flow_holds_git_operation, git_flow_pause};
use super::undo::{other_checkout, put_back_text};
use crate::theme::AppTheme;
use crate::view::components;
use crate::view::panels::GitFlowResume;
use gitcomet_state::model::RepoId;
use gitcomet_state::msg::{GitFlowMsg, Msg};
use gpui::div;

pub(in crate::view::panels::popover) fn panel(
    this: &mut PopoverHost,
    repo_id: RepoId,
    cx: &mut gpui::Context<PopoverHost>,
) -> gpui::Div {
    let theme = AppTheme::current(cx);
    let Some(repo) = this.state.repos.iter().find(|repo| repo.id == repo_id) else {
        return div();
    };
    let Some(pause) = git_flow_pause(repo) else {
        return div();
    };
    let mut problem = None;
    let (title, body, button_id, label, message) = match &pause {
        GitFlowPause::Unreadable(reason) => {
            problem = Some((*reason).to_owned());
            (
                "Discard the Git Flow record?".to_owned(),
                "The record of the paused Git Flow command can't be read. \
                 Discarding it lets Git Flow run again. Branches it moved are \
                 not put back."
                    .to_owned(),
                "git_flow_discard_go",
                "Discard the record".to_owned(),
                GitFlowMsg::DiscardRecord { repo_id },
            )
        }
        GitFlowPause::Paused {
            branch,
            foreign: true,
            ..
        } => (
            "Abort the paused finish?".to_owned(),
            format!(
                "Aborts the merge in progress{} and removes the other tool's \
                 record of the finish. Branches stay where they are.",
                branch
                    .map(|branch| format!(" of {branch}"))
                    .unwrap_or_default()
            ),
            "git_flow_abort_go",
            "Abort finish".to_owned(),
            GitFlowMsg::Abort { repo_id },
        ),
        GitFlowPause::Paused {
            branch,
            command,
            put_back,
            resume,
            ..
        } => {
            let branch = branch.unwrap_or("the branch");
            let noun = command.noun();
            let undone = match put_back {
                Some(put_back) => {
                    let moved: Vec<&str> = put_back.moved.iter().map(String::as_str).collect();
                    put_back_text(branch, &moved, put_back.tag, other_checkout(repo, branch))
                }
                None => format!(
                    "Finishes restoring branches the {noun} moved and deleting any tag it created."
                ),
            };
            let remote = match resume {
                Some(GitFlowResume::RetryPush) => {
                    "Check the remote after the failed push. Abort only restores local changes."
                }
                Some(GitFlowResume::Continue) => "Nothing reached the remote.",
                None => "Abort only restores local changes.",
            };
            (
                format!("Abort {} {branch}?", command.gerund()),
                format!("{undone} {remote}"),
                "git_flow_abort_go",
                format!("Abort {noun}"),
                GitFlowMsg::Abort { repo_id },
            )
        }
    };
    let aborts_git_operation =
        matches!(message, GitFlowMsg::Abort { .. }) && git_flow_holds_git_operation(repo);
    let abort = components::Button::new(button_id, label).style(components::ButtonStyle::Danger);
    let mut dialog = ConfirmDialog::new(title, DIALOG_420_WIDTH).text(theme, body);
    if let Some(problem) = problem {
        dialog = dialog.note(theme, problem);
    }
    dialog.render(
        theme,
        dialog_cancel_button(
            "git_flow_abort_cancel",
            "git_flow_abort_cancel_hint",
            theme,
            cx,
        ),
        this.abort_button(abort, repo_id, theme, cx).on_click(
            theme,
            cx,
            move |this, _e, window, cx| {
                if aborts_git_operation {
                    this.confirm_abort(repo_id, AbortOperation::GitFlow, window, cx);
                } else {
                    this.store.dispatch(Msg::GitFlow(message.clone()));
                    this.close_popover_and_restore_focus(window, cx);
                }
            },
        ),
        cx,
    )
}

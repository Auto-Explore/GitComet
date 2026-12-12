//! Confirming Undo of the last Git Flow finish.

use super::super::{ConfirmDialog, DIALOG_420_WIDTH, PopoverHost, dialog_cancel_button};
use super::availability::finish_undo;
use crate::theme::AppTheme;
use crate::view::components;
use gitcomet_state::model::RepoId;
use gitcomet_state::msg::{GitFlowMsg, Msg};
use gpui::div;

const HOOKS_STAY: &str = "What Git Flow's hooks did is not undone.";

pub(in crate::view::panels::popover) fn panel(
    this: &mut PopoverHost,
    repo_id: RepoId,
    cx: &mut gpui::Context<PopoverHost>,
) -> gpui::Div {
    let theme = AppTheme::current(cx);
    let Some(repo) = this.state.repos.iter().find(|repo| repo.id == repo_id) else {
        return div();
    };
    let undo = finish_undo(repo);
    let (title, body) = match &undo {
        Ok(undo) => (
            format!("Undo finishing {}?", undo.branch),
            format!(
                "Puts back every branch the finish moved, recreates {branch}, \
                 deletes any tag it created and checks out {branch}.",
                branch = undo.branch
            ),
        ),
        Err(withheld) => ("Undo isn't available".to_owned(), withheld.to_string()),
    };
    let mut dialog = ConfirmDialog::new(title, DIALOG_420_WIDTH).text(theme, body);
    if undo.is_ok() {
        dialog = dialog.note(theme, HOOKS_STAY);
    }
    dialog.render(
        theme,
        dialog_cancel_button(
            "git_flow_undo_cancel",
            "git_flow_undo_cancel_hint",
            theme,
            cx,
        ),
        components::Button::new("git_flow_undo_go", "Undo finish")
            .style(components::ButtonStyle::Danger)
            .disabled(undo.is_err())
            .on_click(theme, cx, move |this, _e, window, cx| {
                this.store
                    .dispatch(Msg::GitFlow(GitFlowMsg::Undo { repo_id }));
                this.close_popover_and_restore_focus(window, cx);
            }),
        cx,
    )
}

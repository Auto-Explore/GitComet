//! Confirming Undo of the last Git Flow finish.

use super::super::{ConfirmDialog, DIALOG_420_WIDTH, PopoverHost, dialog_cancel_button};
use super::availability::finish_undo;
use crate::theme::AppTheme;
use crate::view::components;
use gitcomet_state::model::RepoId;
use gitcomet_state::msg::{GitFlowMsg, Msg};
use gpui::div;

const HOOKS_STAY: &str = "What Git Flow's hooks did is not undone.";

/// What putting a command's work back does, naming each branch and the tag:
/// "Puts develop and main back, deletes tag 1.1 and checks out release/1.1."
pub(super) fn put_back_text(branch: &str, moved: &[&str], tag: Option<&str>) -> String {
    let others: Vec<&str> = moved
        .iter()
        .copied()
        .filter(|name| *name != branch)
        .collect();
    let mut parts = Vec::new();
    if !others.is_empty() {
        parts.push(format!("puts {} back", and_list(&others)));
    }
    if moved.contains(&branch) {
        parts.push(format!("recreates {branch}"));
    }
    if let Some(tag) = tag {
        parts.push(format!("deletes tag {tag}"));
    }
    parts.push(format!("checks out {branch}"));
    let text = and_list(&parts);
    let mut chars = text.chars();
    let first = chars.next().map(|c| c.to_uppercase().collect::<String>());
    format!("{}{}.", first.unwrap_or_default(), chars.as_str())
}

/// "a", "a and b", "a, b and c".
fn and_list(items: &[impl AsRef<str>]) -> String {
    match items {
        [] => String::new(),
        [only] => only.as_ref().to_owned(),
        [rest @ .., last] => {
            let rest: Vec<&str> = rest.iter().map(AsRef::as_ref).collect();
            format!("{} and {}", rest.join(", "), last.as_ref())
        }
    }
}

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
        Ok(undo) => {
            let moved: Vec<&str> = undo.moved.iter().map(|p| p.branch.as_str()).collect();
            (
                format!("Undo finishing {}?", undo.branch),
                put_back_text(&undo.branch, &moved, undo.tag.as_deref()),
            )
        }
        Err(withheld) => ("Undo isn't available".to_owned(), withheld.to_string()),
    };
    let dialog = ConfirmDialog::new(title, DIALOG_420_WIDTH).text(theme, body);
    // A notice that Undo is withheld has nothing to confirm, so one Close.
    if undo.is_err() {
        return dialog.render(
            theme,
            div(),
            components::Button::new("git_flow_undo_close", "Close")
                .style(components::ButtonStyle::Filled)
                .on_click(theme, cx, |this, _e, window, cx| {
                    this.close_popover_and_restore_focus(window, cx);
                }),
            cx,
        );
    }
    dialog.note(theme, HOOKS_STAY).render(
        theme,
        dialog_cancel_button(
            "git_flow_undo_cancel",
            "git_flow_undo_cancel_hint",
            theme,
            cx,
        ),
        components::Button::new("git_flow_undo_go", "Undo finish")
            .style(components::ButtonStyle::Danger)
            .on_click(theme, cx, move |this, _e, window, cx| {
                this.store
                    .dispatch(Msg::GitFlow(GitFlowMsg::Undo { repo_id }));
                this.close_popover_and_restore_focus(window, cx);
            }),
        cx,
    )
}

#[cfg(test)]
mod tests {
    use super::put_back_text;

    #[test]
    fn put_back_text_names_each_branch_and_the_tag() {
        assert_eq!(
            put_back_text("release/1.1", &["main", "develop"], Some("1.1")),
            "Puts main and develop back, deletes tag 1.1 and checks out release/1.1."
        );
        assert_eq!(
            put_back_text("feature/x", &["develop", "feature/x"], None),
            "Puts develop back, recreates feature/x and checks out feature/x."
        );
        assert_eq!(
            put_back_text("feature/x", &[], None),
            "Checks out feature/x."
        );
    }
}

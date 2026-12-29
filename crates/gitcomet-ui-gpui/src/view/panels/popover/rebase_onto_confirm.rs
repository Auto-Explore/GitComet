use super::*;
use crate::kit::interaction as controls;
use crate::view::author_dates;

pub(super) fn panel(
    this: &mut PopoverHost,
    repo_id: RepoId,
    onto: String,
    cx: &mut gpui::Context<PopoverHost>,
) -> gpui::Div {
    let theme = AppTheme::current(cx);

    // Name the branch being moved rather than the opaque "HEAD".
    let repo = this.state.repos.iter().find(|r| r.id == repo_id);
    let current_branch = repo
        .and_then(|r| match &r.head_branch {
            Loadable::Ready(head) if !head.is_empty() && head != "HEAD" => Some(head.clone()),
            _ => None,
        })
        .unwrap_or_else(|| "HEAD".to_string());
    // The menu entry that opens this popover is gated the same way, but the
    // popover can outlive that check (an operation may start while it is
    // open); git would refuse the rebase, so hold the button too.
    let disabled_reason = repo.and_then(history_rewrite_disabled_reason);

    let label = branch_picker::source_label(&onto);
    ConfirmDialog::new("Rebase", DIALOG_380_WIDTH)
        .text(theme, format!("Rebase {current_branch} onto {label}"))
        .note(
            theme,
            "This rewrites commit history. Avoid rebasing commits already pushed to a shared branch.",
        )
        .divider(theme)
        .section(
            div().px_1().child(
                checkbox_row(
                    "rebase_onto_author_dates",
                    "rebase_onto_author_dates",
                    author_dates::LABEL,
                    this.rebase_onto_committer_date == CommitterDate::FromAuthor,
                    &this.rebase_onto_author_dates_focus_handle,
                    theme,
                    cx,
                )
                .on_activate(
                    false,
                    controls::ControlActivation::Action,
                    cx.listener(|this, _e: &ClickEvent, _w, cx| {
                        author_dates::toggle(&mut this.rebase_onto_committer_date);
                        cx.notify();
                    }),
                ),
            ),
        )
        .note(theme, author_dates::EFFECTS)
        .render(
            theme,
            dialog_cancel_button("rebase_onto_cancel", "rebase_onto_cancel_hint", theme, cx),
            components::Button::new("rebase_onto_go", "Rebase")
                .disabled_reason(disabled_reason)
                .focus_handle(this.rebase_onto_submit_focus_handle.clone())
                .separated_end_slot(super::hotkey_hint(theme, "rebase_onto_go_hint", "Enter"))
                .style(components::ButtonStyle::Filled)
                .on_click(theme, cx, move |this, _e, _w, cx| {
                    this.store.dispatch(Msg::Rebase {
                        repo_id,
                        onto: onto.clone(),
                        committer_date: this.rebase_onto_committer_date,
                    });
                    this.close_popover(cx);
                }),
            cx,
        )
}

use super::*;

/// Names the branch `git stash branch` makes: the stash's base commit checked
/// out as that branch, with the stash applied there and dropped.
pub(super) fn panel(
    this: &mut PopoverHost,
    message: String,
    cx: &mut gpui::Context<PopoverHost>,
) -> gpui::Div {
    let theme = AppTheme::current(cx);
    let disabled_reason = this.stash_branch_disabled_reason(cx);
    let ui_scale_percent = super::popover_ui_scale_percent(cx);
    let scaled_px = crate::ui_scale::scaler(ui_scale_percent);
    let title = gitcomet_core::domain::StashMessage::parse(&message).title();

    div()
        .flex()
        .flex_col()
        .w(scaled_px(540.0))
        .child(popover_title(theme, "Create branch from stash"))
        .child(super::popover_rule(theme))
        .child(super::popover_detail(theme, format!("Stash: {title}")))
        .child(super::popover_detail(
            theme,
            "The branch starts at the commit the stash was made on, is checked out, \
             and gets the stash applied. The stash is dropped once it applies cleanly.",
        ))
        .child(input_label(theme, "Branch name"))
        .child(
            div()
                .px_2()
                .pb_1()
                .w_full()
                .min_w(px(0.0))
                .child(this.create_branch_input.clone()),
        )
        .child(super::popover_rule(theme))
        .child(
            super::prompt_footer_row()
                .child(
                    cancel_button("stash_branch_cancel", "stash_branch_cancel_hint", theme)
                        .focus_handle(this.create_branch_from_ref_focus.cancel.clone())
                        .on_click(theme, cx, |this, _e, window, cx| {
                            this.dismiss_prompt_popover(window, cx);
                        }),
                )
                .child(
                    components::Button::new("stash_branch_go", "Create branch")
                        .focus_handle(this.create_branch_from_ref_focus.submit.clone())
                        .separated_end_slot(hotkey_hint(theme, "stash_branch_go_hint", "Enter"))
                        .style(components::ButtonStyle::Filled)
                        .disabled_reason(disabled_reason)
                        .on_click(theme, cx, |this, _e, window, cx| {
                            this.submit_stash_branch(window, cx);
                        }),
                ),
        )
}

use super::*;

pub(super) fn panel(
    this: &mut PopoverHost,
    _repo_id: RepoId,
    cx: &mut gpui::Context<PopoverHost>,
) -> gpui::Div {
    let theme = AppTheme::current(cx);
    let disabled_reason = this.remote_add_disabled_reason(cx);
    let scaled_px = super::popover_scaled_px_fn(cx);

    div()
        .flex()
        .flex_col()
        .w(scaled_px(640.0))
        .child(popover_title(theme, "Add remote"))
        .child(super::popover_rule(theme))
        .child(input_label(theme, "Name"))
        .child(
            div()
                .px_2()
                .pb_1()
                .w_full()
                .min_w(px(0.0))
                .child(this.remote_name_input.clone()),
        )
        .child(input_label(theme, "URL"))
        .child(
            div()
                .px_2()
                .pb_1()
                .w_full()
                .min_w(px(0.0))
                .child(this.remote_url_input.clone()),
        )
        .child(super::popover_rule(theme))
        .child(
            super::prompt_footer_row()
                .child(
                    cancel_button("add_remote_cancel", "add_remote_cancel_hint", theme)
                        .focus_handle(this.remote_add_focus.cancel.clone())
                        .on_click(theme, cx, |this, _e, window, cx| {
                            this.dismiss_prompt_popover(window, cx);
                        }),
                )
                .child(
                    components::Button::new("add_remote_go", "Add")
                        .focus_handle(this.remote_add_focus.submit.clone())
                        .disabled_reason(disabled_reason)
                        .separated_end_slot(super::hotkey_hint(
                            theme,
                            "add_remote_go_hint",
                            "Enter",
                        ))
                        .style(components::ButtonStyle::Filled)
                        .on_click(theme, cx, |this, _e, _w, cx| {
                            this.submit_remote_add(cx);
                        }),
                ),
        )
}

use super::*;

pub(super) fn panel(
    this: &mut PopoverHost,
    _repo_id: RepoId,
    name: String,
    kind: RemoteUrlKind,
    cx: &mut gpui::Context<PopoverHost>,
) -> gpui::Div {
    let theme = AppTheme::current(cx);
    let kind_label = match kind {
        RemoteUrlKind::Fetch => "fetch",
        RemoteUrlKind::Push => "push",
    };
    let can_submit = this.can_submit_remote_edit_url(cx);
    let scaled_px = super::popover_scaled_px_fn(cx);

    div()
        .flex()
        .flex_col()
        .w(scaled_px(640.0))
        .child(popover_title(
            theme,
            format!("Edit remote URL ({kind_label})"),
        ))
        .child(super::popover_rule(theme))
        .child(super::popover_detail(theme, format!("Remote: {name}")))
        .child(
            div()
                .px_2()
                .pb_1()
                .w_full()
                .min_w(px(0.0))
                .child(this.remote_url_edit_input.clone()),
        )
        .child(super::popover_rule(theme))
        .child(
            super::prompt_footer_row()
                .child(
                    cancel_button(
                        "edit_remote_url_cancel",
                        "edit_remote_url_cancel_hint",
                        theme,
                    )
                    .focus_handle(this.remote_edit_focus.cancel.clone())
                    .on_click(theme, cx, |this, _e, window, cx| {
                        this.dismiss_prompt_popover(window, cx);
                    }),
                )
                .child(
                    components::Button::new("edit_remote_url_go", "Save")
                        .focus_handle(this.remote_edit_focus.submit.clone())
                        .disabled_when(!can_submit, "Enter the remote URL.")
                        .separated_end_slot(super::hotkey_hint(
                            theme,
                            "edit_remote_url_go_hint",
                            "Enter",
                        ))
                        .style(components::ButtonStyle::Filled)
                        .on_click(theme, cx, |this, _e, _w, cx| {
                            this.submit_remote_edit_url(cx);
                        }),
                ),
        )
}

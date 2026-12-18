use super::*;

pub(super) fn panel(
    this: &mut PopoverHost,
    _repo_id: RepoId,
    path: &std::path::Path,
    cx: &mut gpui::Context<PopoverHost>,
) -> gpui::Div {
    let theme = AppTheme::current(cx);
    let can_submit = this.can_submit_submodule_change_pointer(cx);
    let scaled_px = super::popover_scaled_px_fn(cx);

    div()
        .flex()
        .flex_col()
        .w(scaled_px(420.0))
        .child(popover_title(theme, "Change submodule pointer"))
        .child(super::popover_rule(theme))
        .child(super::popover_detail(
            theme,
            format!("Submodule: {}", path.display()),
        ))
        .child(input_label(theme, "Target ref / branch / tag / commit"))
        .child(
            div()
                .px_2()
                .pb_1()
                .w_full()
                .min_w(px(0.0))
                .child(this.submodule_ref_input.clone()),
        )
        .child(super::popover_rule(theme))
        .child(
            super::prompt_footer_row()
                .child(
                    cancel_button(
                        "submodule_change_pointer_cancel",
                        "submodule_change_pointer_cancel_hint",
                        theme,
                    )
                    .on_click(theme, cx, |this, _e, window, cx| {
                        this.dismiss_inline_popover(window, cx);
                    }),
                )
                .child(
                    components::Button::new("submodule_change_pointer_go", "Change")
                        .separated_end_slot(super::hotkey_hint(
                            theme,
                            "submodule_change_pointer_go_hint",
                            "Enter",
                        ))
                        .style(components::ButtonStyle::Filled)
                        .disabled_when(!can_submit, "Enter a revision for the submodule.")
                        .on_click(theme, cx, |this, _e, window, cx| {
                            this.submit_submodule_change_pointer(window, cx);
                        }),
                ),
        )
}

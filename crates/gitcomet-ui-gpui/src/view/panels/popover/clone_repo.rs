use super::*;

pub(super) fn panel(this: &mut PopoverHost, cx: &mut gpui::Context<PopoverHost>) -> gpui::Div {
    let theme = AppTheme::current(cx);
    let disabled_reason = this.clone_repo_disabled_reason(cx);
    let scaled_px = super::popover_scaled_px_fn(cx);

    div()
        .flex()
        .flex_col()
        .w(scaled_px(420.0))
        .child(popover_title(theme, "Clone repository"))
        .child(super::popover_rule(theme))
        .child(input_label(theme, "Repository URL / Path"))
        .child(
            div()
                .px_2()
                .pb_1()
                .w_full()
                .min_w(px(0.0))
                .child(this.clone_repo_url_input.clone()),
        )
        .child(input_label(theme, "Destination parent folder"))
        .child(
            div()
                .px_2()
                .pb_1()
                .w_full()
                .min_w(px(0.0))
                .flex()
                .items_center()
                .gap_2()
                .child(
                    div()
                        .flex_1()
                        .min_w(px(0.0))
                        .child(this.clone_repo_parent_dir_input.clone()),
                )
                .child(
                    components::Button::new("clone_repo_browse", "Browse")
                        .focus_handle(this.clone_repo_browse_focus_handle.clone())
                        .style(components::ButtonStyle::Outlined)
                        .on_click(theme, cx, |this, _e, window, cx| {
                            cx.stop_propagation();
                            let view = cx.weak_entity();
                            let directory = crate::view::path_prompt::existing_folder(
                                this.clone_repo_parent_dir_input.read(cx).text(),
                                None,
                            );
                            let rx = cx.prompt_for_paths(gpui::PathPromptOptions {
                                files: false,
                                directories: true,
                                multiple: false,
                                prompt: Some("Clone into folder".into()),
                                starting_directory: directory,
                            });

                            window
                                .spawn(cx, async move |cx| {
                                    let result = rx.await;
                                    let paths = match result {
                                        Ok(Ok(Some(paths))) => paths,
                                        Ok(Ok(None)) => return,
                                        Ok(Err(_)) | Err(_) => return,
                                    };
                                    let Some(path) = paths.into_iter().next() else {
                                        return;
                                    };
                                    let _ = view.update(cx, |this, cx| {
                                        this.clone_repo_parent_dir_input.update(cx, |input, cx| {
                                            input.set_text(path.display().to_string(), cx);
                                        });
                                        cx.notify();
                                    });
                                })
                                .detach();
                        }),
                ),
        )
        .child(super::popover_rule(theme))
        .child(
            super::prompt_footer_row()
                .child(
                    cancel_button("clone_repo_cancel", "clone_repo_cancel_hint", theme)
                        .focus_handle(this.clone_repo_focus.cancel.clone())
                        .on_click(theme, cx, |this, _e, window, cx| {
                            this.dismiss_prompt_popover(window, cx);
                        }),
                )
                .child(
                    components::Button::new("clone_repo_go", "Clone")
                        .focus_handle(this.clone_repo_focus.submit.clone())
                        .separated_end_slot(super::hotkey_hint(
                            theme,
                            "clone_repo_go_hint",
                            "Enter",
                        ))
                        .style(components::ButtonStyle::Filled)
                        .disabled_reason(disabled_reason)
                        .on_click(theme, cx, |this, _e, _w, cx| {
                            this.submit_clone_repo(cx);
                        }),
                ),
        )
}

use super::*;
use crate::view::panels::layout::CommitAuthorSlot;

pub(super) fn panel(
    this: &mut PopoverHost,
    repo_id: RepoId,
    cx: &mut gpui::Context<PopoverHost>,
) -> gpui::Div {
    let theme = AppTheme::current(cx);
    let disabled_reason = this.commit_prompt_disabled_reason(cx);
    let (label, _) = this
        .details_pane
        .read(cx)
        .palette_commit_options()
        .button_text();
    let scaled_px = super::popover_scaled_px_fn(cx);
    let repo = this.state.repos.iter().find(|repo| repo.id == repo_id);
    let author = CommitAuthorSlot::for_commit(&this.state, repo, false)
        .map(|slot| slot.render("commit_prompt_author_line", theme, cx).px_2());

    div()
        .flex()
        .flex_col()
        .w(scaled_px(420.0))
        .on_action(
            cx.listener(|this, _: &crate::view::TextInputCommitSubmit, window, cx| {
                this.submit_commit_prompt(window, cx);
                cx.stop_propagation();
            }),
        )
        .child(popover_title(theme, "Commit Changes"))
        .child(super::popover_rule(theme).debug_selector(|| "commit_prompt_rule".to_owned()))
        .child(
            div()
                .flex()
                .flex_col()
                .gap_1()
                .px_2()
                .pt_2()
                .pb_1()
                .w_full()
                .min_w(px(0.0))
                .child(this.commit_prompt_message_input.clone())
                .children(author),
        )
        .child(
            super::prompt_footer_row()
                .child(
                    cancel_button("commit_prompt_cancel", "commit_prompt_cancel_hint", theme)
                        .focus_handle(this.commit_prompt_focus.cancel.clone())
                        .on_click(theme, cx, |this, _e, window, cx| {
                            this.dismiss_prompt_popover(window, cx);
                        }),
                )
                .child(
                    components::Button::new("commit_prompt_submit", label)
                        .focus_handle(this.commit_prompt_focus.submit.clone())
                        .separated_end_slot(super::hotkey_hint(
                            theme,
                            "commit_prompt_submit_hint",
                            crate::kit::components::secondary_shortcut("Enter"),
                        ))
                        .style(components::ButtonStyle::Filled)
                        .disabled_reason(disabled_reason)
                        .on_click(theme, cx, move |this, _e, window, cx| {
                            this.submit_commit_prompt(window, cx);
                        }),
                ),
        )
}

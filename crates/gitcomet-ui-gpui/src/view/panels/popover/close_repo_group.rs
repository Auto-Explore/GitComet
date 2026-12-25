use super::{ConfirmDialog, DIALOG_440_WIDTH, PopoverHost, dialog_cancel_button, popover_ui_scale};
use crate::theme::AppTheme;
use crate::view::gitcomet_view_requests::{RootRequest, RootRequests as _};
use crate::view::{RepoGroupClose, components, path_display};
use gpui::{
    Context, Div, FontWeight, InteractiveElement as _, ParentElement as _,
    StatefulInteractiveElement as _, Styled as _, div,
};
use std::sync::Arc;

pub(super) fn scroll_list(
    this: &mut PopoverHost,
    event: &gpui::KeyDownEvent,
    _: &mut gpui::Window,
    cx: &mut Context<PopoverHost>,
) {
    if event.keystroke.modifiers.number_of_modifiers() != 0 {
        return;
    }
    let scroll = &this.picker_prompt_scroll;
    let mut offset = scroll.offset();
    let page = scroll.bounds().size.height;
    let end = -scroll.max_offset().y;
    offset.y = match event.keystroke.key.as_str() {
        "home" => gpui::px(0.0),
        "end" => end,
        "pageup" => (offset.y + page).min(gpui::px(0.0)),
        "pagedown" => (offset.y - page).max(end),
        _ => return,
    };
    scroll.set_offset(offset);
    cx.stop_propagation();
    cx.notify();
}

fn path_focus(path: &str, is_submodule: bool) -> Option<std::ops::Range<usize>> {
    if !is_submodule {
        return None;
    }
    let (end, _) = path.char_indices().next_back()?;
    Some(end..path.len())
}

pub(super) fn panel(
    this: &PopoverHost,
    prompt: Arc<RepoGroupClose>,
    cx: &mut Context<PopoverHost>,
) -> Div {
    let theme = AppTheme::current(cx);
    let scale = popover_ui_scale(cx);
    let count = prompt.tabs.len();
    let rows = prompt.tabs.iter().map(|tab| {
        let path = path_display::home_relative_display(&tab.workdir);
        let focus = path_focus(&path, tab.is_submodule);
        let id = tab.id.0;
        let label = div()
            .flex()
            .flex_col()
            .min_w_0()
            .flex_1()
            .child(
                div().flex().min_w_0().child(
                    components::TruncatedText::new(tab.label.clone(), theme.ui_text(14.0))
                        .id(("repo_group_tab_branch", id))
                        .text_color(theme.colors.foreground.primary)
                        .font_weight(FontWeight::MEDIUM)
                        .full_text_tooltip(this.tooltip_host.clone())
                        .render(cx),
                ),
            )
            .child(
                div().flex().min_w_0().child(
                    components::TruncatedText::path(path, theme.ui_text(12.0))
                        .id(("repo_group_tab_path", id))
                        .focus_range(focus)
                        .text_color(theme.colors.foreground.secondary)
                        .full_text_tooltip(this.tooltip_host.clone())
                        .render(cx),
                ),
            );
        div()
            .id(("repo_group_close_tab", id))
            .debug_selector(move || format!("repo_group_close_tab_{id}"))
            .flex()
            .items_center()
            .gap_2()
            .flex_none()
            .px_2()
            .py_1()
            .child(
                components::RepositoryBadge::for_name(&tab.label, tab.is_submodule)
                    .render(theme, scale, false, None),
            )
            .child(label)
    });
    let scroll = this.picker_prompt_scroll.clone();
    let list = div()
        .id("repo_group_close_list")
        .debug_selector(|| "repo_group_close_list".into())
        .flex()
        .flex_col()
        .min_h_0()
        .max_h(scale.px(200.0))
        .pr(components::Scrollbar::visible_gutter(
            &scroll,
            components::ScrollbarAxis::Vertical,
        ))
        .track_scroll(&scroll)
        .overflow_y_scroll()
        .children(rows);
    let scrollbar = components::Scrollbar::new("repo_group_close_scrollbar", scroll).render(theme);
    ConfirmDialog::new("Close group?", DIALOG_440_WIDTH)
        .section(
            div()
                .px_2()
                .py_1()
                .truncate()
                .text_size(theme.ui_text(14.0))
                .child(prompt.name.clone()),
        )
        .section(div().relative().child(list).child(scrollbar))
        .note(
            theme,
            "Closing these tabs leaves the worktrees and local changes on disk.",
        )
        .render(
            theme,
            dialog_cancel_button(
                "repo_group_close_cancel",
                "repo_group_close_cancel_hint",
                theme,
                cx,
            ),
            components::Button::new("repo_group_close_confirm", format!("Close {count} tabs"))
                .style(components::ButtonStyle::Danger)
                .on_click(theme, cx, move |this, _, window, cx| {
                    let root = this.root_view.clone();
                    let prompt = prompt.clone();
                    this.close_popover_and_restore_focus(window, cx);
                    cx.defer(move |cx| {
                        let _ = root.request(RootRequest::CloseRepoGroup(prompt), None, cx);
                    });
                }),
            cx,
        )
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::kit::text_truncation::{TextTruncationProfile, shape_truncated_line_cached};
    use gitcomet_ui_kit::test_support::TestWindows as _;

    #[gpui::test]
    fn submodule_paths_keep_the_worktree_visible_when_the_leaf_names_match(
        cx: &mut gpui::TestAppContext,
    ) {
        let (_, cx) = cx.open_view(|_, _| gpui::Empty);
        cx.update(|window, app| {
            let mut style = window.text_style();
            style.font_size = gpui::px(12.).into();
            for (root, suffix) in [
                (
                    "/home/developer/sources/working-trees/client/repositories/",
                    "project/fixtures/syntax_test",
                ),
                (
                    r"C:\Users\developer\sources\working-trees\client\repositories\",
                    r"project-feature\fixtures\syntax_test",
                ),
                (
                    "/work/feature/a-folder-name-longer-than-the-dialog-with-a-distinct-ending-",
                    "moduuli-Ω",
                ),
            ] {
                let path = gpui::SharedString::from(format!("{root}{suffix}"));
                let line = shape_truncated_line_cached(
                    window,
                    app,
                    &style,
                    &path,
                    Some(gpui::px(300.)),
                    TextTruncationProfile::Path,
                    &[],
                    path_focus(&path, true),
                );
                assert!(line.truncated);
                assert!(line.display_text.ends_with(suffix), "{}", line.display_text);
                assert_eq!(path_focus(&path, false), None);
            }
        });
    }
}

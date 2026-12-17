use gitcomet_ui_kit::{components::*, theme::AppTheme};
use gpui::prelude::*;
use gpui::{Div, FontWeight, ScrollHandle, SharedString, div, px};

pub fn scroll(
    id: &'static str,
    handle: &ScrollHandle,
    theme: AppTheme,
    content: impl IntoElement,
) -> Div {
    let area = div()
        .id(id)
        .size_full()
        .overflow_y_scroll()
        .track_scroll(handle)
        .pr(Scrollbar::gutter(ScrollbarAxis::Vertical))
        .child(content);
    div()
        .relative()
        .flex_1()
        .min_h_0()
        .w_full()
        .child(gitcomet_ui_kit::restrict_scroll_to_vertical_axis(area))
        .child(
            Scrollbar::new(
                (gpui::ElementId::from("gallery-scroll"), id),
                handle.clone(),
            )
            .render(theme),
        )
}

pub fn column() -> Div {
    div().w_full().min_w_0().flex().flex_col().gap_5()
}

pub fn input(
    options: TextInputOptions,
    text: &'static str,
    window: &mut gpui::Window,
    cx: &mut gpui::App,
) -> gpui::Entity<TextInput> {
    cx.new(|cx| {
        let mut input = TextInput::new(options, window, cx);
        input.set_text(text, cx);
        input
    })
}

pub fn row() -> Div {
    div().min_w_0().flex().flex_wrap().items_center().gap_3()
}

pub fn caption(theme: AppTheme, text: impl Into<SharedString>) -> Div {
    div()
        .text_size(theme.ui_text(13.0))
        .text_color(theme.colors.foreground.secondary)
        .child(text.into())
}

pub fn section(
    theme: AppTheme,
    title: &'static str,
    note: &'static str,
    content: impl IntoElement,
) -> Div {
    div()
        .debug_selector(move || title.into())
        .min_w_0()
        .flex()
        .flex_col()
        .gap_2()
        .child(
            div()
                .flex()
                .flex_col()
                .gap_1()
                .child(
                    div()
                        .text_size(theme.ui_text(16.0))
                        .font_weight(FontWeight::SEMIBOLD)
                        .child(title),
                )
                .child(caption(theme, note)),
        )
        .child(
            div()
                .w_full()
                .min_w_0()
                .rounded(px(theme.radii.panel))
                .bg(theme.colors.surface.panel)
                .border_1()
                .border_color(theme.colors.stroke.subtle)
                .p_4()
                .child(content),
        )
}

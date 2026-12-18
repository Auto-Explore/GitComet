use super::{settings_window_client_inset_for_scale, settings_window_frame};
use crate::kit::window_chrome::{self, TitledWindow};
use crate::theme::AppTheme;
use crate::ui_scale::UiScale;
use crate::view::{components, restrict_scroll_to_vertical_axis};
use gpui::prelude::*;
use gpui::{
    App, Div, Entity, MouseDownEvent, ScrollHandle, SharedString, Stateful, Window, div, px,
};

pub(super) fn search_input(window: &mut Window, cx: &mut App) -> Entity<components::TextInput> {
    cx.new(|cx| {
        components::TextInput::new(
            components::TextInputOptions {
                placeholder: "Search".into(),
                leading_icon: Some("icons/zoom.svg"),
                ..Default::default()
            },
            window,
            cx,
        )
    })
}

pub(super) fn navigation(
    search: &Entity<components::TextInput>,
    scroll: &ScrollHandle,
    items: Vec<Stateful<Div>>,
    theme: AppTheme,
    scale: UiScale,
) -> Stateful<Div> {
    let gutter = components::Scrollbar::gutter(components::ScrollbarAxis::Vertical);
    let list = div()
        .id("settings_window_nav_list")
        .debug_selector(|| "settings_window_nav_list".to_string())
        .h_full()
        .min_h(px(0.0))
        .w_full()
        .pr(gutter)
        .overflow_y_scroll()
        .track_scroll(scroll)
        .flex()
        .flex_col()
        .gap(px(1.0));

    let list = if items.is_empty() {
        list.child(
            div()
                .debug_selector(|| "settings_window_nav_empty".into())
                .px_2()
                .py_1()
                .text_size(theme.ui_text(14.0))
                .text_color(theme.colors.foreground.secondary)
                .child("No matching settings"),
        )
    } else {
        list.children(items)
    };

    div()
        .id("settings_window_nav")
        .debug_selector(|| "settings_window_nav".to_string())
        .flex_none()
        .w(scale.px(components::SETTINGS_NAV_COLUMN_WIDTH_PX))
        .h_full()
        .min_h(px(0.0))
        .flex()
        .flex_col()
        .gap_2()
        .py_2()
        .pl_2()
        .bg(theme.colors.surface.chrome)
        .child(
            div()
                .id("settings_window_nav_search")
                .debug_selector(|| "settings_window_nav_search".into())
                .flex_none()
                .w_full()
                .pr(gutter)
                .child(search.clone()),
        )
        .child(
            div()
                .relative()
                .flex_1()
                .min_h(px(0.0))
                .w_full()
                .child(restrict_scroll_to_vertical_axis(list))
                .child(
                    components::Scrollbar::new("settings_window_nav_scrollbar", scroll.clone())
                        .always_visible()
                        .render(theme),
                ),
        )
}

/// The padding `page` puts around the active card, three quarters of a rem.
const PAGE_PADDING_REMS: f32 = 0.75;
/// The widest `page` draws the active card: a column that stays readable in
/// a wide window, centred in the room left over.
const PAGE_MAX_WIDTH_REMS: f32 = 65.0;

/// The width `page` leaves the active card in a window of this size.
pub(super) fn card_width(window: &Window, ui_scale_percent: u32) -> gpui::Pixels {
    let pane = super::settings_window_content_width(window, ui_scale_percent)
        - UiScale::from_percent(ui_scale_percent).px(components::SETTINGS_NAV_COLUMN_WIDTH_PX)
        - window.rem_size() * PAGE_PADDING_REMS * 2.0
        - components::Scrollbar::gutter(components::ScrollbarAxis::Vertical);
    pane.min(window.rem_size() * PAGE_MAX_WIDTH_REMS)
}

pub(super) fn page(
    navigation: impl IntoElement,
    active_card: impl IntoElement,
    scroll: &ScrollHandle,
    theme: AppTheme,
) -> Stateful<Div> {
    let scroll_surface = restrict_scroll_to_vertical_axis(
        div()
            .id("settings_window_scroll")
            .debug_selector(|| "settings_window_scroll".to_string())
            .w_full()
            .h_full()
            .min_w(px(0.0))
            .min_h(px(0.0))
            .overflow_y_scroll()
            .track_scroll(scroll),
    )
    .flex()
    .flex_col()
    .items_center()
    .gap_3()
    .p(gpui::rems(PAGE_PADDING_REMS))
    .child(
        div()
            .w_full()
            .min_w(px(0.0))
            .max_w(gpui::rems(PAGE_MAX_WIDTH_REMS))
            .child(active_card),
    );

    let content_pane = div()
        .id("settings_window_content_pane")
        .debug_selector(|| "settings_window_content_pane".to_string())
        .relative()
        .flex_1()
        .h_full()
        .min_w(px(0.0))
        .min_h(px(0.0))
        .bg(theme.colors.surface.canvas)
        .child(
            div()
                .w_full()
                .flex_1()
                .h_full()
                .min_w(px(0.0))
                .min_h(px(0.0))
                .pr(components::Scrollbar::gutter(
                    components::ScrollbarAxis::Vertical,
                ))
                .child(scroll_surface),
        )
        .child(
            {
                let scrollbar =
                    components::Scrollbar::new("settings_window_scrollbar", scroll.clone())
                        .always_visible();
                #[cfg(test)]
                let scrollbar = scrollbar.debug_selector("settings_window_scrollbar");
                scrollbar
            }
            .render(theme),
        );

    div()
        .id("settings_window_root_view")
        .debug_selector(|| "settings_window_root_view".to_string())
        .w_full()
        .flex_1()
        .min_w(px(0.0))
        .min_h(px(0.0))
        .flex()
        .flex_row()
        .child(navigation)
        .child(content_pane)
}

pub(super) fn frame<V: TitledWindow>(
    view: &mut V,
    title: impl Into<SharedString>,
    content: impl IntoElement,
    theme: AppTheme,
    percent: u32,
    window: &mut Window,
    cx: &mut gpui::Context<V>,
) -> Div {
    let decorations = window.window_decorations();
    let show_custom_window_chrome =
        !crate::linux_gui_env::LinuxGuiEnvironment::has_native_title_bar(window);
    let frame_rounding = window_chrome::client_frame_corner_rounding(theme, window);

    let body = div()
        .id("settings_window_content")
        .size_full()
        .flex()
        .flex_col()
        .bg(theme.colors.surface.canvas)
        .when_some(frame_rounding, |d, rounding| {
            d.when(rounding.bottom_left, |d| d.rounded_bl(rounding.radius))
                .when(rounding.bottom_right, |d| d.rounded_br(rounding.radius))
        })
        .text_size(theme.ui_text(16.0))
        .font(crate::font_preferences::current_ui_font(cx))
        .text_color(theme.colors.foreground.primary);

    let body = if show_custom_window_chrome {
        body.child(window_chrome::title_bar(title, theme, window, cx).text_ellipsis_middle())
            .child(content)
    } else {
        body.child(content)
    };

    let root = div()
        .size_full()
        .text_color(theme.colors.foreground.primary)
        .relative()
        // Any click anywhere hides visible tooltips.
        .capture_any_mouse_down(cx.listener(|_this, _e: &MouseDownEvent, _window, cx| {
            crate::view::tooltip::dismiss_tooltips_on_mouse_down(cx);
        }));
    let inset = settings_window_client_inset_for_scale(percent);
    let root = window_chrome::resizable_frame(view, root, inset, window, cx);

    root.child(settings_window_frame(
        theme,
        decorations,
        body.into_any_element(),
        percent,
    ))
}

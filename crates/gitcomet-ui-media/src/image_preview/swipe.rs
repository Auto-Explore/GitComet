use super::Group;
use super::Span;
use super::comparison::{NEW_LABEL, OLD_LABEL, Slider};
use gitcomet_ui_kit::theme::AppTheme;
use gitcomet_ui_kit::tooltip::GitCometTooltipExt as _;
use gpui::prelude::*;
use gpui::{Pixels, Window, div, px, relative};

const DIVIDER_TOOLTIP: &str =
    "Drag to compare · Left and Right arrow keys move the divider · Double-click to center";

/// A corner tag naming the side under it.
fn tag(
    label: &'static str,
    right: bool,
    theme: AppTheme,
    scaled_px: impl Fn(f32) -> Pixels,
) -> gpui::Div {
    div()
        .absolute()
        .top(scaled_px(6.0))
        .when(right, |d| d.right(scaled_px(6.0)))
        .when(!right, |d| d.left(scaled_px(6.0)))
        .px(scaled_px(6.0))
        .py(scaled_px(2.0))
        .rounded(px(theme.radii.row))
        .bg(theme.colors.surface.raised)
        .border_1()
        .border_color(theme.colors.stroke.default)
        .text_size(theme.ui_text(11.0))
        .text_color(theme.colors.foreground.secondary)
        .debug_selector(move || format!("image_swipe_label_{}", usize::from(right)))
        .child(label)
}

pub(super) fn render(
    root: gpui::Stateful<gpui::Div>,
    group: &mut Group,
    (old, new): (usize, usize),
    theme: AppTheme,
    window: &Window,
    cx: &mut gpui::Context<Group>,
) -> gpui::Stateful<gpui::Div> {
    let scaled_px = gitcomet_ui_kit::ui_scale::scaler(
        gitcomet_ui_kit::ui_scale::UiScale::current(cx).percent(),
    );
    let state = &group.overlay;
    let divider = state.divider;
    let focused = state.focus.is_focused(window);
    let hit = scaled_px(12.0);
    let handle = Slider::Divider
        .control(state, cx)
        .absolute()
        .top_0()
        .bottom_0()
        .left(-hit / 2.0)
        .w(hit)
        .flex()
        .items_center()
        .justify_center()
        .cursor(gpui::CursorStyle::ResizeLeftRight)
        .child(
            div()
                .absolute()
                .top_0()
                .bottom_0()
                .left(hit / 2.0 - px(0.5))
                .w(px(1.0))
                .bg(if focused || state.dragging {
                    theme.colors.interaction.focus_ring
                } else {
                    theme.colors.foreground.primary
                }),
        )
        .child(
            div()
                .w(scaled_px(8.0))
                .h(scaled_px(28.0))
                .rounded(px(theme.radii.row))
                .bg(theme.colors.surface.raised)
                .border_1()
                .border_color(if focused {
                    theme.colors.interaction.focus_ring
                } else {
                    theme.colors.stroke.control
                }),
        )
        .gitcomet_tooltip(theme, DIVIDER_TOOLTIP.into());
    root.on_prepaint(
        cx.listener(|group, info: &gpui::InteractivityPrepaint, _, _| {
            group.overlay.track = info.bounds;
        }),
    )
    .child(group.render_viewport(new, theme, Span::After(divider), cx))
    .child(
        div()
            .absolute()
            .top_0()
            .left_0()
            .size_full()
            .child(group.render_viewport(old, theme, Span::Before(divider), cx)),
    )
    .child(tag(OLD_LABEL, false, theme, scaled_px))
    .child(tag(NEW_LABEL, true, theme, scaled_px))
    .child(
        div()
            .absolute()
            .top_0()
            .bottom_0()
            .left(relative(divider))
            .w(px(0.))
            .child(handle),
    )
}

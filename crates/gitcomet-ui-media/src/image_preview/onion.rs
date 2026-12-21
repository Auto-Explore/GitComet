use super::comparison::{NEW_LABEL, OLD_LABEL, Slider};
use super::{Group, Span};
use gitcomet_ui_kit::theme::AppTheme;
use gitcomet_ui_kit::tooltip::GitCometTooltipExt as _;
use gpui::prelude::*;
use gpui::{Pixels, Window, div, px, relative};

const SLIDER_TOOLTIP: &str =
    "Opacity of B (after) · Drag, or use the Left and Right arrow keys · Double-click for 50%";

fn slider(
    group: &Group,
    window: &Window,
    theme: AppTheme,
    scaled_px: impl Fn(f32) -> Pixels,
    cx: &mut gpui::Context<Group>,
) -> gpui::Stateful<gpui::Div> {
    let opacity = group.overlay.opacity;
    let focused = group.overlay.focus.is_focused(window);
    let knob = scaled_px(10.0);
    let height = scaled_px(16.0);
    let rail = |width: f32, color: gpui::Rgba| {
        div()
            .absolute()
            .left_0()
            .top(height / 2.0 - px(1.0))
            .h(px(2.0))
            .w(relative(width))
            .bg(color)
    };
    Slider::Opacity
        .control(&group.overlay, cx)
        .on_prepaint(
            cx.listener(|group, info: &gpui::InteractivityPrepaint, _, _| {
                group.overlay.track = info.bounds;
            }),
        )
        .relative()
        .flex_1()
        .min_w(px(0.))
        .h(height)
        .rounded(px(theme.radii.row))
        .border_1()
        .border_color(if focused {
            theme.colors.interaction.focus_ring
        } else {
            gpui::rgba(0)
        })
        .cursor(gpui::CursorStyle::PointingHand)
        .child(rail(1.0, theme.colors.stroke.control))
        .child(rail(opacity, theme.colors.interaction.focus_ring))
        .child(
            div()
                .absolute()
                .top_0()
                .bottom_0()
                .left(relative(opacity))
                .w(px(0.0))
                .child(
                    div()
                        .absolute()
                        .left(-knob / 2.0)
                        .top(height / 2.0 - knob / 2.0)
                        .size(knob)
                        .rounded_full()
                        .bg(theme.colors.foreground.primary)
                        .border_1()
                        .border_color(theme.colors.surface.raised),
                ),
        )
        .gitcomet_tooltip(theme, SLIDER_TOOLTIP.into())
}

pub(super) fn render(
    root: gpui::Stateful<gpui::Div>,
    group: &mut Group,
    (old, new): (usize, usize),
    theme: AppTheme,
    window: &Window,
    cx: &mut gpui::Context<Group>,
) -> gpui::Stateful<gpui::Div> {
    let opacity = group.overlay.opacity;
    let layers = div()
        .relative()
        .flex_1()
        .min_h(px(0.))
        .w_full()
        .overflow_hidden();
    let layers = if opacity == 0. || opacity == 1. {
        let (shown, hidden) = if opacity == 0. {
            (old, new)
        } else {
            (new, old)
        };
        if !group.sides[hidden].requested.is_empty() {
            group.sides[hidden].cancel();
        }
        layers.child(group.render_viewport(shown, theme, Span::Full, cx))
    } else {
        layers
            .child(group.render_viewport(old, theme, Span::Full, cx))
            .child(
                div()
                    .absolute()
                    .top_0()
                    .left_0()
                    .size_full()
                    .bg(theme.colors.surface.canvas)
                    .opacity(opacity)
                    .child(group.render_viewport(new, theme, Span::Overlay, cx)),
            )
    };
    let scaled_px = gitcomet_ui_kit::ui_scale::scaler(
        gitcomet_ui_kit::ui_scale::UiScale::current(cx).percent(),
    );
    let track = slider(group, window, theme, scaled_px, cx);
    let controls = div()
        .w_full()
        .flex_none()
        .px(scaled_px(6.))
        .flex()
        .justify_center()
        .child(
            div()
                .w(scaled_px(334.))
                .max_w_full()
                .min_w(px(0.))
                .h(scaled_px(30.))
                .child(gpui::container_query(move |size, _, _| {
                    let (old_label, new_label) = if size.width < scaled_px(272.) {
                        ("A", "B")
                    } else {
                        (OLD_LABEL, NEW_LABEL)
                    };
                    div()
                        .size_full()
                        .flex()
                        .items_center()
                        .gap(scaled_px(8.))
                        .px(scaled_px(8.))
                        .py(scaled_px(4.))
                        .rounded(px(theme.radii.row))
                        .bg(theme.colors.surface.raised)
                        .border_1()
                        .border_color(theme.colors.stroke.default)
                        .text_size(theme.ui_text(11.0))
                        .text_color(theme.colors.foreground.secondary)
                        .whitespace_nowrap()
                        .child(old_label)
                        .child(track)
                        .child(new_label)
                        .child(
                            div()
                                .debug_selector(|| "image_onion_percent".into())
                                .min_w(scaled_px(32.))
                                .child(format!("{:.0}%", opacity * 100.)),
                        )
                })),
        );
    root.flex()
        .flex_col()
        .gap(scaled_px(6.))
        .child(layers)
        .child(controls)
}

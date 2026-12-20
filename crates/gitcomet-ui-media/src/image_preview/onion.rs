//! Transparency: the new image drawn over the old one at an opacity the user
//! picks with a slider, so what changed fades in and out in place.
use super::swipe::{Layer, NEW_LABEL, OLD_LABEL};
use super::*;
use gitcomet_ui_kit::theme::AppTheme;
use gitcomet_ui_kit::tooltip::GitCometTooltipExt as _;
use gpui::App;
use gpui::Entity;
use gpui::Pixels;
use gpui::Window;
use gpui::div;
use gpui::px;
use gpui::relative;

/// The share one Left or Right arrow press changes the opacity by.
pub(super) const OPACITY_STEP: f32 = 0.05;
const SLIDER_TOOLTIP: &str =
    "Opacity of B (after) · Drag, or use the Left and Right arrow keys · Double-click for 50%";

impl Group {
    /// The new image's opacity in the Transparency mode, from 0.0 (only the
    /// old image shows) to 1.0 (only the new one).
    pub fn opacity(&self) -> f32 {
        self.swipe.opacity
    }

    /// Sets the new image's opacity, kept between 0 and 1.
    pub fn set_opacity(&mut self, opacity: f32, cx: &mut gpui::Context<Self>) {
        let opacity = if opacity.is_finite() {
            opacity.clamp(0.0, 1.0)
        } else {
            0.5
        };
        if self.swipe.opacity != opacity {
            self.swipe.opacity = opacity;
            cx.notify();
        }
    }

    fn drag_opacity(&mut self, x: Pixels, cx: &mut gpui::Context<Self>) {
        let Some(track) = self.swipe.track else {
            return;
        };
        let width = f32::from(track.size.width);
        if width > 0.0 {
            self.set_opacity(f32::from(x - track.origin.x) / width, cx);
        }
    }

    /// Handles an opacity slider key, returning whether it was one.
    fn opacity_key(&mut self, key: &str, cx: &mut gpui::Context<Self>) -> bool {
        let opacity = match key {
            "left" => self.swipe.opacity - OPACITY_STEP,
            "right" => self.swipe.opacity + OPACITY_STEP,
            "home" => 0.0,
            "end" => 1.0,
            _ => return false,
        };
        self.set_opacity(opacity, cx);
        true
    }
}

#[derive(gpui::IntoElement)]
pub(super) struct OnionViewport {
    pub(super) group: Entity<Group>,
    pub(super) old: usize,
    pub(super) new: usize,
    pub(super) theme: AppTheme,
}

/// Records the track's bounds, and follows the pointer anywhere in the window
/// while the slider is held.
fn track_tracker(group: Entity<Group>) -> impl IntoElement {
    let tracked = group.clone();
    let released = group.clone();
    gpui::canvas(
        move |bounds, _, cx| {
            tracked.update(cx, |group, _| group.swipe.track = Some(bounds));
        },
        move |_, _, window, _| {
            window.on_mouse_event(move |event: &gpui::MouseMoveEvent, phase, _, cx| {
                if phase != gpui::DispatchPhase::Bubble {
                    return;
                }
                group.update(cx, |group, cx| {
                    if !group.swipe.dragging_opacity {
                        return;
                    }
                    if event.dragging() {
                        group.drag_opacity(event.position.x, cx);
                    } else {
                        group.swipe.dragging_opacity = false;
                        cx.notify();
                    }
                });
            });
            window.on_mouse_event(move |event: &gpui::MouseUpEvent, phase, _, cx| {
                if phase == gpui::DispatchPhase::Bubble && event.button == gpui::MouseButton::Left {
                    released.update(cx, |group, cx| {
                        if std::mem::take(&mut group.swipe.dragging_opacity) {
                            cx.notify();
                        }
                    });
                }
            });
        },
    )
    .absolute()
    .top_0()
    .left_0()
    .size_full()
}

/// The opacity slider: a rail, its filled part and a knob, which drags,
/// double-clicks back to 50% and takes the arrow keys.
fn slider(
    group: Entity<Group>,
    window: &Window,
    theme: AppTheme,
    scaled_px: impl Fn(f32) -> Pixels,
    cx: &App,
) -> gpui::Stateful<gpui::Div> {
    let (opacity, focus) = {
        let state = group.read(cx);
        (state.swipe.opacity, state.swipe.opacity_focus.clone())
    };
    let focused = focus.is_focused(window);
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
    let pressed = group.clone();
    let keyed = group.clone();
    let stepped = group.clone();
    let decremented = group.clone();
    let focus_on_press = focus.clone();
    div()
        .id("image_onion_opacity")
        .debug_selector(|| "image_onion_opacity".into())
        .role(gpui::Role::Slider)
        .aria_label("Opacity of the new image")
        .aria_numeric_value(f64::from((opacity * 100.0).round()))
        .aria_min_numeric_value(0.0)
        .aria_max_numeric_value(100.0)
        .aria_numeric_value_step(f64::from(OPACITY_STEP * 100.0))
        .relative()
        .w(scaled_px(160.0))
        .h(height)
        .rounded(px(theme.radii.row))
        .border_1()
        .border_color(if focused {
            theme.colors.interaction.focus_ring
        } else {
            gpui::Rgba::default()
        })
        .cursor(gpui::CursorStyle::PointingHand)
        .track_focus(&focus)
        .tab_index(0)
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
                        .bg(theme.colors.surface.raised)
                        .border_1()
                        .border_color(theme.colors.stroke.control),
                ),
        )
        .child(track_tracker(group))
        .gitcomet_tooltip(theme, SLIDER_TOOLTIP.into())
        .on_mouse_down(gpui::MouseButton::Left, move |event, window, cx| {
            window.focus(&focus_on_press, cx);
            pressed.update(cx, |group, cx| {
                if event.click_count == 2 {
                    group.swipe.dragging_opacity = false;
                    group.set_opacity(0.5, cx);
                } else {
                    group.swipe.dragging_opacity = true;
                    group.drag_opacity(event.position.x, cx);
                }
                cx.notify();
            });
            cx.stop_propagation();
        })
        .on_key_down(move |event: &gpui::KeyDownEvent, _, cx| {
            let modifiers = &event.keystroke.modifiers;
            if modifiers.control || modifiers.platform || modifiers.alt {
                return;
            }
            let key = event.keystroke.key.clone();
            if keyed.update(cx, |group, cx| group.opacity_key(&key, cx)) {
                cx.stop_propagation();
            }
        })
        .on_a11y_action(gpui::AccessibleAction::Increment, move |_, _, cx| {
            stepped.update(cx, |group, cx| group.opacity_key("right", cx));
        })
        .on_a11y_action(gpui::AccessibleAction::Decrement, move |_, _, cx| {
            decremented.update(cx, |group, cx| group.opacity_key("left", cx));
        })
}

impl gpui::RenderOnce for OnionViewport {
    fn render(self, window: &mut Window, cx: &mut App) -> impl IntoElement {
        let Self {
            group,
            old,
            new,
            theme,
        } = self;
        let opacity = group.read(cx).swipe.opacity;
        if opacity == 0.0 || opacity == 1.0 {
            let hidden = if opacity == 0.0 { new } else { old };
            group.update(cx, |group, _| {
                let side = &mut group.sides[hidden];
                if !side.requested.is_empty() {
                    side.cancel();
                }
            });
        }
        let scaled_px = gitcomet_ui_kit::ui_scale::scaler(
            gitcomet_ui_kit::ui_scale::UiScale::current(cx).percent(),
        );
        let controls = div()
            .absolute()
            .bottom(scaled_px(6.0))
            .left_0()
            .right_0()
            .flex()
            .justify_center()
            .child(
                div()
                    .flex()
                    .items_center()
                    .gap(scaled_px(6.0))
                    .px(scaled_px(8.0))
                    .py(scaled_px(4.0))
                    .rounded(px(theme.radii.row))
                    .bg(theme.colors.surface.raised)
                    .border_1()
                    .border_color(theme.colors.stroke.default)
                    .text_size(theme.ui_text(11.0))
                    .text_color(theme.colors.foreground.secondary)
                    .whitespace_nowrap()
                    .child(OLD_LABEL)
                    .child(slider(group.clone(), window, theme, scaled_px, cx))
                    .child(NEW_LABEL)
                    .child(
                        div()
                            .debug_selector(|| "image_onion_percent".into())
                            .min_w(scaled_px(32.0))
                            .child(format!("{:.0}%", opacity * 100.0)),
                    ),
            );
        div()
            .id("image_onion")
            .debug_selector(|| "image_onion".into())
            .relative()
            .size_full()
            .min_w(px(0.0))
            .min_h(px(0.0))
            .overflow_hidden()
            .child(Layer {
                group: group.clone(),
                side: if opacity == 1.0 { new } else { old },
                theme,
                span: Span::Full,
            })
            .when(opacity > 0.0 && opacity < 1.0, |d| {
                d.child(
                    div()
                        .absolute()
                        .top_0()
                        .left_0()
                        .size_full()
                        .bg(theme.colors.surface.canvas)
                        .opacity(opacity)
                        .child(Layer {
                            group: group.clone(),
                            side: new,
                            theme,
                            span: Span::Overlay,
                        }),
                )
            })
            .child(controls)
    }
}

use super::{CompareMode, Group, onion, swipe};
use gitcomet_ui_kit::paint_hook::{on_paint, on_prepaint};
use gitcomet_ui_kit::theme::AppTheme;
use gpui::prelude::*;
use gpui::{AnyElement, App, Bounds, Entity, Pixels, Window, div, px};

pub(super) const OLD_LABEL: &str = "A (before)";
pub(super) const NEW_LABEL: &str = "B (after)";

pub(super) struct Overlay {
    pub mode: CompareMode,
    pub divider: f32,
    pub opacity: f32,
    pub dragging: bool,
    pub track: Bounds<Pixels>,
    pub focus: gpui::FocusHandle,
    allowed: bool,
}

/// Goes inside the element a slider travels across, to follow its bounds.
pub(super) fn track_probe(cx: &gpui::Context<Group>) -> impl IntoElement + use<> {
    let group = cx.entity();
    on_prepaint(move |bounds, _, cx| group.update(cx, |group, _| group.overlay.track = bounds))
}

impl Overlay {
    pub fn new(mode: CompareMode, cx: &App) -> Self {
        Self {
            mode,
            divider: 0.5,
            opacity: 0.5,
            dragging: false,
            track: Bounds::default(),
            focus: gitcomet_ui_kit::focus_order::field(cx),
            allowed: false,
        }
    }

    pub fn reset(&mut self) {
        self.divider = 0.5;
        self.opacity = 0.5;
        self.dragging = false;
    }
}

impl Group {
    pub fn allow_overlay(&mut self, allowed: bool, cx: &mut gpui::Context<Self>) {
        if self.overlay.allowed != allowed {
            self.overlay.allowed = allowed;
            self.overlay.dragging = false;
            cx.notify();
        }
    }

    pub(super) fn overlay_pair(&self) -> Option<(usize, usize)> {
        if !self.overlay.allowed {
            return None;
        }
        let mut present = (0..self.sides.len()).filter(|&i| self.sides[i].input.source.is_some());
        let pair = (present.next()?, present.next()?);
        present.next().is_none().then_some(pair)
    }

    pub(super) fn active_overlay(&self) -> Option<(usize, usize)> {
        if self.overlay.mode == CompareMode::SideBySide {
            return None;
        }
        self.overlay_pair()
    }

    pub(super) fn set_slider(&mut self, slider: Slider, value: f32, cx: &mut gpui::Context<Self>) {
        let value = if value.is_finite() {
            value.clamp(0., 1.)
        } else {
            0.5
        };
        let current = match slider {
            Slider::Divider => &mut self.overlay.divider,
            Slider::Opacity => &mut self.overlay.opacity,
        };
        if *current != value {
            *current = value;
            cx.notify();
        }
    }
}

#[derive(Clone, Copy, PartialEq)]
pub(super) enum Slider {
    Divider,
    Opacity,
}

impl Slider {
    fn value(self, state: &Overlay) -> f32 {
        match self {
            Self::Divider => state.divider,
            Self::Opacity => state.opacity,
        }
    }

    fn step_percent(self) -> f32 {
        match self {
            Self::Divider => 2.,
            Self::Opacity => 5.,
        }
    }

    fn drag(self, group: &mut Group, x: Pixels, cx: &mut gpui::Context<Group>) {
        let track = group.overlay.track;
        if track.size.width > px(0.) {
            group.set_slider(
                self,
                f32::from(x - track.left()) / f32::from(track.size.width),
                cx,
            );
        }
    }

    fn key(self, group: &mut Group, key: &str, cx: &mut gpui::Context<Group>) -> bool {
        let percent = (self.value(&group.overlay) * 100.).round();
        let value = match key {
            "left" => percent - self.step_percent(),
            "right" => percent + self.step_percent(),
            "home" => 0.,
            "end" => 100.,
            _ => return false,
        };
        group.set_slider(self, value / 100., cx);
        true
    }

    pub fn control(
        self,
        state: &Overlay,
        cx: &mut gpui::Context<Group>,
    ) -> gpui::Stateful<gpui::Div> {
        let (id, label) = match self {
            Self::Divider => ("image_swipe_divider", "Swipe divider"),
            Self::Opacity => ("image_onion_opacity", "Opacity of the new image"),
        };
        let moving = cx.entity();
        let released = cx.entity();
        let increment = cx.entity();
        let decrement = cx.entity();
        div()
            .id(id)
            .debug_selector(move || id.into())
            .role(gpui::Role::Slider)
            .aria_label(label)
            .aria_numeric_value(f64::from((self.value(state) * 100.).round()))
            .aria_min_numeric_value(0.)
            .aria_max_numeric_value(100.)
            .aria_numeric_value_step(f64::from(self.step_percent()))
            .track_focus(&state.focus)
            .on_mouse_down(
                gpui::MouseButton::Left,
                cx.listener(move |group, event: &gpui::MouseDownEvent, window, cx| {
                    window.focus(&group.overlay.focus, cx);
                    group.overlay.dragging = event.click_count != 2;
                    if !group.overlay.dragging {
                        group.set_slider(self, 0.5, cx);
                    } else if self == Self::Opacity {
                        self.drag(group, event.position.x, cx);
                    }
                    cx.notify();
                    cx.stop_propagation();
                }),
            )
            .child(on_paint(move |_, window, _| {
                window.on_mouse_event(move |event: &gpui::MouseMoveEvent, phase, _, cx| {
                    if phase != gpui::DispatchPhase::Capture || !moving.read(cx).overlay.dragging {
                        return;
                    }
                    moving.update(cx, |group, cx| {
                        if event.dragging() {
                            self.drag(group, event.position.x, cx);
                        } else {
                            group.overlay.dragging = false;
                            cx.notify();
                        }
                    });
                });
                window.on_mouse_event(move |event: &gpui::MouseUpEvent, phase, _, cx| {
                    if phase == gpui::DispatchPhase::Capture
                        && event.button == gpui::MouseButton::Left
                        && released.read(cx).overlay.dragging
                    {
                        released.update(cx, |group, cx| {
                            group.overlay.dragging = false;
                            cx.notify();
                        });
                    }
                });
            }))
            .on_key_down(
                cx.listener(move |group, event: &gpui::KeyDownEvent, _, cx| {
                    let modifiers = &event.keystroke.modifiers;
                    if !modifiers.control
                        && !modifiers.platform
                        && !modifiers.alt
                        && self.key(group, &event.keystroke.key, cx)
                    {
                        cx.stop_propagation();
                    }
                }),
            )
            .on_a11y_action(gpui::AccessibleAction::Increment, move |_, _, cx| {
                increment.update(cx, |group, cx| self.key(group, "right", cx));
            })
            .on_a11y_action(gpui::AccessibleAction::Decrement, move |_, _, cx| {
                decrement.update(cx, |group, cx| self.key(group, "left", cx));
            })
    }
}

#[derive(gpui::IntoElement)]
struct OverlayViewport {
    group: Entity<Group>,
    old: usize,
    new: usize,
    theme: AppTheme,
}

pub fn overlay_viewport(group: Entity<Group>, theme: AppTheme, cx: &App) -> Option<AnyElement> {
    let (old, new) = group.read(cx).active_overlay()?;
    Some(
        OverlayViewport {
            group,
            old,
            new,
            theme,
        }
        .into_any_element(),
    )
}

impl gpui::RenderOnce for OverlayViewport {
    fn render(self, window: &mut Window, cx: &mut App) -> impl IntoElement {
        let Self {
            group,
            old,
            new,
            theme,
        } = self;
        group.update(cx, |group, cx| {
            let swipe = group.overlay.mode == CompareMode::Swipe;
            let id = if swipe { "image_swipe" } else { "image_onion" };
            let root = div()
                .id(id)
                .debug_selector(move || id.into())
                .relative()
                .size_full()
                .min_w(px(0.))
                .min_h(px(0.))
                .overflow_hidden();
            let root = if swipe {
                swipe::render(root, group, (old, new), theme, window, cx)
            } else {
                onion::render(root, group, (old, new), theme, window, cx)
            };
            let errors =
                [(old, OLD_LABEL), (new, NEW_LABEL)]
                    .into_iter()
                    .filter_map(|(side, label)| {
                        let error = group.sides[side].error.as_ref()?;
                        Some(
                            div()
                                .debug_selector(move || format!("image_detail_error_{side}"))
                                .bg(theme.colors.surface.raised)
                                .text_color(theme.colors.status.warning.foreground)
                                .p_1()
                                .child(format!("{label} · Detailed preview unavailable: {error}")),
                        )
                    });
            root.when(
                group.sides[old].error.is_some() || group.sides[new].error.is_some(),
                |root| {
                    root.child(
                        div()
                            .absolute()
                            .left_0()
                            .right_0()
                            .bottom(if swipe {
                                px(0.)
                            } else {
                                gitcomet_ui_kit::ui_scale::UiScale::current(cx).px(40.)
                            })
                            .flex()
                            .flex_col()
                            .children(errors),
                    )
                },
            )
        })
    }
}

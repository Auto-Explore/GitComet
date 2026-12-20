//! Swipe: the old and new image in one place, split by a divider the user
//! drags, so a small change shows as the divider crosses it. Also the state
//! the Transparency mode shares with it.
use super::*;
use gitcomet_ui_kit::theme::AppTheme;
use gitcomet_ui_kit::tooltip::GitCometTooltipExt as _;
use gpui::AnyElement;
use gpui::App;
use gpui::Bounds;
use gpui::Entity;
use gpui::Pixels;
use gpui::Window;
use gpui::div;
use gpui::px;
use gpui::relative;

/// The share of the width one Left or Right arrow press moves the divider.
pub(super) const KEY_STEP: f32 = 0.02;
/// The labels match the side-by-side columns' headers.
pub(super) const OLD_LABEL: &str = "A (before)";
pub(super) const NEW_LABEL: &str = "B (after)";
const DIVIDER_TOOLTIP: &str =
    "Drag to compare · Left and Right arrow keys move the divider · Double-click to center";

/// The two-image views' state: Swipe's divider and Transparency's opacity.
pub(super) struct Swipe {
    /// The saved compare mode, kept here because layout has no `App`.
    pub(super) compare: CompareMode,
    /// Whether the host can lay out two images in one place; conflict
    /// previews cannot.
    allowed: bool,
    divider: f32,
    dragging: bool,
    bounds: Option<Bounds<Pixels>>,
    focus: gpui::FocusHandle,
    /// The new image's opacity in the Transparency mode.
    pub(super) opacity: f32,
    pub(super) dragging_opacity: bool,
    /// The opacity slider's track, for its drag.
    pub(super) track: Option<Bounds<Pixels>>,
    pub(super) opacity_focus: gpui::FocusHandle,
}

impl Swipe {
    pub(super) fn new(compare: CompareMode, cx: &mut gpui::Context<Group>) -> Self {
        Self {
            compare,
            allowed: false,
            divider: 0.5,
            dragging: false,
            bounds: None,
            focus: gitcomet_ui_kit::focus_order::field(cx),
            opacity: 0.5,
            dragging_opacity: false,
            track: None,
            opacity_focus: gitcomet_ui_kit::focus_order::field(cx),
        }
    }

    /// Another file starts with the divider centered and half opacity.
    pub(super) fn reset(&mut self) {
        self.divider = 0.5;
        self.dragging = false;
        self.opacity = 0.5;
        self.dragging_opacity = false;
    }
}

impl Group {
    /// Lets this preview show two images in one place, as a swipe or with
    /// transparency. Off until the host says it lays them out.
    pub fn allow_swipe(&mut self, allowed: bool, cx: &mut gpui::Context<Self>) {
        if self.swipe.allowed != allowed {
            self.swipe.allowed = allowed;
            cx.notify();
        }
    }

    /// The old and new side of a swipe or transparency view: exactly two
    /// images, in a host that allows it.
    pub fn overlay_pair(&self) -> Option<(usize, usize)> {
        if !self.swipe.allowed {
            return None;
        }
        let mut present = (0..self.sides.len()).filter(|&i| self.sides[i].input.source.is_some());
        let pair = (present.next()?, present.next()?);
        present.next().is_none().then_some(pair)
    }

    /// Whether the preview shows a swipe rather than side by side.
    pub fn swiping(&self) -> bool {
        self.swipe.compare == CompareMode::Swipe && self.overlay_pair().is_some()
    }

    /// Whether the two images share one place: Swipe or Transparency.
    pub fn overlaid(&self) -> bool {
        self.swipe.compare != CompareMode::SideBySide && self.overlay_pair().is_some()
    }

    /// The divider's position, from 0.0 at the left edge to 1.0 at the right.
    pub fn divider(&self) -> f32 {
        self.swipe.divider
    }

    /// Moves the divider, kept within the view.
    pub fn set_divider(&mut self, divider: f32, cx: &mut gpui::Context<Self>) {
        let divider = if divider.is_finite() {
            divider.clamp(0.0, 1.0)
        } else {
            0.5
        };
        if self.swipe.divider != divider {
            self.swipe.divider = divider;
            cx.notify();
        }
    }

    fn drag_divider(&mut self, x: Pixels, cx: &mut gpui::Context<Self>) {
        let Some(bounds) = self.swipe.bounds else {
            return;
        };
        let width = f32::from(bounds.size.width);
        if width > 0.0 {
            self.set_divider(f32::from(x - bounds.origin.x) / width, cx);
        }
    }

    /// Handles a divider key, returning whether it was one.
    fn divider_key(&mut self, key: &str, cx: &mut gpui::Context<Self>) -> bool {
        let divider = match key {
            "left" => self.swipe.divider - KEY_STEP,
            "right" => self.swipe.divider + KEY_STEP,
            "home" => 0.0,
            "end" => 1.0,
            _ => return false,
        };
        self.set_divider(divider, cx);
        true
    }
}

/// One image of a two-image view: the whole view's camera, painting only its
/// span.
#[derive(gpui::IntoElement)]
pub(super) struct Layer {
    pub(super) group: Entity<Group>,
    pub(super) side: usize,
    pub(super) theme: AppTheme,
    pub(super) span: Span,
}

impl gpui::RenderOnce for Layer {
    fn render(self, _: &mut Window, cx: &mut App) -> impl IntoElement {
        self.group.update(cx, |group, cx| {
            group.render_viewport(self.side, self.theme, self.span, cx)
        })
    }
}

#[derive(gpui::IntoElement)]
struct SwipeViewport {
    group: Entity<Group>,
    old: usize,
    new: usize,
    theme: AppTheme,
}

/// `group`'s two images in one place, as a swipe or with transparency, when
/// that is the saved mode and the preview has exactly two. `None` means lay
/// them out side by side.
pub fn overlay_viewport(group: Entity<Group>, theme: AppTheme, cx: &App) -> Option<AnyElement> {
    let state = group.read(cx);
    if !state.overlaid() {
        return None;
    }
    let (old, new) = state.overlay_pair()?;
    Some(match state.swipe.compare {
        CompareMode::Onion => super::onion::OnionViewport {
            group,
            old,
            new,
            theme,
        }
        .into_any_element(),
        _ => SwipeViewport {
            group,
            old,
            new,
            theme,
        }
        .into_any_element(),
    })
}

/// A corner tag naming the side under it.
pub(super) fn tag(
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

/// Records the view's bounds for the divider's drag, and follows the pointer
/// anywhere in the window while the divider is held.
fn tracker(group: Entity<Group>) -> impl IntoElement {
    let tracked = group.clone();
    let released = group.clone();
    gpui::canvas(
        move |bounds, _, cx| {
            tracked.update(cx, |group, _| group.swipe.bounds = Some(bounds));
        },
        move |_, _, window, _| {
            window.on_mouse_event(move |event: &gpui::MouseMoveEvent, phase, _, cx| {
                if phase != gpui::DispatchPhase::Bubble {
                    return;
                }
                group.update(cx, |group, cx| {
                    if !group.swipe.dragging {
                        return;
                    }
                    if event.dragging() {
                        group.drag_divider(event.position.x, cx);
                    } else {
                        group.swipe.dragging = false;
                        cx.notify();
                    }
                });
            });
            window.on_mouse_event(move |event: &gpui::MouseUpEvent, phase, _, cx| {
                if phase == gpui::DispatchPhase::Bubble && event.button == gpui::MouseButton::Left {
                    released.update(cx, |group, cx| {
                        if std::mem::take(&mut group.swipe.dragging) {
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

/// The divider: a line, a grip, and a wider hit area that drags, double-clicks
/// back to the middle, and takes the arrow keys.
fn handle(
    group: Entity<Group>,
    window: &Window,
    theme: AppTheme,
    scaled_px: impl Fn(f32) -> Pixels,
    cx: &App,
) -> gpui::Stateful<gpui::Div> {
    let (divider, focus, dragging) = {
        let state = group.read(cx);
        (
            state.swipe.divider,
            state.swipe.focus.clone(),
            state.swipe.dragging,
        )
    };
    let focused = focus.is_focused(window);
    let hit = scaled_px(12.0);
    let keyed = group.clone();
    let stepped = group.clone();
    let decremented = group.clone();
    let focus_on_press = focus.clone();
    div()
        .id("image_swipe_divider")
        .debug_selector(|| "image_swipe_divider".into())
        .role(gpui::Role::Slider)
        .aria_label("Swipe divider")
        .aria_numeric_value(f64::from((divider * 100.0).round()))
        .aria_min_numeric_value(0.0)
        .aria_max_numeric_value(100.0)
        .aria_numeric_value_step(f64::from(KEY_STEP * 100.0))
        .absolute()
        .top_0()
        .bottom_0()
        .left(-hit / 2.0)
        .w(hit)
        .flex()
        .items_center()
        .justify_center()
        .cursor(gpui::CursorStyle::ResizeLeftRight)
        .track_focus(&focus)
        .tab_index(0)
        .child(
            div()
                .absolute()
                .top_0()
                .bottom_0()
                .left(hit / 2.0 - px(0.5))
                .w(px(1.0))
                .bg(if focused || dragging {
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
        .gitcomet_tooltip(theme, DIVIDER_TOOLTIP.into())
        .on_mouse_down(gpui::MouseButton::Left, move |event, window, cx| {
            window.focus(&focus_on_press, cx);
            group.update(cx, |group, cx| {
                if event.click_count == 2 {
                    group.swipe.dragging = false;
                    group.set_divider(0.5, cx);
                } else {
                    group.swipe.dragging = true;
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
            if keyed.update(cx, |group, cx| group.divider_key(&key, cx)) {
                cx.stop_propagation();
            }
        })
        .on_a11y_action(gpui::AccessibleAction::Increment, move |_, _, cx| {
            stepped.update(cx, |group, cx| group.divider_key("right", cx));
        })
        .on_a11y_action(gpui::AccessibleAction::Decrement, move |_, _, cx| {
            decremented.update(cx, |group, cx| group.divider_key("left", cx));
        })
}

impl gpui::RenderOnce for SwipeViewport {
    fn render(self, window: &mut Window, cx: &mut App) -> impl IntoElement {
        let Self {
            group,
            old,
            new,
            theme,
        } = self;
        let divider = group.read(cx).swipe.divider;
        let scaled_px = gitcomet_ui_kit::ui_scale::scaler(
            gitcomet_ui_kit::ui_scale::UiScale::current(cx).percent(),
        );
        div()
            .id("image_swipe")
            .debug_selector(|| "image_swipe".into())
            .relative()
            .size_full()
            .min_w(px(0.0))
            .min_h(px(0.0))
            .overflow_hidden()
            .child(Layer {
                group: group.clone(),
                side: new,
                theme,
                span: Span::After(divider),
            })
            .child(div().absolute().top_0().left_0().size_full().child(Layer {
                group: group.clone(),
                side: old,
                theme,
                span: Span::Before(divider),
            }))
            .child(tag(OLD_LABEL, false, theme, scaled_px))
            .child(tag(NEW_LABEL, true, theme, scaled_px))
            .child(
                div()
                    .absolute()
                    .top_0()
                    .bottom_0()
                    .left(relative(divider))
                    .w(px(0.0))
                    .child(handle(group.clone(), window, theme, scaled_px, cx)),
            )
            .child(tracker(group))
    }
}

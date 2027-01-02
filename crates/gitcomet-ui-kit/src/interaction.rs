//! Interaction policy for discrete controls. Geometry and content belong to
//! their component; pointer feedback, persistent state and focus cues live here.
use crate::theme::{AppTheme, composite_over, with_alpha};
use crate::tooltip::GitCometTooltipExt as _;
use gpui::prelude::*;
use gpui::{
    BoxShadow, CursorStyle, Div, Refineable, Rgba, SharedString, Stateful, StyleRefinement, point,
    px,
};

pub const REMOVE_BUTTON_HOVER_ALPHA: f32 = 0.18;
pub const REMOVE_BUTTON_PRESSED_ALPHA: f32 = 0.26;

#[derive(Clone, Copy, Debug, Default, Eq, PartialEq)]
pub enum InteractionFeedback {
    #[default]
    Resting,
    Hovered,
    Pressed,
}

/// Ordinary actions activate on a completed click (including Enter/Space).
/// Composite rows leave focus management to their owner; suggestions preserve
/// input focus until activation. Nested actions also consume the press so that
/// the enclosing row cannot act on it. Tab can focus them for keyboard use.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum ControlActivation {
    Action,
    Nested,
    /// A leaf control whose renderer already configured its focus handle.
    ManagedFocus,
    Composite,
    PreserveFocus,
}

/// What a click on a row with a double-click action asks for. A triple click
/// reports a second click and then a third; the third asks for nothing, so
/// the double-click action runs once.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum RowClick {
    Single,
    Double,
}

impl RowClick {
    /// `None` for a click that is not a standard one, and for a third click
    /// and beyond. Keyboard activation is a single click.
    pub fn from_event(event: &gpui::ClickEvent) -> Option<Self> {
        if !event.standard_click() {
            return None;
        }
        match event.click_count() {
            1 => Some(Self::Single),
            2 => Some(Self::Double),
            _ => None,
        }
    }
}

#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct InteractionState {
    selected: Option<Rgba>,
    open: bool,
    busy: bool,
    disabled: bool,
}

impl InteractionState {
    pub fn selected(mut self, selected: bool, background: Rgba) -> Self {
        self.selected = selected.then_some(background);
        self
    }

    pub fn open(mut self, open: bool) -> Self {
        self.open = open;
        self
    }

    pub fn busy(mut self, busy: bool) -> Self {
        self.busy = busy;
        self
    }

    pub fn disabled(mut self, disabled: bool) -> Self {
        self.disabled = disabled;
        self
    }
}

/// Keyboard focus and light-theme selection share this ring, in different
/// widths and theme colors. An inset shadow preserves geometry and split edges.
pub fn inset_outline(color: Rgba, width: f32) -> BoxShadow {
    BoxShadow {
        color: color.into(),
        offset: point(px(0.0), px(0.0)),
        blur_radius: px(0.0),
        spread_radius: px(width),
        inset: true,
    }
}

pub fn interaction_outline(color: Rgba) -> BoxShadow {
    inset_outline(color, 1.0)
}

/// A border paints over its element's inset shadows, so a ring only as wide
/// as the border is invisible. Two pixels leaves one inside any border.
pub const FOCUS_RING_WIDTH_PX: f32 = 2.0;

pub fn focus_outline(color: Rgba) -> BoxShadow {
    inset_outline(color, FOCUS_RING_WIDTH_PX)
}

pub fn control_open_background(theme: AppTheme) -> Rgba {
    with_alpha(
        theme.colors.accent.foreground,
        if theme.is_dark { 0.26 } else { 0.20 },
    )
}

#[derive(Clone)]
pub struct InteractionStyle {
    theme: AppTheme,
    resting: Option<Rgba>,
    persistent: Rgba,
    hover: StyleRefinement,
    pressed: StyleRefinement,
    focus: StyleRefinement,
    focus_ring: BoxShadow,
    pointer_feedback: bool,
    hover_feedback: bool,
    selection_outline: bool,
    dim_when_disabled: bool,
}

impl InteractionStyle {
    pub fn new(theme: AppTheme) -> Self {
        Self {
            theme,
            resting: None,
            persistent: theme.active_overlay(),
            hover: StyleRefinement::default().bg(theme.hover_overlay()),
            pressed: StyleRefinement::default().bg(theme.active_overlay()),
            focus: StyleRefinement::default(),
            focus_ring: focus_outline(theme.colors.interaction.focus_ring),
            pointer_feedback: true,
            hover_feedback: true,
            selection_outline: true,
            dim_when_disabled: false,
        }
    }

    pub fn accent(theme: AppTheme) -> Self {
        Self::new(theme).persistent_background(control_open_background(theme))
    }

    /// Compact selectors in table and diff headers share a quieter hover.
    pub fn header(theme: AppTheme) -> Self {
        Self::new(theme)
            .persistent_background(theme.colors.interaction.pressed_background)
            .hover(
                StyleRefinement::default()
                    .bg(with_alpha(theme.colors.interaction.hover_background, 0.55)),
            )
            .pressed(StyleRefinement::default().bg(theme.colors.interaction.pressed_background))
    }

    /// Links are bare text, often unpadded: a wider ring would sit on the glyphs.
    pub fn link(theme: AppTheme) -> Self {
        Self::new(theme)
            .hover(StyleRefinement::default().text_color(theme.colors.accent.foreground))
            .pressed(StyleRefinement::default().text_color(theme.colors.accent.foreground))
            .focus_ring(interaction_outline(theme.colors.interaction.focus_ring))
    }

    pub fn destructive(theme: AppTheme) -> Self {
        Self::tinted(theme, theme.colors.status.danger.foreground)
    }

    /// Semantic actions (remove, stage, unstage) differ in hue, while their
    /// pointer feedback follows the same intensity and precedence.
    pub fn tinted(theme: AppTheme, color: Rgba) -> Self {
        Self::new(theme)
            .hover(StyleRefinement::default().bg(with_alpha(color, REMOVE_BUTTON_HOVER_ALPHA)))
            .pressed(StyleRefinement::default().bg(with_alpha(color, REMOVE_BUTTON_PRESSED_ALPHA)))
    }

    /// Menus in both the input kit and application views use this profile.
    /// Their host owns arrow-key navigation and selection.
    pub fn menu(theme: AppTheme) -> Self {
        Self::new(theme).selection_outline(false)
    }

    /// Resolve solid fills for custom-painted controls and their opaque
    /// decorations using the very same precedence as `apply`.
    pub fn fill(&self, state: InteractionState, feedback: InteractionFeedback) -> Option<Rgba> {
        if let Some(persistent) = self.persistent_fill(state) {
            return Some(persistent);
        }
        let feedback = if state.disabled || !self.pointer_feedback {
            InteractionFeedback::Resting
        } else {
            feedback
        };
        let resting = self.resting.map(|fill| self.color(fill, state));
        let refinement = match feedback {
            InteractionFeedback::Resting => return resting,
            InteractionFeedback::Hovered => &self.hover,
            InteractionFeedback::Pressed => &self.pressed,
        };
        refinement
            .background
            .as_ref()
            .and_then(|fill| fill.color())
            .and_then(|background| background.as_solid())
            .map(|color| color.into())
            .or(resting)
    }

    pub fn resolved_background(
        &self,
        surface: Rgba,
        state: InteractionState,
        feedback: InteractionFeedback,
    ) -> Rgba {
        self.fill(state, feedback)
            .map_or(surface, |fill| composite_over(surface, fill))
    }

    /// Flatten fills onto an opaque backing, for label masks and tinted rows.
    /// Geometry and text/border refinements are retained.
    pub fn on_surface(mut self, surface: Rgba) -> Self {
        assert!(
            surface.a >= 1.0,
            "on_surface requires an opaque backing; use unflattened overlays for transparent controls"
        );
        self.resting = Some(
            self.resting
                .map_or(surface, |fill| composite_over(surface, fill)),
        );
        self.persistent = composite_over(surface, self.persistent);
        for style in [&mut self.hover, &mut self.pressed, &mut self.focus] {
            if let Some(fill) = style
                .background
                .as_ref()
                .and_then(|fill| fill.color())
                .and_then(|background| background.as_solid())
            {
                style.background = Some(composite_over(surface, fill.into()).into());
            }
        }
        self
    }

    pub fn resting_background(mut self, background: Rgba) -> Self {
        self.resting = Some(background);
        self
    }

    pub fn persistent_background(mut self, background: Rgba) -> Self {
        self.persistent = background;
        self
    }

    pub fn hover(mut self, style: StyleRefinement) -> Self {
        self.hover = style;
        self
    }

    pub fn pressed(mut self, style: StyleRefinement) -> Self {
        self.pressed = style;
        self
    }

    /// Extra style under keyboard focus, beneath the ring. A fill here yields
    /// to a persistent state, as hover's does.
    pub fn focus(mut self, style: StyleRefinement) -> Self {
        self.focus = style;
        self
    }

    /// For a solid fill, where the theme's ring would be the fill's own hue.
    pub fn focus_ring(mut self, ring: BoxShadow) -> Self {
        self.focus_ring = ring;
        self
    }

    pub fn selection_outline(mut self, show: bool) -> Self {
        self.selection_outline = show;
        self
    }

    /// A parent menu may hold a highlight while other items remain actionable.
    /// Suppressing transient feedback must not disable activation or focus.
    pub fn pointer_feedback(mut self, enabled: bool) -> Self {
        self.pointer_feedback = enabled;
        self
    }

    /// Skips only the hover style, so pointer moves don't invalidate rows whose
    /// feedback comes from elsewhere (e.g. a highlighted drop target).
    pub fn hover_feedback(mut self, enabled: bool) -> Self {
        self.hover_feedback = enabled;
        self
    }

    /// A disabled control dims its fills; `color` dims the component's own
    /// text, border and icon colours from the same decision.
    pub fn dim_when_disabled(mut self, dim: bool) -> Self {
        self.dim_when_disabled = dim;
        self
    }

    pub fn persistent_fill(&self, state: InteractionState) -> Option<Rgba> {
        let fill = if state.open || state.busy {
            Some(self.persistent)
        } else {
            state.selected
        };
        fill.map(|fill| self.color(fill, state))
    }

    pub fn resting_fill(&self, state: InteractionState) -> Option<Rgba> {
        self.persistent_fill(state)
            .or(self.resting.map(|fill| self.color(fill, state)))
    }

    /// What keyboard focus adds to the control's resting style.
    pub fn focus_refinement(&self, state: InteractionState) -> StyleRefinement {
        let mut focus = self.focus.clone();
        if self.persistent_fill(state).is_some() {
            focus.background = None;
        }
        focus.shadow(vec![self.focus_ring.clone()])
    }

    pub fn dims(&self, state: InteractionState) -> bool {
        state.disabled && self.dim_when_disabled
    }

    pub fn color(&self, color: Rgba, state: InteractionState) -> Rgba {
        self.theme.disabled_color_if(self.dims(state), color)
    }

    pub fn apply(self, mut control: Stateful<Div>, state: InteractionState) -> Stateful<Div> {
        let persistent = self.persistent_fill(state);
        if let Some(background) = self.resting_fill(state) {
            control = control.bg(background);
        }
        if persistent.is_some() && self.selection_outline && !self.theme.is_dark {
            control = control.shadow(vec![interaction_outline(
                self.color(self.theme.colors.interaction.selected_indicator, state),
            )]);
        }
        if state.disabled {
            let control = control
                .aria_disabled(true)
                .tab_stop(false)
                .cursor(CursorStyle::Arrow)
                .on_mouse_down(gpui::MouseButton::Left, |_, window, cx| {
                    window.prevent_default();
                    cx.stop_propagation();
                });
            return gpui::MouseButton::all()
                .into_iter()
                .fold(control, |control, button| {
                    control.on_mouse_up(button, |_, _, cx| cx.stop_propagation())
                });
        }

        let focus = self.focus_refinement(state);
        // GPUI's focus-visible ends when the pointer moves; the kit's lasts
        // until a press.
        control = if crate::window_focus::keyboard_focus_shown() {
            control.focus(move |_| focus)
        } else {
            control.focus_visible(move |_| focus)
        };
        control = control
            .capture_any_mouse_down(|_, window, _| crate::window_focus::pointer_pressed(window))
            .on_mouse_down_out(|_, window, _| crate::window_focus::pointer_pressed(window));
        if !self.pointer_feedback {
            return control.cursor(CursorStyle::Arrow);
        }

        let hover = persistent.map_or(self.hover, |bg| StyleRefinement::default().bg(bg));
        let pressed = persistent.map_or(self.pressed, |bg| StyleRefinement::default().bg(bg));
        control
            .cursor(CursorStyle::PointingHand)
            .when(self.hover_feedback, |control| {
                control.hover(move |mut style| {
                    style.refine(&hover);
                    style
                })
            })
            .active(move |mut style| {
                style.refine(&pressed);
                style
            })
    }
}

pub trait ControlInteractionExt: Sized {
    fn control_interaction(self, style: InteractionStyle, state: InteractionState) -> Self;
    /// [`Self::control_interaction`] for a control with hover help. A reason
    /// disables the control and replaces its tooltip, so the two cannot disagree.
    fn control_interaction_with_help(
        self,
        theme: AppTheme,
        style: InteractionStyle,
        state: InteractionState,
        disabled_reason: Option<SharedString>,
        tooltip: Option<(SharedString, Vec<SharedString>)>,
    ) -> Self;
    fn on_activate(
        self,
        disabled: bool,
        activation: ControlActivation,
        handler: impl Fn(&gpui::ClickEvent, &mut gpui::Window, &mut gpui::App) + 'static,
    ) -> Self;
    /// Menu entries require a completed click on the same entry.
    /// Focus and text selection stay on the surface the menu acts upon.
    fn on_menu_activate(
        self,
        disabled: bool,
        handler: impl Fn(&gpui::ClickEvent, &mut gpui::Window, &mut gpui::App) + 'static,
    ) -> Self;
}

impl ControlInteractionExt for Stateful<Div> {
    fn control_interaction(self, style: InteractionStyle, state: InteractionState) -> Self {
        style.apply(self, state)
    }

    fn control_interaction_with_help(
        self,
        theme: AppTheme,
        style: InteractionStyle,
        state: InteractionState,
        disabled_reason: Option<SharedString>,
        tooltip: Option<(SharedString, Vec<SharedString>)>,
    ) -> Self {
        style
            .apply(self, state.disabled(disabled_reason.is_some()))
            .gitcomet_control_tooltip(theme, disabled_reason, tooltip)
    }

    fn on_menu_activate(
        self,
        disabled: bool,
        handler: impl Fn(&gpui::ClickEvent, &mut gpui::Window, &mut gpui::App) + 'static,
    ) -> Self {
        if disabled {
            return self;
        }
        let handler = std::rc::Rc::new(handler);
        let primary = handler.clone();
        let control = self.on_any_mouse_down(|_, window, cx| {
            crate::text_selection_owner::preserve(cx);
            window.prevent_default();
            cx.stop_propagation();
        });
        let control = super::click::on_click(
            control,
            gpui::MouseButton::Left,
            move |event, window, cx| primary(event, window, cx),
        );
        super::click::on_click(
            control,
            gpui::MouseButton::Right,
            move |event, window, cx| handler(event, window, cx),
        )
    }

    fn on_activate(
        mut self,
        disabled: bool,
        activation: ControlActivation,
        handler: impl Fn(&gpui::ClickEvent, &mut gpui::Window, &mut gpui::App) + 'static,
    ) -> Self {
        if disabled {
            return self;
        }
        if matches!(
            activation,
            ControlActivation::Action | ControlActivation::Nested
        ) {
            self = self.tab_index(0);
        }
        if activation == ControlActivation::PreserveFocus {
            self = self.on_mouse_down(gpui::MouseButton::Left, |_, window, _| {
                window.prevent_default();
            });
        }
        if activation == ControlActivation::Nested {
            self = self.on_mouse_down(gpui::MouseButton::Left, |_, _, cx| cx.stop_propagation());
        }
        let owns_keyboard = matches!(
            activation,
            ControlActivation::Action | ControlActivation::Nested | ControlActivation::ManagedFocus
        );
        if owns_keyboard {
            // GPUI records its pending keyboard click before these bubble
            // listeners. Consume the key without preventing that default.
            self = self
                .on_key_down(|event, _, cx| {
                    if is_activation_key(&event.keystroke) {
                        cx.stop_propagation();
                    }
                })
                .on_key_up(|event, _, cx| {
                    if is_activation_key(&event.keystroke) {
                        cx.stop_propagation();
                    }
                });
        }
        super::click::on_click(self, gpui::MouseButton::Left, move |event, window, cx| {
            if matches!(event, gpui::ClickEvent::Keyboard(_)) && !owns_keyboard {
                return;
            }
            if activation == ControlActivation::Nested {
                cx.stop_propagation();
            }
            handler(event, window, cx);
        })
    }
}

fn is_activation_key(stroke: &gpui::Keystroke) -> bool {
    !stroke.modifiers.modified() && matches!(stroke.key.as_str(), "enter" | "space")
}

impl<E: gpui::Element + InteractiveElement + ParentElement> crate::hold::HoldExt for Stateful<E> {
    fn on_hold(
        self,
        gesture: &crate::hold::HoldGesture,
        handler: impl Fn(gpui::Point<gpui::Pixels>, &mut gpui::Window, &mut gpui::App) + 'static,
    ) -> impl IntoElement<Element = Self::Element> {
        // GPUI advertises Click only while the finished control accepts it.
        // Omitting the binding on a disabled frame retires an earlier press.
        let mut node = gpui::accesskit::Node::new(gpui::Role::GenericContainer);
        self.write_a11y_info(&mut node);
        if !node.supports_action(gpui::AccessibleAction::Click) {
            return self;
        }
        let action = std::rc::Rc::new(crate::hold::HoldAction::new(gesture, handler));
        let pressed = action.clone();
        self.capture_any_mouse_down(move |event, _, cx| {
            if event.button == gpui::MouseButton::Left {
                pressed.on_press_capture(cx);
            }
        })
        .child(
            gpui::canvas(
                {
                    let action = action.clone();
                    move |bounds, window, _| {
                        action.bind(bounds, window);
                        window.insert_hitbox(bounds, gpui::HitboxBehavior::Normal)
                    }
                },
                move |_, hitbox, window, _| {
                    window.on_mouse_event(
                        move |event: &gpui::MouseMoveEvent, phase, window, cx| {
                            if phase == gpui::DispatchPhase::Capture
                                && (!hitbox.is_hovered(window)
                                    || !hitbox.bounds.contains(&event.position))
                            {
                                crate::click::HoldPress::leave(&action, window, cx);
                            }
                        },
                    );
                    window.on_mouse_event(move |event: &gpui::MouseUpEvent, phase, window, cx| {
                        if phase == gpui::DispatchPhase::Capture {
                            crate::click::HoldPress::other_button_released(event, window, cx);
                        }
                    });
                },
            )
            .absolute()
            .inset_0(),
        )
    }
}

#[cfg(test)]
#[path = "interaction_tests.rs"]
mod tests;

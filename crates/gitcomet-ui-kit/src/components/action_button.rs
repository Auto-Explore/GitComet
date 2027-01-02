//! Data-driven actions shared by built-in and contributed toolbars.

use super::split_button::filled_action_frame_border;
use super::{BarButton, ButtonStyle, filled_action_frame, keystrokes_display};
use crate::{theme::AppTheme, ui_scale::UiScale};
use gpui::prelude::*;
use gpui::{AnyElement, App, SharedString, div, px};
use std::rc::Rc;

pub type ActionRun<C> = Rc<dyn Fn(C, &mut App)>;
/// Why the action cannot run for this context, or `None` when it can.
pub type ActionAvailability<C> = Rc<dyn Fn(&C) -> Option<SharedString>>;

#[derive(Clone, Copy, Debug, Default, Eq, PartialEq)]
#[non_exhaustive]
pub enum ActionButtonStyle {
    #[default]
    Default,
    Primary,
    /// A neutral frame and an accent icon, like the Commit button.
    Framed,
}

/// An action and its presentation. The owner supplies the invocation context
/// when rendering: a selected item, a line range, or any other plain value.
/// Availability uses the same context as invocation, and every way to
/// disable the action carries the reason its tooltip shows. Callbacks run after the
/// current update so they can safely update the view that owns the toolbar.
#[derive(Clone)]
#[non_exhaustive]
pub struct ActionButton<C> {
    pub id: SharedString,
    pub label: SharedString,
    pub icon: Option<SharedString>,
    /// GPUI keystroke syntax, for display. The owner registers the binding.
    pub shortcut: Option<SharedString>,
    pub tooltip: Option<SharedString>,
    pub disabled_reason: Option<SharedString>,
    pub style: ActionButtonStyle,
    pub available: Option<ActionAvailability<C>>,
    pub run: ActionRun<C>,
}

impl<C> ActionButton<C> {
    pub fn new(
        id: impl Into<SharedString>,
        label: impl Into<SharedString>,
        run: impl Fn(C, &mut App) + 'static,
    ) -> Self {
        Self {
            id: id.into(),
            label: label.into(),
            icon: None,
            shortcut: None,
            tooltip: None,
            disabled_reason: None,
            style: ActionButtonStyle::Default,
            available: None,
            run: Rc::new(run),
        }
    }

    pub fn with_icon(mut self, icon: impl Into<SharedString>) -> Self {
        self.icon = Some(icon.into());
        self
    }

    pub fn with_shortcut(mut self, keystrokes: impl Into<SharedString>) -> Self {
        self.shortcut = Some(keystrokes.into());
        self
    }

    pub fn with_tooltip(mut self, tooltip: impl Into<SharedString>) -> Self {
        self.tooltip = Some(tooltip.into());
        self
    }

    pub fn primary(mut self) -> Self {
        self.style = ActionButtonStyle::Primary;
        self
    }

    pub fn framed(mut self) -> Self {
        self.style = ActionButtonStyle::Framed;
        self
    }

    pub fn disabled_reason(mut self, reason: Option<impl Into<SharedString>>) -> Self {
        self.disabled_reason = reason.map(Into::into);
        debug_assert!(
            self.disabled_reason
                .as_ref()
                .is_none_or(|reason| !reason.trim().is_empty()),
            "a disabled action needs a reason to show"
        );
        self
    }

    /// Enables the action only for contexts `available` accepts; `reason`
    /// tells the user what the others are missing.
    pub fn enabled_when(
        mut self,
        available: impl Fn(&C) -> bool + 'static,
        reason: impl Into<SharedString>,
    ) -> Self {
        let reason = reason.into();
        debug_assert!(
            !reason.trim().is_empty(),
            "a disabled action needs a reason to show"
        );
        self.available = Some(Rc::new(move |context| {
            (!available(context)).then(|| reason.clone())
        }));
        self
    }

    pub fn disabled_reason_for(&self, context: &C) -> Option<SharedString> {
        self.disabled_reason
            .clone()
            .or_else(|| self.available.as_ref()?(context))
    }
}

impl<C: Clone + 'static> ActionButton<C> {
    /// `id` identifies this mounting of the action (including its debug
    /// selector), so the same action can appear in several toolbars.
    pub fn render(
        &self,
        id: impl Into<SharedString>,
        context: C,
        theme: AppTheme,
        scale: UiScale,
    ) -> AnyElement {
        let id = id.into();
        let disabled_reason = self.disabled_reason_for(&context);
        let disabled = disabled_reason.is_some();
        let shortcut = self.shortcut.as_deref().map(keystrokes_display);
        let frame_selector = format!("{id}_frame");
        let mut button = BarButton::new(id, self.label.clone())
            .primary(self.style != ActionButtonStyle::Default)
            .disabled_reason(disabled_reason);
        if let Some(icon) = &self.icon {
            button = button.icon(icon.clone());
        }
        if let Some(shortcut) = &shortcut {
            button = button.shortcut(shortcut.clone());
        }
        let run = Rc::clone(&self.run);
        let button = button.into_button(theme, scale);
        let button = if self.style == ActionButtonStyle::Framed {
            button.style(ButtonStyle::Subtle)
        } else {
            button
        };
        let button = button
            .tooltip_keyed(
                self.tooltip.clone().unwrap_or_else(|| self.label.clone()),
                shortcut.into_iter().map(SharedString::from).collect(),
            )
            .on_click_handler(theme, scale, move |_, _, cx| {
                let run = Rc::clone(&run);
                let context = context.clone();
                cx.defer(move |cx| run(context, cx));
            })
            .into_any_element();
        if self.style == ActionButtonStyle::Framed {
            // The frame dims with the button, or a disabled action still reads as live.
            filled_action_frame(theme, scale)
                .border_color(theme.disabled_color_if(disabled, filled_action_frame_border(theme)))
                .debug_selector(move || frame_selector)
                .child(
                    div()
                        .flex()
                        .items_center()
                        .h_full()
                        .rounded(px(theme.radii.control))
                        .bg(theme.disabled_color_if(disabled, theme.colors.surface.raised))
                        .overflow_hidden()
                        .child(button),
                )
                .into_any_element()
        } else {
            button
        }
    }
}

impl<C> std::fmt::Debug for ActionButton<C> {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("ActionButton")
            .field("id", &self.id)
            .field("label", &self.label)
            .field("icon", &self.icon)
            .field("shortcut", &self.shortcut)
            .field("tooltip", &self.tooltip)
            .field("disabled_reason", &self.disabled_reason)
            .field("style", &self.style)
            .finish_non_exhaustive()
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::test_support::{TestWindows as _, VisualTestContext};
    use crate::test_support::{
        assert_color_close, color_close, painted_control_quads, painted_fills_inside, redraw,
        solid_color,
    };
    use gpui::{Context, Render, TestAppContext, Window};

    struct FramedPair(AppTheme, Rc<std::cell::Cell<usize>>);

    impl Render for FramedPair {
        fn render(&mut self, _: &mut Window, _: &mut Context<Self>) -> impl IntoElement {
            let action = |enabled: bool| {
                let runs = self.1.clone();
                ActionButton::new("save", "Save", move |(), _| runs.set(runs.get() + 1))
                    .framed()
                    .disabled_reason((!enabled).then_some("There are no edits to save."))
            };
            let scale = UiScale::from_percent(100);
            div()
                .flex()
                .child(action(true).render("on", (), self.0, scale))
                .child(action(false).render("off", (), self.0, scale))
        }
    }

    #[test]
    fn a_disabled_action_reports_its_static_reason_before_its_context_reason() {
        let action = || {
            ActionButton::new("note", "Note", |_: Option<u8>, _| {})
                .enabled_when(Option::is_some, "Select a line first.")
        };
        assert_eq!(action().disabled_reason_for(&Some(1)), None);
        assert_eq!(
            action().disabled_reason_for(&None).as_deref(),
            Some("Select a line first.")
        );
        let locked = action().disabled_reason(Some("The file is read-only."));
        for context in [None, Some(1)] {
            assert_eq!(
                locked.disabled_reason_for(&context).as_deref(),
                Some("The file is read-only.")
            );
        }
    }

    #[gpui::test]
    fn only_enabled_actions_run_on_click(cx: &mut TestAppContext) {
        let runs = Rc::new(std::cell::Cell::new(0));
        let (_, cx) = cx.open_view(|_, _| FramedPair(AppTheme::gitcomet_dark(), runs.clone()));
        redraw(cx);
        for (id, expected) in [("off", 0), ("on", 1), ("off", 1)] {
            let center = cx.debug_bounds(id).unwrap().center();
            cx.simulate_click(center, Default::default());
            cx.run_until_parked();
            assert_eq!(runs.get(), expected, "clicked {id}");
        }
    }

    #[gpui::test]
    fn disabled_framed_action_replaces_its_normal_tooltip(cx: &mut TestAppContext) {
        use crate::test_support::hover_tooltip;

        let (_view, cx) =
            cx.open_view(|_, _| FramedPair(AppTheme::gitcomet_light(), Default::default()));
        redraw(cx);
        assert_eq!(
            hover_tooltip(cx, "off").as_deref(),
            Some("There are no edits to save.")
        );
        assert_eq!(hover_tooltip(cx, "on").as_deref(), Some("Save"));
    }

    #[gpui::test]
    fn a_disabled_framed_action_dims_its_frame_and_fill(cx: &mut TestAppContext) {
        for theme in [
            AppTheme::from_key(crate::theme::DEFAULT_DARK_THEME_KEY).unwrap(),
            AppTheme::gitcomet_light(),
        ] {
            let (_view, cx) = cx.open_view(move |_, _| FramedPair(theme, Default::default()));
            redraw(cx);
            let border = |cx: &mut VisualTestContext, selector| {
                painted_control_quads(cx, selector)
                    .first()
                    .and_then(|(_, border)| solid_color(border))
            };
            let enabled = border(cx, "on_frame");
            assert!(enabled.is_some());
            assert_color_close(
                border(cx, "off_frame"),
                enabled.map(|color| theme.disabled_color(color)),
            );

            let raised = theme.colors.surface.raised;
            let has =
                |fills: &[gpui::Rgba], color| fills.iter().any(|fill| color_close(*fill, color));
            let enabled = painted_fills_inside(cx, "on_frame");
            let disabled = painted_fills_inside(cx, "off_frame");
            assert!(has(&enabled, raised), "{enabled:?}");
            assert!(has(&disabled, theme.disabled_color(raised)), "{disabled:?}");
            assert!(!has(&disabled, raised), "{disabled:?}");
        }
    }
}

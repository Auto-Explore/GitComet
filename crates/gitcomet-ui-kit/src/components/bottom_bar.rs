//! The pieces of a diff's bottom bar: the row itself, the arrow buttons that
//! step through files (and, in the header, through changes), and labelled
//! buttons that show their shortcut as keycaps. Shared so every bar, the
//! host's and an extension's own, looks the same.

use super::{Button, ButtonSlot, ButtonStyle};
use crate::icons::svg_icon;
use crate::theme::AppTheme;
use crate::ui_scale::UiScale;
use gpui::prelude::*;
use gpui::{Div, SharedString, div};

/// The bar's row: the header's band colour, a quiet rule above, controls
/// centred.
pub fn bottom_bar(theme: AppTheme, scale: UiScale) -> Div {
    div()
        .flex()
        .items_center()
        .gap(scale.px(6.0))
        .px(scale.px(8.0))
        .py(scale.px(3.0))
        .bg(crate::theme::content_header_bg(theme))
        .border_t_1()
        .border_color(theme.colors.stroke.subtle)
}

/// A borderless icon button for stepping: previous/next file in the bar,
/// previous/next change in the header. Disabled at either end. The icon's
/// debug selector is `{id}_icon`.
pub fn nav_arrow_button(
    id: impl Into<SharedString>,
    icon: &'static str,
    theme: AppTheme,
    scale: UiScale,
    disabled_reason: Option<&'static str>,
) -> Button {
    let color = if disabled_reason.is_none() {
        theme.colors.foreground.primary
    } else {
        theme.colors.foreground.disabled
    };
    let id: SharedString = id.into();
    let icon_selector = format!("{id}_icon");
    Button::new(id, "")
        .borderless()
        .style(ButtonStyle::Subtle)
        .start_slot(svg_icon(icon, color, scale.px(14.0)).debug_selector(move || icon_selector))
        .disabled_reason(disabled_reason)
}

/// A labelled bar button: an optional icon, the label, and the shortcut
/// that runs it as compact keycaps. `primary` is the bar's main action.
pub struct BarButton {
    id: SharedString,
    label: SharedString,
    icon: Option<SharedString>,
    shortcut: Option<SharedString>,
    primary: bool,
    disabled_reason: Option<SharedString>,
}

impl BarButton {
    pub fn new(id: impl Into<SharedString>, label: impl Into<SharedString>) -> Self {
        Self {
            id: id.into(),
            label: label.into(),
            icon: None,
            shortcut: None,
            primary: false,
            disabled_reason: None,
        }
    }

    pub fn icon(mut self, path: impl Into<SharedString>) -> Self {
        self.icon = Some(path.into());
        self
    }

    /// As displayed, keys joined by `+` (e.g. "Space", "Ctrl+S").
    pub fn shortcut(mut self, shortcut: impl Into<SharedString>) -> Self {
        self.shortcut = Some(shortcut.into());
        self
    }

    pub fn primary(mut self, primary: bool) -> Self {
        self.primary = primary;
        self
    }

    pub fn disabled_reason(mut self, reason: Option<SharedString>) -> Self {
        self.disabled_reason = reason;
        self
    }

    /// The button, ready for `on_click` and a tooltip.
    pub fn into_button(self, theme: AppTheme, scale: UiScale) -> Button {
        let text = if self.disabled_reason.is_some() {
            theme.colors.foreground.disabled
        } else if self.primary {
            theme.colors.accent.foreground
        } else {
            theme.colors.foreground.secondary
        };
        let mut button = Button::new(self.id, self.label)
            .style(if self.primary {
                ButtonStyle::Filled
            } else {
                ButtonStyle::Subtle
            })
            .disabled_reason(self.disabled_reason);
        if !self.primary {
            button = button.borderless();
        }
        if let Some(icon) = self.icon {
            button = button.start_slot(svg_icon(icon, text, scale.px(14.0)));
        }
        if let Some(shortcut) = self.shortcut {
            button = button.end_slot(ButtonSlot::keys(shortcut, text, scale));
        }
        button
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use gpui::px;

    struct Bar {
        theme: AppTheme,
    }

    impl gpui::Render for Bar {
        fn render(
            &mut self,
            _: &mut gpui::Window,
            _: &mut gpui::Context<Self>,
        ) -> impl IntoElement {
            div()
                .w(px(300.0))
                .child(bottom_bar(self.theme, UiScale::from_percent(100)).child("1 of 3 files"))
        }
    }

    /// The rule above the bar is the quiet separator, so the edge of the
    /// panel it closes stays the clearer line.
    #[gpui::test]
    fn the_rule_above_the_bar_is_the_quiet_one(cx: &mut gpui::TestAppContext) {
        let theme = AppTheme::gitcomet_dark();
        let (_view, cx) = cx.add_window_view(|_, _| Bar { theme });
        crate::test_support::redraw(cx);
        // A border-only quad is painted as clipped strips of one quad.
        let rules: Vec<gpui::Background> = cx.update(|window, _| {
            window
                .painted_quads()
                .into_iter()
                .filter(|quad| quad.border_widths.top.0 > 0.0)
                .map(|quad| quad.border_color)
                .collect()
        });
        let quiet: gpui::Background = theme.colors.stroke.subtle.into();
        assert!(
            !rules.is_empty() && rules.iter().all(|rule| *rule == quiet),
            "{rules:?}"
        );
    }
}

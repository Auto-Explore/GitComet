//! The checkbox: a box that is clear, ticked, or mixed when it stands for
//! several items that disagree.

use crate::icons::svg_icon;
use crate::interaction::{ControlInteractionExt, InteractionState, InteractionStyle};
use crate::theme::AppTheme;
use crate::ui_scale::UiScale;
use gpui::prelude::*;
use gpui::{Div, SharedString, Stateful, div, px};

const BOX_SIZE_PX: f32 = 16.0;
const MARK_ICON_SIZE_PX: f32 = 12.0;

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum CheckState {
    Clear,
    Mixed,
    Checked,
}

impl From<bool> for CheckState {
    fn from(checked: bool) -> Self {
        if checked { Self::Checked } else { Self::Clear }
    }
}

/// The box alone, for a row that is itself the click target. `id` names its
/// debug selectors: `{id}_box`, and `{id}_check` on the mark inside.
pub fn checkbox_mark(
    id: &SharedString,
    state: CheckState,
    interaction: InteractionState,
    theme: AppTheme,
    scale: UiScale,
) -> Div {
    let style = InteractionStyle::new(theme).dim_when_disabled(true);
    let color = |color| style.color(color, interaction);
    let accent = theme.colors.accent;
    let icon = match state {
        CheckState::Clear => None,
        CheckState::Mixed => Some("icons/minus.svg"),
        CheckState::Checked => Some("icons/check.svg"),
    };
    let box_selector = format!("{id}_box");
    let check_selector = format!("{id}_check");
    div()
        .debug_selector(move || box_selector.clone())
        .size(scale.px(BOX_SIZE_PX))
        .flex_none()
        .flex()
        .items_center()
        .justify_center()
        .rounded(scale.px(theme.radii.control * 0.5))
        .border_1()
        .border_color(color(theme.colors.foreground.secondary))
        .when_some(icon, |mark, icon| {
            mark.border_color(color(accent.solid))
                .bg(color(accent.solid))
                .child(
                    svg_icon(icon, color(accent.on_solid), scale.px(MARK_ICON_SIZE_PX))
                        .debug_selector(move || check_selector.clone()),
                )
        })
}

/// A checkbox that is its own control, with an optional label beside the
/// box. The caller tracks focus and attaches activation; a disabled one is
/// dimmed and takes neither.
pub fn checkbox(
    id: impl Into<SharedString>,
    label: Option<SharedString>,
    state: CheckState,
    disabled: bool,
    theme: AppTheme,
    scale: UiScale,
) -> Stateful<Div> {
    let id = id.into();
    let debug = id.to_string();
    let interaction = InteractionState::default().disabled(disabled);
    let style = InteractionStyle::new(theme).dim_when_disabled(true);
    div()
        .id(id.clone())
        .debug_selector(move || debug.clone())
        .flex_none()
        .max_w_full()
        .min_w(px(0.0))
        .p_1()
        .flex()
        .items_center()
        .gap_2()
        .rounded(px(theme.radii.row))
        .text_size(theme.ui_text(14.0))
        .text_color(style.color(theme.colors.foreground.primary, interaction))
        .control_interaction(style, interaction)
        .child(checkbox_mark(&id, state, interaction, theme, scale))
        .when_some(label, |control, label| {
            control.child(div().min_w(px(0.0)).truncate().child(label))
        })
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::test_support::{TestWindows as _, VisualTestContext};
    use crate::test_support::{assert_color_close, painted_control_quads, redraw, solid_color};

    struct Boxes {
        theme: AppTheme,
    }

    impl gpui::Render for Boxes {
        fn render(
            &mut self,
            _: &mut gpui::Window,
            _: &mut gpui::Context<Self>,
        ) -> impl gpui::IntoElement {
            let scale = UiScale::from_percent(100);
            let theme = self.theme;
            let labelled = |id: &'static str, state, disabled| {
                checkbox(id, Some("Label".into()), state, disabled, theme, scale)
            };
            div()
                .w(px(320.0))
                .flex()
                .flex_col()
                .items_start()
                .child(labelled("clear", CheckState::Clear, false))
                .child(labelled("checked", CheckState::Checked, false))
                .child(labelled("mixed", CheckState::Mixed, false))
                .child(labelled("disabled", CheckState::Checked, true))
                .child(checkbox(
                    "bare",
                    None,
                    CheckState::Clear,
                    false,
                    theme,
                    scale,
                ))
        }
    }

    fn box_fill(cx: &mut VisualTestContext, selector: &'static str) -> Option<gpui::Rgba> {
        painted_control_quads(cx, selector)
            .first()
            .and_then(|(fill, _)| solid_color(fill))
            .filter(|fill| fill.a > 0.0)
    }

    #[gpui::test]
    fn only_a_ticked_or_mixed_box_is_filled_and_a_disabled_one_is_dimmed(
        cx: &mut gpui::TestAppContext,
    ) {
        let theme = AppTheme::gitcomet_dark();
        let (_view, cx) = cx.open_view(|_, _| Boxes { theme });
        redraw(cx);
        let accent = theme.colors.accent.solid;

        assert_eq!(box_fill(cx, "clear_box"), None);
        assert!(cx.debug_bounds("clear_check").is_none());
        assert_color_close(box_fill(cx, "checked_box"), Some(accent));
        assert_color_close(box_fill(cx, "mixed_box"), Some(accent));
        assert!(cx.debug_bounds("mixed_check").is_some());
        assert_color_close(
            box_fill(cx, "disabled_box"),
            Some(theme.disabled_color(accent)),
        );
    }

    #[gpui::test]
    fn a_bare_checkbox_is_no_wider_than_its_box_and_padding(cx: &mut gpui::TestAppContext) {
        let theme = AppTheme::gitcomet_dark();
        let (_view, cx) = cx.open_view(|_, _| Boxes { theme });
        redraw(cx);
        let bare = cx.debug_bounds("bare").unwrap().size.width;
        let labelled = cx.debug_bounds("clear").unwrap().size.width;
        assert_eq!(bare, px(BOX_SIZE_PX + 8.0));
        assert!(labelled > bare);
    }
}

//! Shared shell of the whole-file resolvers. Each caller owns its choices
//! and the layout within the content panel.
use super::AppTheme;
use gpui::{AnyElement, Div, FontWeight, SharedString, div, prelude::*, px};

pub(super) struct ConflictFrame {
    pub theme: AppTheme,
    pub title: SharedString,
}

impl ConflictFrame {
    pub fn render(
        self,
        id: &'static str,
        actions: Div,
        content: impl FnOnce(Div) -> Div,
    ) -> AnyElement {
        let theme = self.theme;
        let heading = div()
            .text_size(theme.ui_text(14.0))
            .font_weight(FontWeight::BOLD)
            .text_color(theme.colors.foreground.primary)
            .child(self.title);
        let panel = div()
            .flex_1()
            .min_h(px(0.0))
            .border_1()
            .border_color(theme.colors.stroke.default)
            .rounded(px(theme.radii.row))
            .overflow_hidden()
            .flex()
            .flex_col()
            .bg(theme.colors.surface.canvas);

        div()
            .id(id)
            .debug_selector(move || id.to_string())
            .flex()
            .flex_col()
            .w_full()
            .h_full()
            .min_h(px(0.0))
            .overflow_hidden()
            .px_2()
            .py_2()
            .gap_2()
            .child(div().flex().items_center().gap_2().child(heading))
            .child(content(panel).child(actions))
            .into_any_element()
    }
}

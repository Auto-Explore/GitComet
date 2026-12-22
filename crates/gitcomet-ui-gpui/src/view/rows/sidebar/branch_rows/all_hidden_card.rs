//! The dashed card the list shows when every section is hidden: what
//! happened and the way back, as one row two lines tall under one outline.

use super::*;

const CARD_TOP_GAP_PX: f32 = 8.0;

impl SidebarPaneView {
    pub(super) fn sidebar_all_hidden_card_row(
        ctx: &SidebarRowContext,
        ix: usize,
        cx: &mut gpui::Context<Self>,
    ) -> AnyElement {
        let theme = ctx.theme;
        let row_height = ctx.row_height();
        let line = || div().w_full().flex().items_center();

        let title_line = line()
            .flex_1()
            .min_h(px(0.0))
            .gap(ctx.gap())
            .child(ctx.tree_icon_slot("icons/eye_off.svg", ctx.icon_primary, BRANCH_TREE_ICON_PX))
            .child(
                div()
                    .min_w(px(0.0))
                    .line_clamp(1)
                    .whitespace_nowrap()
                    .font_weight(FontWeight::MEDIUM)
                    .text_color(theme.colors.foreground.primary)
                    .child("Every section is hidden"),
            );
        // The outline's bottom edge sits inside the last slot.
        let action_line = line().h(row_height - px(1.0)).child(
            components::Button::new(
                format!("all_sections_hidden_settings_{ix}"),
                "Sidebar settings",
            )
            .start_slot(ctx.svg_icon("icons/cog.svg", theme.colors.foreground.primary, 12.0))
            .on_click(theme, cx, |_this, _e, _window, cx| {
                cx.defer(crate::view::settings_window::open_settings_window_to_sidebar);
            })
            .w_full(),
        );

        div()
            .id(("all_sections_hidden_card", ix))
            .debug_selector(move || format!("all_sections_hidden_card_{ix}"))
            .size_full()
            .px(ctx.px(ctx.content_inset + BRANCH_TREE_BASE_PAD_PX))
            // Air above the card's outline.
            .pt(ctx.px(CARD_TOP_GAP_PX))
            .child(
                div()
                    .size_full()
                    .px_2()
                    .flex()
                    .flex_col()
                    .border_1()
                    .border_dashed()
                    .rounded(ctx.px(6.0))
                    .border_color(theme.colors.stroke.default)
                    .text_size(theme.ui_text(13.0))
                    .text_color(theme.colors.foreground.secondary)
                    .child(title_line)
                    .child(action_line),
            )
            .into_any_element()
    }
}

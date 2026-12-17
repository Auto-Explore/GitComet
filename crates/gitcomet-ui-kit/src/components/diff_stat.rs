use crate::theme::AppTheme;
use crate::ui_scale::UiScale;
use gpui::prelude::*;
use gpui::{Div, div};

/// Plain `+N` / `-N` counters. Each part right-aligns inside a fixed minimum
/// width so consecutive rows line up into two tidy columns instead of a
/// ragged ("waving") edge — the colored text carries the meaning without a
/// chip background.
pub fn diff_stat(theme: AppTheme, scale: impl Into<UiScale>, added: usize, removed: usize) -> Div {
    let scale = scale.into();
    // Fits "+9999"; wider stats simply grow and stay right-aligned.
    let part_min_w = scale.px(30.0);
    let part = |text: String, color: gpui::Rgba| {
        div()
            .min_w(part_min_w)
            .flex()
            .justify_end()
            .text_size(scale.ui_text(12.0))
            .text_color(color)
            .child(text)
    };
    div()
        .flex()
        .items_center()
        .flex_none()
        .gap_1()
        .child(part(
            format!("+{added}"),
            theme.colors.diff.added.foreground,
        ))
        .child(part(
            format!("-{removed}"),
            theme.colors.diff.removed.foreground,
        ))
}

/// [`diff_stat`] for lists where some rows have no counts. Always reserves the
/// two columns: a row that rendered nothing would let its label run wider and
/// drag the shared truncation anchor.
pub fn diff_stat_optional(
    theme: AppTheme,
    scale: impl Into<UiScale>,
    added: Option<u32>,
    removed: Option<u32>,
) -> Div {
    let scale = scale.into();
    let part_min_w = scale.px(30.0);
    let part = |text: String, color: gpui::Rgba| {
        div()
            .min_w(part_min_w)
            .flex()
            .justify_end()
            .text_xs()
            .text_color(color)
            .child(text)
            .whitespace_nowrap()
    };
    div()
        .flex()
        .items_center()
        .flex_none()
        .gap_1()
        .child(part(
            added.map(|n| format!("+{n}")).unwrap_or_default(),
            theme.colors.diff.added.foreground,
        ))
        .child(part(
            removed.map(|n| format!("-{n}")).unwrap_or_default(),
            theme.colors.diff.removed.foreground,
        ))
}

#[cfg(test)]
mod tests {
    use super::*;
    use gpui::{Context, Window, px};

    struct Counts;

    impl Render for Counts {
        fn render(&mut self, _: &mut Window, _: &mut Context<Self>) -> impl IntoElement {
            let theme = AppTheme::gitcomet_dark();
            let scale = UiScale::from_percent(100);
            div().flex().flex_col().items_start().children([
                diff_stat(theme, scale, 0, 0).debug_selector(|| "known".into()),
                diff_stat_optional(theme, scale, None, None).debug_selector(|| "unknown".into()),
                diff_stat_optional(theme, scale, None, Some(0)).debug_selector(|| "partial".into()),
                diff_stat_optional(theme, scale, Some(u32::MAX), None)
                    .debug_selector(|| "wide".into()),
            ])
        }
    }

    #[gpui::test]
    fn missing_counts_reserve_the_same_columns_and_wide_counts_can_grow(
        cx: &mut gpui::TestAppContext,
    ) {
        crate::test_support::use_real_text_backend(cx);
        let (_, cx) = cx.add_window_view(|_, _| Counts);
        crate::test_support::redraw(cx);

        let mut width = |key| cx.debug_bounds(key).unwrap().size.width;
        assert!(width("known") >= px(60.0));
        assert_eq!(width("unknown"), width("known"));
        assert_eq!(width("partial"), width("known"));
        assert!(width("wide") > width("known"));
    }
}

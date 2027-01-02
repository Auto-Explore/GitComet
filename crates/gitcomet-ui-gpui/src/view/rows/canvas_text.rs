//! Text painting for the diff canvas and what is laid out like it.

use super::*;
use gpui::{Bounds, HighlightStyle, Pixels, TextRun, TextStyle, Window};
use palette::IntoColor;
use rustc_hash::FxHasher;
use std::cell::RefCell;
use std::hash::{Hash, Hasher};
use std::ops::Range;
use std::sync::{Arc, OnceLock};

pub(super) type HighlightSpans = Arc<[(Range<usize>, HighlightStyle)]>;

#[derive(Clone, Copy, Debug)]
pub(super) struct LineMetrics {
    pub(super) font_size: Pixels,
    pub(super) line_height: Pixels,
}

pub(super) fn diff_text_style(window: &Window) -> TextStyle {
    let mut style = window.text_style();
    style.font_weight = FontWeight::NORMAL;
    style
}

pub(super) fn line_metrics(window: &Window, theme: AppTheme) -> LineMetrics {
    line_metrics_scaled(window, theme, 1.0)
}

/// Metrics at `extra_scale` times the base diff font size (1.0 = the regular
/// row text; the annotation "when" column uses a slightly smaller scale).
pub(super) fn line_metrics_scaled(
    window: &Window,
    theme: AppTheme,
    extra_scale: f32,
) -> LineMetrics {
    let percent = crate::ui_scale::UiScale::from_window(window).percent();
    let font_size = theme.editor_font_size(percent) * extra_scale;
    let line_height = theme.editor_row_height(percent) * extra_scale;
    LineMetrics {
        font_size,
        line_height,
    }
}

pub(super) fn center_text_y(bounds: Bounds<Pixels>, line_height: Pixels) -> Pixels {
    let extra = (bounds.size.height - line_height).max(px(0.0));
    bounds.top() + extra * 0.5
}

/// Shapes gutter text, keyed on text, metrics, family/weight, and color.
///
/// The caller supplies its own cache so each canvas keeps its cache keys and
/// capacities separate, and the resolved text style (`diff_text_style`),
/// computed once per paint closure: `window.text_style()` re-merges the style
/// stack on every call, which added up across the gutter cells of a frame.
pub(super) fn shaped_gutter_line(
    text: &SharedString,
    color: gpui::Rgba,
    metrics: LineMetrics,
    style: &TextStyle,
    cache: &RefCell<FxLruCache<u64, gpui::ShapedLine>>,
    window: &mut Window,
) -> gpui::ShapedLine {
    let key = {
        let mut hasher = FxHasher::default();
        text.as_ref().hash(&mut hasher);
        metrics.font_size.hash(&mut hasher);
        style.font_family.hash(&mut hasher);
        style.font_weight.hash(&mut hasher);
        color.red.to_bits().hash(&mut hasher);
        color.green.to_bits().hash(&mut hasher);
        color.blue.to_bits().hash(&mut hasher);
        color.alpha.to_bits().hash(&mut hasher);
        hasher.finish()
    };

    let shaped = cache.borrow_mut().get(&key).cloned();
    shaped.unwrap_or_else(|| {
        let mut run = style.to_run(text.len());
        run.color = color.into_color();
        let shaped = window
            .text_system()
            .shape_line(text.clone(), metrics.font_size, &[run]);

        cache.borrow_mut().put(key, shaped.clone());

        shaped
    })
}

pub(super) fn compute_runs(
    text: &str,
    default_style: &TextStyle,
    highlights: &[(Range<usize>, HighlightStyle)],
) -> Vec<TextRun> {
    crate::text_runs::text_runs_for_highlights(text, default_style, highlights)
}

pub(super) fn empty_highlights() -> HighlightSpans {
    static EMPTY: OnceLock<HighlightSpans> = OnceLock::new();
    Arc::clone(EMPTY.get_or_init(|| Arc::from(Vec::new())))
}

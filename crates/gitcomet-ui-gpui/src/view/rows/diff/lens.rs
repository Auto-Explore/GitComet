//! The Diff Lens strip under the split diff (#872): the active row's old line
//! above its new line, each with the styled text and spans its row paints.

use std::ops::Range;

use gpui::prelude::FluentBuilder;
use gpui::{
    AnyElement, Div, InteractiveElement, IntoElement, ParentElement, Pixels, SharedString,
    StatefulInteractiveElement, Styled, Window, div, point, px,
};

use super::super::canvas_text::diff_text_style;
use super::super::diff_canvas;
use super::super::diff_text::*;
use super::file_rows::{SplitSideStyle, cache_file_diff_split_styled_text};
use super::patch_rows::{cache_patch_split_styled_text, cached_patch_split_styled_text};
use crate::theme::AppTheme;
use crate::view::components::{Scrollbar, ScrollbarAxis};
use crate::view::{CachedDiffStyledText, DiffRenderer, DiffTextRegion};
use gitcomet_core::domain::DiffLineKind;
use gitcomet_core::file_diff::FileDiffLineText;

/// Bytes of a streamed (very long) line the lens shows around its first change.
const LENS_STREAMED_WINDOW_BYTES: usize = 8 * 1024;
/// Shown where a streamed line's window starts or ends inside the line.
const LENS_ELLIPSIS: &str = "…";
/// The lens leaves its scroll alone while the first change starts inside this
/// share of the visible width...
const LENS_SCROLL_KEEP_FRACTION: f32 = 0.75;
/// ...and otherwise scrolls it to this share.
const LENS_SCROLL_TARGET_FRACTION: f32 = 0.25;
/// Space above and below the two lines.
const LENS_VERTICAL_PADDING_PX: f32 = 4.0;
/// The rule over the strip, inside its height.
const LENS_TOP_BORDER_PX: f32 = 1.0;
/// Where the `−`/`+` sign sits from the gutter's left edge. The number keeps
/// the rows' right edge, and at the default size a four-digit number still
/// fits beside the sign.
const LENS_SIGN_INSET_PX: f32 = 4.0;

/// Where a lens line's styled text lives, so the strip colours it as its row.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub(in crate::view) enum DiffLensSource {
    FileSplit {
        row_ix: usize,
        region: DiffTextRegion,
    },
    Patch {
        src_ix: usize,
    },
}

/// The row the lens's horizontal scroll was last placed for.
#[derive(Clone, Copy, Debug, Default, Eq, PartialEq)]
pub(in crate::view) enum DiffLensScrollPlacement {
    #[default]
    Unplaced,
    /// The strip had no width to place against yet; it waits one frame.
    AwaitingWidth(Option<DiffLensSource>),
    Placed(Option<DiffLensSource>),
}

/// The lens's preference and its horizontal scroll.
#[derive(Default)]
pub(in crate::view) struct DiffLensState {
    pub(in crate::view) enabled: bool,
    pub(in crate::view) scroll: gpui::ScrollHandle,
    pub(in crate::view) placement: DiffLensScrollPlacement,
}

impl DiffLensState {
    pub(in crate::view) fn new(enabled: bool) -> Self {
        Self {
            enabled,
            ..Self::default()
        }
    }
}

/// One side of the active row.
#[derive(Clone, Debug)]
pub(in crate::view) struct DiffLensLine {
    /// One-based, as the row's gutter shows it.
    pub(in crate::view) line: Option<u32>,
    pub(in crate::view) text: FileDiffLineText,
    /// Exactly the words the row marks.
    pub(in crate::view) marks: RowMarks,
    pub(in crate::view) source: DiffLensSource,
    /// A side the row shows without marks or fill: one that only moved by
    /// layout, or the unchanged side of a Difftastic row.
    pub(in crate::view) unmarked: bool,
}

/// The active row's sides; a pure insertion or deletion has one.
#[derive(Clone, Debug)]
pub(in crate::view) enum DiffLensLines {
    Old(DiffLensLine),
    New(DiffLensLine),
    Both {
        old: DiffLensLine,
        new: DiffLensLine,
    },
}

impl DiffLensLines {
    pub(in crate::view) fn from_sides(
        old: Option<DiffLensLine>,
        new: Option<DiffLensLine>,
    ) -> Option<Self> {
        match (old, new) {
            (Some(old), Some(new)) => Some(Self::Both { old, new }),
            (Some(old), None) => Some(Self::Old(old)),
            (None, Some(new)) => Some(Self::New(new)),
            (None, None) => None,
        }
    }

    fn into_sides(self) -> (Option<DiffLensLine>, Option<DiffLensLine>) {
        match self {
            Self::Old(old) => (Some(old), None),
            Self::New(new) => (None, Some(new)),
            Self::Both { old, new } => (Some(old), Some(new)),
        }
    }
}

/// The strip's measures at the current scale and settings.
#[derive(Clone, Copy)]
struct LensMetrics {
    ui_scale_percent: u32,
    row_height: Pixels,
    padding: Pixels,
    /// The rows' own inset before their text.
    text_inset: Pixels,
    /// The blame column, when the left rows show it, and the line numbers,
    /// when the rows show them: the lens text starts where the row text does.
    gutter_width: Pixels,
    numbered: bool,
}

impl LensMetrics {
    fn height(self) -> Pixels {
        self.row_height * 2.0
            + self.padding * 2.0
            + px(LENS_TOP_BORDER_PX)
            + Scrollbar::gutter(ScrollbarAxis::Horizontal)
    }
}

/// One lens line's fill and the text over it.
struct LensText {
    fill: Div,
    text: Div,
}

/// Builds one lens line's gutter cell and text, colored as its row: an
/// unmarked side wears no fill.
fn lens_cells(
    theme: AppTheme,
    metrics: LensMetrics,
    (kind, sign): (DiffLineKind, &'static str),
    line: Option<&DiffLensLine>,
    styled: Option<CachedDiffStyledText>,
) -> (Div, LensText) {
    let kind = if line.is_some_and(|line| line.unmarked) {
        DiffLineKind::Context
    } else {
        kind
    };
    let (background, foreground, number) = diff_line_colors(theme, kind);
    let present = line.is_some();
    let number_text: SharedString = line
        .and_then(|line| line.line)
        .map(|number| number.to_string().into())
        .unwrap_or_default();
    // The sign has its own slot at the left, so the number ends where the
    // rows' numbers end.
    let gutter = div()
        .h(metrics.row_height)
        .flex_none()
        .w(metrics.gutter_width)
        .flex()
        .items_center()
        .text_color(number)
        .when(metrics.numbered, |cell| {
            cell.pl(diff_canvas::diff_scaled_px(
                LENS_SIGN_INSET_PX,
                metrics.ui_scale_percent,
            ))
            .pr(metrics.text_inset)
            .when(present, |cell| {
                cell.bg(background).child(div().flex_none().child(sign))
            })
            .child(div().flex_1().flex().justify_end().child(number_text))
        });
    let fill = div()
        .h(metrics.row_height)
        .w_full()
        .when(present, |cell| cell.bg(background));
    let text = div()
        .h(metrics.row_height)
        .flex()
        .items_center()
        .pr(metrics.text_inset)
        .whitespace_nowrap()
        .text_color(foreground)
        .when_some(styled, |cell, styled| {
            cell.child(
                gpui::StyledText::new(styled.text.clone())
                    .with_highlights(styled.highlights.iter().cloned()),
            )
        });
    (gutter, LensText { fill, text })
}

/// Where the lens's shared scroll puts a row whose first change starts at
/// `change_x`, for a visible width of `viewport`.
fn lens_scroll_offset(change_x: Option<Pixels>, viewport: Pixels) -> Pixels {
    match change_x {
        Some(x) if viewport > px(0.0) && x > viewport * LENS_SCROLL_KEEP_FRACTION => {
            (x - viewport * LENS_SCROLL_TARGET_FRACTION).max(px(0.0))
        }
        _ => px(0.0),
    }
}

/// A window of a streamed line around its first mark, with its marks
/// shifted into it; rows paint such lines streamed and cache no text for them.
fn streamed_line_window(
    tab_width: usize,
    theme: AppTheme,
    text: &str,
    marks: &RowMarks,
    kind: crate::theme::DiffColorKind,
) -> CachedDiffStyledText {
    let first = marks
        .changed
        .iter()
        .chain(marks.moved.iter())
        .map(|range| range.start)
        .min()
        .unwrap_or(0);
    let mut start = first.saturating_sub(LENS_STREAMED_WINDOW_BYTES / 4);
    while !text.is_char_boundary(start) {
        start -= 1;
    }
    let mut end = start
        .saturating_add(LENS_STREAMED_WINDOW_BYTES)
        .min(text.len());
    while !text.is_char_boundary(end) {
        end -= 1;
    }
    let lead = if start > 0 { LENS_ELLIPSIS } else { "" };
    let tail = if end < text.len() { LENS_ELLIPSIS } else { "" };
    let window = format!("{lead}{}{tail}", &text[start..end]);
    let shift = |ranges: &[Range<usize>]| {
        ranges
            .iter()
            .filter_map(|range| {
                let (from, to) = (range.start.max(start), range.end.min(end));
                (from < to).then(|| from - start + lead.len()..to - start + lead.len())
            })
            .collect::<Vec<_>>()
    };
    build_cached_diff_styled_text_for_request(
        tab_width,
        theme,
        DiffTextBuildRequest {
            text: &window,
            word_ranges: &shift(&marks.changed),
            moved_ranges: &shift(&marks.moved),
            query: "",
            syntax: DiffSyntaxConfig {
                language: None,
                mode: DiffSyntaxMode::HeuristicOnly,
            },
            word_kind: Some(kind),
        },
    )
}

/// Where the first changed span starts in `styled`, as a display offset.
fn first_span_start(styled: &CachedDiffStyledText) -> Option<usize> {
    styled
        .highlights
        .iter()
        .filter(|(_, style)| style.background_color.is_some())
        .map(|(range, _)| range.start)
        .min()
}

impl DiffRenderer {
    /// One lens line's styled text, built and cached exactly as its row's.
    pub(in crate::view) fn diff_lens_styled_text(
        &mut self,
        line: &DiffLensLine,
        kind: crate::theme::DiffColorKind,
        cx: &mut gpui::Context<Self>,
    ) -> CachedDiffStyledText {
        if diff_canvas::is_streamable_diff_text(&line.text) {
            return streamed_line_window(
                self.display_tab_width,
                self.theme,
                line.text.as_ref(),
                &line.marks,
                kind,
            );
        }
        let cached = match line.source {
            DiffLensSource::FileSplit { row_ix, region } => {
                self.ensure_file_diff_side_syntax(region, cx);
                let style = SplitSideStyle::current(self, region);
                self.file_diff_split_cache_key(row_ix, region)
                    .and_then(|key| {
                        cache_file_diff_split_styled_text(
                            self,
                            key,
                            style,
                            &line.text,
                            &line.marks,
                            Some(kind),
                            line.line,
                            cx,
                        );
                        self.diff_text_segments_cache_get(key, style.cache_epoch)
                            .cloned()
                    })
            }
            DiffLensSource::Patch { src_ix } => {
                cache_patch_split_styled_text(
                    self,
                    src_ix,
                    Some(&line.text),
                    &line.marks.changed,
                    Some(kind),
                );
                cached_patch_split_styled_text(self, src_ix).cloned()
            }
        };
        cached.unwrap_or_else(|| {
            build_cached_diff_styled_text_for_request(
                self.display_tab_width,
                self.theme,
                DiffTextBuildRequest {
                    text: line.text.as_ref(),
                    word_ranges: &line.marks.changed,
                    moved_ranges: &line.marks.moved,
                    query: "",
                    syntax: DiffSyntaxConfig {
                        language: None,
                        mode: DiffSyntaxMode::HeuristicOnly,
                    },
                    word_kind: Some(kind),
                },
            )
        })
    }

    /// One lens line's text as the strip shows it: its row's styled text,
    /// with whitespace revealed where the rows reveal it.
    fn diff_lens_line_text(
        &mut self,
        line: &DiffLensLine,
        kind: crate::theme::DiffColorKind,
        cx: &mut gpui::Context<Self>,
    ) -> CachedDiffStyledText {
        let styled = self.diff_lens_styled_text(line, kind, cx);
        if !self.reveal_whitespace_chars {
            return styled;
        }
        whitespace_visible_line_styled_text_for_raw(
            self.display_tab_width,
            &styled,
            line.text.as_ref(),
        )
    }

    /// A new row scrolls its first change into view. A strip that has no
    /// width yet, as on its first frame, places it on the next one.
    fn sync_diff_lens_scroll(
        &mut self,
        row: Option<DiffLensSource>,
        lines: [Option<&CachedDiffStyledText>; 2],
        editor_font_family: &SharedString,
        font_size: Pixels,
        window: &mut Window,
        cx: &mut gpui::Context<Self>,
    ) {
        if self.diff_lens.placement == DiffLensScrollPlacement::Placed(row) {
            return;
        }
        let viewport = self.diff_lens.scroll.bounds().size.width;
        if viewport <= px(0.0)
            && self.diff_lens.placement != DiffLensScrollPlacement::AwaitingWidth(row)
        {
            self.diff_lens.placement = DiffLensScrollPlacement::AwaitingWidth(row);
            let view = cx.entity();
            window.on_next_frame(move |_, cx| view.update(cx, |_, cx| cx.notify()));
            return;
        }
        self.diff_lens.placement = DiffLensScrollPlacement::Placed(row);
        let mut style = diff_text_style(window);
        style.font_family = editor_font_family.clone();
        let change_x = lines
            .into_iter()
            .flatten()
            .filter_map(|styled| {
                let start = first_span_start(styled)?;
                let prefix = styled.text.get(..start)?;
                let run = style.to_run(prefix.len());
                Some(
                    window
                        .text_system()
                        .shape_line(SharedString::from(prefix.to_owned()), font_size, &[run])
                        .width,
                )
            })
            .min();
        self.diff_lens
            .scroll
            .set_offset(point(-lens_scroll_offset(change_x, viewport), px(0.0)));
    }

    /// The lens under the split columns, when it shows.
    pub(in crate::view) fn render_diff_lens(
        &mut self,
        window: &mut Window,
        cx: &mut gpui::Context<Self>,
    ) -> Option<AnyElement> {
        self.diff_lens_visible()
            .then(|| self.render_diff_lens_strip(window, cx))
    }

    /// The strip itself: a gutter of signs and line numbers beside one
    /// horizontally scrolling text area that holds both lines, so they move
    /// together over their fills, with the split columns' scrollbar under it.
    /// A row with no lines keeps the strip's height for a hint.
    pub(in crate::view) fn render_diff_lens_strip(
        &mut self,
        window: &mut Window,
        cx: &mut gpui::Context<Self>,
    ) -> AnyElement {
        let theme = self.row_theme();
        let scale = crate::ui_scale::UiScale::current(cx);
        let ui_scale_percent = scale.percent();
        let annotation_width = if self.annotation_active() {
            self.annotate_column_width_px(ui_scale_percent)
        } else {
            px(0.0)
        };
        let numbers_width = if self.diff_show_line_numbers {
            diff_canvas::diff_gutter_total_width(scale)
        } else {
            px(0.0)
        };
        let metrics = LensMetrics {
            ui_scale_percent,
            row_height: theme.editor_row_height(ui_scale_percent),
            padding: diff_canvas::diff_scaled_px(LENS_VERTICAL_PADDING_PX, ui_scale_percent),
            text_inset: diff_canvas::diff_row_horizontal_padding(ui_scale_percent),
            gutter_width: annotation_width + numbers_width,
            numbered: self.diff_show_line_numbers,
        };
        let font_size = theme.editor_font_size(ui_scale_percent);
        let editor_font_family: SharedString =
            crate::font_preferences::current_editor_font_family(cx).into();

        let (old, new) = self
            .diff_lens()
            .map_or((None, None), DiffLensLines::into_sides);
        let old_styled = old
            .as_ref()
            .map(|line| self.diff_lens_line_text(line, crate::theme::DiffColorKind::Removed, cx));
        let new_styled = new
            .as_ref()
            .map(|line| self.diff_lens_line_text(line, crate::theme::DiffColorKind::Added, cx));
        let row = old.as_ref().or(new.as_ref()).map(|line| line.source);
        self.sync_diff_lens_scroll(
            row,
            [old_styled.as_ref(), new_styled.as_ref()],
            &editor_font_family,
            font_size,
            window,
            cx,
        );

        let strip = div()
            .id("diff_lens")
            .debug_selector(|| "diff_lens".to_string())
            .flex_none()
            .w_full()
            .h(metrics.height())
            .py(metrics.padding)
            .flex()
            .items_start()
            .border_t(px(LENS_TOP_BORDER_PX))
            .border_color(theme.colors.stroke.subtle)
            .bg(theme.colors.editor.background);
        if old.is_none() && new.is_none() {
            return strip
                .px(metrics.text_inset)
                .child(
                    div()
                        .h(metrics.row_height)
                        .flex()
                        .items_center()
                        .text_color(theme.colors.foreground.secondary)
                        .child("Select a changed line to compare its old and new text here."),
                )
                .into_any_element();
        }

        let (old_gutter, old) = lens_cells(
            theme,
            metrics,
            (DiffLineKind::Remove, "−"),
            old.as_ref(),
            old_styled,
        );
        let (new_gutter, new) = lens_cells(
            theme,
            metrics,
            (DiffLineKind::Add, "+"),
            new.as_ref(),
            new_styled,
        );
        strip
            .font_family(editor_font_family)
            .text_size(font_size)
            .child(
                div()
                    .flex_none()
                    .flex()
                    .flex_col()
                    .child(old_gutter)
                    .child(new_gutter),
            )
            .child(self.lens_text_column(theme, metrics, [old, new]))
            .into_any_element()
    }

    /// The two lines over their fills, scrolling together inside the rows'
    /// inset, which stays put, with the scrollbar along the bottom.
    fn lens_text_column(
        &self,
        theme: AppTheme,
        metrics: LensMetrics,
        [old, new]: [LensText; 2],
    ) -> Div {
        let fills = div()
            .absolute()
            .inset_0()
            .flex()
            .flex_col()
            .child(old.fill)
            .child(new.fill);
        // A flex scroller, so its `flex_none` content takes the width of its
        // longest line and gives the scroll room to move.
        let scroller = div()
            .id("diff_lens_text")
            .debug_selector(|| "diff_lens_text".to_string())
            .size_full()
            .flex()
            .overflow_x_scroll()
            .track_scroll(&self.diff_lens.scroll)
            .child(
                div()
                    .flex_none()
                    .min_w_full()
                    .flex()
                    .flex_col()
                    .child(old.text)
                    .child(new.text),
            );
        div()
            .flex_1()
            .min_w(px(0.0))
            .flex()
            .flex_col()
            .child(
                div()
                    .relative()
                    .h(metrics.row_height * 2.0)
                    .child(fills)
                    .child(div().size_full().pl(metrics.text_inset).child(scroller)),
            )
            .child(
                div()
                    .h(Scrollbar::gutter(ScrollbarAxis::Horizontal))
                    .pl(metrics.text_inset)
                    .child(
                        Scrollbar::horizontal(
                            "diff_lens_hscrollbar",
                            self.diff_lens.scroll.clone(),
                        )
                        .always_visible()
                        .render(theme),
                    ),
            )
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_change_near_the_start_keeps_the_lens_at_its_start() {
        assert_eq!(lens_scroll_offset(Some(px(100.0)), px(400.0)), px(0.0));
        assert_eq!(lens_scroll_offset(Some(px(300.0)), px(400.0)), px(0.0));
        assert_eq!(lens_scroll_offset(None, px(400.0)), px(0.0));
    }

    #[test]
    fn a_change_past_the_visible_text_scrolls_it_into_view() {
        assert_eq!(lens_scroll_offset(Some(px(1000.0)), px(400.0)), px(900.0));
        // Before the strip has a width, nothing to scroll against.
        assert_eq!(lens_scroll_offset(Some(px(1000.0)), px(0.0)), px(0.0));
    }

    #[test]
    fn a_streamed_line_shows_a_window_around_its_first_change() {
        let text = format!("{}CHANGED{}", "a".repeat(40_000), "b".repeat(40_000));
        let marks = RowMarks::changed(std::iter::once(40_000..40_007).collect());
        let styled = streamed_line_window(
            4,
            AppTheme::gitcomet_dark(),
            &text,
            &marks,
            crate::theme::DiffColorKind::Added,
        );
        assert!(styled.text.len() <= LENS_STREAMED_WINDOW_BYTES + 2 * LENS_ELLIPSIS.len());
        assert!(styled.text.starts_with(LENS_ELLIPSIS));
        assert!(styled.text.ends_with(LENS_ELLIPSIS));
        let start = first_span_start(&styled).expect("the change keeps its wash");
        assert_eq!(&styled.text[start..start + "CHANGED".len()], "CHANGED");
    }
}

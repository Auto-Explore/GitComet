//! The Diff Lens strip under the split diff (#872): the active row's old line
//! above its new line, each with the styled text and spans its row paints.

use super::super::canvas_text::diff_text_style;
use super::super::diff_canvas;
use super::super::diff_text::*;
use super::super::*;
use super::file_rows::{SplitSideStyle, cache_file_diff_split_styled_text};
use super::patch_rows::{cache_patch_split_styled_text, cached_patch_split_styled_text};
use crate::view::panes::diff::lens::{
    DiffLensLine, DiffLensLines, DiffLensScrollPlacement, DiffLensSource,
};
use gitcomet_core::domain::DiffLineKind;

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
    changed: &[Range<usize>],
    moved: &[Range<usize>],
    kind: crate::theme::DiffColorKind,
) -> CachedDiffStyledText {
    let first = changed
        .iter()
        .chain(moved)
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
            word_ranges: &shift(changed),
            moved_ranges: &shift(moved),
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
                &line.changed,
                &line.moved,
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
                            &line.changed,
                            &line.moved,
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
                    &line.changed,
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
                    word_ranges: &line.changed,
                    moved_ranges: &line.moved,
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
        if self.diff_lens_scroll_placement == DiffLensScrollPlacement::Placed(row) {
            return;
        }
        let viewport = self.diff_lens_scroll.bounds().size.width;
        if viewport <= px(0.0)
            && self.diff_lens_scroll_placement != DiffLensScrollPlacement::AwaitingWidth(row)
        {
            self.diff_lens_scroll_placement = DiffLensScrollPlacement::AwaitingWidth(row);
            let view = cx.entity();
            window.on_next_frame(move |_, cx| view.update(cx, |_, cx| cx.notify()));
            return;
        }
        self.diff_lens_scroll_placement = DiffLensScrollPlacement::Placed(row);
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
        self.diff_lens_scroll
            .set_offset(point(-lens_scroll_offset(change_x, viewport), px(0.0)));
    }

    /// The strip itself: a gutter of signs and line numbers beside one
    /// horizontally scrolling text area that holds both lines, so they move
    /// together. A row with no lines keeps the strip's height for a hint.
    pub(in crate::view) fn render_diff_lens_strip(
        &mut self,
        window: &mut Window,
        cx: &mut gpui::Context<Self>,
    ) -> AnyElement {
        let theme = self.row_theme();
        let scale = crate::ui_scale::UiScale::current(cx);
        let ui_scale_percent = scale.percent();
        let row_height = theme.editor_row_height(ui_scale_percent);
        let font_size = theme.editor_font_size(ui_scale_percent);
        let padding = diff_canvas::diff_scaled_px(LENS_VERTICAL_PADDING_PX, ui_scale_percent);
        let editor_font_family: SharedString =
            crate::font_preferences::current_editor_font_family(cx).into();
        let tab_width = self.display_tab_width;
        let reveal_whitespace_chars = self.reveal_whitespace_chars;

        let (old, new) = match self.diff_lens() {
            None => (None, None),
            Some(DiffLensLines::Old(old)) => (Some(old), None),
            Some(DiffLensLines::New(new)) => (None, Some(new)),
            Some(DiffLensLines::Both { old, new }) => (Some(old), Some(new)),
        };
        let old_styled = old
            .as_ref()
            .map(|line| self.diff_lens_styled_text(line, crate::theme::DiffColorKind::Removed, cx));
        let new_styled = new
            .as_ref()
            .map(|line| self.diff_lens_styled_text(line, crate::theme::DiffColorKind::Added, cx));
        let row = old.as_ref().or(new.as_ref()).map(|line| line.source);
        self.sync_diff_lens_scroll(
            row,
            [old_styled.as_ref(), new_styled.as_ref()],
            &editor_font_family,
            font_size,
            window,
            cx,
        );

        let top_border = px(LENS_TOP_BORDER_PX);
        let strip = div()
            .id("diff_lens")
            .debug_selector(|| "diff_lens".to_string())
            .flex_none()
            .w_full()
            .h(row_height * 2.0 + padding * 2.0 + top_border)
            .py(padding)
            .flex()
            .border_t(top_border)
            .border_color(theme.colors.stroke.subtle)
            .bg(theme.colors.editor.background);
        if old.is_none() && new.is_none() {
            return strip
                .px(diff_canvas::diff_row_horizontal_padding(ui_scale_percent))
                .items_start()
                .child(
                    div()
                        .h(row_height)
                        .flex()
                        .items_center()
                        .text_color(theme.colors.foreground.secondary)
                        .child("Select a changed line to compare its old and new text here."),
                )
                .into_any_element();
        }

        let side = |kind: DiffLineKind,
                    sign: &'static str,
                    line: Option<&DiffLensLine>,
                    styled: Option<CachedDiffStyledText>| {
            let (background, foreground, number) = diff_line_colors(theme, kind);
            let present = line.is_some();
            let number_text: SharedString = line
                .and_then(|line| line.line)
                .map(|number| number.to_string().into())
                .unwrap_or_default();
            // The sign has its own slot at the left, so the number ends where
            // the rows' numbers end.
            let gutter = div()
                .h(row_height)
                .flex()
                .items_center()
                .pl(diff_canvas::diff_scaled_px(
                    LENS_SIGN_INSET_PX,
                    ui_scale_percent,
                ))
                .pr(diff_canvas::diff_row_horizontal_padding(ui_scale_percent))
                .text_color(number)
                .when(present, |cell| {
                    cell.bg(background).child(div().flex_none().child(sign))
                })
                .child(div().flex_1().flex().justify_end().child(number_text));
            let text = div()
                .h(row_height)
                .flex()
                .items_center()
                .px(diff_canvas::diff_row_horizontal_padding(ui_scale_percent))
                .whitespace_nowrap()
                .text_color(foreground)
                .when(present, |cell| cell.bg(background))
                .when_some(styled.zip(line), |cell, (styled, line)| {
                    let styled = if reveal_whitespace_chars {
                        whitespace_visible_line_styled_text_for_raw(
                            tab_width,
                            &styled,
                            line.text.as_ref(),
                        )
                    } else {
                        styled
                    };
                    cell.child(
                        gpui::StyledText::new(styled.text.clone())
                            .with_highlights(styled.highlights.iter().cloned()),
                    )
                });
            (gutter, text)
        };
        let (old_gutter, old_text) = side(DiffLineKind::Remove, "−", old.as_ref(), old_styled);
        let (new_gutter, new_text) = side(DiffLineKind::Add, "+", new.as_ref(), new_styled);

        strip
            .font_family(editor_font_family)
            .text_size(font_size)
            .child(
                div()
                    .flex_none()
                    .w(diff_canvas::diff_gutter_total_width(scale))
                    .flex()
                    .flex_col()
                    .child(old_gutter)
                    .child(new_gutter),
            )
            .child(
                // A flex scroller, so its `flex_none` content takes the width
                // of its longest line and gives the scroll room to move.
                div()
                    .id("diff_lens_text")
                    .debug_selector(|| "diff_lens_text".to_string())
                    .flex_1()
                    .min_w(px(0.0))
                    .flex()
                    .overflow_x_scroll()
                    .track_scroll(&self.diff_lens_scroll)
                    .child(
                        div()
                            .flex_none()
                            .min_w_full()
                            .flex()
                            .flex_col()
                            .child(old_text)
                            .child(new_text),
                    ),
            )
            .into_any_element()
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
        let changed = [40_000..40_007];
        let styled = streamed_line_window(
            4,
            AppTheme::gitcomet_dark(),
            &text,
            &changed,
            &[],
            crate::theme::DiffColorKind::Added,
        );
        assert!(styled.text.len() <= LENS_STREAMED_WINDOW_BYTES + 2 * LENS_ELLIPSIS.len());
        assert!(styled.text.starts_with(LENS_ELLIPSIS));
        assert!(styled.text.ends_with(LENS_ELLIPSIS));
        let start = first_span_start(&styled).expect("the change keeps its wash");
        assert_eq!(&styled.text[start..start + "CHANGED".len()], "CHANGED");
    }
}

use super::super::diff_canvas;
use super::super::diff_text::*;
use super::super::*;
use crate::view::panes::diff::helpers::state::CollapsedDiffExpansionKind;

use super::DiffRowsRenderPass;
use super::DiffSearchOptions;
use super::SplitColumn;
use super::SplitDiffRowsRenderPass;
use gitcomet_core::file_diff::FileDiffLineText;

use super::headers::{CollapsedHunkHeader, DiffHeaders};

use super::lines::{
    ChangeHighlight, DiffRowContent, DiffRowDecor, DiffRowStyle, diff_line_word_kind,
    diff_placeholder_row, line_row, line_word_fills,
};

impl DiffRenderer {
    /// A patch line's text. A row passes no words and fills its changed
    /// words itself; the Diff Lens washes them into the text.
    pub(super) fn styled_patch_line(
        &self,
        text: &FileDiffLineText,
        src_ix: usize,
        word_ranges: &[Range<usize>],
        kind: Option<crate::theme::DiffColorKind>,
    ) -> CachedDiffStyledText {
        if let Some(truncated) = self.truncated_text(text) {
            return truncated;
        }
        build_cached_diff_styled_text_with_source_identity(
            self.display_tab_width,
            self.theme,
            text.as_ref(),
            Some(DiffTextSourceIdentity::from_str(text.as_ref())),
            word_ranges,
            "",
            self.diff_language_for_src_ix.get(src_ix).copied().flatten(),
            self.patch_diff_syntax_mode(),
            kind,
        )
    }

    fn patch_row_style(&self, src_ix: usize) -> (Option<(usize, usize)>, ChangeHighlight) {
        let file = self.patch_file_for_source(src_ix);
        let stat = file
            .filter(|file| file.header == src_ix)
            .map(|file| (file.added, file.removed));
        let highlight = file
            .and_then(|file| file.side)
            .or_else(|| self.one_sided_change_side())
            .map_or(ChangeHighlight::Line, ChangeHighlight::Gutter);
        (stat, highlight)
    }

    /// The fills under a patch line's changed words.
    fn patch_line_word_fills(
        &mut self,
        src_ix: usize,
        text: &FileDiffLineText,
    ) -> Arc<[diff_canvas::DiffWordFill]> {
        self.diff_row_word_fills(src_ix, 0, |pane| {
            pane.ensure_patch_diff_word_highlight_for_src_ix(src_ix);
            let changed = pane
                .diff_word_highlights
                .get(src_ix)
                .and_then(Option::as_deref)
                .unwrap_or_default();
            line_word_fills(
                pane.theme,
                pane.display_tab_width,
                text,
                changed,
                &[],
                diff_line_word_kind(pane.patch_visual_line_kind(src_ix)),
            )
        })
    }
}

// A patch-only comparison has no surrounding text to reveal. Its separators
// still use the same presentation and scroll behavior as a file comparison.
#[allow(clippy::too_many_arguments)]
fn patch_header(
    pane: &mut DiffRenderer,
    headers: &DiffHeaders,
    visible_ix: usize,
    selected: bool,
    src_ix: usize,
    kind: DiffClickKind,
    query: &str,
    options: DiffSearchOptions,
    cx: &mut gpui::Context<DiffRenderer>,
) -> AnyElement {
    let file_stat = pane.patch_row_style(src_ix).0;
    let header = CollapsedHunkHeader::for_row(pane, Some(src_ix));
    let styled = if query.is_empty() {
        None
    } else {
        if pane.diff_text_segments_cache_get(src_ix, 0).is_none() {
            let display = pane.diff_text_line_for_region(visible_ix, headers.region);
            let computed = build_cached_diff_styled_text(
                pane.display_tab_width,
                pane.theme,
                display.as_ref(),
                &[],
                "",
                None,
                pane.patch_diff_syntax_mode(),
                None,
            );
            pane.diff_text_segments_cache_set(src_ix, 0, computed);
        }
        pane.diff_text_segments_cache_get_for_query(src_ix, query, options, 0)
    };
    if kind == DiffClickKind::FileHeader {
        headers.file(visible_ix, selected, file_stat, header.display, styled, cx)
    } else {
        headers.hunk(
            visible_ix,
            selected,
            header,
            styled,
            src_ix,
            CollapsedDiffExpansionKind::None,
            0,
            cx,
        )
    }
}

// A Git patch has one source index per line. The layouts can share the
// styled text and search overlay even when they pair the lines differently.
fn patch_line_text<'a>(
    pane: &'a mut DiffRenderer,
    pass: &DiffRowsRenderPass,
    src_ix: usize,
    text: &FileDiffLineText,
) -> (
    Option<&'a CachedDiffStyledText>,
    Option<diff_canvas::StreamedDiffTextPaintSpec>,
) {
    let streamable = diff_canvas::is_streamable_diff_text(text);
    if streamable || pane.diff_text_segments_cache_get(src_ix, 0).is_none() {
        if streamable {
            let language = pane.diff_language_for_src_ix.get(src_ix).copied().flatten();
            let mode = pane.patch_diff_syntax_mode();
            use diff_canvas::StreamedDiffTextSyntaxSource as Syntax;
            let syntax = language.map_or(Syntax::None, |language| Syntax::Heuristic {
                language,
                mode,
            });
            return (None, Some(pass.streamed_text(text, syntax)));
        }
        let styled = pane.styled_patch_line(text, src_ix, &[], None);
        pane.diff_text_segments_cache_set(src_ix, 0, styled);
    }
    (
        pane.diff_text_segments_cache_get_for_query(src_ix, &pass.query, pass.query_options, 0),
        None,
    )
}

// A raw Git line can appear in either layout. Only aligned text has
// separate left and right sources.
fn patch_source_row(
    this: &mut DiffRenderer,
    pass: &mut DiffRowsRenderPass,
    headers: &DiffHeaders,
    visible_ix: usize,
    src_ix: usize,
    click_kind: DiffClickKind,
    cx: &mut gpui::Context<DiffRenderer>,
) -> AnyElement {
    let selected = this.diff_row_selected(visible_ix);
    if click_kind != DiffClickKind::Line {
        return patch_header(
            this,
            headers,
            visible_ix,
            selected,
            src_ix,
            click_kind,
            &pass.query,
            pass.query_options,
            cx,
        );
    }
    let column = match headers.region {
        DiffTextRegion::Inline => None,
        DiffTextRegion::SplitLeft => Some(SplitColumn::Left),
        DiffTextRegion::SplitRight => Some(SplitColumn::Right),
    };
    let Some(line) = this.patch_diff_row(src_ix) else {
        return diff_placeholder_row(
            ("diff_oob", visible_ix),
            this.theme,
            pass.style.ui_scale_percent,
        );
    };
    let raw = crate::view::diff_utils::diff_content_line_text(&line);
    let visual_kind = this.patch_visual_line_kind(src_ix);
    let highlight = this.patch_row_style(src_ix).1;
    let wrap = this.diff_text_wrap_for_visible_ix(visible_ix);
    let row_tint = this.hosted_row_tint(visible_ix, column.map(SplitColumn::side));
    let word_fills = this.patch_line_word_fills(src_ix, &raw);
    let (styled, streamed_spec) = patch_line_text(this, pass, src_ix, &raw);
    line_row(
        &pass.style,
        visible_ix,
        DiffRowContent::Line {
            column,
            old: line.old_line,
            new: line.new_line,
            kind: visual_kind,
            text: &raw,
        },
        DiffRowDecor {
            tint: row_tint,
            selected,
            highlight,
            word_fills,
            styled,
            streamed_spec,
            wrap,
        },
        pass.blame_ctx.as_mut(),
        cx,
    )
}

pub(super) fn render_patch_diff_rows(
    this: &mut DiffRenderer,
    range: Range<usize>,
    mut pass: DiffRowsRenderPass,
    cx: &mut gpui::Context<DiffRenderer>,
) -> Vec<AnyElement> {
    let headers = DiffHeaders::new(
        this,
        DiffTextRegion::Inline,
        pass.style.min_width,
        pass.style.ui_scale_percent,
    );
    range
        .map(|visible_ix| {
            let Some(src_ix) = this.diff_mapped_ix_for_visible_ix(visible_ix) else {
                return diff_placeholder_row(
                    ("diff_missing", visible_ix),
                    this.theme,
                    pass.style.ui_scale_percent,
                );
            };
            let click_kind = this
                .diff_click_kinds
                .get(src_ix)
                .copied()
                .unwrap_or(DiffClickKind::Line);
            patch_source_row(
                this, &mut pass, &headers, visible_ix, src_ix, click_kind, cx,
            )
        })
        .collect()
}

pub(super) fn render_patch_diff_split_rows(
    this: &mut DiffRenderer,
    range: Range<usize>,
    pass: SplitDiffRowsRenderPass,
    cx: &mut gpui::Context<DiffRenderer>,
) -> Vec<AnyElement> {
    let SplitDiffRowsRenderPass {
        mut common,
        column,
        region,
        id_missing,
        id_oob,
    } = pass;
    let DiffRowStyle {
        min_width,
        ui_scale_percent,
        ..
    } = common.style;

    let theme = this.theme;
    let headers = DiffHeaders::new(this, region, min_width, ui_scale_percent);
    range
        .map(|visible_ix| {
            let Some(row_ix) = this.diff_mapped_ix_for_visible_ix(visible_ix) else {
                return diff_placeholder_row((id_missing, visible_ix), theme, ui_scale_percent);
            };
            let Some(row) = this.patch_diff_split_row(row_ix) else {
                return diff_placeholder_row((id_oob, visible_ix), theme, ui_scale_percent);
            };

            let visual_kind = this.patch_split_visual_row_kind(&row);
            match row {
                PatchSplitRow::Aligned {
                    row,
                    old_src_ix,
                    new_src_ix,
                } => {
                    let src_ix = column.pick(old_src_ix, new_src_ix);
                    let highlight =
                        src_ix.map_or(ChangeHighlight::Line, |ix| this.patch_row_style(ix).1);
                    let row_tint = this.hosted_row_tint(visible_ix, Some(column.side()));
                    let selected = this.diff_row_selected(visible_ix);
                    let wrap = this.diff_text_wrap_for_visible_ix(visible_ix);

                    let line = src_ix.zip(column.text(&row));
                    let word_fills = line.map_or_else(
                        || Arc::from([]),
                        |(ix, text)| this.patch_line_word_fills(ix, text),
                    );
                    let (styled, streamed_spec) = match line {
                        Some((ix, text)) => patch_line_text(this, &common, ix, text),
                        None => (None, None),
                    };
                    line_row(
                        &common.style,
                        visible_ix,
                        DiffRowContent::Split {
                            column,
                            row: &row,
                            kind: visual_kind,
                        },
                        DiffRowDecor {
                            tint: row_tint,
                            selected,
                            highlight,
                            word_fills,
                            styled,
                            streamed_spec,
                            wrap,
                        },
                        common.blame_ctx.as_mut(),
                        cx,
                    )
                }
                PatchSplitRow::Raw { src_ix, click_kind } => patch_source_row(
                    this,
                    &mut common,
                    &headers,
                    visible_ix,
                    src_ix,
                    click_kind,
                    cx,
                ),
            }
        })
        .collect()
}

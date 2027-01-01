use super::super::diff_canvas;
use super::super::diff_text::*;
use super::super::*;
use crate::view::panes::diff::helpers::state::CollapsedDiffVisibleRow;
use gitcomet_core::domain::DiffLineKind;
use gitcomet_core::file_diff::FileDiffLineText;

use super::DiffRowsRenderPass;
use super::SplitDiffRowsRenderPass;
use super::headers::{CollapsedHunkHeader, DiffHeaders};

use super::lines::{
    ChangeHighlight, DiffRowContent, DiffRowDecor, DiffRowStyle, diff_line_word_kind,
    diff_placeholder_row, line_row, line_word_fills,
};

/// Syntax belongs to one source document even when the layout interleaves
/// lines from both sides. Resolve it only for streamed lines and cache misses.
struct FileLineStyle {
    source: DiffTextRegion,
    projected: rows::PreparedDiffSyntaxLine,
    language: Option<DiffSyntaxLanguage>,
}

impl FileLineStyle {
    fn streamed_syntax(&self, pane: &DiffRenderer) -> diff_canvas::StreamedDiffTextSyntaxSource {
        use diff_canvas::StreamedDiffTextSyntaxSource as Syntax;
        match (self.language, self.projected.document) {
            (Some(language), Some(document)) => Syntax::Prepared {
                viewport: gitcomet_syntax::PreparedSyntaxViewportRequest::current(),
                document_text: pane.file_diff_side_document_text(self.source).into(),
                line_starts: if self.source == DiffTextRegion::SplitLeft {
                    Arc::clone(&pane.file_diff_old_line_starts)
                } else {
                    Arc::clone(&pane.file_diff_new_line_starts)
                },
                document,
                language,
                line_ix: self.projected.line_ix,
            },
            (Some(language), None) => Syntax::Heuristic {
                language,
                mode: DiffSyntaxMode::Auto,
            },
            (None, _) => Syntax::None,
        }
    }
}

impl DiffRenderer {
    /// A file line's text. A row passes no marks and fills its changed words
    /// itself; the Diff Lens washes them into the text.
    pub(super) fn styled_file_line(
        &mut self,
        text: &FileDiffLineText,
        prepared_line: PreparedDiffSyntaxLine,
        language: Option<DiffSyntaxLanguage>,
        marks: &RowMarks,
        word_kind: Option<crate::theme::DiffColorKind>,
        cx: &mut gpui::Context<Self>,
    ) -> CachedDiffStyledText {
        if let Some(truncated) = self.truncated_text(text) {
            return truncated;
        }
        let (styled, pending) = build_cached_diff_styled_text_for_prepared_request_nonblocking(
            self.display_tab_width,
            self.theme,
            PreparedDiffTextBuildRequest {
                build: DiffTextBuildRequest {
                    text: text.as_ref(),
                    word_ranges: &marks.changed,
                    moved_ranges: &marks.moved,
                    query: "",
                    syntax: DiffSyntaxConfig {
                        language,
                        mode: DiffSyntaxMode::Auto,
                    },
                    word_kind,
                },
                prepared_line,
            },
        )
        .into_parts();
        if pending {
            self.ensure_prepared_syntax_chunk_poll(cx);
        }
        styled
    }
}

fn file_line_text<'a>(
    pane: &'a mut DiffRenderer,
    pass: &DiffRowsRenderPass,
    text: &FileDiffLineText,
    key: usize,
    epoch: u64,
    prepare: impl FnOnce(&mut DiffRenderer) -> FileLineStyle,
    cx: &mut gpui::Context<DiffRenderer>,
) -> (
    Option<&'a CachedDiffStyledText>,
    Option<diff_canvas::StreamedDiffTextPaintSpec>,
) {
    let streamable = diff_canvas::is_streamable_diff_text(text);
    if streamable || pane.diff_text_segments_cache_get(key, epoch).is_none() {
        let style = prepare(pane);
        if streamable {
            let syntax = style.streamed_syntax(pane);
            return (None, Some(pass.streamed_text(text, syntax)));
        }
        let styled = pane.styled_file_line(
            text,
            style.projected,
            style.language,
            &RowMarks::changed(no_word_ranges()),
            None,
            cx,
        );
        pane.diff_text_segments_cache_set(key, epoch, styled);
    }
    let styled =
        pane.diff_text_segments_cache_get_for_query(key, &pass.query, pass.query_options, epoch);
    debug_assert!(
        styled.is_some(),
        "diff text segment {key} missing after populate"
    );
    (styled, None)
}

// A collapsed file uses the same rows as Full. Only positions that
// do not map to a file row can be separators.
fn separator_or_placeholder(
    pane: &DiffRenderer,
    headers: &DiffHeaders,
    visible_ix: usize,
    selected: bool,
    missing_id: &'static str,
    cx: &mut gpui::Context<DiffRenderer>,
) -> AnyElement {
    if pane.is_collapsed_diff_projection_active()
        && let Some(source) = pane.diff_source_visible_ix_for_visible_ix(visible_ix)
        && let Some(CollapsedDiffVisibleRow::HunkHeader {
            src_ix,
            display_src_ix,
            expansion_kind,
            hidden_rows,
        }) = pane.collapsed_visible_row(source)
    {
        return headers.hunk(
            visible_ix,
            selected,
            CollapsedHunkHeader::for_row(pane, display_src_ix),
            None,
            src_ix,
            expansion_kind,
            hidden_rows,
            cx,
        );
    }
    diff_placeholder_row(
        (missing_id, visible_ix),
        pane.theme,
        ui_scale::UiScale::current(cx).percent(),
    )
}

/// Batch the viewport's lines from the two source documents. Long lines are
/// handled by the individual row painter.
fn prepare_inline_syntax(
    this: &mut DiffRenderer,
    range: Range<usize>,
    language: DiffSyntaxLanguage,
    cx: &mut gpui::Context<DiffRenderer>,
) {
    let tab_width = this.display_tab_width;
    let theme = this.theme;
    struct SyntaxOnlyBatchRow {
        inline_ix: usize,
        cache_epoch: u64,
        line: AnnotatedDiffLine,
        text: gitcomet_core::file_diff::FileDiffLineText,
    }

    let mut syntax_only_rows = Vec::new();
    for visible_ix in range {
        let Some(inline_ix) = this.diff_mapped_ix_for_visible_ix(visible_ix) else {
            continue;
        };
        let Some(row) = this.file_diff_inline_render_data(inline_ix) else {
            continue;
        };
        if diff_canvas::is_streamable_diff_text(&row.text) {
            continue;
        }
        if should_truncate_file_diff_display(&row.text) {
            continue;
        }
        let cache_epoch = this.file_diff_style_cache_epochs.inline_epoch(row.kind);
        if this
            .diff_text_segments_cache_get(inline_ix, cache_epoch)
            .is_some()
        {
            continue;
        }
        if !matches!(
            row.kind,
            DiffLineKind::Add | DiffLineKind::Remove | DiffLineKind::Context
        ) {
            continue;
        }
        let line = AnnotatedDiffLine {
            kind: row.kind,
            text: "".into(),
            old_line: row.old_line,
            new_line: row.new_line,
        };
        syntax_only_rows.push(SyntaxOnlyBatchRow {
            inline_ix,
            cache_epoch,
            line,
            text: row.text,
        });
    }

    if !syntax_only_rows.is_empty() {
        let batch_rows = syntax_only_rows
            .iter()
            .map(|row| InlineDiffSyntaxOnlyRow {
                text: row.text.as_ref(),
                line: &row.line,
            })
            .collect::<Vec<_>>();
        let batched_styles = build_cached_diff_styled_text_for_inline_syntax_only_rows_nonblocking(
            tab_width,
            theme,
            Some(language),
            PreparedDiffSyntaxTextSource {
                document: this.file_diff_split_prepared_syntax_document(DiffTextRegion::SplitLeft),
            },
            PreparedDiffSyntaxTextSource {
                document: this.file_diff_split_prepared_syntax_document(DiffTextRegion::SplitRight),
            },
            batch_rows.as_slice(),
            DiffSyntaxMode::Auto,
        );
        let mut pending_batch = false;
        for (row, prepared) in syntax_only_rows.iter().zip(batched_styles) {
            let (styled, is_pending) = prepared.into_parts();
            pending_batch |= is_pending;
            this.diff_text_segments_cache_set(row.inline_ix, row.cache_epoch, styled);
        }
        if pending_batch {
            this.ensure_prepared_syntax_chunk_poll(cx);
        }
    }
}

pub(super) fn render_file_diff_rows(
    this: &mut DiffRenderer,
    range: Range<usize>,
    mut pass: DiffRowsRenderPass,
    cx: &mut gpui::Context<DiffRenderer>,
) -> Vec<AnyElement> {
    this.ensure_file_diff_side_syntax(DiffTextRegion::SplitLeft, cx);
    this.ensure_file_diff_side_syntax(DiffTextRegion::SplitRight, cx);
    let highlight = ChangeHighlight::file(this);
    let DiffRowStyle {
        theme,
        min_width,
        ui_scale_percent,
        ..
    } = pass.style;
    let language = this.file_diff_cache_language;
    let headers = DiffHeaders::new(this, DiffTextRegion::Inline, min_width, ui_scale_percent);
    if let Some(language) = language {
        prepare_inline_syntax(this, range.clone(), language, cx);
    }

    range
        .map(|visible_ix| {
            let selected = this.diff_row_selected(visible_ix);
            let wrap = this.diff_text_wrap_for_visible_ix(visible_ix);

            let Some(inline_ix) = this.diff_mapped_ix_for_visible_ix(visible_ix) else {
                return separator_or_placeholder(
                    this,
                    &headers,
                    visible_ix,
                    selected,
                    "diff_missing",
                    cx,
                );
            };
            let Some(row) = this.file_diff_inline_render_data(inline_ix) else {
                return diff_placeholder_row(("diff_oob", visible_ix), theme, ui_scale_percent);
            };
            let visual_kind = this.file_diff_inline_visual_kind(inline_ix);
            let row_tint = this.hosted_row_tint(visible_ix, None);
            let epoch = this.file_diff_style_cache_epochs.inline_epoch(row.kind);
            let word_fills = this.diff_row_word_fills(inline_ix, epoch, |pane| {
                let marks = pane.file_diff_inline_marks(inline_ix);
                line_word_fills(
                    theme,
                    pane.display_tab_width,
                    &row.text,
                    &marks.changed,
                    &marks.moved,
                    diff_line_word_kind(visual_kind),
                )
            });
            let (styled, streamed_spec) = file_line_text(
                this,
                &pass,
                &row.text,
                inline_ix,
                epoch,
                |pane| FileLineStyle {
                    source: if row.kind == DiffLineKind::Remove {
                        DiffTextRegion::SplitLeft
                    } else {
                        DiffTextRegion::SplitRight
                    },
                    projected: pane.file_diff_inline_projected_syntax(&AnnotatedDiffLine {
                        kind: row.kind,
                        text: "".into(),
                        old_line: row.old_line,
                        new_line: row.new_line,
                    }),
                    language: match row.kind {
                        DiffLineKind::Add | DiffLineKind::Remove | DiffLineKind::Context => {
                            language
                        }
                        DiffLineKind::Header | DiffLineKind::Hunk => None,
                    },
                },
                cx,
            );
            line_row(
                &pass.style,
                visible_ix,
                DiffRowContent::Line {
                    column: None,
                    old: row.old_line,
                    new: row.new_line,
                    kind: visual_kind,
                    text: &row.text,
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
        })
        .collect()
}

pub(super) fn render_file_diff_split_rows(
    this: &mut DiffRenderer,
    range: Range<usize>,
    pass: SplitDiffRowsRenderPass,
    cx: &mut gpui::Context<DiffRenderer>,
) -> Vec<AnyElement> {
    let highlight = ChangeHighlight::file(this);
    let SplitDiffRowsRenderPass {
        mut common,
        column,
        region,
        id_missing,
        id_oob,
    } = pass;
    let DiffRowStyle {
        theme,
        min_width,
        ui_scale_percent,
        ..
    } = common.style;
    this.ensure_file_diff_side_syntax(region, cx);
    let headers = DiffHeaders::new(this, region, min_width, ui_scale_percent);
    let epoch = this.file_diff_split_style_cache_epoch(region);
    let syntax_document = this.file_diff_split_prepared_syntax_document(region);
    range
        .map(|visible_ix| {
            let selected = this.diff_row_selected(visible_ix);
            let wrap = this.diff_text_wrap_for_visible_ix(visible_ix);

            let Some(row_ix) = this.diff_mapped_ix_for_visible_ix(visible_ix) else {
                return separator_or_placeholder(
                    this, &headers, visible_ix, selected, id_missing, cx,
                );
            };
            let Some(row) = this.file_diff_split_render_data(row_ix) else {
                return diff_placeholder_row((id_oob, visible_ix), theme, ui_scale_percent);
            };
            let visual_kind = this.file_diff_split_visual_kind(row_ix);
            let row_tint = this.hosted_row_tint(visible_ix, Some(column.side()));
            let word_fills = match (
                this.file_diff_split_cache_key(row_ix, region),
                column.text(&row),
            ) {
                (Some(key), Some(text)) => this.diff_row_word_fills(key, epoch, |pane| {
                    let marks = pane.file_diff_split_marks(row_ix, region);
                    line_word_fills(
                        theme,
                        pane.display_tab_width,
                        text,
                        &marks.changed,
                        &marks.moved,
                        diff_line_word_kind(column.line_kind(visual_kind)),
                    )
                }),
                _ => Arc::from([]),
            };
            let (styled, streamed_spec) = match (
                this.file_diff_split_cache_key(row_ix, region),
                column.text(&row),
            ) {
                (Some(key), Some(text)) => file_line_text(
                    this,
                    &common,
                    text,
                    key,
                    epoch,
                    |pane| FileLineStyle {
                        source: region,
                        projected: rows::prepared_diff_syntax_line_for_one_based_line(
                            syntax_document,
                            column.pick(row.old_line, row.new_line),
                        ),
                        language: pane.file_diff_cache_language,
                    },
                    cx,
                ),
                _ => (None, None),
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
        })
        .collect()
}

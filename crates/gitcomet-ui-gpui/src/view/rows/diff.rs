use super::diff_canvas;
use super::diff_text::*;
use super::*;
use crate::view::panes::diff::diff_search::DiffSearchMatcher;
use crate::view::panes::diff::diff_search::DiffSearchOptions;
use crate::view::panes::diff::helpers::state::VersionedCachedDiffStyledText;
use crate::view::panes::diff::helpers::state::versioned_query_cached_diff_styled_text_is_current;
use blame_presentation::BlameRenderCtx;
use lines::DiffRowStyle;

pub(super) mod blame_presentation;
mod file_rows;
mod headers;
mod lens;
mod lines;
pub(in crate::view) use lens::{DiffLensLine, DiffLensLines, DiffLensSource, DiffLensState};
mod patch_rows;

pub(in crate::view) fn whole_file_bar_color(
    theme: AppTheme,
    side: gitcomet_core::domain::DiffPreviewTextSide,
) -> gpui::Rgba {
    use gitcomet_core::domain::DiffPreviewTextSide;
    match side {
        DiffPreviewTextSide::Old => theme.colors.status.danger.foreground,
        DiffPreviewTextSide::New => theme.colors.status.success.foreground,
    }
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub(super) enum SplitColumn {
    Left,
    Right,
}

impl SplitColumn {
    fn pick<T>(self, old: T, new: T) -> T {
        match self {
            Self::Left => old,
            Self::Right => new,
        }
    }

    fn side(self) -> gitcomet_extension_api::DiffLineSide {
        use gitcomet_extension_api::DiffLineSide;
        self.pick(DiffLineSide::Old, DiffLineSide::New)
    }

    fn text(self, row: &FileDiffRow) -> Option<&gitcomet_core::file_diff::FileDiffLineText> {
        self.pick(row.old.as_ref(), row.new.as_ref())
    }
}

struct DiffRowsRenderPass {
    style: DiffRowStyle,
    query: SharedString,
    query_options: DiffSearchOptions,
    query_matcher: Option<Arc<DiffSearchMatcher>>,
    blame_ctx: Option<BlameRenderCtx>,
}

impl DiffRowsRenderPass {
    fn new(
        pane: &mut DiffRenderer,
        region: DiffTextRegion,
        cx: &mut gpui::Context<DiffRenderer>,
    ) -> Self {
        let ui_scale_percent = crate::ui_scale::UiScale::current(cx).percent();
        // Keep the annotation width stable while blame loads. Only the
        // inline view and the left split column need the blame data.
        let primary = region != DiffTextRegion::SplitRight;
        let annotation_width = if primary && pane.annotation_active() {
            pane.annotate_column_width_px(ui_scale_percent)
        } else {
            px(0.0)
        };
        let min_width = pane
            .diff_horizontal_layout_min_width(diff_canvas::horizontal_column(region))
            + annotation_width;
        Self {
            style: DiffRowStyle {
                tab_width: pane.display_tab_width,
                theme: pane.theme,
                ui_scale_percent,
                min_width,
                reveal_whitespace_chars: pane.reveal_whitespace_chars,
                numbers: pane.line_number_cells(region),
                annotation_width,
                line_end_views: pane.has_hosted_line_end_views(),
                annot_hover: pane.blame_annot_hover,
                stage_area: pane.diff_stage_gutter_area(),
                stage_hover: pane.diff_stage_gutter_hover,
            },
            query: pane.diff_search_query_or_empty(),
            query_options: pane.diff_search_options_or_default(),
            query_matcher: pane.diff_search_query_matcher_shared(),
            blame_ctx: if primary {
                pane.blame_render_ctx(ui_scale_percent)
            } else {
                None
            },
        }
    }

    fn streamed_text(
        &self,
        text: &gitcomet_core::file_diff::FileDiffLineText,
        marks: RowMarks,
        word_kind: Option<crate::theme::DiffColorKind>,
        syntax: diff_canvas::StreamedDiffTextSyntaxSource,
    ) -> diff_canvas::StreamedDiffTextPaintSpec {
        diff_canvas::StreamedDiffTextPaintSpec {
            raw_text: text.clone(),
            query: self.query.clone(),
            query_options: self.query_options,
            query_matcher: self.query_matcher.clone(),
            query_emphasis: DiffSearchMatchEmphasis::Other,
            word_ranges: marks.changed,
            moved_ranges: marks.moved,
            word_kind,
            syntax,
        }
    }
}

struct SplitDiffRowsRenderPass {
    common: DiffRowsRenderPass,
    column: SplitColumn,
    region: DiffTextRegion,
    id_missing: &'static str,
    id_oob: &'static str,
}

impl DiffRenderer {
    fn truncated_text(
        &self,
        text: &gitcomet_core::file_diff::FileDiffLineText,
    ) -> Option<CachedDiffStyledText> {
        if !should_truncate_file_diff_display(text) {
            return None;
        }
        let display = file_diff_display_text(self.display_tab_width, text);
        Some(build_cached_diff_styled_text(
            self.display_tab_width,
            self.theme,
            &display,
            &[],
            "",
            None,
            DiffSyntaxMode::HeuristicOnly,
            None,
        ))
    }

    fn diff_row_selected(&self, visible_ix: usize) -> bool {
        self.diff_selection_range
            .is_some_and(|(a, b)| (a.min(b)..=a.max(b)).contains(&visible_ix))
    }

    fn diff_text_segments_cache_get_for_query(
        &mut self,
        key: usize,
        query: &str,
        options: DiffSearchOptions,
        syntax_epoch: u64,
    ) -> Option<&CachedDiffStyledText> {
        if query.is_empty() {
            return self.diff_text_segments_cache_get(key, syntax_epoch);
        }

        self.sync_diff_text_query_overlay_cache(query, options);
        let query_generation = self.query_overlay.generation;
        if self.query_overlay.segments.len() <= key {
            self.query_overlay.segments.resize_with(key + 1, || None);
        }

        if versioned_query_cached_diff_styled_text_is_current(
            self.query_overlay
                .segments
                .get(key)
                .and_then(Option::as_ref),
            syntax_epoch,
            query_generation,
        )
        .is_none()
        {
            let base = self
                .diff_text_segments_cache_get(key, syntax_epoch)?
                .clone();
            // The diff view marks its current match by selecting the row, so
            // every match here wears the same wash.
            let overlaid = build_cached_diff_query_overlay_styled_text(
                self.theme,
                &base,
                self.query_overlay.matcher.as_ref()?,
                DiffSearchMatchEmphasis::Other,
            );
            self.query_overlay.segments[key] = Some(VersionedCachedDiffStyledText {
                syntax_epoch,
                query_generation,
                styled: overlaid,
            });
        }

        versioned_query_cached_diff_styled_text_is_current(
            self.query_overlay
                .segments
                .get(key)
                .and_then(Option::as_ref),
            syntax_epoch,
            query_generation,
        )
    }

    pub(in super::super) fn render_diff_rows(
        this: &mut Self,
        range: Range<usize>,
        _window: &mut Window,
        cx: &mut gpui::Context<Self>,
    ) -> Vec<AnyElement> {
        let pass = DiffRowsRenderPass::new(this, DiffTextRegion::Inline, cx);
        if this.lists_file_diff_rows() {
            return file_rows::render_file_diff_rows(this, range, pass, cx);
        }

        patch_rows::render_patch_diff_rows(this, range, pass, cx)
    }

    pub(in super::super) fn render_diff_split_left_rows(
        this: &mut Self,
        range: Range<usize>,
        _window: &mut Window,
        cx: &mut gpui::Context<Self>,
    ) -> Vec<AnyElement> {
        Self::render_diff_split_rows(this, SplitColumn::Left, range, cx)
    }

    pub(in super::super) fn render_diff_split_right_rows(
        this: &mut Self,
        range: Range<usize>,
        _window: &mut Window,
        cx: &mut gpui::Context<Self>,
    ) -> Vec<AnyElement> {
        Self::render_diff_split_rows(this, SplitColumn::Right, range, cx)
    }

    fn render_diff_split_rows(
        this: &mut Self,
        column: SplitColumn,
        range: Range<usize>,
        cx: &mut gpui::Context<Self>,
    ) -> Vec<AnyElement> {
        let region = column.pick(DiffTextRegion::SplitLeft, DiffTextRegion::SplitRight);
        // Static ID tags avoid formatting strings for individual rows.
        let (id_missing, id_oob) = column.pick(
            ("diff_split_left_missing", "diff_split_left_oob"),
            ("diff_split_right_missing", "diff_split_right_oob"),
        );

        let pass = SplitDiffRowsRenderPass {
            common: DiffRowsRenderPass::new(this, region, cx),
            column,
            region,
            id_missing,
            id_oob,
        };

        if this.lists_file_diff_rows() {
            return file_rows::render_file_diff_split_rows(this, range, pass, cx);
        }

        patch_rows::render_patch_diff_split_rows(this, range, pass, cx)
    }
}

#[cfg(test)]
mod tests;

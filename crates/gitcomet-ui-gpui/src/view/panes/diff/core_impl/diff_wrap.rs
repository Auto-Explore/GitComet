use super::*;

pub(super) fn line_ranges_intersect(a: &Range<usize>, b: &Range<usize>) -> bool {
    a.start < b.end && b.start < a.end
}

impl DiffRenderer {
    pub(in crate::view) fn line_number_cells(&self, region: DiffTextRegion) -> LineNumberCells {
        if self.diff_show_line_numbers
            && region == DiffTextRegion::Inline
            && !self.one_sided_layout()
        {
            LineNumberCells::Both
        } else {
            LineNumberCells::single(self.diff_show_line_numbers)
        }
    }
}

/// Shared wrap width for the two split columns: the narrower of their usable
/// text widths, each past its own text start, which only the left one's
/// annotation column moves.
pub(super) fn split_wrap_text_width(
    left_w: Pixels,
    right_w: Pixels,
    left_start: Pixels,
    right_start: Pixels,
    pad: Pixels,
) -> Pixels {
    let left = left_w - left_start - pad;
    let right = right_w - right_start - pad;
    left.min(right).max(px(0.0))
}

pub(super) fn diff_wrap_columns_for_width(width: Pixels, char_width: Pixels) -> usize {
    let char_width = f32::from(char_width.max(px(1.0)));
    ((f32::from(width.max(px(0.0))) / char_width).floor() as usize).max(1)
}

pub(super) fn diff_wrap_byte_ranges_for_source_text(
    tab_width: usize,
    text: &str,
    columns: usize,
) -> Vec<rows::DiffWrapByteRange> {
    let display = rows::line_display_text(text);
    let mut ranges = rows::diff_wrap_ranges_for_text(tab_width, display.as_ref(), columns)
        .into_iter()
        .map(rows::DiffWrapByteRange::from_range)
        .collect::<Vec<_>>();
    if ranges.is_empty() {
        ranges.push(rows::DiffWrapByteRange::default());
    }
    // The hidden CR must not consume a column or create a blank wrapped row,
    // but the last slice still owns it for selection and copying.
    if let Some(last) = ranges.last_mut() {
        last.end += text.len() - display.len();
    }
    ranges
}

pub(super) fn diff_wrap_byte_ranges_for_revealed_text(
    tab_width: usize,
    source_text: &str,
    raw_text: Option<&str>,
    columns: usize,
) -> Vec<rows::DiffWrapByteRange> {
    let marker_text = raw_text
        .filter(|raw| {
            crate::view::tab_width::expanded_len(tab_width, raw) == source_text.len()
                || crate::view::tab_width::expanded_patch_len(tab_width, raw) == source_text.len()
        })
        .unwrap_or(source_text);
    // Patch signs are copied with the line but do not advance its tab stops.
    // Map the content separately, then put the sign's byte back in the ranges.
    let prefix = usize::from(
        crate::view::tab_width::expanded_len(tab_width, marker_text) != source_text.len(),
    );
    let offset_map =
        rows::whitespace_visible_diff_offset_map(tab_width, &marker_text[prefix..], true);
    let source_offset = |offset: usize| {
        if offset < prefix {
            return 0;
        }
        let offset = offset - prefix;
        prefix
            + if offset >= offset_map.display_len() {
                offset_map.source_len()
            } else {
                offset_map.source_offset_for_display(offset)
            }
    };
    let mut ranges = rows::diff_wrap_ranges_for_text(
        tab_width,
        rows::whitespace_visible_line_text(marker_text).as_ref(),
        columns,
    )
    .into_iter()
    .map(|display_range| {
        let start = source_offset(display_range.start);
        let end = source_offset(display_range.end);
        rows::DiffWrapByteRange { start, end }
    })
    .collect::<Vec<_>>();
    if ranges.is_empty() {
        ranges.push(rows::DiffWrapByteRange::default());
    }
    ranges
}

pub(super) fn diff_wrap_byte_ranges_for_text(
    tab_width: usize,
    source_text: &str,
    raw_text: Option<&str>,
    columns: usize,
    reveal_whitespace_chars: bool,
) -> Vec<rows::DiffWrapByteRange> {
    if reveal_whitespace_chars {
        diff_wrap_byte_ranges_for_revealed_text(tab_width, source_text, raw_text, columns)
    } else {
        diff_wrap_byte_ranges_for_source_text(tab_width, source_text, columns)
    }
}

pub(super) fn diff_wrap_empty_byte_ranges() -> Vec<rows::DiffWrapByteRange> {
    vec![rows::DiffWrapByteRange::default()]
}

pub(super) fn diff_wrap_byte_ranges_for_file_diff_text(
    tab_width: usize,
    text: &gitcomet_core::file_diff::FileDiffLineText,
    columns: usize,
    reveal_whitespace_chars: bool,
) -> Vec<rows::DiffWrapByteRange> {
    let display = crate::view::file_diff_display::file_diff_display_text(tab_width, text);
    diff_wrap_byte_ranges_for_text(
        tab_width,
        display.as_ref(),
        Some(text.as_ref()),
        columns,
        reveal_whitespace_chars,
    )
}

pub(super) fn diff_wrap_byte_ranges_for_optional_file_diff_text(
    tab_width: usize,
    text: Option<&gitcomet_core::file_diff::FileDiffLineText>,
    columns: usize,
    reveal_whitespace_chars: bool,
) -> Vec<rows::DiffWrapByteRange> {
    text.map(|text| {
        diff_wrap_byte_ranges_for_file_diff_text(tab_width, text, columns, reveal_whitespace_chars)
    })
    .unwrap_or_else(diff_wrap_empty_byte_ranges)
}

pub(super) fn diff_wrap_byte_range_at(
    ranges: &[rows::DiffWrapByteRange],
    wrap_ix: usize,
) -> rows::DiffWrapByteRange {
    ranges.get(wrap_ix).copied().unwrap_or_default()
}

pub(super) fn shift_resolved_output_marker(
    marker: ResolvedOutputConflictMarker,
    line_delta: isize,
) -> ResolvedOutputConflictMarker {
    ResolvedOutputConflictMarker {
        conflict_ix: marker.conflict_ix,
        range_start: shifted_line_index(marker.range_start, line_delta),
        range_end: shifted_line_index(marker.range_end, line_delta),
        is_start: marker.is_start,
        is_end: marker.is_end,
        unresolved: marker.unresolved,
    }
}

impl DiffRenderer {
    pub(in crate::view) fn diff_source_visible_len(&self) -> usize {
        // A file preview has no diff rows: its source rows are the file's
        // lines, and they wrap through the same projection.
        if self.is_file_preview_active() {
            return self.worktree_preview_line_count().unwrap_or(0);
        }
        if self.is_collapsed_diff_projection_active() {
            return self.collapsed_diff_visible_rows.len();
        }
        self.diff_visible_inline_map
            .as_ref()
            .map(|map| map.visible_len())
            .unwrap_or_else(|| self.diff_visible_indices.len())
    }

    /// True when the *text diff's* wrap projection maps list positions to
    /// source rows.
    ///
    /// The rendered markdown preview keeps its own visual-row mapping and
    /// never refreshes these rows, so a preview opened after a wrapped text
    /// diff would otherwise be remapped through that diff's stale rows.
    pub(in crate::view) fn diff_wrap_projection_active(&self) -> bool {
        self.diff_word_wrap
            && self.diff_wrap_visible_cache_key.is_some()
            && !self.is_markdown_preview_active()
    }

    pub(in crate::view) fn diff_visible_len(&self) -> usize {
        if self.diff_wrap_projection_active() {
            return self.diff_wrap_visible_rows.len();
        }
        self.diff_source_visible_len()
    }

    pub(in crate::view) fn diff_source_visible_ix_for_visible_ix(
        &self,
        visible_ix: usize,
    ) -> Option<usize> {
        if self.diff_wrap_projection_active() {
            return self
                .diff_wrap_visible_rows
                .get(visible_ix)
                .map(|row| row.source_visible_ix);
        }
        Some(visible_ix)
    }

    /// Scrolls to source row `source`. While word-wrapped rows wait to be
    /// built its visual row is unknown, so the scroll waits for them.
    pub(in crate::view) fn scroll_diff_to_source_row(
        &mut self,
        source: usize,
        strategy: gpui::ScrollStrategy,
    ) {
        if self.diff_word_wrap
            && !self.diff_wrap_projection_active()
            && !self.is_markdown_preview_active()
        {
            self.diff_wrap_pending_scroll = Some((source, strategy));
            return;
        }
        let visual = self.diff_visual_ix_for_source_visible_ix(source);
        self.scroll_diff_to_item_strict(visual, strategy);
    }

    fn apply_diff_wrap_pending_scroll(&mut self) {
        if let Some((source, strategy)) = self.diff_wrap_pending_scroll.take() {
            let visual = self.diff_visual_ix_for_source_visible_ix(source);
            self.scroll_diff_to_item_strict(visual, strategy);
        }
    }

    pub(in crate::view) fn diff_visual_ix_for_source_visible_ix(
        &self,
        source_visible_ix: usize,
    ) -> usize {
        if !self.diff_wrap_projection_active() {
            return source_visible_ix;
        }

        let visual_ix = self
            .diff_wrap_visible_rows
            .partition_point(|row| row.source_visible_ix < source_visible_ix);
        if self
            .diff_wrap_visible_rows
            .get(visual_ix)
            .is_some_and(|row| row.source_visible_ix == source_visible_ix)
        {
            visual_ix
        } else {
            source_visible_ix
        }
    }

    pub(in crate::view) fn diff_source_mapped_ix_for_visible_ix(
        &self,
        visible_ix: usize,
    ) -> Option<usize> {
        if self.is_collapsed_diff_projection_active() {
            return self
                .collapsed_visible_row(visible_ix)
                .and_then(CollapsedDiffVisibleRow::row_ix);
        }
        if let Some(map) = self.diff_visible_inline_map.as_ref() {
            return map.src_ix_for_visible_ix(visible_ix);
        }
        self.diff_visible_indices.get(visible_ix).copied()
    }

    pub(in crate::view) fn diff_mapped_ix_for_visible_ix(
        &self,
        visible_ix: usize,
    ) -> Option<usize> {
        if self.diff_word_wrap
            && let Some(row) = self.diff_wrap_visible_rows.get(visible_ix)
        {
            return self.diff_source_mapped_ix_for_visible_ix(row.source_visible_ix);
        }
        self.diff_source_mapped_ix_for_visible_ix(visible_ix)
    }

    pub(in crate::view) fn diff_text_wrap_for_visible_ix(
        &self,
        visible_ix: usize,
    ) -> Option<rows::DiffTextWrapSlice> {
        if !self.diff_wrap_projection_active() {
            return None;
        }
        let row = self.diff_wrap_visible_rows.get(visible_ix)?;
        let is_split_source = row.wrap_ix > 0
            || self
                .diff_wrap_visible_rows
                .get(visible_ix.saturating_add(1))
                .is_some_and(|next| next.source_visible_ix == row.source_visible_ix);
        if !is_split_source {
            return None;
        }
        let key = self.diff_wrap_visible_cache_key?;
        let columns = if self.is_file_preview_active() {
            // The preview is one column whatever the diff view is set to.
            key.preview_columns
        } else {
            match self.diff_view {
                DiffViewMode::Inline => key.inline_columns,
                DiffViewMode::Split => key.split_columns,
            }
        };
        Some(rows::DiffTextWrapSlice {
            wrap_ix: row.wrap_ix,
            wrap_columns: columns,
            primary_range: row.primary_range,
            secondary_range: row.secondary_range,
        })
    }

    /// A navigation jump selects a source block. Its opening visual row can
    /// change when earlier text is reflowed. Leave ordinary selections alone.
    pub(super) fn remap_focused_change_after_wrap(&mut self) {
        let Some(block) = self.live_focused_change_block() else {
            return;
        };
        let anchor = self.diff_visual_ix_for_source_visible_ix(block.rows.start);
        if anchor != block.anchor
            && let Some(focus) = &mut self.diff_focused_change_block
        {
            focus.anchor = anchor;
            self.diff_selection_anchor = Some(anchor);
        }
    }

    pub(in crate::view) fn ensure_diff_wrap_visible_rows(
        &mut self,
        window: &mut gpui::Window,
        cx: &mut gpui::Context<Self>,
    ) {
        if !self.diff_word_wrap {
            if self.diff_wrap_visible_cache_key.take().is_some()
                || !self.diff_wrap_visible_rows.is_empty()
            {
                self.diff_wrap_visible_rows = Arc::from([]);
                self.diff_scrollbar_markers_cache = self.compute_diff_scrollbar_markers();
                if self.diff_search_has_query() {
                    self.diff_search_recompute_matches_for_current_view_preserving_current();
                }
            }
            self.apply_diff_wrap_pending_scroll();
            return;
        }

        let source_len = self.diff_source_visible_len();
        let (inline_columns, split_columns) = self.diff_wrap_columns(window, cx);
        let preview_columns = self.worktree_preview_wrap_columns(window, cx);
        let key = DiffWrapVisibleCacheKey {
            source_len,
            diff_view: self.diff_view,
            is_file_view: self.is_file_diff_view_active(),
            preview_columns,
            preview_content_rev: if self.is_file_preview_active() {
                self.worktree_preview_content_rev
            } else {
                0
            },
            collapsed_projection_active: self.is_collapsed_diff_projection_active(),
            projection_rev: if self.is_collapsed_diff_projection_active() {
                self.diff_visible_projection_rev
            } else {
                0
            },
            diff_cache_rev: self.diff_cache_rev,
            file_diff_cache_seq: self.file_diff_cache_seq,
            inline_columns,
            split_columns,
            tab_width: self.display_tab_width,
            reveal_whitespace_chars: self.reveal_whitespace_chars,
        };
        if self.diff_wrap_visible_cache_key == Some(key) {
            self.apply_diff_wrap_pending_scroll();
            return;
        }

        let _batch = self.batch_visible_row_reads();
        let mut wrapped_rows = Vec::with_capacity(source_len);
        for source_visible_ix in 0..source_len {
            let (primary_ranges, secondary_ranges) = self.diff_wrap_ranges_for_source_visible_ix(
                source_visible_ix,
                inline_columns,
                split_columns,
                preview_columns,
            );
            let row_count = primary_ranges.len().max(secondary_ranges.len()).max(1);
            for wrap_ix in 0..row_count {
                wrapped_rows.push(DiffWrapVisualRow {
                    source_visible_ix,
                    wrap_ix,
                    primary_range: diff_wrap_byte_range_at(&primary_ranges, wrap_ix),
                    secondary_range: diff_wrap_byte_range_at(&secondary_ranges, wrap_ix),
                });
            }
        }
        self.diff_wrap_visible_rows = wrapped_rows.into();
        self.diff_wrap_visible_cache_key = Some(key);
        self.remap_focused_change_after_wrap();
        self.diff_scrollbar_markers_cache = self.compute_diff_scrollbar_markers();
        if self.diff_search_result_pending() {
            self.diff_search_start_background(cx);
        } else if self.diff_search_has_query() {
            self.diff_search_recompute_matches_for_current_view_preserving_current();
        }
        self.apply_diff_wrap_pending_scroll();
    }

    /// Font the wrapped diff rows are painted in — the same family the rows
    /// container applies via `.font_family(editor_font_family)`. Wrap widths
    /// must be measured in it, never in the ambient text style.
    pub(in crate::view) fn diff_wrap_measure_font_family(
        &self,
        cx: &mut gpui::Context<Self>,
    ) -> gpui::SharedString {
        crate::font_preferences::current_editor_font_family(cx).into()
    }

    /// Where `region`'s text starts in its row: past a hosted pane's people
    /// column, the annotation column where it is drawn, which is an inline
    /// diff's or a split's old side, and the row's line-number `cells`.
    pub(in crate::view) fn diff_text_start(
        &self,
        region: DiffTextRegion,
        cells: LineNumberCells,
        cx: &mut App,
    ) -> Pixels {
        let scale = ui_scale::UiScale::current(cx);
        let percent = scale.percent();
        let metrics = ui_scale::UiScale::from_percent(percent).with_appearance(self.theme.metrics);
        let gutters = cells.text_start(metrics);
        let annotation = match region {
            DiffTextRegion::Inline | DiffTextRegion::SplitLeft if self.annotation_active() => {
                self.annotate_column_width_px(percent)
            }
            DiffTextRegion::Inline | DiffTextRegion::SplitLeft | DiffTextRegion::SplitRight => {
                px(0.0)
            }
        };
        self.hosted_gutter_width(scale) + annotation + gutters
    }

    pub(in crate::view) fn diff_wrap_columns(
        &self,
        window: &mut gpui::Window,
        cx: &mut gpui::Context<Self>,
    ) -> (usize, usize) {
        let ui_scale_percent = crate::ui_scale::UiScale::current(cx).percent();
        // Measured in the editor font the rows are painted in, not in the
        // ambient UI font that is still current while this element tree is
        // being built. See `diff_text_wrap_char_width`.
        let char_width = rows::diff_canvas_text_wrap_char_width(
            window,
            self.diff_wrap_measure_font_family(cx),
            self.theme.metrics.editor_font_size_px,
        );
        let pad = rows::diff_canvas_row_horizontal_padding(ui_scale_percent);
        let [inline_width, _] = self.diff_columns_for(DiffViewMode::Inline).row_widths();
        let cells = self.line_number_cells(DiffTextRegion::Inline);
        let inline_columns = diff_wrap_columns_for_width(
            inline_width - self.diff_text_start(DiffTextRegion::Inline, cells, cx) - pad,
            char_width,
        );

        let [left_w, right_w] = self.diff_columns_for(DiffViewMode::Split).row_widths();
        // Both columns wrap at one width so their rows stay aligned, so take the
        // narrower of the two. Annotation sits inside the left column only:
        // charging it to whichever column happens to be narrower can leave no
        // room at all and wrap every line to one character.
        let cells = LineNumberCells::single(self.diff_show_line_numbers);
        let split_text_width = split_wrap_text_width(
            left_w,
            right_w,
            self.diff_text_start(DiffTextRegion::SplitLeft, cells, cx),
            self.diff_text_start(DiffTextRegion::SplitRight, cells, cx),
            pad,
        );
        let split_columns = diff_wrap_columns_for_width(split_text_width, char_width);
        (inline_columns, split_columns)
    }

    /// Columns a wrapped file preview row may use.
    /// A preview has its own change bar and a single line number column.
    pub(in crate::view) fn worktree_preview_wrap_columns(
        &self,
        window: &mut gpui::Window,
        cx: &mut gpui::Context<Self>,
    ) -> usize {
        let ui_scale_percent = crate::ui_scale::UiScale::current(cx).percent();
        let [width, _] = self.diff_columns_for(DiffViewMode::Inline).row_widths();
        let char_width = rows::diff_canvas_text_wrap_char_width(
            window,
            self.diff_wrap_measure_font_family(cx),
            self.theme.metrics.editor_font_size_px,
        );
        let pad = rows::diff_canvas_row_horizontal_padding(ui_scale_percent);
        // One column of lines, past its one line number.
        let text_start = self.diff_text_start(
            DiffTextRegion::Inline,
            LineNumberCells::single(self.diff_show_line_numbers),
            cx,
        );
        // The change bar is only drawn for a wholly added or removed file, but
        // it is always subtracted: wrapping a few pixels early is invisible,
        // wrapping late runs the last character under the scrollbar.
        let change_bar = rows::diff_canvas_change_bar_width(ui_scale_percent);
        diff_wrap_columns_for_width(width - change_bar - text_start - pad, char_width)
    }

    pub(super) fn diff_wrap_ranges_for_source_visible_ix(
        &self,
        source_visible_ix: usize,
        inline_columns: usize,
        split_columns: usize,
        preview_columns: usize,
    ) -> (Vec<rows::DiffWrapByteRange>, Vec<rows::DiffWrapByteRange>) {
        let tab_width = self.display_tab_width;

        // A file preview is one column of plain file lines.
        if self.is_file_preview_active() {
            return (
                diff_wrap_byte_ranges_for_optional_file_diff_text(
                    tab_width,
                    self.worktree_preview_line_raw_text(source_visible_ix)
                        .as_ref(),
                    preview_columns,
                    self.reveal_whitespace_chars,
                ),
                diff_wrap_empty_byte_ranges(),
            );
        }
        if self.is_collapsed_diff_projection_active() {
            let Some(row) = self.collapsed_visible_row(source_visible_ix) else {
                return (diff_wrap_empty_byte_ranges(), diff_wrap_empty_byte_ranges());
            };
            return match row {
                CollapsedDiffVisibleRow::HunkHeader { .. } => {
                    (diff_wrap_empty_byte_ranges(), diff_wrap_empty_byte_ranges())
                }
                CollapsedDiffVisibleRow::FileRow { row_ix } => match self.diff_view {
                    DiffViewMode::Inline => {
                        let Some(row) = self.file_diff_inline_render_data(row_ix) else {
                            return (diff_wrap_empty_byte_ranges(), diff_wrap_empty_byte_ranges());
                        };
                        (
                            diff_wrap_byte_ranges_for_file_diff_text(
                                tab_width,
                                &row.text,
                                inline_columns,
                                self.reveal_whitespace_chars,
                            ),
                            diff_wrap_empty_byte_ranges(),
                        )
                    }
                    DiffViewMode::Split => {
                        let Some(row) = self.file_diff_split_render_data(row_ix) else {
                            return (diff_wrap_empty_byte_ranges(), diff_wrap_empty_byte_ranges());
                        };
                        (
                            diff_wrap_byte_ranges_for_optional_file_diff_text(
                                tab_width,
                                row.old.as_ref(),
                                split_columns,
                                self.reveal_whitespace_chars,
                            ),
                            diff_wrap_byte_ranges_for_optional_file_diff_text(
                                tab_width,
                                row.new.as_ref(),
                                split_columns,
                                self.reveal_whitespace_chars,
                            ),
                        )
                    }
                },
            };
        }

        let Some(mapped_ix) = self.diff_source_mapped_ix_for_visible_ix(source_visible_ix) else {
            return (diff_wrap_empty_byte_ranges(), diff_wrap_empty_byte_ranges());
        };
        if self.is_file_diff_view_active() {
            return match self.diff_view {
                DiffViewMode::Inline => {
                    if let Some(row) = self.file_diff_inline_render_data(mapped_ix) {
                        return (
                            diff_wrap_byte_ranges_for_file_diff_text(
                                tab_width,
                                &row.text,
                                inline_columns,
                                self.reveal_whitespace_chars,
                            ),
                            diff_wrap_empty_byte_ranges(),
                        );
                    }
                    let Some(line) = self.file_diff_inline_row(mapped_ix) else {
                        return (diff_wrap_empty_byte_ranges(), diff_wrap_empty_byte_ranges());
                    };
                    let text = self
                        .diff_text_full_line_for_region(source_visible_ix, DiffTextRegion::Inline);
                    (
                        diff_wrap_byte_ranges_for_text(
                            tab_width,
                            text.as_ref(),
                            Some(crate::view::diff_utils::diff_content_text(&line)),
                            inline_columns,
                            self.reveal_whitespace_chars,
                        ),
                        diff_wrap_empty_byte_ranges(),
                    )
                }
                DiffViewMode::Split => {
                    let Some(row) = self.file_diff_split_render_data(mapped_ix) else {
                        return (diff_wrap_empty_byte_ranges(), diff_wrap_empty_byte_ranges());
                    };
                    (
                        diff_wrap_byte_ranges_for_optional_file_diff_text(
                            tab_width,
                            row.old.as_ref(),
                            split_columns,
                            self.reveal_whitespace_chars,
                        ),
                        diff_wrap_byte_ranges_for_optional_file_diff_text(
                            tab_width,
                            row.new.as_ref(),
                            split_columns,
                            self.reveal_whitespace_chars,
                        ),
                    )
                }
            };
        }

        match self.diff_view {
            DiffViewMode::Inline => {
                let click_kind = self
                    .diff_click_kinds
                    .get(mapped_ix)
                    .copied()
                    .unwrap_or(DiffClickKind::Line);
                if click_kind != DiffClickKind::Line {
                    return (diff_wrap_empty_byte_ranges(), diff_wrap_empty_byte_ranges());
                }
                let Some(line) = self.patch_diff_row(mapped_ix) else {
                    return (diff_wrap_empty_byte_ranges(), diff_wrap_empty_byte_ranges());
                };
                let text =
                    self.diff_text_full_line_for_region(source_visible_ix, DiffTextRegion::Inline);
                (
                    diff_wrap_byte_ranges_for_text(
                        tab_width,
                        text.as_ref(),
                        Some(line.text.as_ref()),
                        inline_columns,
                        self.reveal_whitespace_chars,
                    ),
                    diff_wrap_empty_byte_ranges(),
                )
            }
            DiffViewMode::Split => match self.patch_diff_split_row(mapped_ix) {
                Some(PatchSplitRow::Aligned { row, .. }) => {
                    let left = self.diff_text_full_line_for_region(
                        source_visible_ix,
                        DiffTextRegion::SplitLeft,
                    );
                    let right = self.diff_text_full_line_for_region(
                        source_visible_ix,
                        DiffTextRegion::SplitRight,
                    );
                    (
                        diff_wrap_byte_ranges_for_text(
                            tab_width,
                            left.as_ref(),
                            row.old.as_ref().map(|text| text.as_ref()),
                            split_columns,
                            self.reveal_whitespace_chars,
                        ),
                        diff_wrap_byte_ranges_for_text(
                            tab_width,
                            right.as_ref(),
                            row.new.as_ref().map(|text| text.as_ref()),
                            split_columns,
                            self.reveal_whitespace_chars,
                        ),
                    )
                }
                Some(PatchSplitRow::Raw { src_ix, click_kind }) => {
                    if click_kind != DiffClickKind::Line {
                        return (diff_wrap_empty_byte_ranges(), diff_wrap_empty_byte_ranges());
                    }
                    let Some(line) = self.patch_diff_row(src_ix) else {
                        return (diff_wrap_empty_byte_ranges(), diff_wrap_empty_byte_ranges());
                    };
                    let left = self.diff_text_full_line_for_region(
                        source_visible_ix,
                        DiffTextRegion::SplitLeft,
                    );
                    let right = self.diff_text_full_line_for_region(
                        source_visible_ix,
                        DiffTextRegion::SplitRight,
                    );
                    (
                        diff_wrap_byte_ranges_for_text(
                            tab_width,
                            left.as_ref(),
                            (!left.is_empty()).then_some(line.text.as_ref()),
                            split_columns,
                            self.reveal_whitespace_chars,
                        ),
                        diff_wrap_byte_ranges_for_text(
                            tab_width,
                            right.as_ref(),
                            (!right.is_empty()).then_some(line.text.as_ref()),
                            split_columns,
                            self.reveal_whitespace_chars,
                        ),
                    )
                }
                None => (diff_wrap_empty_byte_ranges(), diff_wrap_empty_byte_ranges()),
            },
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    #[allow(clippy::single_range_in_vec_init)]
    fn crlf_wrap_does_not_add_a_row_but_keeps_the_source_terminator() {
        for (text, expected) in [
            ("abcd\r", vec![0..5]),
            ("abcdefgh\r", vec![0..4, 4..9]),
            ("éééé\r", vec![0..9]),
            ("\r", vec![0..1]),
            ("a\tb\r", vec![0..2, 2..4]),
            ("ab\rcd\r", vec![0..3, 3..6]),
            ("abc\rd\r", vec![0..4, 4..6]),
            ("abcd", vec![0..4]),
            ("", vec![0..0]),
        ] {
            assert_eq!(
                diff_wrap_byte_ranges_for_source_text(4, text, 4),
                expected
                    .into_iter()
                    .map(rows::DiffWrapByteRange::from_range)
                    .collect::<Vec<_>>(),
                "{text:?}"
            );
        }
    }

    /// Annotation lives inside the left split column. Charging it to whichever
    /// column is narrower left no room at all and wrapped every line to one
    /// character.
    #[test]
    fn review_revealed_patch_tabs_keep_the_raw_marker_offsets() {
        for raw in ["+a\tb", "-日\tb", " a\tb"] {
            for width in [4, 8] {
                let source = crate::view::tab_width::expand_patch_tabs(width, raw);
                let ranges = diff_wrap_byte_ranges_for_revealed_text(width, &source, Some(raw), 4);
                // The sign, letter, tab marker and final letter fill row one;
                // only the EOL marker wraps. Byte offsets cover the full source.
                assert_eq!(ranges[0].end, source.len(), "{raw:?}, tab width {width}");
            }
        }
    }

    #[test]
    fn annotation_only_narrows_the_left_split_column() {
        let (text_start, pad) = (px(40.0), px(8.0));
        let (left, right) = (px(650.0), px(440.0));
        let annotation = px(375.0);

        let width = split_wrap_text_width(left, right, text_start + annotation, text_start, pad);

        assert_eq!(width, left - annotation - text_start - pad);
        assert!(
            diff_wrap_columns_for_width(width, px(7.8)) > 20,
            "a real annotate column must still leave a readable wrap width"
        );
    }

    /// Whichever column ends up narrower once annotation is charged is the one
    /// that decides, so wrapped rows never overflow either column.
    #[test]
    fn the_shared_wrap_width_is_the_narrower_usable_column() {
        let (text_start, pad) = (px(40.0), px(8.0));

        assert_eq!(
            split_wrap_text_width(px(900.0), px(300.0), text_start, text_start, pad),
            px(300.0) - text_start - pad
        );
        assert_eq!(
            split_wrap_text_width(
                px(400.0),
                px(900.0),
                text_start + px(100.0),
                text_start,
                pad
            ),
            px(400.0) - px(100.0) - text_start - pad
        );
    }

    /// A pane too narrow to hold the annotation column must still wrap at one
    /// column rather than at a negative width.
    #[test]
    fn a_column_narrower_than_its_chrome_never_wraps_below_one() {
        let width = split_wrap_text_width(px(80.0), px(80.0), px(415.0), px(40.0), px(8.0));

        assert_eq!(width, px(0.0));
        assert_eq!(diff_wrap_columns_for_width(width, px(7.8)), 1);
    }
}

use super::highlight::runs_for_line;
use super::row_gaps::{LineGeometry, RowGap, RowGaps, WrappedOffsets};
use super::shaping::*;
use super::state::*;
use super::wrap::*;
use super::*;

impl TextInput {
    pub(super) fn clear_shaped_row_caches(&mut self) {
        self.layout.plain_line_cache.clear();
        self.highlight.prepaint_runs_cache = None;
    }

    pub(super) fn clear_wrap_recompute_state(&mut self) {
        self.wrap.pending_job = None;
        self.wrap.dirty_ranges.clear();
        self.wrap.recompute_requested = false;
    }

    pub(super) fn invalidate_layout_caches_full(&mut self) {
        self.wrap.cache = None;
        self.layout.last = None;
        self.layout.line_starts = None;
        self.wrap.invalidate_geometry();
        self.wrap.row_counts.clear();
        self.wrap.row_counts_current.clear();
        self.wrap.row_counts_width = None;
        self.wrap.row_counts_font = None;
        self.clear_wrap_recompute_state();
        self.wrap.last_rows = None;
        self.clear_shaped_row_caches();
    }

    pub(super) fn invalidate_layout_caches_preserving_wrap_rows(&mut self) {
        self.wrap.cache = None;
        self.layout.last = None;
        self.layout.line_starts = None;
        self.clear_shaped_row_caches();
    }

    pub(super) fn invalidate_layout_caches(&mut self) {
        self.invalidate_layout_caches_full();
    }

    pub(super) fn document_height(&self, window: &Window) -> Pixels {
        let line_height = self.effective_line_height(window);
        if !self.multiline {
            return line_height;
        }
        if !self.row_gaps.is_empty() {
            return self.line_geometry(window).height();
        }
        let rows = self
            .wrapped_height_rows()
            .unwrap_or_else(|| self.content.snapshot().line_count());
        let height = line_height * rows as f32;
        if !self.commit_message {
            return height;
        }
        let gap = self.summary_gap(window);
        (height + gap).max(self.description_top(line_height, gap) + line_height * 3.0)
    }

    /// Hides lines behind folds and keeps space free between lines, for a
    /// multiline input whose host draws there. In line order, without overlaps.
    ///
    /// They belong to the current text, until the host sets them again: an edit
    /// moves those below it and drops those over lines that it changes, and
    /// [`set_text`](Self::set_text) drops them all.
    pub fn set_row_gaps(&mut self, gaps: Vec<RowGap>, cx: &mut Context<Self>) {
        let gaps = RowGaps::new(gaps, self.content.snapshot().line_count());
        if self.row_gaps == gaps {
            return;
        }
        self.row_gaps = gaps;
        self.leave_folds();
        self.wrap.invalidate_geometry();
        cx.notify();
    }

    /// The gap `index` of those passed to [`set_row_gaps`](Self::set_row_gaps),
    /// where the edits since then moved it. `None` once an edit dropped it.
    pub fn row_gap(&self, index: usize) -> Option<RowGap> {
        self.row_gaps.get(index)
    }

    /// Where the lines of the current text sit. Wrapped text is placed by the
    /// rows measured so far.
    pub fn line_geometry(&self, window: &Window) -> LineGeometry {
        self.line_geometry_for(
            self.content.snapshot().line_count(),
            self.effective_line_height(window),
            window,
        )
    }

    pub(super) fn line_geometry_for(
        &self,
        line_count: usize,
        line_height: Pixels,
        window: &Window,
    ) -> LineGeometry {
        let measured = self.multiline && self.soft_wrap && self.wrap.row_counts.len() == line_count;
        let wrapped = measured.then(|| WrappedOffsets {
            offsets: self
                .wrap
                .offsets(line_height, self.summary_gap(window), &self.row_gaps),
            projection: self.wrap.projection().clone(),
        });
        LineGeometry::new(line_count, line_height, self.row_gaps.clone(), wrapped)
    }

    /// The top of `line` as last painted, from the top of the text.
    pub(super) fn painted_line_top(&self, line: usize) -> Pixels {
        self.layout
            .geometry
            .as_ref()
            .map_or(Pixels::ZERO, |geometry| geometry.line_top(line))
    }

    /// The line last painted at `y`, from the top of the text.
    pub(super) fn painted_line_at(&self, y: Pixels) -> usize {
        self.layout
            .geometry
            .as_ref()
            .map_or(0, |geometry| geometry.line_at(y))
    }

    /// How many rows a soft-wrapped multiline input is tall, from the wrap
    /// cache or the last rows it measured; `None` for any other input.
    pub(super) fn wrapped_height_rows(&self) -> Option<usize> {
        if !(self.multiline && self.soft_wrap) {
            return None;
        }
        self.wrap
            .cache
            .filter(|cache| cache.width > px(0.0) && cache.rows > 0)
            .map(|cache| cache.rows)
            .or(self.wrap.last_rows.filter(|rows| *rows > 0))
    }

    pub(super) fn request_wrap_recompute(&mut self) {
        self.wrap.recompute_requested = true;
    }

    pub(super) fn bump_shape_style_epoch(&mut self) {
        self.layout.shape_style_epoch = self.layout.shape_style_epoch.wrapping_add(1).max(1);
        self.invalidate_layout_caches();
    }

    pub(super) fn bump_shape_style_epoch_preserving_wrap_rows(&mut self) {
        self.layout.shape_style_epoch = self.layout.shape_style_epoch.wrapping_add(1).max(1);
        self.invalidate_layout_caches_preserving_wrap_rows();
    }

    pub(super) fn queue_cursor_autoscroll(&mut self) {
        // The latest request owns the scroll.
        self.interaction.pending_top_reveal = None;
        self.interaction.pending_cursor_autoscroll = true;
        self.interaction.cursor_autoscroll_retries_remaining = TEXT_INPUT_CURSOR_AUTOSCROLL_RETRIES;
        self.interaction.cursor_autoscroll_layout_waits_remaining =
            TEXT_INPUT_CURSOR_AUTOSCROLL_RETRIES;
    }

    pub(super) fn trim_shape_caches(&mut self) {
        if self.layout.plain_line_cache.len() > TEXT_INPUT_SHAPE_CACHE_LIMIT {
            self.layout.plain_line_cache.clear();
        }
    }

    pub(super) fn shape_plain_line_cached(
        &mut self,
        line: LineShapeInput<'_>,
        precomputed_runs: Option<&[TextRun]>,
        shape_style: &TextShapeStyle<'_>,
        window: &mut Window,
    ) -> EditorLine {
        let key = ShapedRowCacheKey {
            line_ix: line.line_ix,
            font_size_key: f32::from(shape_style.font_size).round() as i32,
        };
        if let Some(cached) = self.layout.plain_line_cache.get(&key) {
            return cached.clone();
        }
        let shaped = self.shape_plain_line(line, precomputed_runs, shape_style, window);
        self.layout.plain_line_cache.insert(key, shaped.clone());
        self.trim_shape_caches();
        shaped
    }

    pub(super) fn shape_plain_line(
        &self,
        line: LineShapeInput<'_>,
        precomputed_runs: Option<&[TextRun]>,
        shape_style: &TextShapeStyle<'_>,
        window: &mut Window,
    ) -> EditorLine {
        let capped_text = build_shaping_text(line.line_text, TEXT_INPUT_MAX_LINE_SHAPE_BYTES);
        let owned_runs;
        let runs = if let Some(precomputed_runs) = precomputed_runs {
            precomputed_runs
        } else {
            owned_runs = runs_for_line(
                shape_style.base_font,
                shape_style.text_color,
                line.line_start,
                capped_text.as_ref(),
                shape_style.highlights,
            );
            owned_runs.as_slice()
        };
        EditorLine::shape(
            capped_text,
            shape_style.font_size,
            runs,
            None,
            self.tab_size,
            shape_style.reveal_whitespace,
            window,
        )
    }

    pub(super) fn mark_wrap_dirty_from_edit(
        &mut self,
        old_lines: Range<usize>,
        new_lines: Range<usize>,
    ) {
        if !(self.multiline && self.soft_wrap) || self.wrap.row_counts.is_empty() {
            return;
        }
        debug_assert_eq!(old_lines.start, new_lines.start);
        // Keep each previous height until shaping replaces it. Most edits
        // change no line boundaries and can reuse both prefix arrays.
        if old_lines.len() == new_lines.len() {
            self.wrap.row_counts_current[old_lines].fill(true);
        } else {
            if new_lines.len() > old_lines.len() {
                self.wrap.row_counts.splice(
                    old_lines.end..old_lines.end,
                    std::iter::repeat_n(1, new_lines.len() - old_lines.len()),
                );
            } else {
                self.wrap.row_counts.drain(new_lines.end..old_lines.end);
            }
            self.wrap.row_counts_current.splice(
                old_lines.clone(),
                std::iter::repeat_n(true, new_lines.len()),
            );
            self.wrap.invalidate_geometry();
            // A background snapshot still addresses the old line indices.
            if self.wrap.pending_job.take().is_some() {
                self.request_wrap_recompute();
            }
            for dirty in &mut self.wrap.dirty_ranges {
                dirty.start = if dirty.start >= old_lines.end {
                    dirty.start - old_lines.end + new_lines.end
                } else {
                    dirty.start.min(old_lines.start)
                };
                dirty.end = if dirty.end >= old_lines.end {
                    dirty.end - old_lines.end + new_lines.end
                } else if dirty.end > old_lines.start {
                    new_lines.end
                } else {
                    dirty.end
                };
            }
        }
        self.wrap.dirty_ranges.push(new_lines);
        self.wrap.last_rows = Some(self.wrap.projection().total_rows().max(1));
    }

    pub(super) fn take_normalized_wrap_dirty_ranges(
        &mut self,
        line_count: usize,
    ) -> Vec<Range<usize>> {
        let mut ranges = std::mem::take(&mut self.wrap.dirty_ranges);
        ranges.retain_mut(|range| {
            range.start = range.start.min(line_count);
            range.end = range.end.min(line_count);
            range.start < range.end
        });
        if ranges.is_empty() {
            return ranges;
        }

        ranges.sort_by(|a, b| a.start.cmp(&b.start).then(a.end.cmp(&b.end)));
        let mut merged: Vec<Range<usize>> = Vec::with_capacity(ranges.len());
        for range in ranges {
            if let Some(last) = merged.last_mut()
                && range.start <= last.end
            {
                last.end = last.end.max(range.end);
                continue;
            }
            merged.push(range);
        }
        merged
    }

    pub(super) fn substitute_display_text(
        &self,
        content: &TextModelSnapshot,
    ) -> Option<SharedString> {
        if content.is_empty() {
            Some(self.placeholder.clone())
        } else if self.masked {
            Some(mask_text_for_display(content.as_ref()).into())
        } else {
            None
        }
    }

    /// Wraps edited lines before layout, at the last frame's width and font, so
    /// this frame is laid out at their height. Prepaint corrects a resize.
    pub(super) fn measure_edited_wrap_rows(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.wrap.dirty_ranges.is_empty() {
            return;
        }
        self.measure_wrap_rows(window, cx, |input, line_count, _| {
            let dirty_ranges = input.take_normalized_wrap_dirty_ranges(line_count);
            // Left for prepaint to confirm at the final width.
            input.wrap.dirty_ranges.clone_from(&dirty_ranges);
            let dirty_line_count = dirty_ranges.iter().map(Range::len).sum::<usize>();
            if dirty_line_count > TEXT_INPUT_WRAP_DIRTY_SYNC_LINE_LIMIT {
                return Vec::new();
            }
            dirty_ranges.into_iter().flatten().collect()
        });
    }

    /// Wraps the lines of soft-wrapped text that are in `view`, measured from
    /// the top of the text, at the last frame's width and font. A host that
    /// lays something out beside the lines before they are laid out themselves
    /// has their final rows then. When there is something to do it takes some
    /// lines around `view` too, since every change of the rows makes work for
    /// the whole text.
    pub fn measure_rows_in(
        &mut self,
        view: Range<Pixels>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.measure_wrap_rows(window, cx, |input, line_count, window| {
            let line_height = input.effective_line_height(window);
            let geometry = input.line_geometry_for(line_count, line_height, window);
            let estimated = |view: Range<Pixels>| -> Vec<usize> {
                let lines = geometry.lines_between(view.start, view.end, 0);
                let is_estimated = |&line: &usize| !input.wrap.row_counts_current[line];
                lines.lines().filter(is_estimated).collect()
            };
            if estimated(view.clone()).is_empty() {
                return Vec::new();
            }
            let around = (view.end - view.start) / 3.0;
            estimated(view.start - around..view.end + around)
        });
    }

    /// Wraps the lines that `choose` picks out of so many, at the last frame's
    /// width and font. Does nothing before the first frame.
    fn measure_wrap_rows(
        &mut self,
        window: &mut Window,
        cx: &mut Context<Self>,
        choose: impl FnOnce(&mut Self, usize, &Window) -> Vec<usize>,
    ) {
        if !(self.multiline && self.soft_wrap) {
            return;
        }
        let Some((base_font, font_size)) = self.wrap.row_counts_font.clone() else {
            return;
        };
        let Some(wrap_width) = self
            .layout
            .bounds
            .map(|bounds| self.wrap.width_in(bounds))
            .filter(|width| self.wrap.row_counts_width == Some(width.round()))
        else {
            return;
        };
        let content = self.content.snapshot();
        let substitute_text = self.substitute_display_text(&content);
        let line_starts = LineStarts::for_display(substitute_text.as_deref(), &content);
        let line_count = line_starts.line_count().max(1);
        if self.wrap.row_counts.len() != line_count {
            return;
        }
        let lines = choose(self, line_count, window);

        let has_content = !content.is_empty();
        let line_source = match substitute_text.as_deref() {
            Some(text) => LineTextSource::whole(text, &line_starts),
            None => LineTextSource::Document(&content),
        };
        let mut rows_changed = false;
        for line_ix in lines {
            let line_start = line_starts.line_start(line_ix).unwrap_or(0);
            let line_text = line_source.line_text(line_ix);
            // Bold or italic highlights move wrap points.
            let highlights = has_content.then(|| {
                self.highlights_polling_provider(line_start..line_start + line_text.len(), cx)
            });
            let line_style = TextShapeStyle {
                base_font: &base_font,
                text_color: self.style.text,
                highlights: highlights.as_ref().map(|highlights| highlights.as_slice()),
                font_size,
                reveal_whitespace: false,
            };
            let wrapped = shape_wrapped_line(
                LineShapeInput {
                    line_ix,
                    line_start,
                    line_text: &line_text,
                },
                wrap_width,
                None,
                &line_style,
                self.tab_size,
                window,
            );
            rows_changed |= self.set_measured_wrap_rows(line_ix, wrapped.line_count());
        }
        if !rows_changed {
            return;
        }
        let rows = self.wrap.projection().total_rows().max(1);
        self.wrap.last_rows = Some(rows);
        if let Some(cache) = self.wrap.cache.as_mut() {
            cache.rows = rows;
        }
    }

    pub(super) fn prepare_wrap_measurements(
        &mut self,
        line_count: usize,
        width: Pixels,
        font: gpui::Font,
        font_size: Pixels,
    ) -> Vec<usize> {
        if self.wrap.row_counts.len() != line_count {
            self.wrap.invalidate_geometry();
            self.wrap.row_counts.resize(line_count, 1);
            self.wrap.row_counts_current.resize(line_count, false);
            self.request_wrap_recompute();
        }
        let wrap_font = (font, font_size);
        if self.wrap.row_counts_width != Some(width)
            || self.wrap.row_counts_font.as_ref() != Some(&wrap_font)
        {
            self.wrap.row_counts_width = Some(width);
            self.wrap.row_counts_font = Some(wrap_font);
            self.wrap.row_counts_current.fill(false);
            self.wrap.pending_job = None;
            self.request_wrap_recompute();
        }
        let dirty_ranges = self.take_normalized_wrap_dirty_ranges(line_count);
        let dirty_line_count = dirty_ranges.iter().map(Range::len).sum::<usize>();
        if dirty_line_count <= TEXT_INPUT_WRAP_DIRTY_SYNC_LINE_LIMIT {
            // A normal edit keeps its last measured height until we shape
            // its current text, even when the edited line is off-screen.
            // Feeding a monospace estimate through here first made the
            // same line shrink and grow again during a single keystroke.
            return dirty_ranges.into_iter().flatten().collect();
        }
        // Bulk replacements remain bounded. Prepaint still measures the
        // visible portion before drawing this frame.
        for range in dirty_ranges {
            self.wrap.row_counts_current[range].fill(false);
        }
        self.request_wrap_recompute();
        Vec::new()
    }

    pub(super) fn set_measured_wrap_rows(&mut self, line_ix: usize, rows: usize) -> bool {
        let rows = rows.max(1);
        let changed = self.wrap.row_counts[line_ix] != rows;
        if changed {
            self.wrap.row_counts[line_ix] = rows;
            // Another line can shrink by the same amount during this frame.
            // Comparing the total height alone would leave a stale gutter.
            self.wrap.ancestor_rows_stale = true;
            self.wrap.invalidate_geometry();
        }
        // Protect even an unchanged count: a late estimator may disagree with
        // shaping, including on the very frame that launched its job.
        self.wrap.row_counts_current[line_ix] = true;
        changed
    }

    pub(super) fn maybe_recompute_wrap_rows(
        &mut self,
        display_text: &str,
        line_starts: &[usize],
        rounded_wrap_width: Pixels,
        font_size: Pixels,
        line_count: usize,
        cx: &mut Context<Self>,
    ) {
        if !self.wrap.recompute_requested {
            return;
        }
        let width_key = wrap_width_cache_key(rounded_wrap_width);
        let wrap_columns = wrap_columns_for_width(rounded_wrap_width, font_size);
        let synchronous = line_count <= TEXT_INPUT_WRAP_SYNC_LINE_THRESHOLD;
        let tab_size = self.tab_size;
        let changed = estimate_wrap_rows_budgeted(
            display_text,
            line_starts,
            wrap_columns,
            tab_size,
            &mut self.wrap.row_counts,
            &self.wrap.row_counts_current,
            if synchronous {
                Duration::MAX
            } else {
                Duration::from_millis(TEXT_INPUT_WRAP_FOREGROUND_BUDGET_MS)
            },
        );
        if changed {
            self.wrap.invalidate_geometry();
            self.wrap.ancestor_rows_stale = true;
        }
        self.wrap.row_counts_width = Some(rounded_wrap_width);
        self.wrap.recompute_requested = false;
        self.wrap.pending_job = None;
        if synchronous {
            return;
        }

        let sequence = self.wrap.recompute_sequence.wrapping_add(1).max(1);
        self.wrap.recompute_sequence = sequence;
        self.wrap.pending_job = Some(PendingWrapJob {
            sequence,
            width_key,
            line_count,
            wrap_columns,
        });

        let snapshot = display_text.to_string();
        let estimate = cx
            .background_executor()
            .spawn(async move { estimate_wrap_rows_for_text(&snapshot, wrap_columns, tab_size) });
        cx.spawn(
            async move |input: gpui::WeakEntity<TextInput>, cx: &mut gpui::AsyncApp| {
                let rows = estimate.await;
                let _ = input.update(cx, |input, cx| {
                    input.complete_wrap_recompute_job(sequence, width_key, line_count, rows, cx);
                });
            },
        )
        .detach();
    }

    pub(super) fn complete_wrap_recompute_job(
        &mut self,
        sequence: u64,
        width_key: i32,
        line_count: usize,
        mut rows: Vec<usize>,
        cx: &mut Context<Self>,
    ) {
        let Some(job) = self.wrap.pending_job else {
            return;
        };
        if job.sequence != sequence || job.width_key != width_key || job.line_count != line_count {
            return;
        }

        rows.resize(line_count, 1);
        let mut changed = false;
        for (ix, rows) in rows.into_iter().enumerate() {
            if !self.wrap.row_counts_current[ix] && self.wrap.row_counts[ix] != rows.max(1) {
                self.wrap.row_counts[ix] = rows.max(1);
                changed = true;
            }
        }
        if changed {
            self.wrap.invalidate_geometry();
        }
        self.wrap.pending_job = None;
        self.wrap.last_rows = Some(self.wrap.projection().total_rows().max(1));
        self.wrap.cache = None;
        cx.notify();
    }
}

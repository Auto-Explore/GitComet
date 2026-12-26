use super::helpers::*;
use super::*;

impl DiffRenderer {
    pub(super) fn is_rendered_markdown_diff_active(&self) -> bool {
        self.is_markdown_preview_active() && !self.is_file_preview_active()
    }

    /// Remembers the block navigation landed on at visual row `target`, for
    /// the accent bar that marks it.
    pub(in crate::view::panes::diff) fn focus_change_block_at(&mut self, target: usize) {
        let rows = self.change_at(target);
        self.diff_focused_change_block = rows.map(|rows| DiffFocusedChangeBlock {
            anchor: target,
            sides: self.diff_block_change_sides(rows.clone()),
            rows,
            layout: self.diff_visible_layout_key(),
        });
    }

    /// The inverse of [`Self::diff_source_mapped_ix_for_visible_ix`].
    pub(super) fn diff_source_visible_ix_for_mapped_ix(&self, mapped_ix: usize) -> Option<usize> {
        if self.is_collapsed_diff_projection_active() {
            return self
                .collapsed_visible_ix_at_or_below_row(mapped_ix)
                .filter(|&ix| self.collapsed_diff_visible_rows[ix].row_ix() == Some(mapped_ix));
        }
        if let Some(map) = self.diff_visible_inline_map.as_ref() {
            return map.visible_ix_for_src_ix(mapped_ix);
        }
        if self.diff_visible_indices.is_empty()
            || self
                .diff_visible_indices
                .get(mapped_ix)
                .is_some_and(|visible_mapped_ix| *visible_mapped_ix == mapped_ix)
        {
            return Some(mapped_ix);
        }
        let visible_ix = self
            .diff_visible_indices
            .partition_point(|visible_mapped_ix| *visible_mapped_ix < mapped_ix);
        self.diff_visible_indices
            .get(visible_ix)
            .is_some_and(|visible_mapped_ix| *visible_mapped_ix == mapped_ix)
            .then_some(visible_ix)
    }

    /// The first collapsed row that shows file row `row_ix` or a row below it.
    pub(super) fn collapsed_visible_ix_at_or_below_row(&self, row_ix: usize) -> Option<usize> {
        let rows = &self.collapsed_diff_visible_rows;
        // Rows grow down the list; a hunk header sorts with the row below it.
        let ix = super::helpers::first_not_before(rows.len(), |ix| {
            rows[ix..]
                .iter()
                .find_map(|row| row.row_ix())
                .is_some_and(|row| row < row_ix)
        });
        (ix..rows.len()).find(|&ix| rows[ix].row_ix().is_some())
    }

    fn diff_row_focus_visible_range(&self) -> Option<(usize, usize)> {
        self.diff_selection_range
            .map(|(a, b)| (a.min(b), a.max(b)))
            .or_else(|| self.diff_selection_anchor.map(|ix| (ix, ix)))
    }

    pub(in crate::view) fn diff_focus_visible_range(&self) -> Option<(usize, usize)> {
        self.diff_text_selection_visible_range()
            .or_else(|| self.diff_row_focus_visible_range())
    }

    /// Shared by the keys and the toolbar buttons so both agree on reachability.
    pub(in crate::view) fn diff_nav_prev_target_ix(&self, entries: &[usize]) -> Option<usize> {
        let current = self.diff_focus_visible_range().map(|(start, _end)| start);
        diff_navigation::diff_nav_prev_target(entries, current)
    }

    pub(in crate::view) fn diff_nav_next_target_ix(&self, entries: &[usize]) -> Option<usize> {
        let current = self.diff_focus_visible_range().map(|(_start, end)| end);
        diff_navigation::diff_nav_next_target(entries, current)
    }

    fn clear_diff_navigation_selection(&mut self) {
        self.clear_diff_text_selection();
        self.diff_selection_range = None;
    }

    pub(in crate::view) fn scroll_diff_to_item_strict(
        &mut self,
        target: usize,
        strategy: gpui::ScrollStrategy,
    ) {
        // The rendered markdown diff flows, so its rows are revealed once laid out.
        if self.is_rendered_markdown_diff_active() {
            match strategy {
                gpui::ScrollStrategy::Top => self.markdown_interaction.reveal.request_top(target),
                _ => self.markdown_interaction.reveal.request(target),
            }
            return;
        }
        let target = self.diff_list_index(target);
        self.reveal_diff_list_row(target, strategy, super::scroll::RevealColumns::Both);
    }

    fn has_active_diff_target(&self) -> bool {
        self.rendered_diff_target().is_some()
    }

    fn navigate_diff_change(&mut self, previous: bool, cx: &mut gpui::Context<Self>) -> bool {
        if let Some(stream) = self.stream_body().cloned() {
            return stream.update(cx, |stream, cx| stream.step_change(previous, cx));
        }
        if !self.has_active_diff_target() {
            return false;
        }

        if let Some(diff) = self.comparison_pane().cloned() {
            return diff.update(cx, |pane, cx| {
                cx.notify();
                pane.navigate_diff_change(previous, cx)
            });
        }

        if self.is_conflict_resolver_active() {
            if self.is_conflict_rendered_preview_active() || self.merge_view().is_none() {
                return false;
            }
            self.merge_step(
                if previous {
                    super::merge::MergeStep::PreviousConflict
                } else {
                    super::merge::MergeStep::NextConflict
                },
                cx,
            );
            return true;
        }

        if self.is_file_preview_active() {
            return false;
        }

        if previous {
            self.diff_jump_prev();
        } else {
            self.diff_jump_next();
        }
        true
    }

    /// Change navigation from outside the diff hands it keyboard focus once
    /// it outlines a block, so S and U then act on that block.
    pub(in crate::view) fn focus_diff_after_navigation(
        &self,
        window: &mut gpui::Window,
        cx: &mut gpui::Context<Self>,
    ) {
        if let Some(diff) = self.comparison_pane().cloned() {
            diff.update(cx, |pane, cx| pane.focus_diff_after_navigation(window, cx));
            return;
        }
        if !self.diff_search_active && self.live_focused_change_block().is_some() {
            window.focus(&self.diff_panel_focus_handle, cx);
        }
    }

    pub(in crate::view) fn navigate_prev_diff_change(
        &mut self,
        cx: &mut gpui::Context<Self>,
    ) -> bool {
        self.navigate_diff_change(true, cx)
    }

    pub(in crate::view) fn navigate_next_diff_change(
        &mut self,
        cx: &mut gpui::Context<Self>,
    ) -> bool {
        self.navigate_diff_change(false, cx)
    }

    fn navigate_search_match_or_diff_change(
        &mut self,
        previous: bool,
        cx: &mut gpui::Context<Self>,
    ) -> bool {
        if let Some(diff) = self.comparison_pane().cloned() {
            return diff.update(cx, |pane, cx| {
                cx.notify();
                pane.navigate_search_match_or_diff_change(previous, cx)
            });
        }
        if self.diff_search_active {
            self.diff_search_step(!previous);
            return true;
        }
        self.navigate_diff_change(previous, cx)
    }

    pub(in crate::view) fn navigate_prev_search_match_or_diff_change(
        &mut self,
        cx: &mut gpui::Context<Self>,
    ) -> bool {
        self.navigate_search_match_or_diff_change(true, cx)
    }

    pub(in crate::view) fn navigate_next_search_match_or_diff_change(
        &mut self,
        cx: &mut gpui::Context<Self>,
    ) -> bool {
        self.navigate_search_match_or_diff_change(false, cx)
    }

    pub(in crate::view) fn diff_jump_prev(&mut self) {
        let entries = self.diff_nav_entries();
        self.diff_jump(entries, true);
    }

    pub(in crate::view) fn diff_jump_next(&mut self) {
        let entries = self.diff_nav_entries();
        self.diff_jump(entries, false);
    }

    fn diff_jump(&mut self, entries: std::rc::Rc<[usize]>, previous: bool) {
        self.diff_stage_advance = None;
        if entries.is_empty() {
            return;
        }
        let target = if previous {
            self.diff_nav_prev_target_ix(&entries)
        } else {
            self.diff_nav_next_target_ix(&entries)
        };

        let Some(target) = target else {
            // Past the last stop: collapse to the edge being left. With nothing
            // focused, leave it so the first stop stays reachable.
            if let Some((start, end)) = self.diff_focus_visible_range() {
                let current = if previous { start } else { end };
                self.clear_diff_navigation_selection();
                self.diff_selection_anchor = Some(current);
            }
            return;
        };

        self.scroll_diff_to_item_strict(target, gpui::ScrollStrategy::Center);
        // Anchor only, like a line click: the block's bar and outline mark
        // where navigation is, so its first row gets no selection wash.
        self.clear_diff_navigation_selection();
        self.diff_selection_anchor = Some(target);
        self.focus_change_block_at(target);
    }

    pub(super) fn diff_content_revs(&self) -> (u64, u64) {
        (
            self.rendered_patch_diff_rev(),
            self.rendered_file_diff_rev(),
        )
    }

    /// S staged lines from `first_row` (a visual row) on: once the diff
    /// reloads, outline the block that then sits where they were.
    pub(in crate::view) fn arm_stage_advance(&mut self, first_row: usize) {
        let blocks_above = self.changes_before(first_row);
        self.diff_stage_advance = Some(DiffStageAdvance {
            blocks_above,
            revs: self.diff_content_revs(),
        });
    }

    /// Runs the advance S armed, once the reloaded diff's rows are built.
    pub(in crate::view) fn maybe_advance_after_stage(&mut self) {
        let Some(advance) = self.diff_stage_advance else {
            return;
        };
        let revs = self.diff_content_revs();
        // The patch can arrive first and clear diff_reload_in_flight. Advancing
        // on the retained file rows would lose the outline at the provider swap.
        let rows_ready = if self.lists_file_diff_rows() {
            revs.1 != advance.revs.1
                && self.file_diff_cache_rev == revs.1
                && self.file_diff_cache_inflight.is_none()
        } else {
            revs.0 != advance.revs.0
        };
        if self.diff_cache_rev != revs.0 || self.diff_actions_busy() || !rows_ready {
            return;
        }
        self.diff_stage_advance = None;
        let entries = self.diff_nav_entries();
        // Past the last block, the one before it; none left, no outline.
        let Some(&target) = entries.get(advance.blocks_above).or(entries.last()) else {
            self.diff_focused_change_block = None;
            return;
        };
        self.scroll_diff_to_item_strict(target, gpui::ScrollStrategy::Center);
        self.clear_diff_navigation_selection();
        self.diff_selection_anchor = Some(target);
        self.focus_change_block_at(target);
    }

    pub(super) fn has_visible_diff_rows(&self) -> bool {
        if self.is_rendered_markdown_diff_active() {
            self.diff_markdown.cache_repo_id == self.diff_source_id()
                && self.diff_markdown.cache_target.as_ref() == self.rendered_diff_target()
                && self.diff_markdown.cache_rev == self.rendered_file_diff_rev()
                && self
                    .markdown_preview_row_count()
                    .is_some_and(|rows| rows > 0)
        } else {
            self.diff_visible_len() > 0
        }
    }

    pub(in crate::view) fn maybe_autoscroll_diff_to_first_change(&mut self) {
        // A section loading near the stream's viewport must not pull the
        // stream to its first change.
        if self.is_stream_section() || self.holds_history_viewport() {
            self.diff_autoscroll_pending = false;
            return;
        }
        if !self.diff_autoscroll_pending || self.review_diff_is_loading() {
            return;
        }
        if self.diff_search_has_query() {
            self.diff_autoscroll_pending = false;
            self.review_file_jump = None;
            return;
        }
        if !self.has_visible_diff_rows() {
            return;
        }
        if self.review_file_jump.is_none() && self.restore_review_position() {
            return;
        }

        let entries = self.diff_nav_entries();
        let review_landing = self.review_file_jump.as_ref().filter(|jump| {
            self.active_repo_id() == Some(jump.repo)
                && self.rendered_diff_target() == Some(&jump.to)
        });
        let lands_on_last = review_landing.map(|jump| jump.last);
        let target = if lands_on_last == Some(true) {
            entries.last().copied()
        } else {
            self.change_to_open_at(&entries)
        }
        .unwrap_or(0);
        if lands_on_last.is_some() {
            self.review_file_jump = None;
        }

        // Strict: the scroll offset survives a target change, and centring
        // clamps to the top when the first block is near it, keeping a
        // collapsed hunk's header in view.
        self.scroll_diff_to_item_strict(target, gpui::ScrollStrategy::Center);
        // A hosted pane reports its selection to the extension that made
        // it; opening at a change is not selecting it.
        if self.hosted_decor.is_none() || self.compared_merge().is_some() {
            self.diff_selection_anchor = Some(target);
            self.diff_selection_range = None;
        }
        if entries.is_empty() {
            self.diff_focused_change_block = None;
        } else {
            self.focus_change_block_at(target);
        }
        self.diff_autoscroll_pending = false;
    }
}

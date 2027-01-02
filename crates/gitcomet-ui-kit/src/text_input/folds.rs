//! What a fold means for the caret and for edits. Nobody sees the lines in it,
//! so the caret goes past them, and nothing but a selection that covers all of
//! them deletes them.

use super::TextInput;
use gpui::Context;
use std::ops::Range;

impl TextInput {
    /// `offset`, or the nearest place beyond the fold that hides it: below when
    /// the caret goes `forward`, else above.
    pub(super) fn outside_folds(&self, offset: usize, forward: bool) -> usize {
        if self.row_gaps.is_empty() {
            return offset;
        }
        let content = self.content.snapshot();
        let line = content.row_for_offset(offset);
        if !self.row_gaps.hides(line) {
            return offset;
        }
        let below = self.row_gaps.shown_from(line);
        let below = (below < content.line_count()).then(|| content.line_range(below).start);
        let above = self.row_gaps.shown_up_to(line);
        let above = above.map(|line| content.line_range(line).end);
        let place = if forward {
            below.or(above)
        } else {
            above.or(below)
        };
        // With every line hidden no place is better.
        place.unwrap_or(offset)
    }

    /// Whether `range` starts or ends in a fold without covering all of it.
    pub(super) fn cuts_fold(&self, range: &Range<usize>) -> bool {
        if self.row_gaps.is_empty() {
            return false;
        }
        let content = self.content.snapshot();
        [range.start, range.end].into_iter().any(|offset| {
            let Some(fold) = self.row_gaps.fold_at(content.row_for_offset(offset)) else {
                return false;
            };
            let start = content.line_range(fold.start).start;
            let end = content.line_range_with_terminator(fold.end - 1).end;
            range.is_empty() || range.start > start || range.end < end
        })
    }

    /// Take the caret and the ends of the selection out of the folds, after
    /// those or the text changed.
    pub(super) fn leave_folds(&mut self) {
        if !self.cuts_fold(&self.selection.range) {
            return;
        }
        let Range { start, end } = self.selection.range;
        let first = self.outside_folds(start, true);
        // Both ends can be in the same fold.
        let last = if start == end {
            first
        } else {
            self.outside_folds(end, false).max(first)
        };
        self.selection.range = first..last;
        self.selection.reversed &= first < last;
    }

    /// Select what a key deletes from the caret to `target`. Nothing when
    /// hidden lines are between, because nobody would see them go.
    pub(super) fn select_to_delete(&mut self, target: usize, cx: &mut Context<Self>) -> bool {
        if !self.row_gaps.is_empty() {
            let content = self.content.snapshot();
            let line = |offset| content.row_for_offset(offset);
            let caret = self.cursor_offset();
            let lines = line(caret.min(target))..line(caret.max(target)) + 1;
            if self.row_gaps.shown(lines.clone()).len() < lines.len() {
                return false;
            }
        }
        self.extend_selection_to(target, cx);
        true
    }
}

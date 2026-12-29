//! Text typed into the result.

use super::{ChangeCount, MergeDocument, ResultBytes, overlap};
use gitcomet_text::rope::Rope;
use gpui_sum_tree::{Bias, Dimensions};
use std::ops::Range;

impl MergeDocument {
    /// Follow an edit somebody made in the result: `replaced` became `inserted`
    /// bytes, which gave the text `result`.
    ///
    /// Text typed into a change decides it. At the start of a change the caret
    /// is on its first line, so text typed there is part of it, while text
    /// typed right below it is not. Lines pasted at an undecided conflict that
    /// has no text become its text.
    pub fn note_edit(&mut self, replaced: Range<usize>, inserted: usize, result: &Rope) {
        self.state.len = (self.state.len + inserted).saturating_sub(replaced.len());
        debug_assert_eq!(result.len(), self.state.len);
        let inserted_end = replaced.start + inserted;
        let starts_line = |offset: usize| result.offset_to_point(offset).column == 0;
        let is_lines = replaced.is_empty()
            && starts_line(replaced.start)
            && starts_line(inserted_end)
            && !result
                .text_for_range(replaced.start..inserted_end)
                .trim()
                .is_empty();

        let mut cursor = self
            .state
            .records
            .cursor::<Dimensions<ResultBytes, ChangeCount>>(());
        cursor.seek(&ResultBytes(replaced.start), Bias::Left);
        let first = cursor.start().1.0;
        // Where the record starts before and after the edit.
        let mut before = cursor.start().0.0;
        let mut after = before;
        // The nearest piece of text below the edit takes what it inserted.
        let mut to_insert = inserted;
        // Bytes that go to the unchanged text of the next record.
        let mut carried = 0;
        let mut records = Vec::new();
        for record in cursor {
            if before > replaced.end {
                break;
            }
            let unchanged = before..before + record.gap;
            let own = unchanged.end..unchanged.end + record.len;
            before = own.end;

            let mut next = record.clone();
            next.gap = next.gap + carried - overlap(&unchanged, &replaced);
            carried = 0;
            let removed = overlap(&own, &replaced);
            next.len -= removed;
            let takes_text = if own.is_empty() {
                own.start == replaced.start && record.is_open_conflict() && is_lines
            } else {
                // The last line of the result can end without a newline.
                own.contains(&replaced.start)
                    || (own.end == replaced.start && !starts_line(own.end))
            };
            let mut taken = 0;
            if takes_text {
                taken = std::mem::take(&mut to_insert);
                next.len += taken;
            } else if replaced.start < own.start {
                next.gap += std::mem::take(&mut to_insert);
            }

            // Its first line became the end of the line above.
            let is_joined =
                own.start == replaced.end && !own.is_empty() && !starts_line(inserted_end);
            let is_surrounded = own.start > replaced.start && own.end < replaced.end;
            if removed > 0
                || taken > 0
                || (is_joined && !replaced.is_empty())
                || (is_surrounded && !record.decision.is_resolved())
            {
                next.decision.edited = true;
                next.decision.rule = None;
            }

            let position = after + next.gap;
            if next.len == 0 && position < result.len() {
                // A change without text stands between two lines.
                let column = result.offset_to_point(position).column as usize;
                carried = if column <= next.gap { column } else { 0 };
                next.gap -= carried;
            }
            after += next.gap + next.len;
            records.push(next);
        }

        let end = first + records.len();
        if carried > 0
            && let Some(mut record) = self.state.records_in(end..end + 1).pop()
        {
            record.gap += carried;
            records.push(record);
        }
        self.state.splice(first..first + records.len(), records);
    }
}

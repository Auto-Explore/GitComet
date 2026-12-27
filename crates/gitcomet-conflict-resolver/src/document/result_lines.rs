//! The lines the changes are on in the result.

use super::{MergeDocument, lines_of};
use gitcomet_text::rope::Rope;
use std::ops::{Deref, Range};

/// The lines of every change in the result, in order.
///
/// After an edit, only the changes beside it are looked up in the text. The
/// others are where they were, or below by as many lines as the edit added.
#[derive(Clone, Debug, Default, Eq, PartialEq)]
pub struct ResultLines {
    lines: Vec<Range<usize>>,
    /// The bytes those lines were found for.
    bytes: Vec<Range<usize>>,
    line_count: usize,
}

impl ResultLines {
    /// Those of `document`, which reads `result`.
    pub fn of(document: &MergeDocument, result: &Rope) -> Self {
        let bytes: Vec<_> = document.result_ranges().collect();
        Self {
            lines: bytes
                .iter()
                .map(|bytes| lines_of(bytes.clone(), result))
                .collect(),
            bytes,
            line_count: result.line_count() as usize,
        }
    }

    /// Follow an edit that put `inserted` bytes in the place of `replaced`,
    /// after which `document` reads `result`. Its changes can be others now.
    pub fn note_edit(
        &mut self,
        replaced: Range<usize>,
        inserted: usize,
        document: &MergeDocument,
        result: &Rope,
    ) {
        let last_row = result.offset_to_point(replaced.start + inserted).row;
        let last_line = result.line_range(last_row);
        let line_count = std::mem::replace(&mut self.line_count, result.line_count() as usize);

        let known = self.lines.len();
        let count = document.changes().len();
        self.lines.resize(count, 0..0);
        self.bytes.resize(count, 0..0);
        let places = self.lines.iter_mut().zip(&mut self.bytes);
        for ((index, bytes), (lines, own)) in document.result_ranges().enumerate().zip(places) {
            let is_above = bytes.end <= replaced.start && *own == bytes;
            // The text from the next line on is the same.
            let is_below = bytes.start > last_line.end
                && own.start + inserted == bytes.start + replaced.len()
                && own.len() == bytes.len();
            if index >= known || !(is_above || is_below) {
                *lines = lines_of(bytes.clone(), result);
            } else if is_below {
                let moved = |line: usize| line + self.line_count - line_count;
                *lines = moved(lines.start)..moved(lines.end);
            }
            *own = bytes;
        }
    }
}

impl Deref for ResultLines {
    type Target = [Range<usize>];

    fn deref(&self) -> &Self::Target {
        &self.lines
    }
}

//! The lines of a text that read like conflict markers.

use gitcomet_core::conflict_session::{ConflictBlocks, MarkerSize};
use gitcomet_text::rope::Rope;
use memchr::memchr_iter;
use std::ops::Range;

/// A line that starts with a marker.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
struct MarkerLine {
    start: usize,
    marker: u8,
    length: usize,
}

impl MarkerLine {
    /// The line of `text` that starts at `start`, with `marker`, if it can be a
    /// conflict marker.
    fn at(text: &Rope, start: usize, marker: u8, size: MarkerSize) -> Option<Self> {
        let mut length = 0;
        let mut next = None;
        for chunk in text.chunks_in_range(start..text.len()) {
            let own = chunk.bytes().take_while(|&byte| byte == marker).count();
            length += own;
            next = chunk.as_bytes().get(own).copied();
            if next.is_some() {
                break;
            }
        }
        size.is_marker(length, next).then_some(Self {
            start,
            marker,
            length,
        })
    }
}

/// The lines of the result that can be conflict markers, which there are few
/// of. Following an edit does not take longer in a longer text.
#[derive(Clone, Debug, Default, Eq, PartialEq)]
pub struct MarkerLines {
    size: MarkerSize,
    lines: Vec<MarkerLine>,
    mark_a_conflict: bool,
}

impl MarkerLines {
    /// Those of `text`, where the file has markers of this `size`.
    pub fn of(text: &Rope, size: MarkerSize) -> Self {
        let mut own = Self {
            size,
            lines: Vec::new(),
            mark_a_conflict: false,
        };
        own.read_again(0..0, 0..text.len(), text);
        own
    }

    /// Whether some of them mark a whole conflict: one that was pasted, or one
    /// of a file about them. Single ones, such as the line below a Markdown
    /// heading, mean nothing.
    pub fn mark_a_conflict(&self) -> bool {
        self.mark_a_conflict
    }

    /// Follow an edit that put `inserted` bytes in the place of `replaced`,
    /// which gave `text`.
    pub fn note_edit(&mut self, replaced: Range<usize>, inserted: usize, text: &Rope) {
        let row = |offset| text.line_range(text.offset_to_point(offset).row);
        let start = row(replaced.start).start;
        let end = row(replaced.start + inserted).end;
        let above = self.lines.partition_point(|line| line.start < start);
        let below = self
            .lines
            .partition_point(|line| line.start <= replaced.end);
        for line in &mut self.lines[below..] {
            line.start = line.start + inserted - replaced.len();
        }
        self.read_again(above..below, start..end, text);
    }

    /// Put what the lines in `bytes` of `text` say in the place of the lines
    /// `known`.
    fn read_again(&mut self, known: Range<usize>, bytes: Range<usize>, text: &Rope) {
        let mut found = Vec::new();
        let mut starts_line = true;
        let mut offset = bytes.start;
        for chunk in text.chunks_in_range(bytes) {
            let chunk = chunk.as_bytes();
            let first = starts_line.then_some(0);
            let others = memchr_iter(b'\n', chunk).map(|newline| newline + 1);
            for start in first.into_iter().chain(others) {
                if let Some(&marker @ (b'<' | b'=' | b'>')) = chunk.get(start) {
                    found.extend(MarkerLine::at(text, offset + start, marker, self.size));
                }
            }
            starts_line = chunk.last() == Some(&b'\n');
            offset += chunk.len();
        }
        let same = self.lines[known.clone()]
            .iter()
            .map(|line| (line.marker, line.length));
        let is_same = same.eq(found.iter().map(|line| (line.marker, line.length)));
        self.lines.splice(known, found);
        if !is_same {
            let mut blocks = ConflictBlocks::default();
            let mut lines = self.lines.iter();
            self.mark_a_conflict = lines.any(|line| blocks.is_closed_by(line.marker, line.length));
        }
    }
}

//! The text of a file that marks conflicts.

use crate::document::MergeSide;
use gitcomet_core::conflict_session::{
    ParsedConflictBlockRanges, ParsedConflictSegmentRanges, parse_conflict_marker_ranges,
};
use memchr::memmem;
use std::cell::OnceCell;
use std::ops::Range;

/// A conflict that a file marks.
pub(super) struct Marked {
    /// The piece of the file that it is.
    pub(super) piece: usize,
    parsed: ParsedConflictBlockRanges,
}

impl Marked {
    pub(super) fn bytes(&self) -> Range<usize> {
        self.parsed.marker_start..self.parsed.marker_end
    }
}

/// The text of a file in pieces: its lines, and whole conflicts with their
/// markers.
pub(super) struct FileText<'a> {
    text: &'a str,
    /// Where every piece starts, and where the last one ends.
    starts: Vec<usize>,
    pub(super) marked: Vec<Marked>,
    /// What looks like a marked conflict but is the text of a side.
    pub(super) literal: Vec<Range<usize>>,
}

/// What a text says from every line on that can open a marked conflict.
fn openings(text: &str) -> impl Iterator<Item = &str> {
    let found = memmem::find_iter(text.as_bytes(), "<<<<<<<");
    found
        .filter(|&at| at == 0 || text.as_bytes()[at - 1] == b'\n')
        .map(|at| &text[at..])
}

impl<'a> FileText<'a> {
    /// `sides` are the texts of both sides.
    pub(super) fn new(text: &'a str, sides: [&str; 2]) -> Self {
        let mut file = Self {
            text,
            starts: Vec::new(),
            marked: Vec::new(),
            literal: Vec::new(),
        };
        let own_openings = OnceCell::new();
        // Both sides can have changed something in it, each on its own.
        let is_text_of_a_side = |parsed: &ParsedConflictBlockRanges| {
            let openings = own_openings
                .get_or_init(|| sides.into_iter().flat_map(openings).collect::<Vec<_>>());
            openings.iter().any(|own| {
                let mut own = own.lines();
                let mut lines = text[parsed.marker_start..parsed.theirs.start].lines();
                lines.all(|line| own.next() == Some(line))
            })
        };
        for segment in parse_conflict_marker_ranges(text) {
            let lines = match segment {
                ParsedConflictSegmentRanges::Text(range) => range,
                ParsedConflictSegmentRanges::Conflict(parsed) if is_text_of_a_side(&parsed) => {
                    let bytes = parsed.marker_start..parsed.marker_end;
                    file.literal.push(bytes.clone());
                    bytes
                }
                ParsedConflictSegmentRanges::Conflict(parsed) => {
                    let piece = file.starts.len();
                    file.starts.push(parsed.marker_start);
                    file.marked.push(Marked { piece, parsed });
                    continue;
                }
            };
            let mut start = lines.start;
            for line in text[lines].split_inclusive('\n') {
                file.starts.push(start);
                start += line.len();
            }
        }
        file.starts.push(text.len());
        file
    }

    pub(super) fn piece_count(&self) -> usize {
        self.starts.len() - 1
    }

    pub(super) fn bytes(&self, pieces: &Range<usize>) -> Range<usize> {
        self.starts[pieces.start]..self.starts[pieces.end]
    }

    pub(super) fn slice(&self, bytes: Range<usize>) -> &'a str {
        &self.text[bytes]
    }

    /// The first line of a piece.
    pub(super) fn line(&self, piece: usize) -> &'a str {
        let text = self.slice(self.bytes(&(piece..piece + 1)));
        text.lines().next().unwrap_or_default()
    }

    /// What the file says that a side has in a marked conflict.
    pub(super) fn side(&self, marked: &Marked, side: MergeSide) -> &'a str {
        self.slice(match side {
            MergeSide::Local => marked.parsed.ours.clone(),
            MergeSide::Remote => marked.parsed.theirs.clone(),
        })
    }

    pub(super) fn base(&self, marked: &Marked) -> Option<&'a str> {
        Some(self.slice(marked.parsed.base.clone()?))
    }

    /// The conflicts among some pieces, counted from the top of the file.
    pub(super) fn marked_in(&self, pieces: &Range<usize>) -> Range<usize> {
        let above = |piece| self.marked.partition_point(|marked| marked.piece < piece);
        above(pieces.start)..above(pieces.end)
    }

    /// The piece that starts at a byte, or the end.
    pub(super) fn piece_at(&self, byte: usize) -> Option<usize> {
        self.starts.binary_search(&byte).ok()
    }

    /// Where `lines` end if they are what the file says from the byte `start`
    /// on.
    pub(super) fn end_of<'b>(
        &self,
        start: usize,
        lines: impl Iterator<Item = &'b str>,
    ) -> Option<usize> {
        let mut own = self.text[start..].split_inclusive('\n');
        let mut end = start;
        for line in lines {
            let next = own.next()?;
            if next.lines().next() != Some(line) {
                return None;
            }
            end += next.len();
        }
        Some(end)
    }
}

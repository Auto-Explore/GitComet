//! The text of a file that marks conflicts.

use crate::document::marked::begun_in;
use crate::document::{ChangeDecision, MarkerStyle, MergeDocument, MergeSide};
use gitcomet_core::conflict_session::{
    MarkerSize, ParsedConflictBlockRanges, ParsedConflictSegmentRanges,
    parse_conflict_marker_ranges_of_versions,
};
use memchr::memchr_iter;
use std::cell::OnceCell;
use std::ops::Range;

/// A conflict that a file marks.
pub(super) struct Marked {
    /// The piece of the file that it is.
    pub(super) piece: usize,
    parsed: ParsedConflictBlockRanges,
    /// What was decided about one of its sides, which the file does not say.
    pub(super) begun: ChangeDecision,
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
    /// What looks like a marked conflict but is the text of a version.
    pub(super) literal: Vec<Range<usize>>,
}

/// What a text says from every line on that can open a marked conflict.
fn openings(text: &str, size: MarkerSize) -> impl Iterator<Item = &str> {
    let below = memchr_iter(b'\n', text.as_bytes()).map(|newline| newline + 1);
    let starts = [0].into_iter().chain(below);
    starts
        .map(|start| &text[start..])
        .filter(move |text| size.marker_in(text.as_bytes(), b'<').is_some())
}

impl<'a> FileText<'a> {
    /// `versions` are the texts that are merged. They can have what looks like
    /// marked conflicts, which are not those of this merge. `before` is the
    /// merge that wrote the file, if it is still there.
    pub(super) fn new(
        text: &'a str,
        versions: &[&str],
        size: MarkerSize,
        before: Option<&MergeDocument>,
    ) -> Self {
        let mut file = Self {
            text,
            starts: Vec::new(),
            marked: Vec::new(),
            literal: Vec::new(),
        };
        let own_openings = OnceCell::new();
        // Both sides can have changed something in it, each on its own. So only
        // its text above `theirs` is looked for.
        let is_text_of_a_version = |block: &str| {
            let openings = own_openings.get_or_init(|| {
                let openings = versions.iter().flat_map(|text| openings(text, size));
                openings.collect::<Vec<_>>()
            });
            openings.iter().any(|own| {
                let mut own = own.lines();
                block.lines().all(|line| own.next() == Some(line))
            })
        };
        let segments = parse_conflict_marker_ranges_of_versions(text, size, is_text_of_a_version);
        let mut begun = begun_in(before, &segments).into_iter();
        for segment in segments {
            let lines = match segment {
                ParsedConflictSegmentRanges::Text(range) => range,
                ParsedConflictSegmentRanges::Conflict(parsed) => {
                    let begun = begun.next().unwrap_or_default();
                    let bytes = parsed.marker_start..parsed.marker_end;
                    if !is_text_of_a_version(&text[parsed.marker_start..parsed.theirs.start]) {
                        let piece = file.starts.len();
                        file.starts.push(bytes.start);
                        file.marked.push(Marked {
                            piece,
                            parsed,
                            begun,
                        });
                        continue;
                    }
                    file.literal.push(bytes.clone());
                    bytes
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

    /// How it marks conflicts, if it does.
    pub(super) fn style(&self) -> Option<MarkerStyle> {
        let first = self.marked.first()?;
        Some(MarkerStyle::of(self.text, &first.parsed))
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

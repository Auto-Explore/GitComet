//! Writing the result to a file while conflicts are still undecided.

use super::{MergeChange, MergeDocument, MergeInput};
use gitcomet_core::conflict_output::{
    ConflictMarkerLabels, ConflictOutputBlockRef, ConflictOutputChoice,
    render_unresolved_marker_block_with_size,
};
use gitcomet_core::conflict_session::{ParsedConflictSegmentRanges, parse_conflict_marker_ranges};
use gitcomet_core::merge::DEFAULT_MARKER_SIZE;
use gitcomet_text::rope::Rope;
use memchr::memchr_iter;

/// How the conflicts in a file are marked.
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct MarkerStyle {
    /// What the markers call the sides.
    pub local: String,
    pub remote: String,
    /// What they call the base, or `None` when they leave it out.
    pub base: Option<String>,
    pub size: usize,
}

impl Default for MarkerStyle {
    fn default() -> Self {
        Self {
            local: "ours".to_string(),
            remote: "theirs".to_string(),
            base: None,
            size: DEFAULT_MARKER_SIZE,
        }
    }
}

impl MarkerStyle {
    /// How the first conflict in `text` is marked, if there is one.
    pub fn of(text: &str) -> Option<Self> {
        let segments = parse_conflict_marker_ranges(text);
        let block = segments.iter().find_map(|segment| match segment {
            ParsedConflictSegmentRanges::Conflict(block) => Some(block),
            ParsedConflictSegmentRanges::Text(_) => None,
        })?;
        let style = Self::default();
        let first = &text[block.marker_start..block.ours.start];
        let last = &text[block.theirs.end..block.marker_end];
        let base = block.base.as_ref().map(|base| {
            let marker = &text[block.ours.end..base.start];
            label(marker, '|').unwrap_or("base").to_string()
        });
        Some(Self {
            local: label(first, '<').map_or(style.local, str::to_string),
            remote: label(last, '>').map_or(style.remote, str::to_string),
            base,
            size: first.len() - first.trim_start_matches('<').len(),
        })
    }
}

/// What a marker line says after its marker.
fn label(line: &str, marker: char) -> Option<&str> {
    let label = line.trim_start_matches(marker).trim();
    (!label.is_empty()).then_some(label)
}

/// Whether the text itself holds a whole conflict in markers: one that was
/// pasted, or one of a file about them.
pub fn has_conflict_markers(text: &Rope) -> bool {
    const OPENING: &str = "<<<<<<<";
    let mut offset = 0;
    let mut starts_line = true;
    for chunk in text.chunks() {
        let bytes = chunk.as_bytes();
        let first = starts_line.then_some(0);
        let others = memchr_iter(b'\n', bytes).map(|newline| newline + 1);
        for start in first.into_iter().chain(others) {
            // The marker may go on in the next chunk.
            let own = &bytes[start..];
            let marker = &OPENING.as_bytes()[..own.len().min(OPENING.len())];
            if marker.is_empty() || !own.starts_with(marker) {
                continue;
            }
            let start = offset + start;
            if text.text_for_range(start..start + OPENING.len()) == OPENING {
                return holds_a_whole_conflict(&text.text_for_range(start..text.len()));
            }
        }
        starts_line = bytes.last().map_or(starts_line, |&last| last == b'\n');
        offset += bytes.len();
    }
    false
}

/// Whether one of the conflicts that `text` begins has all of its markers.
/// Single marker lines, such as the one under a Markdown heading, mean nothing.
fn holds_a_whole_conflict(text: &str) -> bool {
    enum Within {
        Nothing,
        Ours,
        Theirs,
    }
    let mut within = Within::Nothing;
    for line in text.lines() {
        within = match within {
            _ if line.starts_with("<<<<<<<") => Within::Ours,
            Within::Ours if line.starts_with("=======") => Within::Theirs,
            Within::Theirs if line.starts_with(">>>>>>>") => return true,
            within => within,
        };
    }
    false
}

impl MergeDocument {
    /// The result with conflict markers around every undecided conflict, the
    /// way Git writes a file it could not merge.
    pub fn text_with_markers(&self, result: &Rope, style: &MarkerStyle) -> String {
        debug_assert_eq!(result.len(), self.state.len);
        let mut out = String::with_capacity(self.state.len);
        let mut position = 0;
        for (index, change) in self.open_conflicts() {
            let Some(own) = self.result_range(index) else {
                continue;
            };
            for chunk in result.chunks_in_range(position..own.start) {
                out.push_str(chunk);
            }
            if !out.is_empty() && !out.ends_with('\n') {
                out.push_str(self.inputs.line_ending());
            }
            let base = self
                .inputs
                .text(MergeInput::Base)
                .filter(|_| style.base.is_some())
                .map(|_| self.inputs.lines_text(MergeInput::Base, &change.base));
            out.push_str(&render_unresolved_marker_block_with_size(
                ConflictOutputBlockRef {
                    base: base.as_deref(),
                    ours: &self.inputs.lines_text(MergeInput::Local, &change.local),
                    theirs: &self.inputs.lines_text(MergeInput::Remote, &change.remote),
                    choice: ConflictOutputChoice::empty(),
                    resolved: false,
                },
                ConflictMarkerLabels {
                    local: &style.local,
                    remote: &style.remote,
                    base: style.base.as_deref().unwrap_or_default(),
                },
                style.size,
            ));
            position = own.end;
        }
        for chunk in result.chunks_in_range(position..result.len()) {
            out.push_str(chunk);
        }
        out
    }

    pub(super) fn open_conflicts(&self) -> impl Iterator<Item = (usize, &MergeChange)> {
        (0..self.open_conflict_count()).filter_map(|position| {
            let index = self.open_conflict(position)?;
            Some((index, self.change(index)?))
        })
    }
}

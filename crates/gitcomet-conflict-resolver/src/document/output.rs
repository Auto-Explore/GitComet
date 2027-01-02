//! Writing the result to a file while conflicts are still undecided.

use super::{MergeChange, MergeDocument, MergeInput};
use gitcomet_core::conflict_output::{
    ConflictMarkerLabels, ConflictOutputBlockRef, render_unresolved_marker_block,
};
use gitcomet_core::conflict_session::{MarkerSize, ParsedConflictBlockRanges};
use gitcomet_text::rope::Rope;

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
        Self::with_size(MarkerSize::default())
    }
}

impl MarkerStyle {
    /// The markers of a file that has none yet.
    pub fn with_size(size: MarkerSize) -> Self {
        Self {
            local: "ours".to_string(),
            remote: "theirs".to_string(),
            base: None,
            size: size.get(),
        }
    }

    /// How a conflict in `text` is marked.
    pub(super) fn of(text: &str, block: &ParsedConflictBlockRanges) -> Self {
        let style = Self::default();
        let first = &text[block.marker_start..block.ours.start];
        let last = &text[block.theirs.end..block.marker_end];
        let base = block.base.as_ref().map(|base| {
            let marker = &text[block.ours.end..base.start];
            label(marker, '|').unwrap_or("base").to_string()
        });
        Self {
            local: label(first, '<').map_or(style.local, str::to_string),
            remote: label(last, '>').map_or(style.remote, str::to_string),
            base,
            size: first.len() - first.trim_start_matches('<').len(),
        }
    }
}

/// What a marker line says after its marker.
fn label(line: &str, marker: char) -> Option<&str> {
    let label = line.trim_start_matches(marker).trim();
    (!label.is_empty()).then_some(label)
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
            out.push_str(&render_unresolved_marker_block(
                ConflictOutputBlockRef {
                    base: base.as_deref(),
                    ours: &self.inputs.lines_text(MergeInput::Local, &change.local),
                    theirs: &self.inputs.lines_text(MergeInput::Remote, &change.remote),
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

//! Writing the result to a file while conflicts are still undecided.

use super::{MergeChange, MergeDocument, MergeInput};
use gitcomet_core::conflict_output::{
    ConflictMarkerLabels, ConflictOutputBlockRef, ConflictOutputChoice,
    render_unresolved_marker_block_with_size,
};
use gitcomet_text::rope::Rope;

impl MergeDocument {
    /// The result with conflict markers around every undecided conflict, the
    /// way Git writes a file it could not merge.
    pub fn text_with_markers(
        &self,
        result: &Rope,
        labels: ConflictMarkerLabels<'_>,
        marker_size: usize,
    ) -> String {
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
                .map(|_| self.inputs.lines_text(MergeInput::Base, &change.base));
            out.push_str(&render_unresolved_marker_block_with_size(
                ConflictOutputBlockRef {
                    base: base.as_deref(),
                    ours: &self.inputs.lines_text(MergeInput::Local, &change.local),
                    theirs: &self.inputs.lines_text(MergeInput::Remote, &change.remote),
                    choice: ConflictOutputChoice::empty(),
                    resolved: false,
                },
                labels,
                marker_size,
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

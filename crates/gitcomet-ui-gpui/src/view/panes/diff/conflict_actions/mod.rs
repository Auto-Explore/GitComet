//! What a [`DiffRenderer`](super::DiffRenderer) does about a conflicted file:
//! follow the store's copy of it, and show its merge.

mod blaming;
mod comparing;
mod fingerprint;
mod merging;
mod preparing;
mod searching;
mod sync;

pub(in crate::view) use comparing::{COMPARED_VERSIONS, ComparedMerge, ComparedVersions};
pub(super) use merging::ShownMerge;
pub(in crate::view) use preparing::MissingSides;
pub(super) use preparing::Preparation;

/// What keeps the merge on screen from being staged.
#[derive(Clone, Copy, Debug, Default, Eq, PartialEq)]
pub(in crate::view) struct ConflictStageSafetyCheck {
    /// Markers in the result that no conflict of the merge stands for.
    pub(in crate::view) has_conflict_markers: bool,
    pub(in crate::view) unresolved_blocks: usize,
}

impl ConflictStageSafetyCheck {
    pub(in crate::view) fn blocks_save(self) -> bool {
        self.has_conflict_markers || self.unresolved_blocks > 0
    }
}

//! Output ownership outlives a render pass. The preview can lag behind the
//! editor while an outline is being rebuilt. A newer revision supersedes a
//! pending update without copying or hashing the editor text.
use super::super::helpers::ResolvedOutputSourceRevision;
use super::{ConflictEditSession, DiffRenderer, TextModelSnapshot, conflict_resolver};
use conflict_resolver::{ConflictSegment, ResolvedOutputBlockMap, ResolvedOutputProjection};
use std::ops::Range;
use std::path::PathBuf;

#[derive(Default)]
pub(in crate::view) struct OutputPreview {
    /// Never reuse a generation after navigating away, even if a restored
    /// draft has the same path and text revision.
    pub(in crate::view) generation: u64,
    pub(in crate::view) path: Option<PathBuf>,
    pub(in crate::view) revision: Option<ResolvedOutputSourceRevision>,
    pub(in crate::view) projection: Option<ResolvedOutputProjection>,
    /// Snapshot for the last applied outline, used to compute incremental edits.
    pub(in crate::view::panes::diff) text: TextModelSnapshot,
}

impl OutputPreview {
    pub(in crate::view::panes::diff) fn reset(&mut self) {
        *self = Self {
            generation: self.generation.wrapping_add(1),
            ..Self::default()
        };
    }

    pub(in crate::view::panes::diff) fn accepts(
        &self,
        generation: u64,
        path: Option<&PathBuf>,
        revision: ResolvedOutputSourceRevision,
    ) -> bool {
        generation == self.generation && self.matches(path, revision)
    }

    pub(in crate::view::panes::diff) fn matches(
        &self,
        path: Option<&PathBuf>,
        revision: ResolvedOutputSourceRevision,
    ) -> bool {
        self.revision == Some(revision) && self.path.as_ref() == path
    }

    pub(in crate::view::panes::diff) fn observe(
        &mut self,
        path: Option<&PathBuf>,
        revision: ResolvedOutputSourceRevision,
    ) {
        if self.path.as_ref() != path {
            self.path = path.cloned();
        }
        self.revision = Some(revision);
    }

    pub(in crate::view::panes::diff) fn apply_snapshot(
        &mut self,
        path: Option<&PathBuf>,
        snapshot: TextModelSnapshot,
    ) {
        self.observe(path, ResolvedOutputSourceRevision::from_snapshot(&snapshot));
        self.text = snapshot;
    }
}

impl ConflictEditSession {
    pub(super) fn take_active(&mut self) -> Self {
        let mut active = std::mem::take(self);
        self.drafts = std::mem::take(&mut active.drafts);
        self.preview.generation = active.preview.generation.wrapping_add(1);
        active
    }

    pub(in crate::view::panes::diff) fn show_projection(
        &mut self,
        path: Option<&PathBuf>,
        projection: ResolvedOutputProjection,
        segments: &[ConflictSegment],
    ) {
        self.blocks = ResolvedOutputBlockMap::from_segments(segments);
        self.preview = OutputPreview {
            path: path.cloned(),
            generation: self.preview.generation.wrapping_add(1),
            projection: Some(projection),
            ..Default::default()
        };
    }

    pub(in crate::view::panes::diff) fn apply_output_edits(
        &mut self,
        segments: &[ConflictSegment],
        edits: Vec<(Range<usize>, Range<usize>)>,
        output: &(impl conflict_resolver::ResolvedOutputSource + ?Sized),
    ) {
        if !edits.is_empty()
            && (!self.blocks.apply_edit_deltas(edits)
                || !self.blocks.is_valid_for(segments, output))
        {
            self.blocks = ResolvedOutputBlockMap::default();
        }
    }
}

impl DiffRenderer {
    pub(in crate::view) fn invalidate_pending_outline(&mut self) -> u64 {
        let preview = &mut self.conflict_edits.preview;
        preview.generation = preview.generation.wrapping_add(1);
        preview.generation
    }

    pub(in crate::view) fn conflict_output_preview(&self) -> &OutputPreview {
        &self.conflict_edits.preview
    }

    pub(in crate::view) fn conflict_output_blocks(&self) -> &ResolvedOutputBlockMap {
        &self.conflict_edits.blocks
    }
}

#[cfg(test)]
mod tests {
    use super::{ConflictEditSession, ResolvedOutputSourceRevision};
    use std::path::PathBuf;
    #[test]
    fn a_reopened_draft_cannot_accept_a_previous_outline() {
        let mut session = ConflictEditSession::default();
        let file = PathBuf::from("a");
        let path = Some(&file);
        let revision = ResolvedOutputSourceRevision {
            model_id: 3,
            revision: 7,
        };
        session.preview.observe(path, revision);
        let generation = session.preview.generation;
        assert!(session.preview.accepts(generation, path, revision));
        assert!(
            !session
                .preview
                .accepts(generation, Some(&PathBuf::from("b")), revision)
        );
        assert!(!session.preview.accepts(
            generation,
            path,
            ResolvedOutputSourceRevision {
                model_id: 4,
                ..revision
            }
        ));
        assert!(!session.preview.accepts(
            generation,
            path,
            ResolvedOutputSourceRevision {
                revision: 8,
                ..revision
            }
        ));
        session.take_active();
        session.preview.observe(path, revision);
        assert!(!session.preview.accepts(generation, path, revision));
        let next = session.preview.generation;
        session.preview.reset();
        session.preview.observe(path, revision);
        assert!(!session.preview.accepts(next, path, revision));
    }
}

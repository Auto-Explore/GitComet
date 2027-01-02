//! Who wrote the lines of the open merge: asks the store for it, and passes on
//! what it knows.

use super::super::DiffRenderer;
use super::super::core_impl::should_request_blame;
use crate::view::GitCometViewMode;
use crate::view::conflict_resolver::document::MergeSide;
use crate::view::pane_store::BlameNavigation;
use gitcomet_core::conflict_session::ConflictSession;
use gitcomet_core::domain::{BlameSource, CommitId};
use gitcomet_core::services::{BlameLine, ConflictSide};
use gitcomet_state::model::{ConflictBlame, Loadable};
use gitcomet_state::msg::Msg;
use std::sync::Arc;

fn conflict_side(side: MergeSide) -> ConflictSide {
    match side {
        MergeSide::Local => ConflictSide::Ours,
        MergeSide::Remote => ConflictSide::Theirs,
    }
}

impl DiffRenderer {
    /// The conflict whose sides are on screen as Git has them, with what is
    /// known about who wrote them. A merge that is not planned shows what the
    /// file with the markers says instead, and the pane of an extension only
    /// asks for the blame of its own file. Files that are in no repository have
    /// none.
    fn blamed_conflict(&self) -> Option<(&ConflictSession, &ConflictBlame)> {
        if !self.store.policy.allow_annotate {
            return None;
        }
        let session = self.merge.as_ref()?.planned_session()?;
        let conflict = &self.active_repo()?.conflict_state;
        let is_open = conflict.conflict_file_path.as_ref() == Some(&session.path);
        (is_open && self.hosted_decor.is_none()).then_some((session, &conflict.blame))
    }

    /// Whether the merge on screen says who wrote the lines of its sides.
    pub(super) fn shows_blame_of_sides(&self) -> bool {
        self.annotate_enabled && self.blamed_conflict().is_some()
    }

    /// Load who wrote the lines of both sides, unless that is known. `force`
    /// tries again what failed.
    pub(in crate::view::panes::diff) fn request_blame_of_sides(&self, force: bool) {
        let (Some(repo_id), Some((session, blame))) =
            (self.active_repo_id(), self.blamed_conflict())
        else {
            return;
        };
        for side in MergeSide::ALL.map(conflict_side) {
            if should_request_blame(true, blame.lines(side), force) {
                self.store.dispatch(Msg::LoadBlame {
                    repo_id,
                    path: session.path.clone(),
                    source: BlameSource::ConflictSide(side),
                });
            }
        }
    }

    /// What is known about who wrote the lines of a side.
    pub(super) fn blame_of_side(&self, side: MergeSide) -> Loadable<Arc<Vec<BlameLine>>> {
        match self.blamed_conflict() {
            Some((_, blame)) => blame.lines(conflict_side(side)).clone(),
            None => Loadable::NotLoaded,
        }
    }

    /// Whether this window has a history to show a commit in.
    pub(super) fn has_history(&self) -> bool {
        self.hosted_decor.is_none() && self.view_mode != GitCometViewMode::FocusedMergetool
    }

    pub(super) fn show_blamed_commit(&self, commit: CommitId) {
        if let Some(repo) = self.active_repo() {
            self.store
                .navigate_blame(repo, BlameNavigation::Commit(commit));
        }
    }
}

use super::RepoState;
use gitcomet_core::domain::{CommitId, DiffArea, DiffTarget};
use std::path::Path;

/// How the window shows History's selected diff.
#[derive(Clone, Copy, Debug, Default, Eq, PartialEq)]
pub enum DiffSelectionMode {
    /// One file at a time; the selection loads its own content.
    #[default]
    Single,
    /// Every file of the selection's list stacked in one stream, which loads
    /// its sections itself.
    Stream,
}

/// The list a diff stream walks: one status area, a commit's files, or a
/// comparison's.
#[derive(Clone, Debug, Eq, PartialEq)]
pub enum StreamScope {
    Worktree {
        area: DiffArea,
    },
    Commit {
        commit_id: CommitId,
    },
    Range {
        from: CommitId,
        to: Option<CommitId>,
    },
}

impl RepoState {
    /// The stream that shows `target` as a plain diff: `None` for a conflict,
    /// a linked worktree's file, or a file outside every list the store
    /// holds. A submodule is ruled out where a selection is admitted, which
    /// can also ask its `.git` marker.
    pub fn stream_scope(&self, target: &DiffTarget) -> Option<StreamScope> {
        if self.conflict_target_path(target).is_some() {
            return None;
        }
        self.stream_list_scope(target)
    }

    /// The stream whose list holds `target`, whether it draws there as a
    /// diff or as a card (a conflict, a submodule).
    pub fn stream_list_scope(&self, target: &DiffTarget) -> Option<StreamScope> {
        match target {
            DiffTarget::WorkingTree {
                path,
                area,
                worktree: None,
                ..
            } => self
                .status_entry_for_path(*area, path)
                .map(|_| StreamScope::Worktree { area: *area }),
            DiffTarget::WorkingTree { .. } => None,
            DiffTarget::Commit {
                commit_id, path, ..
            } => self.lists_file(target, path).then(|| StreamScope::Commit {
                commit_id: commit_id.clone(),
            }),
            DiffTarget::CommitRange {
                from_commit_id,
                to_commit_id,
                path: Some(path),
                ..
            } => self.lists_file(target, path).then(|| StreamScope::Range {
                from: from_commit_id.clone(),
                to: to_commit_id.clone(),
            }),
            DiffTarget::CommitRange { path: None, .. } => None,
        }
    }

    /// Whether `target` is a submodule the single-file view summarizes, as
    /// far as the loaded state says: the stream shows it as a card. One only
    /// its `.git` marker reveals is classified when it is selected.
    pub fn shows_submodule_summary(&self, target: &DiffTarget) -> bool {
        match target {
            DiffTarget::WorkingTree {
                path,
                area,
                worktree: None,
                ..
            } => {
                self.known_worktree_gitlink(path, self.status_entry_for_path(*area, path))
                    == Some(true)
            }
            DiffTarget::Commit { .. } => self
                .history_state
                .committed_file_change(target)
                .is_some_and(|file| file.is_submodule),
            // A comparison has no submodule summary.
            DiffTarget::WorkingTree { .. } | DiffTarget::CommitRange { .. } => false,
        }
    }

    fn lists_file(&self, target: &DiffTarget, path: &Path) -> bool {
        self.history_state
            .listed_files(target)
            .is_some_and(|files| files.iter().any(|file| file.path == path))
    }
}

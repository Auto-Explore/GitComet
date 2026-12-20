use super::RepoState;
use gitcomet_core::domain::{CommitId, DiffArea, DiffTarget, FileStatus};

/// How the window shows History's selected diff.
#[derive(Clone, Copy, Debug, Default, Eq, Hash, PartialEq)]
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
#[derive(Clone, Debug, Eq, Hash, PartialEq)]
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

impl StreamScope {
    pub fn for_file(target: &DiffTarget) -> Option<Self> {
        match target {
            DiffTarget::WorkingTree {
                area,
                worktree: None,
                ..
            } => Some(Self::Worktree { area: *area }),
            DiffTarget::Commit { commit_id, .. } => Some(Self::Commit {
                commit_id: commit_id.clone(),
            }),
            DiffTarget::CommitRange {
                from_commit_id,
                to_commit_id,
                path: Some(_),
                ..
            } => Some(Self::Range {
                from: from_commit_id.clone(),
                to: to_commit_id.clone(),
            }),
            _ => None,
        }
    }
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
        let path = target.file_path()?;
        match target {
            DiffTarget::WorkingTree {
                area,
                worktree: None,
                ..
            } => {
                self.status_entry_for_path(*area, path)?;
            }
            DiffTarget::WorkingTree { .. } => return None,
            _ => {
                self.history_state
                    .listed_files(target)?
                    .iter()
                    .find(|file| file.path == path)?;
            }
        }
        StreamScope::for_file(target)
    }

    pub fn status_shows_submodule_summary(&self, entry: &FileStatus) -> bool {
        self.known_worktree_gitlink(&entry.path, Some(entry)) == Some(true)
    }
}

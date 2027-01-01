//! Worktree removals Git was asked for, kept until the UI has read how each
//! ended. They belong to the app, not a repository tab: closing the tab that
//! asked does not stop Git, and a quit still has to see the removal.

use super::RepoId;
use std::path::{Path, PathBuf};

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum WorktreeRemovalStatus {
    Running,
    Finished,
    Failed,
}

#[derive(Clone, Debug, Eq, PartialEq)]
pub struct WorktreeRemovalRecord {
    pub id: u64,
    pub repo_id: RepoId,
    pub path: PathBuf,
    pub status: WorktreeRemovalStatus,
}

#[derive(Clone, Debug, Default)]
pub struct WorktreeRemovals {
    pub records: Vec<WorktreeRemovalRecord>,
    last_id: u64,
}

impl WorktreeRemovals {
    pub fn running(&self) -> impl Iterator<Item = &WorktreeRemovalRecord> {
        self.records
            .iter()
            .filter(|record| record.status == WorktreeRemovalStatus::Running)
    }

    pub(crate) fn start(&mut self, repo_id: RepoId, path: PathBuf) -> u64 {
        self.last_id += 1;
        self.records.push(WorktreeRemovalRecord {
            id: self.last_id,
            repo_id,
            path,
            status: WorktreeRemovalStatus::Running,
        });
        self.last_id
    }

    /// Removals of one repository finish in the order they were asked for.
    pub(crate) fn settle(&mut self, repo_id: RepoId, path: &Path, succeeded: bool) {
        if let Some(record) = self.records.iter_mut().find(|record| {
            record.status == WorktreeRemovalStatus::Running
                && record.repo_id == repo_id
                && record.path == path
        }) {
            record.status = if succeeded {
                WorktreeRemovalStatus::Finished
            } else {
                WorktreeRemovalStatus::Failed
            };
        }
    }

    pub(crate) fn acknowledge(&mut self, ids: &[u64]) {
        self.records.retain(|record| {
            record.status == WorktreeRemovalStatus::Running || !ids.contains(&record.id)
        });
    }
}

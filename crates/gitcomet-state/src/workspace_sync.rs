mod queue;

use crate::model::RepoId;
use gitcomet_core::error::Error;
use gitcomet_core::services::CancellationToken;
use gitcomet_core::workspace_sync::{
    BranchSyncPlan, BranchSyncResult, BranchSyncStatus, RepositorySyncPreview, SyncFetchMode,
};
use std::path::PathBuf;
use std::sync::Arc;

#[derive(Clone, Debug)]
pub enum SyncAction {
    Preview,
    Toggle {
        generation: u64,
        repo_id: RepoId,
        index: usize,
    },
    ToggleSafe {
        generation: u64,
        repo_id: Option<RepoId>,
    },
    Apply {
        generation: u64,
        selected: Vec<(RepoId, usize)>,
        unsaved: Vec<PathBuf>,
    },
    Cancel {
        generation: u64,
    },
    Back {
        generation: u64,
    },
}

#[derive(Clone, Debug)]
pub struct SyncEffect {
    pub generation: u64,
    pub repo_id: RepoId,
    pub workdir: PathBuf,
    pub job: SyncJob,
    pub(crate) cancellation: CancellationToken,
}

#[derive(Clone, Debug)]
pub enum SyncJob {
    Resolve,
    Preview {
        common_dir: PathBuf,
        mode: SyncFetchMode,
    },
    Apply {
        preview: Arc<RepositorySyncPreview>,
        index: usize,
    },
}

#[derive(Clone, Debug)]
pub struct SyncReply {
    pub generation: u64,
    pub repo_id: RepoId,
    pub completion: SyncCompletion,
}

#[derive(Clone, Debug)]
pub enum SyncCompletion {
    Resolved(Result<PathBuf, Error>),
    Previewed(Result<Arc<RepositorySyncPreview>, Error>),
    Applied {
        index: usize,
        result: Result<BranchSyncResult, Error>,
    },
}

impl SyncEffect {
    pub(crate) fn reply(&self, completion: SyncCompletion) -> SyncReply {
        SyncReply {
            generation: self.generation,
            repo_id: self.repo_id,
            completion,
        }
    }

    pub(crate) fn failed(&self, error: Error) -> SyncReply {
        self.reply(match &self.job {
            SyncJob::Resolve => SyncCompletion::Resolved(Err(error)),
            SyncJob::Preview { .. } => SyncCompletion::Previewed(Err(error)),
            SyncJob::Apply { index, .. } => SyncCompletion::Applied {
                index: *index,
                result: Err(error),
            },
        })
    }
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum SyncPhase {
    Discovering,
    Previewing,
    Review,
    Applying,
    Finished,
}

#[derive(Clone, Debug)]
pub struct SyncTab {
    pub repo_id: RepoId,
    pub workdir: PathBuf,
    pub live: bool,
}

#[derive(Clone, Debug)]
pub enum RepositoryStage {
    Waiting,
    Resolving,
    Resolved(PathBuf),
    Fetching(PathBuf),
    Ready(Arc<RepositorySyncPreview>),
    Failed(String),
}

#[derive(Clone, Debug, Default)]
pub struct SyncRow {
    pub selected: bool,
    pub result: Option<BranchSyncResult>,
}

#[derive(Clone, Debug)]
pub struct SyncRepository {
    pub id: RepoId,
    pub tabs: Vec<SyncTab>,
    pub stage: RepositoryStage,
    pub rows: Vec<SyncRow>,
    pub applying: Option<usize>,
    closed: bool,
    cancellation: CancellationToken,
}

impl SyncRepository {
    pub fn totals(&self) -> SyncTotals {
        SyncTotals::from_repositories(std::slice::from_ref(self))
    }

    pub fn preview(&self) -> Option<&RepositorySyncPreview> {
        match &self.stage {
            RepositoryStage::Ready(p) => Some(p),
            _ => None,
        }
    }

    pub fn representative(&self) -> &SyncTab {
        &self.tabs[0]
    }

    pub fn entries(&self) -> impl Iterator<Item = (&BranchSyncPlan, &SyncRow)> {
        self.preview()
            .into_iter()
            .flat_map(|p| &p.branches)
            .zip(&self.rows)
    }

    pub fn running(&self) -> bool {
        self.applying.is_some()
            || matches!(
                self.stage,
                RepositoryStage::Resolving | RepositoryStage::Fetching(_)
            )
    }

    pub fn safe_selection(&self) -> Selection {
        let mut selection = Selection::default();
        for (_, row) in self.entries().filter(|(plan, _)| tracked_update(plan)) {
            selection.available += 1;
            selection.selected += usize::from(row.selected);
        }
        selection
    }
}

pub fn selectable(plan: &BranchSyncPlan) -> bool {
    matches!(
        &plan.status,
        BranchSyncStatus::Ready(_)
            | BranchSyncStatus::Recover { .. }
            | BranchSyncStatus::ManualRecovery { .. }
    )
}

fn tracked_update(plan: &BranchSyncPlan) -> bool {
    matches!(&plan.status,BranchSyncStatus::Ready(target) if !target.set_upstream)
}

#[derive(Default, Debug, Copy, Clone, Eq, PartialEq)]
pub struct Selection {
    pub selected: usize,
    pub available: usize,
}

#[derive(Clone, Debug)]
pub struct WorkspaceSync {
    pub generation: u64,
    pub phase: SyncPhase,
    pub repositories: Vec<SyncRepository>,
    pub cancelled: bool,
}

impl WorkspaceSync {
    #[cfg(any(test, feature = "test-support"))]
    #[doc(hidden)]
    pub fn review_for_test(tab: SyncTab, preview: RepositorySyncPreview) -> Self {
        let mut sync = Self::new(1, [tab]);
        let resolve = sync.pump().remove(0);
        sync.complete(resolve.reply(SyncCompletion::Resolved(Ok(preview.common_dir.clone()))));
        let read = sync.pump().remove(0);
        sync.complete(read.reply(SyncCompletion::Previewed(Ok(Arc::new(preview)))));
        sync.pump();
        sync
    }

    pub fn running(&self) -> bool {
        matches!(
            self.phase,
            SyncPhase::Discovering | SyncPhase::Previewing | SyncPhase::Applying
        )
    }

    pub fn safe_selection(&self, repo_id: Option<RepoId>) -> Selection {
        let mut total = Selection::default();
        for repo in &self.repositories {
            if repo_id.is_none_or(|id| id == repo.id) {
                let selection = repo.safe_selection();
                total.selected += selection.selected;
                total.available += selection.available;
            }
        }
        total
    }

    pub fn entries(&self) -> impl Iterator<Item = (&BranchSyncPlan, &SyncRow)> {
        self.repositories.iter().flat_map(SyncRepository::entries)
    }

    pub fn selected(&self) -> impl Iterator<Item = &BranchSyncPlan> {
        self.entries()
            .filter_map(|(plan, row)| row.selected.then_some(plan))
    }

    pub fn selected_rows(&self) -> Vec<(RepoId, usize)> {
        self.repositories
            .iter()
            .flat_map(|repo| {
                repo.rows
                    .iter()
                    .enumerate()
                    .filter_map(move |(index, row)| row.selected.then_some((repo.id, index)))
            })
            .collect()
    }
}

#[derive(Copy, Clone, Default, Debug, Eq, PartialEq)]
pub struct SyncTotals {
    pub branches: usize,
    pub selected: usize,
    pub done: usize,
    pub updated: usize,
    pub recovered: usize,
    pub cleared: usize,
    pub current: usize,
    pub skipped: usize,
    pub unselected: usize,
    pub issues: usize,
}

impl SyncTotals {
    pub fn label(self) -> String {
        let mut parts = Vec::new();
        for (number, word) in [
            (self.updated, "updated"),
            (self.recovered, "recovered"),
            (
                self.cleared,
                if self.cleared == 1 {
                    "record cleared"
                } else {
                    "records cleared"
                },
            ),
            (self.current, "up to date"),
            (self.skipped, "skipped"),
            (self.unselected, "not selected"),
            (
                self.issues,
                if self.issues == 1 { "issue" } else { "issues" },
            ),
        ] {
            if number > 0 {
                parts.push(format!("{number} {word}"));
            }
        }
        parts.join(" · ")
    }
}

impl WorkspaceSync {
    pub fn totals(&self) -> SyncTotals {
        SyncTotals::from_repositories(&self.repositories)
    }
}

impl SyncTotals {
    fn from_repositories(repositories: &[SyncRepository]) -> Self {
        let mut counts = SyncTotals::default();
        for repo in repositories {
            match &repo.stage {
                RepositoryStage::Failed(_) => counts.issues += 1,
                RepositoryStage::Ready(p)
                    if !p.branches.iter().any(|plan| {
                        matches!(
                            plan.status,
                            BranchSyncStatus::Recover { .. }
                                | BranchSyncStatus::ManualRecovery { .. }
                        )
                    }) =>
                {
                    counts.issues += p.issues.len()
                }
                _ => {}
            }
            for (plan, row) in repo.entries() {
                counts.branches += 1;
                counts.selected += usize::from(row.selected);
                counts.done += usize::from(row.result.is_some());
                match &row.result {
                    Some(BranchSyncResult::Updated) => counts.updated += 1,
                    Some(BranchSyncResult::UpstreamFailed(_)) => {
                        counts.updated += 1;
                        counts.issues += 1;
                    }
                    Some(BranchSyncResult::Recovered) => counts.recovered += 1,
                    Some(BranchSyncResult::Acknowledged) => counts.cleared += 1,
                    Some(BranchSyncResult::RecoveryRequired(_)) => counts.issues += 1,
                    Some(BranchSyncResult::Skipped(_)) => counts.skipped += 1,
                    None if matches!(plan.status, BranchSyncStatus::Current) => counts.current += 1,
                    None if !selectable(plan) => counts.skipped += 1,
                    None if !row.selected => counts.unselected += 1,
                    None => {}
                }
            }
        }
        counts
    }
}

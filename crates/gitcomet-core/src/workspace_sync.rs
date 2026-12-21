use crate::domain::{CommitId, Upstream, UpstreamDivergence};
use std::path::PathBuf;

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum SyncFetchMode {
    Interactive,
    Background,
}

#[derive(Clone, Debug, Eq, PartialEq)]
pub enum BranchSyncResult {
    Updated,
    Recovered,
    Acknowledged,
    RecoveryRequired(String),
    Skipped(String),
    UpstreamFailed(String),
}

#[derive(Clone, Debug, Eq, PartialEq)]
pub struct RepositorySyncPreview {
    pub common_dir: PathBuf,
    pub fetch: Option<Result<(), String>>,
    pub branches: Vec<BranchSyncPlan>,
    pub issues: Vec<SyncIssue>,
}

#[derive(Clone, Debug, Eq, PartialEq)]
pub struct SyncIssue {
    pub worktree: Option<PathBuf>,
    pub reason: String,
}

#[derive(Clone, Debug, Eq, PartialEq)]
pub struct BranchSyncPlan {
    pub name: String,
    pub local: CommitId,
    pub worktrees: Vec<PathBuf>,
    pub upstream: Option<Upstream>,
    pub status: BranchSyncStatus,
}

#[derive(Clone, Debug, Eq, PartialEq)]
pub enum BranchSyncStatus {
    Ready(BranchTarget),
    ManualRecovery {
        record: String,
        reason: String,
    },
    Recover {
        record: String,
        branch_advanced: bool,
    },
    Current,
    Ahead(usize),
    Diverged(UpstreamDivergence),
    Skipped(String),
}

#[derive(Clone, Debug, Eq, PartialEq)]
pub struct BranchTarget {
    pub commit: CommitId,
    pub tracking_ref: String,
    pub incoming: usize,
    pub set_upstream: bool,
    pub remote_stamp: u64,
    pub alternative_refs: Vec<(String, Option<CommitId>)>,
}

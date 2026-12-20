//! Linked worktrees against the main worktree: how far each is from the main
//! worktree's branch, the update preview, and locking. See
//! `gitcomet_core::worktree_update`.

use crate::model::{Loadable, RepoId};
use crate::msg::{InternalMsg, Msg, RepoActionKind};
use gitcomet_core::domain::{CommitId, UpstreamDivergence, Worktree};
use gitcomet_core::error::Error;
use gitcomet_core::worktree_update::{
    WorktreeUpdate, WorktreeUpdateOutcome, WorktreeUpdatePreview,
};
use std::path::PathBuf;
use std::sync::Arc;

/// The heads a main-divergence read compares: the main worktree's, and each
/// linked worktree's that has a branch or a commit.
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct MainDivergenceKey {
    pub main_path: PathBuf,
    pub main_branch: Option<String>,
    pub main_head: CommitId,
    pub linked: Vec<(PathBuf, CommitId)>,
}

impl MainDivergenceKey {
    /// The key for a worktree list, or `None` when there is nothing to
    /// compare: a bare or unborn main worktree, or no linked worktree.
    pub fn for_worktrees(worktrees: &[Worktree]) -> Option<Self> {
        let (main, linked) = worktrees.split_first()?;
        if main.bare {
            return None;
        }
        let linked: Vec<_> = linked
            .iter()
            .filter(|worktree| !worktree.missing && !worktree.bare)
            .filter_map(|worktree| Some((worktree.path.clone(), worktree.head.clone()?)))
            .collect();
        if linked.is_empty() {
            return None;
        }
        Some(Self {
            main_path: main.path.clone(),
            main_branch: main.branch.clone(),
            main_head: main.head.clone()?,
            linked,
        })
    }
}

/// Each linked worktree's commits against the main worktree's head.
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct MainDivergence {
    pub key: MainDivergenceKey,
    /// `ahead`: commits only the linked worktree has; `behind`: commits only
    /// the main worktree has.
    pub counts: Vec<(PathBuf, UpstreamDivergence)>,
}

impl MainDivergence {
    /// The counts for `worktree`, while its head and the main head are the
    /// ones they were read for.
    pub fn for_worktree(
        &self,
        worktrees: &[Worktree],
        worktree: &Worktree,
    ) -> Option<UpstreamDivergence> {
        let main = worktrees.first()?;
        if main.head.as_ref() != Some(&self.key.main_head) {
            return None;
        }
        let (_, head) = self
            .key
            .linked
            .iter()
            .find(|(path, _)| *path == worktree.path)?;
        if worktree.head.as_ref() != Some(head) {
            return None;
        }
        self.counts
            .iter()
            .find(|(path, _)| *path == worktree.path)
            .map(|(_, counts)| *counts)
    }
}

/// The update dialog's preview of one linked worktree.
#[derive(Clone, Debug)]
pub struct UpdatePreviewState {
    pub path: PathBuf,
    pub preview: Loadable<Arc<WorktreeUpdatePreview>>,
    pub(crate) request: u64,
}

impl UpdatePreviewState {
    /// A loaded preview, for view tests.
    #[cfg(any(test, feature = "test-support"))]
    pub fn ready(preview: WorktreeUpdatePreview) -> Self {
        Self {
            path: preview.path.clone(),
            preview: Loadable::Ready(Arc::new(preview)),
            request: 0,
        }
    }
}

#[derive(Clone, Debug, Default)]
pub struct WorktreeOpsState {
    pub main_divergence: Option<Arc<MainDivergence>>,
    /// The read in flight and the heads it compares.
    pub(crate) pending: Option<(u64, MainDivergenceKey)>,
    pub(crate) request: u64,
    pub preview: Option<UpdatePreviewState>,
    /// Bumped whenever anything above that the view shows changes.
    pub rev: u64,
}

impl WorktreeOpsState {
    pub(crate) fn next_request(&mut self) -> u64 {
        self.request = self.request.wrapping_add(1);
        self.rev = self.rev.wrapping_add(1);
        self.request
    }

    pub(crate) fn reset(&mut self) {
        self.main_divergence = None;
        self.pending = None;
        self.preview = None;
        self.next_request();
    }
}

#[derive(Clone, Debug)]
pub enum WorktreeOpsMsg {
    Lock {
        repo_id: RepoId,
        path: PathBuf,
        reason: Option<String>,
    },
    Unlock {
        repo_id: RepoId,
        path: PathBuf,
    },
    /// Opens the update dialog's preview for the linked worktree at `path`.
    Preview {
        repo_id: RepoId,
        path: PathBuf,
    },
    ClosePreview {
        repo_id: RepoId,
    },
    Update {
        repo_id: RepoId,
        update: WorktreeUpdate,
    },
    /// Reloads the worktree list and changes after a worktree command.
    Refresh {
        repo_id: RepoId,
    },
}

impl WorktreeOpsMsg {
    pub fn repo_id(&self) -> RepoId {
        match self {
            Self::Lock { repo_id, .. }
            | Self::Unlock { repo_id, .. }
            | Self::Preview { repo_id, .. }
            | Self::ClosePreview { repo_id }
            | Self::Update { repo_id, .. }
            | Self::Refresh { repo_id } => *repo_id,
        }
    }

    /// Whether the message runs Git.
    pub(crate) fn runs_git(&self) -> bool {
        !matches!(self, Self::ClosePreview { .. })
    }
}

#[derive(Clone, Debug)]
pub enum WorktreeOpsEffect {
    LoadMainDivergence {
        repo_id: RepoId,
        request: u64,
        key: MainDivergenceKey,
    },
    Preview {
        repo_id: RepoId,
        request: u64,
        path: PathBuf,
    },
    Lock {
        repo_id: RepoId,
        path: PathBuf,
        reason: Option<String>,
    },
    Unlock {
        repo_id: RepoId,
        path: PathBuf,
    },
    Update {
        repo_id: RepoId,
        update: WorktreeUpdate,
    },
}

impl WorktreeOpsEffect {
    pub(crate) fn repo_id(&self) -> RepoId {
        match self {
            Self::LoadMainDivergence { repo_id, .. }
            | Self::Preview { repo_id, .. }
            | Self::Lock { repo_id, .. }
            | Self::Unlock { repo_id, .. }
            | Self::Update { repo_id, .. } => *repo_id,
        }
    }

    /// The repo action a command runs as; reads are not actions.
    pub(crate) fn action(&self) -> Option<RepoActionKind> {
        match self {
            Self::Lock { .. } => Some(RepoActionKind::LockWorktree),
            Self::Unlock { .. } => Some(RepoActionKind::UnlockWorktree),
            Self::Update { .. } => Some(RepoActionKind::UpdateWorktree),
            Self::LoadMainDivergence { .. } | Self::Preview { .. } => None,
        }
    }
}

/// A worker's reply, sent as `InternalMsg::WorktreeOps`.
#[derive(Clone, Debug)]
pub enum WorktreeOpsReply {
    MainDivergence {
        request: u64,
        result: Result<MainDivergence, Error>,
    },
    Preview {
        request: u64,
        result: Result<WorktreeUpdatePreview, Error>,
    },
    /// An update finished with this outcome; its repo action finishes after.
    Updated {
        path: PathBuf,
        outcome: WorktreeUpdateOutcome,
    },
}

impl WorktreeOpsReply {
    /// The worktree a conflicted update leaves to be opened in its own tab.
    pub(crate) fn opens_worktree(&self) -> Option<&PathBuf> {
        match self {
            Self::Updated { path, outcome } if outcome.needs_attention() => Some(path),
            _ => None,
        }
    }
}

impl WorktreeOpsEffect {
    /// The completion the effect sends when Git cannot run at all.
    pub(crate) fn failed(self, error: Error) -> Msg {
        let repo_id = self.repo_id();
        let action = self.action();
        let reply = match self {
            WorktreeOpsEffect::LoadMainDivergence { request, .. } => {
                WorktreeOpsReply::MainDivergence {
                    request,
                    result: Err(error),
                }
            }
            WorktreeOpsEffect::Preview { request, .. } => WorktreeOpsReply::Preview {
                request,
                result: Err(error),
            },
            WorktreeOpsEffect::Lock { .. }
            | WorktreeOpsEffect::Unlock { .. }
            | WorktreeOpsEffect::Update { .. } => {
                return Msg::Internal(InternalMsg::RepoActionFinished {
                    repo_id,
                    action: action.unwrap_or(RepoActionKind::LockWorktree),
                    result: Err(error),
                });
            }
        };
        Msg::Internal(InternalMsg::WorktreeOps { repo_id, reply })
    }
}

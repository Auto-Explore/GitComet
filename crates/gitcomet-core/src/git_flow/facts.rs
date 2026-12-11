//! What a Git Flow command reads from the repository before it plans. Only
//! local reads: the dialog's fetch runs before, as a fetch command.

use crate::domain::{CommitId, HeadTracking, Upstream, UpstreamDivergence};
use crate::error::ErrorKind;
use crate::git_flow::config::FlowConfig;
use crate::services::{CancellationToken, GitRepository, Result};
use std::path::PathBuf;

/// What a command needs read beyond the branches, tags and worktrees.
#[derive(Clone, Debug, Default, Eq, Hash, PartialEq)]
pub struct FactsRequest {
    /// Revisions to resolve, such as a start point given as a tag or commit.
    pub revisions: Vec<String>,
}

/// A local branch's copy on the Git Flow remote, when the branch tracks it.
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct RemoteCopy {
    pub tip: CommitId,
    pub divergence: UpstreamDivergence,
}

impl RemoteCopy {
    /// The local branch can fast-forward to its copy.
    pub fn local_is_strictly_behind(&self) -> bool {
        self.divergence.ahead == 0 && self.divergence.behind > 0
    }
}

#[derive(Clone, Debug, Eq, PartialEq)]
pub struct LocalBranch {
    pub name: String,
    pub tip: CommitId,
    pub remote: Option<RemoteCopy>,
}

#[derive(Clone, Debug, Eq, PartialEq)]
pub struct NamedTip {
    pub name: String,
    pub tip: CommitId,
}

#[derive(Clone, Debug, Eq, PartialEq)]
pub struct FlowFacts {
    /// The checked-out branch; `None` when HEAD is detached.
    pub head: Option<String>,
    pub branches: Vec<LocalBranch>,
    /// The Git Flow remote's branches without the remote prefix; `None` when
    /// the repository has no such remote.
    pub remote_branches: Option<Vec<NamedTip>>,
    /// Each tag with the commit it names.
    pub tags: Vec<NamedTip>,
    /// Each worktree path with the branch checked out there.
    pub worktrees: Vec<(String, PathBuf)>,
    /// The request's revisions in order; `None` for one that names nothing.
    pub revisions: Vec<(String, Option<CommitId>)>,
}

impl FlowFacts {
    pub fn branch(&self, name: &str) -> Option<&LocalBranch> {
        self.branches.iter().find(|branch| branch.name == name)
    }

    pub fn remote_branch(&self, name: &str) -> Option<&NamedTip> {
        self.remote_branches
            .as_deref()?
            .iter()
            .find(|branch| branch.name == name)
    }

    pub fn tag(&self, name: &str) -> Option<&NamedTip> {
        self.tags.iter().find(|tag| tag.name == name)
    }

    pub fn revision(&self, revision: &str) -> Option<&CommitId> {
        self.revisions
            .iter()
            .find(|(asked, _)| asked == revision)?
            .1
            .as_ref()
    }

    /// The worktrees with `branch` checked out.
    pub fn worktrees_of(&self, branch: &str) -> Vec<PathBuf> {
        self.worktrees
            .iter()
            .filter(|(checked_out, _)| checked_out == branch)
            .map(|(_, path)| path.clone())
            .collect()
    }
}

/// Reads the facts through the repository, without network access.
pub fn gather(
    repo: &dyn GitRepository,
    config: &FlowConfig,
    request: &FactsRequest,
    cancellation: &CancellationToken,
) -> Result<FlowFacts> {
    let head = match repo.head_tracking(cancellation)? {
        HeadTracking::Detached => None,
        HeadTracking::Untracked { branch } | HeadTracking::Tracking { branch, .. } => Some(branch),
    };
    let remote_branches = repo
        .list_remotes(cancellation)?
        .iter()
        .any(|remote| remote.name == config.remote)
        .then(|| repo.list_remote_branches(cancellation))
        .transpose()?
        .map(|branches| {
            branches
                .into_iter()
                .filter(|branch| branch.remote == config.remote)
                .map(|branch| NamedTip {
                    name: branch.name,
                    tip: branch.target,
                })
                .collect::<Vec<_>>()
        });
    let branches = repo
        .list_branches(cancellation)?
        .into_iter()
        .map(|branch| {
            let tracks_copy = branch.upstream
                == Some(Upstream {
                    remote: config.remote.clone(),
                    branch: branch.name.clone(),
                });
            let copy = remote_branches
                .iter()
                .flatten()
                .find(|copy| copy.name == branch.name)
                .filter(|_| tracks_copy);
            let remote = copy
                .zip(branch.divergence)
                .map(|(copy, divergence)| RemoteCopy {
                    tip: copy.tip.clone(),
                    divergence,
                });
            LocalBranch {
                name: branch.name,
                tip: branch.target,
                remote,
            }
        })
        .collect();
    let tags = repo
        .list_tags(cancellation)?
        .into_iter()
        .map(|tag| NamedTip {
            name: tag.name,
            tip: tag.target,
        })
        .collect();
    let worktrees = repo
        .list_worktrees(cancellation)?
        .into_iter()
        .filter_map(|worktree| Some((worktree.branch?, worktree.path)))
        .collect();
    let revisions = request
        .revisions
        .iter()
        .map(|revision| {
            let resolved = match repo.resolve_commit(&CommitId(revision.as_str().into())) {
                Ok(commit) => Some(commit.id),
                Err(error) if matches!(error.kind(), ErrorKind::Cancelled) => return Err(error),
                Err(_) => None,
            };
            Ok((revision.clone(), resolved))
        })
        .collect::<Result<_>>()?;
    cancellation.check_cancelled()?;
    Ok(FlowFacts {
        head,
        branches,
        remote_branches,
        tags,
        worktrees,
        revisions,
    })
}

//! What a Git Flow command reads from the repository before it plans. Only
//! local reads: the dialog's fetch runs before, as a fetch command.

use crate::domain::{
    Branch, CommitId, FileStatusKind, HeadTracking, RepoStatus, Upstream, UpstreamDivergence,
};
use crate::error::ErrorKind;
use crate::git_flow::config::FlowConfig;
use crate::git_flow::defaults::{DefaultsRequest, FlowDefaults, read_defaults};
use crate::git_flow::plan::FlowBlocker;
use crate::services::{CancellationToken, GitRepository, Result, SequencerState};
use std::fmt;
use std::path::PathBuf;

/// What a command needs read beyond the branches, tags and worktrees.
#[derive(Clone, Debug, Default, Eq, Hash, PartialEq)]
pub struct FactsRequest {
    /// Revisions to resolve, such as a start point given as a tag or commit.
    pub revisions: Vec<String>,
    /// The topic branch a finish works on, read against its possible targets.
    pub topic: Option<String>,
    /// Read whether the worktree is clean and what Git operation is running.
    pub working_tree: bool,
    /// The dialog's defaults that run a filter or read a file; a run never
    /// asks, so it runs no filter.
    pub defaults: Option<DefaultsRequest>,
}

impl FactsRequest {
    /// What a command on `branch` plans from, asked before its options
    /// exist: the branch against its possible targets, and the worktree.
    pub fn for_branch(branch: &str) -> Self {
        Self {
            revisions: Vec::new(),
            topic: Some(branch.to_owned()),
            working_tree: true,
            defaults: None,
        }
    }
}

/// What the plan reads about the branch a command works on.
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct TopicFacts {
    pub branch: String,
    /// `gitflow.branch.<branch>.base`.
    pub base: Option<String>,
    /// The branch against each local base branch and its recorded base:
    /// `ahead` counts the commits that branch lacks.
    pub against: Vec<(String, UpstreamDivergence)>,
    /// The worktree other than this one that has the branch checked out.
    pub worktree: Option<BranchWorktree>,
}

/// A branch's own worktree, which a finish frees before deleting it.
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct BranchWorktree {
    pub path: PathBuf,
    /// `gitflow.worktree.<branch>.managed`: Git Flow made it.
    pub managed: bool,
    pub state: WorktreeFacts,
    /// It holds untracked files, which `git worktree remove` keeps it for.
    pub untracked: bool,
}

impl BranchWorktree {
    /// Git Flow made it and removing it loses nothing.
    pub fn removable(&self) -> bool {
        self.managed && self.state.clean && !self.untracked
    }
}

#[derive(Clone, Debug, Eq, PartialEq)]
pub struct WorktreeFacts {
    /// No staged or unstaged change to a tracked file.
    pub clean: bool,
    pub operation: Option<GitOperation>,
}

/// A Git operation in progress in this worktree.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum GitOperation {
    Merge,
    Rebase,
    CherryPick,
    Revert,
}

impl fmt::Display for GitOperation {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(match self {
            Self::Merge => "merge",
            Self::Rebase => "rebase",
            Self::CherryPick => "cherry-pick",
            Self::Revert => "revert",
        })
    }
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
    /// The repository's main worktree, where new worktree paths start.
    pub main_worktree: PathBuf,
    /// The user's home folder, for a worktree path that starts with `~`.
    pub home: Option<PathBuf>,
    /// The request's revisions in order; `None` for one that names nothing.
    pub revisions: Vec<(String, Option<CommitId>)>,
    /// Read when the request names a topic.
    pub topic: Option<TopicFacts>,
    /// Read when the request asks for the working tree.
    pub worktree: Option<WorktreeFacts>,
    /// Read when the request asks for them.
    pub defaults: Option<FlowDefaults>,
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

    /// The topic against `target`, when the facts read it.
    pub fn topic_divergence(&self, target: &str) -> Option<UpstreamDivergence> {
        self.topic
            .as_ref()?
            .against
            .iter()
            .find(|(name, _)| name == target)
            .map(|(_, divergence)| *divergence)
    }

    /// The other worktree with `branch` checked out. Git checks a branch out
    /// in one worktree at a time, so any but this one's HEAD is another.
    pub fn other_worktree(&self, branch: &str) -> Option<PathBuf> {
        if self.head.as_deref() == Some(branch) {
            return None;
        }
        self.worktrees_of(branch).into_iter().next()
    }

    /// Why the dialog's defaults can't be had, which stops the command.
    pub fn defaults_blocker(&self) -> Option<&FlowBlocker> {
        match &self.defaults {
            Some(FlowDefaults::Failed(blocker)) => Some(blocker),
            _ => None,
        }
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
    let mut branches = Vec::new();
    for branch in repo.list_branches(cancellation)? {
        let copy = remote_branches
            .iter()
            .flatten()
            .find(|copy| copy.name == branch.name);
        let remote = match copy {
            Some(copy) => Some(remote_copy(repo, config, &branch, copy, cancellation)?),
            None => None,
        };
        branches.push(LocalBranch {
            name: branch.name,
            tip: branch.target,
            remote,
        });
    }
    let tags: Vec<NamedTip> = repo
        .list_tags(cancellation)?
        .into_iter()
        .map(|tag| NamedTip {
            name: tag.name,
            tip: tag.target,
        })
        .collect();
    let defaults = match &request.defaults {
        Some(asked) => Some(read_defaults(repo, config, asked, &tags)?),
        None => None,
    };
    let listed = repo.list_worktrees(cancellation)?;
    // Git lists the main worktree first.
    let main_worktree = listed
        .first()
        .map_or_else(|| repo.spec().workdir.clone(), |main| main.path.clone());
    let worktrees: Vec<(String, PathBuf)> = listed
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
    let topic = match &request.topic {
        Some(topic) => {
            let own_worktree = (head.as_deref() != Some(topic.as_str()))
                .then(|| worktrees.iter().find(|(branch, _)| branch == topic))
                .flatten()
                .map(|(_, path)| path);
            topic_facts(repo, config, &branches, topic, own_worktree, cancellation)?
        }
        None => None,
    };
    let worktree = match request.working_tree {
        true => Some(worktree_facts(repo, cancellation)?),
        false => None,
    };
    cancellation.check_cancelled()?;
    Ok(FlowFacts {
        head,
        branches,
        remote_branches,
        tags,
        worktrees,
        main_worktree,
        home: std::env::home_dir(),
        revisions,
        topic,
        worktree,
        defaults,
    })
}

/// The branch against its copy on the Git Flow remote: from its upstream
/// when it tracks that copy, else from a walk.
fn remote_copy(
    repo: &dyn GitRepository,
    config: &FlowConfig,
    branch: &Branch,
    copy: &NamedTip,
    cancellation: &CancellationToken,
) -> Result<RemoteCopy> {
    let tracks_copy = branch.upstream
        == Some(Upstream {
            remote: config.remote.clone(),
            branch: branch.name.clone(),
        });
    let divergence = match branch.divergence.filter(|_| tracks_copy) {
        Some(divergence) => divergence,
        None => repo.ref_divergence(&branch.target, &copy.tip, cancellation)?,
    };
    Ok(RemoteCopy {
        tip: copy.tip.clone(),
        divergence,
    })
}

/// `None` when the topic is not a local branch.
fn topic_facts(
    repo: &dyn GitRepository,
    config: &FlowConfig,
    branches: &[LocalBranch],
    topic: &str,
    own_worktree: Option<&PathBuf>,
    cancellation: &CancellationToken,
) -> Result<Option<TopicFacts>> {
    let Some(tip) = branches.iter().find(|branch| branch.name == topic) else {
        return Ok(None);
    };
    let inputs = repo.git_flow_inputs(cancellation)?;
    let base = inputs.branch_base(topic);
    let mut against = Vec::new();
    let candidates = config
        .bases
        .iter()
        .map(|base| base.name.as_str())
        .chain(base.as_deref());
    for name in candidates {
        let Some(other) = branches.iter().find(|branch| branch.name == name) else {
            continue;
        };
        if against.iter().any(|(known, _)| known == name) {
            continue;
        }
        let divergence = repo.ref_divergence(&tip.tip, &other.tip, cancellation)?;
        against.push((name.to_owned(), divergence));
    }
    let worktree = match own_worktree {
        Some(path) => {
            let other = repo.open_worktree(path)?;
            let status = other.status(cancellation)?;
            Some(BranchWorktree {
                path: path.clone(),
                managed: inputs.worktree_managed(topic),
                untracked: status
                    .unstaged
                    .iter()
                    .any(|file| file.kind == FileStatusKind::Untracked),
                state: worktree_state(other.as_ref(), &status, cancellation)?,
            })
        }
        None => None,
    };
    Ok(Some(TopicFacts {
        branch: topic.to_owned(),
        base,
        against,
        worktree,
    }))
}

fn worktree_facts(
    repo: &dyn GitRepository,
    cancellation: &CancellationToken,
) -> Result<WorktreeFacts> {
    worktree_state(repo, &repo.status(cancellation)?, cancellation)
}

/// Clean ignores untracked files, which no checkout or merge touches.
fn worktree_state(
    repo: &dyn GitRepository,
    status: &RepoStatus,
    cancellation: &CancellationToken,
) -> Result<WorktreeFacts> {
    let clean = status.staged.is_empty()
        && status
            .unstaged
            .iter()
            .all(|file| file.kind == FileStatusKind::Untracked);
    let operation = match repo.sequencer_state(cancellation)? {
        SequencerState::RebaseOrApply => Some(GitOperation::Rebase),
        SequencerState::CherryPick => Some(GitOperation::CherryPick),
        SequencerState::Revert => Some(GitOperation::Revert),
        SequencerState::None => repo
            .merge_commit_message(cancellation)?
            .map(|_| GitOperation::Merge),
    };
    Ok(WorktreeFacts { clean, operation })
}

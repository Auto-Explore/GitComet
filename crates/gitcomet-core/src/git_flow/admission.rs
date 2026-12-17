//! What a fresh run checks before it changes anything, and the fast-forwards
//! of stale branches, shared by every command that merges.

use crate::git_flow::classify::{FlowRole, classify};
use crate::git_flow::config::{FlowConfig, TopicType};
use crate::git_flow::facts::{FlowFacts, LocalBranch, WorktreeFacts};
use crate::git_flow::plan::{FlowBlocker, FlowStep, PushBranch};
use std::path::Path;

/// The type `type_id` and its local branch `branch`, which must be of that
/// type.
pub(crate) fn topic_branch<'a>(
    config: &'a FlowConfig,
    facts: &'a FlowFacts,
    type_id: &str,
    branch: &str,
) -> Result<(&'a TopicType, &'a LocalBranch), Vec<FlowBlocker>> {
    let Some(topic) = config.topics.iter().find(|t| t.id == type_id) else {
        return Err(vec![FlowBlocker::UnknownType {
            type_id: type_id.to_owned(),
        }]);
    };
    let Some(local) = facts.branch(branch) else {
        return Err(vec![FlowBlocker::MissingBranch {
            branch: branch.to_owned(),
        }]);
    };
    if !matches!(classify(&local.name, config), FlowRole::Topic { topic: found, .. } if found.id == topic.id)
    {
        return Err(vec![FlowBlocker::WrongType {
            branch: local.name.clone(),
            type_id: topic.id.clone(),
        }]);
    }
    Ok((topic, local))
}

/// A dirty worktree or a Git operation in progress.
pub(crate) fn worktree_blockers(facts: &FlowFacts) -> Vec<FlowBlocker> {
    let Some(worktree) = &facts.worktree else {
        return Vec::new();
    };
    let mut blockers = Vec::new();
    if !worktree.clean {
        blockers.push(FlowBlocker::DirtyWorktree);
    }
    if let Some(operation) = worktree.operation {
        blockers.push(FlowBlocker::OperationInProgress { operation });
    }
    blockers
}

/// Identify which checkout needs attention when a command spans worktrees.
pub(crate) fn branch_worktree_blockers(
    branch: &str,
    path: &Path,
    worktree: &WorktreeFacts,
) -> Vec<FlowBlocker> {
    let mut blockers = Vec::new();
    if !worktree.clean {
        blockers.push(FlowBlocker::BranchWorktreeDirty {
            branch: branch.to_owned(),
            worktree: path.to_owned(),
        });
    }
    if let Some(operation) = worktree.operation {
        blockers.push(FlowBlocker::BranchWorktreeBusy {
            branch: branch.to_owned(),
            worktree: path.to_owned(),
            operation,
        });
    }
    blockers
}

/// Each branch the run checks out that another worktree has checked out.
pub(crate) fn checked_out_elsewhere<'a>(
    facts: &'a FlowFacts,
    branches: impl IntoIterator<Item = &'a LocalBranch> + 'a,
) -> impl Iterator<Item = FlowBlocker> + 'a {
    branches.into_iter().filter_map(|local| {
        facts
            .other_worktree(&local.name)
            .map(|worktree| FlowBlocker::CheckedOutElsewhere {
                branch: local.name.clone(),
                worktree,
            })
    })
}

/// The branch a run works on is behind its remote copy, or diverged from it.
pub(crate) fn behind_its_copy(local: &LocalBranch) -> Option<FlowBlocker> {
    let copy = local.remote.as_ref()?;
    (copy.divergence.behind > 0).then(|| FlowBlocker::BehindRemote {
        branch: local.name.clone(),
        diverged: copy.divergence.ahead > 0,
    })
}

/// A branch the run merges into has diverged from its remote copy, so it is
/// never fast-forwarded.
pub(crate) fn diverged_from_its_copy(local: &LocalBranch) -> Option<FlowBlocker> {
    let copy = local.remote.as_ref()?;
    (copy.divergence.ahead > 0 && copy.divergence.behind > 0).then(|| FlowBlocker::BehindRemote {
        branch: local.name.clone(),
        diverged: true,
    })
}

pub(crate) fn is_strictly_behind(local: &LocalBranch) -> bool {
    local
        .remote
        .as_ref()
        .is_some_and(|copy| copy.local_is_strictly_behind())
}

/// Moves each stale branch to its remote copy's tip as the facts read it.
pub(crate) fn fast_forward_steps(stale: &[&LocalBranch]) -> Vec<FlowStep> {
    stale
        .iter()
        .filter_map(|local| {
            let copy = local.remote.as_ref()?;
            Some(FlowStep::FastForward {
                branch: local.name.clone(),
                from: local.tip.clone(),
                to: copy.tip.clone(),
            })
        })
        .collect()
}

/// The local branch as the push sends it, under a lease on its remote value.
pub(crate) fn push_branch(
    facts: &FlowFacts,
    local: &LocalBranch,
    fast_forward_stale: bool,
) -> PushBranch {
    PushBranch {
        allow_non_fast_forward: !fast_forward_stale && is_strictly_behind(local),
        branch: local.name.clone(),
        expected: facts
            .remote_branch(&local.name)
            .map(|copy| copy.tip.clone()),
    }
}

pub(crate) fn tag_name_blocker(tag: &str) -> Option<FlowBlocker> {
    (tag.starts_with('-') || !crate::branch_name::is_valid_ref_name(&format!("refs/tags/{tag}")))
        .then(|| FlowBlocker::InvalidTag {
            tag: tag.to_owned(),
        })
}

pub(crate) fn tag_blocker(
    facts: &FlowFacts,
    tag: &str,
    on: &LocalBranch,
    nothing_to_merge: bool,
) -> Option<FlowBlocker> {
    if let Some(invalid) = tag_name_blocker(tag) {
        return Some(invalid);
    }
    let existing = facts.tag(tag)?;
    (existing.tip != on.tip || !nothing_to_merge).then(|| FlowBlocker::TagExists {
        tag: tag.to_owned(),
    })
}

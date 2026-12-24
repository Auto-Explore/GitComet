//! Branch actions available from the current snapshot. The backend rechecks
//! the refs and checkout before making changes.

use super::branch_actions::require_upstream_remote;
use super::mod_helpers::REPOSITORY_LOADING_REASON;
use gitcomet_core::branch_ops::{
    DIVERGED, FastForwardBranch, NO_UPSTREAM, PushBranchTo, REMOTE_AHEAD, UPSTREAM_GONE,
};
use gitcomet_core::domain::{Branch, BranchPublication, CommitId};
use gitcomet_core::history_index::MISSING_PARENT;
use gitcomet_state::model::{LargeFileSettings, RepoState};
use gpui::SharedString;
use rustc_hash::{FxHashMap, FxHashSet};
use std::cell::OnceCell;
use std::path::Path;

pub(in crate::view) type Offer<T> = Result<T, SharedString>;

#[derive(Clone, Debug, Eq, PartialEq)]
pub(crate) enum NamedUpstream {
    Configure(String),
    Push(Box<PushBranchTo>),
}

impl NamedUpstream {
    pub(in crate::view) fn branch(&self) -> &str {
        match self {
            Self::Configure(name) => name,
            Self::Push(request) => &request.local_branch,
        }
    }
}

const CURRENT_BRANCH: &str = "Use Pull or Push in the toolbar for the current branch.";
const UP_TO_DATE: &str = "Already up to date with the upstream.";
const NOTHING_TO_PUSH: &str = "Nothing to push.";
const ALREADY_PUBLISHED: &str = "This commit is already published.";
const ANNEX_ADJUSTED: &str =
    "git-annex publishes this adjusted branch. Use Push in the toolbar instead.";

fn other_branch<'a>(repo: &'a RepoState, name: &str) -> Offer<&'a Branch> {
    if repo.branches.ready().is_none() {
        return Err(REPOSITORY_LOADING_REASON.into());
    }
    if !repo.is_bare() && repo.head_branch.ready().is_some_and(|head| head == name) {
        return Err(CURRENT_BRANCH.into());
    }
    repo.local_branch(name)
        .ok_or_else(|| format!("The branch {name} no longer exists.").into())
}

fn linked_checkout<'a>(repo: &'a RepoState, name: &str) -> Offer<Option<&'a Path>> {
    if let Some(trees) = repo.worktrees.ready() {
        let mut holders = trees
            .iter()
            .filter(|tree| !tree.bare && tree.branch.as_deref() == Some(name));
        let Some(tree) = holders.next() else {
            return Ok(None);
        };
        if holders.next().is_some() {
            return Err("Checked out in multiple worktrees.".into());
        }
        if tree.missing {
            return Err(format!("Missing worktree at {}.", tree.path.display()).into());
        }
        return Ok(Some(&tree.path));
    }
    Ok(repo.worktree_dirty.ready().and_then(|rows| {
        rows.iter()
            .find(|row| row.branch.as_deref() == Some(name))
            .map(|row| row.path.as_path())
    }))
}

pub(in crate::view) fn tracking_tip(
    repo: &RepoState,
    remote: &str,
    branch: &str,
) -> Option<CommitId> {
    repo.remote_branch(remote, branch)
        .map(|branch| branch.target.clone())
}

/// Moves `name` to its upstream's tip; `fetch` fetches that branch first, so
/// a tracking ref that is missing or behind does not stop it.
pub(in crate::view) fn fast_forward(
    repo: &RepoState,
    name: &str,
    fetch: bool,
) -> Offer<FastForwardBranch> {
    let local = other_branch(repo, name)?;
    let expected_worktree = linked_checkout(repo, name)?;
    if let Some(path) = expected_worktree
        && !repo.worktree_status_is_stale(path)
        && repo
            .worktree_dirty
            .ready()
            .is_some_and(|rows| rows.iter().any(|row| row.path == path && row.is_dirty()))
    {
        return Err(format!("Commit or stash local changes in {} first.", path.display()).into());
    }
    let upstream = local.configured_upstream().ok_or(NO_UPSTREAM)?;
    if fetch {
        require_upstream_remote(repo, upstream)?;
    } else {
        if local.upstream.is_none() {
            return Err(UPSTREAM_GONE.into());
        }
        if repo.remote_branches.ready().is_none() {
            return Err(REPOSITORY_LOADING_REASON.into());
        }
        let tracking = repo
            .remote_branch(&upstream.remote, &upstream.branch)
            .ok_or(UPSTREAM_GONE)?;
        if tracking.target == local.target {
            return Err(UP_TO_DATE.into());
        }
        if let Some(divergence) = local.divergence {
            if divergence.behind == 0 {
                return Err(UP_TO_DATE.into());
            }
            if divergence.ahead > 0 {
                return Err(DIVERGED.into());
            }
        }
    }
    Ok(FastForwardBranch {
        branch: name.to_owned(),
        expected_tip: local.target.clone(),
        expected_worktree: expected_worktree.map(Path::to_path_buf),
        upstream: upstream.clone(),
        fetch,
    })
}

/// Publishes `new_tip` of `local` to its upstream, or to the first remote
/// (`origin` when there is one) as a new upstream. That first destination is
/// only the dialog's suggestion: the user may pick another, so its tip must
/// not decide whether the push is offered. The backend checks the choice.
fn push_to(repo: &RepoState, local: &Branch, new_tip: CommitId) -> Offer<PushBranchTo> {
    let (remote, remote_branch, set_upstream) = match &local.upstream {
        Some(upstream) => {
            require_upstream_remote(repo, upstream)?;
            (upstream.remote.clone(), upstream.branch.clone(), false)
        }
        None if matches!(local.publication, BranchPublication::UpstreamGone(_)) => {
            return Err(UPSTREAM_GONE.into());
        }
        None => {
            let remotes = repo
                .remotes
                .ready()
                .ok_or(SharedString::from(REPOSITORY_LOADING_REASON))?;
            let remote = remotes
                .iter()
                .find(|remote| remote.name == "origin")
                .or_else(|| remotes.first())
                .ok_or("Add a remote to push to first.")?;
            (remote.name.clone(), local.name.clone(), true)
        }
    };
    if repo.remote_branches.ready().is_none() {
        return Err(REPOSITORY_LOADING_REASON.into());
    }
    Ok(PushBranchTo {
        check_default_branch: false,
        expected_destinations: repo.push_destinations.get(&remote).copied(),
        expected_remote_tip: tracking_tip(repo, &remote, &remote_branch),
        remote,
        remote_branch,
        new_tip,
        local_branch: local.name.clone(),
        local_tip: local.target.clone(),
        set_upstream,
    })
}

/// A push publishes the captured commit and leaves any linked checkout untouched.
pub(in crate::view) fn push_branch(repo: &RepoState, name: &str) -> Offer<PushBranchTo> {
    let local = other_branch(repo, name)?;
    let request = push_to(repo, local, local.target.clone())?;
    if request.set_upstream {
        return Ok(request);
    }
    if request.expected_remote_tip.as_ref() == Some(&local.target) {
        return Err(NOTHING_TO_PUSH.into());
    }
    if request.expected_remote_tip.is_some()
        && let Some(divergence) = local.divergence
    {
        if divergence.behind > 0 {
            return Err(REMOTE_AHEAD.into());
        }
        if divergence.ahead == 0 {
            return Err(NOTHING_TO_PUSH.into());
        }
    }
    Ok(request)
}

// Bound work on the UI thread, including for a history index with millions
// of rows. The push backend always checks ancestry against the repository.
const MENU_WALK_LIMIT: usize = 16_384;

/// A missing parent or an unfinished walk leaves ancestry unknown.
fn reaches<N: Copy + Eq + std::hash::Hash, I: ExactSizeIterator<Item = N>>(
    from: N,
    target: N,
    parents: impl Fn(N) -> Option<I>,
) -> Option<bool> {
    let mut seen = FxHashSet::default();
    let mut stack = vec![from];
    let mut complete = true;
    let mut remaining = MENU_WALK_LIMIT;
    while let Some(current) = stack.pop() {
        if current == target {
            return Some(true);
        }
        if !seen.insert(current) {
            continue;
        }
        match parents(current) {
            Some(next) => {
                // Bound the stack even for a single merge with many parents.
                remaining = remaining.checked_sub(next.len())?;
                stack.extend(next);
            }
            None => complete = false,
        }
    }
    complete.then_some(false)
}

#[derive(Default)]
pub(in crate::view) struct CommitActions {
    pub in_head: bool,
    pub linear_distance: Option<usize>,
    pub push: Option<Offer<PushBranchTo>>,
}

/// Share the HEAD walk between Merge and Push up to here. Use the compact
/// index when it is loaded, otherwise borrow a single page of parent IDs.
pub(in crate::view) fn commit_actions(
    repo: &RepoState,
    settings: &LargeFileSettings,
    commit: &CommitId,
) -> CommitActions {
    let Some(head) = repo.head_commit_id() else {
        return CommitActions::default();
    };
    let history = &repo.history_state;
    let page = history
        .log
        .ready()
        .map(|page| &page.commits[..page.commits.len().min(MENU_WALK_LIMIT)]);
    let linear = |from: &CommitId, target: &CommitId| {
        gitcomet_core::squash::linear_first_parent_distance(page?, from, target)
    };
    let page_parents = OnceCell::new();
    let contains = |from: &CommitId, target: &CommitId| {
        if from == target {
            return Some(true);
        }
        if let Some(index) = &history.indexed.range_index {
            let start = index.position(from.as_ref())? as u32;
            let end = index.position(target.as_ref())? as u32;
            return reaches(start, end, |row| {
                (row != MISSING_PARENT).then(|| index.parents(row as usize).iter().copied())
            });
        }
        let commits = page?;
        let parents = page_parents.get_or_init(|| {
            commits
                .iter()
                .map(|commit| (&commit.id, commit.parent_ids.as_slice()))
                .collect::<FxHashMap<_, _>>()
        });
        reaches(from, target, |id| parents.get(id).map(|ids| ids.iter()))
    };
    // The rebase label needs the distance anyway. On linear history this
    // also proves membership without a map or an extra walk.
    let linear_distance = linear(&head, commit);
    let on_branch = linear_distance
        .map(|_| true)
        .or_else(|| contains(&head, commit));
    let push = repo
        .current_local_branch()
        .filter(|local| local.target == head && on_branch != Some(false))
        .map(|local| {
            if settings.annex_pull_push && repo.annex_adjusted_branch().is_some() {
                return Err(ANNEX_ADJUSTED.into());
            }
            if history.indexed.range_index.is_none() && history.log.ready().is_none() {
                return Err(REPOSITORY_LOADING_REASON.into());
            }
            let request = push_to(repo, local, commit.clone())?;
            if !request.set_upstream
                && let Some(remote) = &request.expected_remote_tip
            {
                if remote == commit || (remote == &head && on_branch == Some(true)) {
                    return Err(ALREADY_PUBLISHED.into());
                }
                let advances = if page_parents.get().is_none() && linear(commit, remote).is_some() {
                    Some(true)
                } else {
                    contains(commit, remote)
                };
                if advances != Some(true) {
                    if contains(remote, commit) == Some(true) {
                        return Err(ALREADY_PUBLISHED.into());
                    }
                    if advances == Some(false) {
                        return Err(REMOTE_AHEAD.into());
                    }
                }
            }
            Ok(request)
        });
    CommitActions {
        in_head: on_branch == Some(true),
        linear_distance,
        push,
    }
}

#[cfg(test)]
mod tests;

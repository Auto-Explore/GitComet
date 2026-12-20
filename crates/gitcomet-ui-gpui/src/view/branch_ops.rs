//! What updating or publishing a branch without checking it out would do,
//! read from one snapshot. The backend checks every fact again before it
//! moves anything, so a stale snapshot can only offer an action that Git then
//! refuses, never one that loses work.

use super::mod_helpers::REPOSITORY_LOADING_REASON;
use gitcomet_core::branch_ops::{
    DIVERGED, FastForwardBranch, NO_UPSTREAM, PushBranchTo, REMOTE_AHEAD, UPSTREAM_GONE,
};
use gitcomet_core::domain::{Branch, CommitId};
use gitcomet_state::model::{Loadable, RepoState};
use gpui::SharedString;
use rustc_hash::{FxHashMap, FxHashSet};
use std::path::Path;

pub(in crate::view) type Offer<T> = Result<T, SharedString>;

pub(in crate::view) const CURRENT_BRANCH: &str =
    "This is the current branch. Pull to update it instead.";
const UP_TO_DATE: &str = "Already up to date with the upstream.";
const NOTHING_TO_PUSH: &str = "Nothing to push.";
const ALREADY_PUBLISHED: &str = "This commit is already published.";
const NOT_ON_BRANCH: &str = "This commit is not on the current branch.";

fn branch<'a>(repo: &'a RepoState, name: &str) -> Offer<&'a Branch> {
    let branches = repo
        .branches
        .ready()
        .ok_or(SharedString::from(REPOSITORY_LOADING_REASON))?;
    branches
        .iter()
        .find(|branch| branch.name == name)
        .ok_or_else(|| format!("The branch {name} no longer exists.").into())
}

fn checkout<'a>(repo: &'a RepoState, name: &str) -> Offer<Option<&'a Path>> {
    if !repo.is_bare() && repo.head_branch.ready().is_some_and(|head| head == name) {
        return Err(CURRENT_BRANCH.into());
    }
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

fn tracking_tip(repo: &RepoState, remote: &str, branch: &str) -> Option<CommitId> {
    repo.remote_branches.ready().and_then(|branches| {
        branches
            .iter()
            .find(|candidate| candidate.remote == remote && candidate.name == branch)
            .map(|candidate| candidate.target.clone())
    })
}

/// Moves `name` to its upstream's tip; `fetch` fetches that branch first, so
/// a tracking ref that is missing or behind does not stop it.
pub(in crate::view) fn fast_forward(
    repo: &RepoState,
    name: &str,
    fetch: bool,
) -> Offer<FastForwardBranch> {
    let local = branch(repo, name)?;
    let expected_worktree = checkout(repo, name)?;
    if let Some(path) = expected_worktree
        && !repo.worktree_status_is_stale(path)
        && repo
            .worktree_dirty
            .ready()
            .is_some_and(|rows| rows.iter().any(|row| row.path == path && row.is_dirty()))
    {
        return Err(format!("Commit or stash local changes in {} first.", path.display()).into());
    }
    let upstream = local.upstream.clone().ok_or(NO_UPSTREAM)?;
    if !fetch {
        if repo.remote_branches.ready().is_none() {
            return Err(REPOSITORY_LOADING_REASON.into());
        }
        if tracking_tip(repo, &upstream.remote, &upstream.branch).is_none() {
            return Err(UPSTREAM_GONE.into());
        }
    }
    if let Some(divergence) = local.divergence {
        if divergence.ahead > 0 && divergence.behind > 0 {
            return Err(DIVERGED.into());
        }
        if !fetch && divergence.behind == 0 {
            return Err(UP_TO_DATE.into());
        }
    }
    Ok(FastForwardBranch {
        branch: name.to_owned(),
        expected_tip: local.target.clone(),
        expected_worktree: expected_worktree.map(Path::to_path_buf),
        upstream,
        fetch,
    })
}

/// Publishes `new_tip` of `local` to its upstream, or to the first remote
/// (`origin` when there is one) as a new upstream.
fn push_to(repo: &RepoState, local: &Branch, new_tip: CommitId) -> Offer<PushBranchTo> {
    let (remote, remote_branch, set_upstream) = match &local.upstream {
        Some(upstream) => (upstream.remote.clone(), upstream.branch.clone(), false),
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

/// Pushes a branch that is not checked out.
pub(in crate::view) fn push_branch(repo: &RepoState, name: &str) -> Offer<PushBranchTo> {
    let local = branch(repo, name)?;
    if let Some(path) = checkout(repo, name)? {
        return Err(format!("Checked out in {}.", path.display()).into());
    }
    let request = push_to(repo, local, local.target.clone())?;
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

/// Whether `target` is reachable from `from` through the loaded history;
/// `None` when the walk left the loaded page without finding it.
fn reaches(
    parents: &FxHashMap<&CommitId, &[CommitId]>,
    from: &CommitId,
    target: &CommitId,
) -> Option<bool> {
    let mut seen = FxHashSet::default();
    let mut stack = vec![from];
    let mut complete = true;
    while let Some(current) = stack.pop() {
        if current == target {
            return Some(true);
        }
        if !seen.insert(current) {
            continue;
        }
        match parents.get(current) {
            Some(next) => stack.extend(next.iter()),
            None => complete = false,
        }
    }
    complete.then_some(false)
}

/// Publishes `commit` and its ancestors from the current branch, keeping
/// newer commits local.
pub(in crate::view) fn push_up_to(repo: &RepoState, commit: &CommitId) -> Offer<PushBranchTo> {
    let head = repo
        .head_branch
        .ready()
        .ok_or(SharedString::from(REPOSITORY_LOADING_REASON))?;
    let local = branch(repo, head)?;
    let Loadable::Ready(page) = &repo.history_state.log else {
        return Err(REPOSITORY_LOADING_REASON.into());
    };
    let parents: FxHashMap<_, _> = page
        .commits
        .iter()
        .map(|commit| (&commit.id, commit.parent_ids.as_slice()))
        .collect();
    if reaches(&parents, &local.target, commit) == Some(false) {
        return Err(NOT_ON_BRANCH.into());
    }
    let request = push_to(repo, local, commit.clone())?;
    if let Some(remote_tip) = &request.expected_remote_tip {
        if reaches(&parents, remote_tip, commit) == Some(true) {
            return Err(ALREADY_PUBLISHED.into());
        }
        if reaches(&parents, commit, remote_tip) == Some(false) {
            return Err(REMOTE_AHEAD.into());
        }
    }
    Ok(request)
}

#[cfg(test)]
mod tests;

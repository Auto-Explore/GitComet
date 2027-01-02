//! Invalidate actions when a refresh removes the ref or changes the
//! checkout that supplied a worktree menu's branch actions.

use super::{
    AppState, BranchMenuTarget, PopoverKind, RemoteBranchPurpose, RepoId, RepoPopoverKind,
    WorktreePopoverKind,
};
use crate::view::{rows::sidebar::branch_commit_id, worktree_checkouts::WorktreeHead};
use gitcomet_state::model::RepoState;

pub(super) fn target_changed(
    before: &AppState,
    after: &AppState,
    popover: Option<&PopoverKind>,
) -> bool {
    let (repo_id, path) = match popover {
        Some(PopoverKind::RemoteBranchPicker(picker)) => {
            let (repo_id, branch) = (picker.repo_id, &picker.branch);
            return match picker.purpose {
                RemoteBranchPurpose::SetUpstream => {
                    upstream_changed(before, after, repo_id, branch)
                }
                RemoteBranchPurpose::PullIntoCurrent => {
                    checkout_left(before, after, repo_id, branch)
                }
            };
        }
        Some(PopoverKind::BranchMenu { repo_id, target }) => {
            return destination_changed(before, after, *repo_id)
                || branch_gone(before, after, *repo_id, target);
        }
        Some(PopoverKind::BranchDropMenu(drop)) => {
            let gone = |branch| branch_gone(before, after, drop.repo_id, branch);
            return destination_changed(before, after, drop.repo_id)
                || gone(&drop.source)
                || gone(&drop.target);
        }
        Some(PopoverKind::RebaseOntoConfirm { repo_id, onto }) => {
            return destination_changed(before, after, *repo_id)
                || onto.strip_prefix("refs/heads/").is_some_and(|name| {
                    let exists = |state: &AppState| {
                        repository(state, *repo_id)
                            .is_some_and(|repo| repo.local_branch(name).is_some())
                    };
                    exists(before) && !exists(after)
                });
        }
        Some(PopoverKind::Repo {
            repo_id,
            kind:
                RepoPopoverKind::Worktree(WorktreePopoverKind::Menu {
                    branch: Some(_), ..
                }),
        }) if destination_changed(before, after, *repo_id) => return true,
        Some(PopoverKind::Repo {
            repo_id,
            kind:
                RepoPopoverKind::Worktree(
                    WorktreePopoverKind::Menu { path, .. }
                    | WorktreePopoverKind::RemoveConfirm { path, .. },
                ),
        }) => (*repo_id, path),
        _ => return false,
    };
    let head = |state: &AppState| WorktreeHead::at(state, repo_id, path);
    head(before).is_some_and(|previous| head(after).as_ref() != Some(&previous))
}

// The first action switches between Create and Unlink. A concurrent tracking
// change invalidates both that action and the branch the user meant to replace.
fn upstream_changed(before: &AppState, after: &AppState, id: RepoId, branch: &str) -> bool {
    let Some(previous) = repository(before, id).and_then(|repo| repo.local_branch(branch)) else {
        return false;
    };
    repository(after, id)
        .and_then(|repo| repo.local_branch(branch))
        .is_none_or(|current| previous.upstream != current.upstream)
}

// A pull lands in the checked-out branch, so it must still be the one named.
fn checkout_left(before: &AppState, after: &AppState, id: RepoId, branch: &str) -> bool {
    if repository(before, id).is_none() {
        return false;
    }
    repository(after, id)
        .is_none_or(|repo| repo.head_branch.ready().is_some_and(|head| head != branch))
}

fn branch_gone(before: &AppState, after: &AppState, id: RepoId, branch: &BranchMenuTarget) -> bool {
    let exists = |state: &AppState| {
        repository(state, id).is_some_and(|repo| branch_commit_id(repo, branch).is_some())
    };
    exists(before) && !exists(after)
}

fn repository(state: &AppState, id: RepoId) -> Option<&RepoState> {
    state.repos.iter().find(|repo| repo.id == id)
}

// "Merge into current" and rebase bind both ends of the operation.
// Changing the destination invalidates the action even if the source remains.
fn destination_changed(before: &AppState, after: &AppState, id: RepoId) -> bool {
    if before.active_repo == Some(id) && after.active_repo != Some(id) {
        return true;
    }
    let Some(previous) = repository(before, id) else {
        return false;
    };
    repository(after, id).is_none_or(|current| {
        previous.head_branch.ready() != current.head_branch.ready()
            || previous.detached_head_commit != current.detached_head_commit
    })
}

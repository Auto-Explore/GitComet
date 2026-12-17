//! Invalidate actions when a refresh removes the ref or changes the
//! checkout that supplied a worktree menu's branch actions.

use super::{AppState, PopoverKind, RepoId, RepoPopoverKind, WorktreePopoverKind};
use crate::view::{rows::sidebar::branch_commit_id, worktree_checkouts::WorktreeHead};
use gpui::SharedString;
use std::path::Path;

pub(super) fn target_changed(
    before: &AppState,
    after: &AppState,
    popover: Option<&PopoverKind>,
) -> bool {
    let (repo_id, path) = match popover {
        Some(PopoverKind::UpstreamPicker { repo_id, branch }) => {
            // The first action switches between Create and Unlink. A
            // concurrent tracking change invalidates both that action
            // and the branch the user intended to replace.
            let Some(previous) = before
                .repos
                .iter()
                .find(|repo| repo.id == *repo_id)
                .and_then(|repo| repo.local_branch(branch))
            else {
                return false;
            };
            return after
                .repos
                .iter()
                .find(|repo| repo.id == *repo_id)
                .and_then(|repo| repo.local_branch(branch))
                .is_none_or(|current| previous.upstream != current.upstream);
        }
        Some(PopoverKind::BranchMenu { repo_id, target }) => {
            let exists = |state: &AppState| {
                state
                    .repos
                    .iter()
                    .find(|repo| repo.id == *repo_id)
                    .is_some_and(|repo| branch_commit_id(repo, target).is_some())
            };
            return !exists(after) && exists(before);
        }
        Some(PopoverKind::Repo {
            repo_id,
            kind:
                RepoPopoverKind::Worktree(
                    WorktreePopoverKind::Menu { path, .. }
                    | WorktreePopoverKind::RemoveConfirm { path, .. },
                ),
        }) => (*repo_id, path),
        Some(PopoverKind::ForceRemoveWorktreeConfirm(prompt)) => (prompt.repo_id, &prompt.path),
        _ => return false,
    };
    let head = |state: &AppState| checkout(state, repo_id, path);
    head(before).is_some_and(|previous| head(after).as_ref() != Some(&previous))
}

fn checkout(state: &AppState, repo_id: RepoId, path: &Path) -> Option<WorktreeHead> {
    let repo = state.repos.iter().find(|repo| repo.id == repo_id)?;
    let tree = repo
        .worktrees
        .ready()?
        .iter()
        .find(|tree| tree.path == path)?;
    let tab = state
        .repos
        .iter()
        .find(|tab| !tab.is_bare() && tab.spec.workdir == path);
    let branch = tree.branch.as_deref().map(SharedString::new);
    Some(WorktreeHead::of(branch.as_ref(), tree.detached, tab))
}

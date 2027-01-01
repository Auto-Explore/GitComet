//! What follows a worktree removal: the force prompt a refusal calls for, and
//! deleting the branch the user asked to remove with the worktree.

use super::prepared::ReducerInputs;
use crate::model::{AppNotificationKind, AppState, ForceRemoveWorktreePrompt, RepoId};
use crate::msg::{Effect, RepoCommandEffect, RepoCommandKind, WorktreeRemoval};
use gitcomet_core::error::{Error, ErrorKind, GitFailureId};
use gitcomet_core::services::CommandOutput;
use std::path::PathBuf;

pub(super) fn request(
    inputs: &ReducerInputs,
    state: &mut AppState,
    repo_id: RepoId,
    path: PathBuf,
    delete_branch: Option<String>,
    force: bool,
) -> Vec<Effect> {
    let Some(repo) = state.repos.iter_mut().find(|repo| repo.id == repo_id) else {
        return Vec::new();
    };
    if state
        .worktree_removals
        .running()
        .any(|record| record.path == path)
    {
        return Vec::new();
    }
    if repo.worktree_status_is_stale(&path) {
        let refresh = super::effects::request_worktree_dirty_path_effect(repo, path);
        super::util::push_notification(
            inputs,
            state,
            AppNotificationKind::Warning,
            "Worktree status is unavailable. Refresh before removing it.".into(),
        );
        return refresh.into_iter().collect();
    }
    let missing = repo.worktree_is_missing(&path);
    repo.worktrees_in_flight = repo.worktrees_in_flight.saturating_add(1);
    state.worktree_removals.start(repo_id, path.clone());
    // A request that starts answers the offer; one refused above keeps it.
    super::force_offers::clear_worktree(state, &path);
    let removal = if missing {
        WorktreeRemoval::UnregisterMissing
    } else if force {
        WorktreeRemoval::Force
    } else {
        WorktreeRemoval::Normal
    };
    vec![Effect::RepoCommand(RepoCommandEffect::RemoveWorktree {
        repo_id,
        path,
        delete_branch,
        removal,
    })]
}

/// The record settles even when the tab that asked has closed.
pub(super) fn settle(
    state: &mut AppState,
    repo_id: RepoId,
    command: &RepoCommandKind,
    succeeded: bool,
) {
    if let RepoCommandKind::RemoveWorktree { path, .. }
    | RepoCommandKind::ForceRemoveWorktree { path, .. } = command
    {
        state.worktree_removals.settle(repo_id, path, succeeded);
    }
}

pub(super) fn acknowledge(state: &mut AppState, ids: &[u64]) -> Vec<Effect> {
    state.worktree_removals.acknowledge(ids);
    Vec::new()
}

/// With its tab closed, nothing else says how a removal ended: the failure has
/// no repository to report to, and the branch delete that follows cannot run.
pub(super) fn report_without_repository(
    inputs: &ReducerInputs,
    state: &mut AppState,
    repo_id: RepoId,
    command: &RepoCommandKind,
    result: &Result<CommandOutput, Error>,
) {
    let (RepoCommandKind::RemoveWorktree {
        path,
        delete_branch,
    }
    | RepoCommandKind::ForceRemoveWorktree {
        path,
        delete_branch,
    }) = command
    else {
        return;
    };
    if state.repos.iter().any(|repo| repo.id == repo_id) {
        return;
    }
    let (kind, message) = match (result, delete_branch) {
        (Err(error), _) => (
            AppNotificationKind::Error,
            super::util::format_failure_summary(
                &format!("Removing the worktree at {}", path.display()),
                error,
            ),
        ),
        (Ok(_), Some(branch)) => (
            AppNotificationKind::Warning,
            format!(
                "The worktree at {} was removed, but the branch '{branch}' was not deleted: its repository tab was closed.",
                path.display()
            ),
        ),
        (Ok(_), None) => return,
    };
    super::util::push_notification(inputs, state, kind, message);
}

/// A plain removal Git refused for a reason `--force` overrides.
pub(super) fn force_prompt(
    generation: u64,
    repo_id: RepoId,
    command: &RepoCommandKind,
    result: &Result<CommandOutput, Error>,
) -> Option<ForceRemoveWorktreePrompt> {
    let (
        RepoCommandKind::RemoveWorktree {
            path,
            delete_branch,
        },
        Err(error),
    ) = (command, result)
    else {
        return None;
    };
    let ErrorKind::Git(failure) = error.kind() else {
        return None;
    };
    let GitFailureId::WorktreeRemovalBlocked(blocker) = failure.id() else {
        return None;
    };
    Some(ForceRemoveWorktreePrompt {
        generation,
        repo_id,
        path: path.clone(),
        delete_branch: delete_branch.clone(),
        blocker,
    })
}

pub(super) fn branch_to_delete(
    command: &RepoCommandKind,
    result: &Result<CommandOutput, Error>,
) -> Option<String> {
    match (command, result) {
        (
            RepoCommandKind::RemoveWorktree {
                delete_branch: Some(branch),
                ..
            }
            | RepoCommandKind::ForceRemoveWorktree {
                delete_branch: Some(branch),
                ..
            },
            Ok(_),
        ) => Some(branch.clone()),
        _ => None,
    }
}

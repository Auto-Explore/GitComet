//! What follows a worktree removal: the force prompt a refusal calls for, and
//! deleting the branch the user asked to remove with the worktree.

use super::prepared::ReducerInputs;
use crate::model::{AppState, ForceRemoveWorktreePrompt, RepoId};
use crate::msg::{Effect, RepoCommandEffect, RepoCommandKind};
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
    if force
        && state
            .force_remove_worktree_prompt
            .as_ref()
            .is_some_and(|prompt| prompt.repo_id == repo_id && prompt.path == path)
    {
        state.force_remove_worktree_prompt = None;
    }
    if let Some(repo) = state.repos.iter_mut().find(|repo| repo.id == repo_id) {
        if repo.worktree_status_is_stale(&path) {
            let refresh = super::effects::request_worktree_dirty_path_effect(repo, path);
            super::util::push_notification(
                inputs,
                state,
                crate::model::AppNotificationKind::Warning,
                "Worktree status is unavailable. Refresh before removing it.".into(),
            );
            return refresh.into_iter().collect();
        }
        repo.worktrees_in_flight = repo.worktrees_in_flight.saturating_add(1);
        repo.worktree_removals_in_flight.push(path.clone());
    }
    let effect = if force {
        RepoCommandEffect::ForceRemoveWorktree {
            repo_id,
            path,
            delete_branch,
        }
    } else {
        RepoCommandEffect::RemoveWorktree {
            repo_id,
            path,
            delete_branch,
        }
    };
    vec![Effect::RepoCommand(effect)]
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

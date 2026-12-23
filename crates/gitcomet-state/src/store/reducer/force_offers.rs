//! The "anyway" offers a refused branch delete or worktree removal leaves:
//! one per target, kept until answered or until that target is asked again.

use super::{ReducerInputs, actions_emit_effects, begin_local_action, worktree_removal};
use crate::model::{AppState, ForceDeleteBranchPrompt, ForceRemoveWorktreePrompt, RepoId};
use crate::msg::Effect;
use std::path::Path;

/// A repeated refusal replaces its target's offer under a new generation.
pub(super) fn offer_branch_delete(state: &mut AppState, repo_id: RepoId, name: String) {
    clear_branch(state, repo_id, &name);
    let generation = state.force_delete_branch_prompt_generation.wrapping_add(1);
    state.force_delete_branch_prompt_generation = generation;
    state
        .force_delete_branch_prompts
        .push(ForceDeleteBranchPrompt {
            generation,
            repo_id,
            name,
        });
}

/// A repeated refusal replaces its target's offer under a new generation.
pub(super) fn offer_worktree_removal(state: &mut AppState, prompt: ForceRemoveWorktreePrompt) {
    clear_worktree(state, &prompt.path);
    state.force_remove_worktree_prompt_generation = prompt.generation;
    state.force_remove_worktree_prompts.push(prompt);
}

/// Linked worktrees share local branches. A tab with no known common
/// directory can only answer its own offers.
pub(super) fn clear_branch(state: &mut AppState, repo_id: RepoId, name: &str) {
    if state.force_delete_branch_prompts.is_empty() {
        return;
    }
    let common_dir = |id| {
        state
            .repos
            .iter()
            .find(|repo| repo.id == id)?
            .tab_common_dir()
    };
    let target = common_dir(repo_id);
    state.force_delete_branch_prompts.retain(|prompt| {
        let same_repo =
            prompt.repo_id == repo_id || (target.is_some() && common_dir(prompt.repo_id) == target);
        prompt.name != name || !same_repo
    });
}

/// Removal paths have already been resolved against the requesting tab.
pub(super) fn clear_worktree(state: &mut AppState, path: &Path) {
    state
        .force_remove_worktree_prompts
        .retain(|prompt| prompt.path != path);
}

/// A deferred click can arrive after another request replaced this offer.
/// Both buttons answer only the generation the user actually saw.
pub(super) fn answer_branch(
    state: &mut AppState,
    prompt: ForceDeleteBranchPrompt,
    force: bool,
) -> Vec<Effect> {
    let Some(index) = state
        .force_delete_branch_prompts
        .iter()
        .position(|shown| *shown == prompt)
    else {
        return Vec::new();
    };
    state.force_delete_branch_prompts.remove(index);
    if !force {
        return Vec::new();
    }
    begin_local_action(state, prompt.repo_id);
    actions_emit_effects::delete_branch(prompt.repo_id, prompt.name, true)
}

pub(super) fn answer_worktree(
    inputs: &ReducerInputs,
    state: &mut AppState,
    prompt: ForceRemoveWorktreePrompt,
    force: bool,
) -> Vec<Effect> {
    if !force {
        state
            .force_remove_worktree_prompts
            .retain(|shown| *shown != prompt);
        return Vec::new();
    }
    if !state.force_remove_worktree_prompts.contains(&prompt) {
        return Vec::new();
    }
    // Keep the offer if a status refresh is needed before removal can start.
    worktree_removal::request(
        inputs,
        state,
        prompt.repo_id,
        prompt.path,
        prompt.delete_branch,
        true,
    )
}

pub(super) fn forget_repo(state: &mut AppState, repo_id: RepoId) {
    state
        .force_delete_branch_prompts
        .retain(|prompt| prompt.repo_id != repo_id);
    state
        .force_remove_worktree_prompts
        .retain(|prompt| prompt.repo_id != repo_id);
}

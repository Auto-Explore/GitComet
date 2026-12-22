//! The "anyway" offers a refused branch delete or worktree removal leaves:
//! one per target, kept until answered or until that target is asked again.

use crate::model::{AppState, ForceDeleteBranchPrompt, ForceRemoveWorktreePrompt, RepoId};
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
    clear_worktree(state, prompt.repo_id, &prompt.path);
    state.force_remove_worktree_prompt_generation = prompt.generation;
    state.force_remove_worktree_prompts.push(prompt);
}

/// A new delete request for the branch answers its old offer.
pub(super) fn clear_branch(state: &mut AppState, repo_id: RepoId, name: &str) {
    state
        .force_delete_branch_prompts
        .retain(|prompt| prompt.repo_id != repo_id || prompt.name != name);
}

/// A new removal request for the worktree answers its old offer.
pub(super) fn clear_worktree(state: &mut AppState, repo_id: RepoId, path: &Path) {
    state
        .force_remove_worktree_prompts
        .retain(|prompt| prompt.repo_id != repo_id || prompt.path != path);
}

pub(super) fn dismiss_branch(state: &mut AppState, prompt: &ForceDeleteBranchPrompt) {
    state
        .force_delete_branch_prompts
        .retain(|shown| shown != prompt);
}

pub(super) fn dismiss_worktree(state: &mut AppState, prompt: &ForceRemoveWorktreePrompt) {
    state
        .force_remove_worktree_prompts
        .retain(|shown| shown != prompt);
}

pub(super) fn forget_repo(state: &mut AppState, repo_id: RepoId) {
    state
        .force_delete_branch_prompts
        .retain(|prompt| prompt.repo_id != repo_id);
    state
        .force_remove_worktree_prompts
        .retain(|prompt| prompt.repo_id != repo_id);
}

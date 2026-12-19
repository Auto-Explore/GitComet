use super::{AppState, RepoId, RepositoryRuntimes};
use crate::store::reducer::{auth, linked_commit, submodule_checkout, submodule_push};

pub(super) fn retire_repository(
    state: &mut AppState,
    repos: &mut RepositoryRuntimes,
    repo_id: RepoId,
) {
    if state
        .branch_exists_prompt
        .as_ref()
        .is_some_and(|prompt| prompt.repo_id == repo_id)
    {
        state.branch_exists_prompt = None;
    }
    if state
        .force_delete_branch_prompt
        .as_ref()
        .is_some_and(|prompt| prompt.repo_id == repo_id)
    {
        state.force_delete_branch_prompt = None;
    }
    if state
        .force_remove_worktree_prompt
        .as_ref()
        .is_some_and(|prompt| prompt.repo_id == repo_id)
    {
        state.force_remove_worktree_prompt = None;
    }
    submodule_push::forget_repo(state, repo_id);
    linked_commit::forget_repo(state, repo_id);
    submodule_checkout::forget_repo(state, repo_id);
    auth::discard_auth_prompt_for_repo(state, repo_id);
    repos.retire(&repo_id);
}

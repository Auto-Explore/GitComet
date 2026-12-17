use super::{AppState, RepoId, RepoState, RepositoryRuntimes};
use crate::store::reducer::auth;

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
    auth::discard_auth_prompt_for_repo(state, repo_id);
    repos.retire(&repo_id);
}

pub(super) fn cancel_history(repo: &RepoState) {
    repo.history_state.commit_signatures_cancellation.cancel();
    repo.history_state.authors.cancellation.cancel();
}

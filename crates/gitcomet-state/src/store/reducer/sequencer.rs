//! Continue and Abort of the merge, rebase, cherry-pick or revert paused in a
//! worktree. While a paused Git Flow command holds Git's operation they
//! continue or abort that command instead; a plain merge, or one beside a
//! command paused at its push, is never taken for one.

use super::begin_local_action;
use super::git_flow;
use super::prepared::ReducerInputs;
use super::reword;
use super::util;
use crate::model::{AppNotificationKind, AppState, RepoId};
use crate::msg::{Effect, GitFlowCommandKind, RepoCommandEffect};

/// Continue and Abort act on sequencer state another command may still be
/// writing: a revert shows REVERT_HEAD while its commit step waits on a slow
/// signer, and an Abort then would reset under the commit. Only such commands
/// count — a merge tool or a submodule clone can run for minutes without
/// touching it.
fn sequencer_step_blocked(inputs: &ReducerInputs, state: &mut AppState, repo_id: RepoId) -> bool {
    let busy = state
        .repos
        .iter()
        .find(|repo| repo.id == repo_id)
        .is_some_and(|repo| repo.sequencer_actions_in_flight > 0);
    if busy {
        util::push_notification(
            inputs,
            state,
            AppNotificationKind::Warning,
            "Wait for the running Git operation to finish, then continue or abort.".to_string(),
        );
    }
    busy
}

pub(super) fn rebase_continue(
    inputs: &ReducerInputs,
    state: &mut AppState,
    repo_id: RepoId,
) -> Vec<Effect> {
    if let Some(request_id) = state
        .repos
        .iter()
        .find(|repo| repo.id == repo_id)
        .and_then(|repo| repo.reword.continuation)
    {
        return reword::resume(inputs, state, repo_id, request_id);
    }
    if !state.git_runtime.is_available() {
        return Vec::new();
    }
    if sequencer_step_blocked(inputs, state, repo_id) {
        return Vec::new();
    }
    if git_flow::holds_git_operation(state, repo_id) {
        let command = GitFlowCommandKind::Continue {
            worktree_cleanup: None,
            finished_locally: None,
        };
        return git_flow::command_effects(state, repo_id, command);
    }
    begin_local_action(state, repo_id);
    vec![Effect::RepoCommand(RepoCommandEffect::RebaseContinue {
        repo_id,
        auth: None,
    })]
}

pub(super) fn rebase_abort(
    inputs: &ReducerInputs,
    state: &mut AppState,
    repo_id: RepoId,
) -> Vec<Effect> {
    if sequencer_step_blocked(inputs, state, repo_id) {
        return Vec::new();
    }
    if git_flow::holds_git_operation(state, repo_id) {
        return git_flow::command_effects(state, repo_id, GitFlowCommandKind::Abort);
    }
    begin_local_action(state, repo_id);
    vec![Effect::RepoCommand(RepoCommandEffect::RebaseAbort {
        repo_id,
    })]
}

pub(super) fn merge_abort(
    inputs: &ReducerInputs,
    state: &mut AppState,
    repo_id: RepoId,
) -> Vec<Effect> {
    if sequencer_step_blocked(inputs, state, repo_id) {
        return Vec::new();
    }
    if git_flow::holds_git_operation(state, repo_id) {
        return git_flow::command_effects(state, repo_id, GitFlowCommandKind::Abort);
    }
    begin_local_action(state, repo_id);
    vec![Effect::RepoCommand(RepoCommandEffect::MergeAbort {
        repo_id,
    })]
}

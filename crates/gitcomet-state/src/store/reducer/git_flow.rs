use crate::model::{AppState, LoadKind, Loadable, RepoId, RepoState};
use crate::msg::{
    Effect, GitFlowCommandKind, GitFlowEffect, GitFlowInternalMsg, GitFlowMsg, RepoCommandEffect,
    RepoExternalChange,
};
use gitcomet_core::error::{Error, ErrorKind};
use gitcomet_core::git_flow::inputs::SHARED_FILE_NAME;
use gitcomet_core::git_flow::snapshot::GitFlowSnapshot;
use std::path::Path;

/// Ask for the Git Flow snapshot, coalescing with a running load.
pub(super) fn request_load(repo_state: &mut RepoState) -> Option<Effect> {
    repo_state
        .loads_in_flight
        .request(LoadKind::GitFlow)
        .then_some(Effect::GitFlow(GitFlowEffect::Load {
            repo_id: repo_state.id,
        }))
}

/// Config and the paused-operation records live in the git directory; the
/// shared file is an ordinary worktree file.
pub(super) fn reload_after_external_change(
    repo_state: &mut RepoState,
    change: &RepoExternalChange,
) -> Option<Effect> {
    let shared_file_changed =
        change.worktree && change.paths.may_have_changed(Path::new(SHARED_FILE_NAME));
    (change.verification_context || change.git_state || shared_file_changed)
        .then(|| request_load(repo_state))
        .flatten()
}

pub(super) fn reduce_msg(state: &mut AppState, message: GitFlowMsg) -> Vec<Effect> {
    let (repo_id, command) = match message {
        GitFlowMsg::SaveSettings { repo_id, config } => {
            (repo_id, GitFlowCommandKind::SaveSettings { config })
        }
    };
    if command.changes_head() {
        super::begin_head_changing_local_action(state, repo_id);
    } else {
        super::begin_local_action(state, repo_id);
    }
    vec![Effect::RepoCommand(RepoCommandEffect::GitFlow {
        repo_id,
        command,
    })]
}

pub(super) fn reduce(state: &mut AppState, message: GitFlowInternalMsg) -> Vec<Effect> {
    match message {
        GitFlowInternalMsg::Loaded { repo_id, result } => loaded(state, repo_id, result),
    }
}

fn loaded(
    state: &mut AppState,
    repo_id: RepoId,
    result: Result<GitFlowSnapshot, Error>,
) -> Vec<Effect> {
    let Some(repo_state) = state.repos.iter_mut().find(|repo| repo.id == repo_id) else {
        return Vec::new();
    };
    match result {
        Ok(snapshot) => repo_state.set_git_flow(Loadable::Ready(snapshot)),
        // Recognition is advisory: keep what was known, never raise a banner.
        Err(error) if matches!(error.kind(), ErrorKind::Cancelled) => {}
        Err(error) => {
            if !matches!(repo_state.git_flow, Loadable::Ready(_)) {
                repo_state.set_git_flow(Loadable::Error(error.to_string()));
            }
        }
    }
    // A refresh requested meanwhile is already marked in flight.
    let replay = repo_state.loads_in_flight.finish(LoadKind::GitFlow);
    replay
        .then_some(Effect::GitFlow(GitFlowEffect::Load { repo_id }))
        .into_iter()
        .collect()
}

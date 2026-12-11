use crate::model::{AppState, FlowFetchState, GitFlowFacts, LoadKind, Loadable, RepoId, RepoState};
use crate::msg::{
    Effect, GitFlowCommandKind, GitFlowEffect, GitFlowInternalMsg, GitFlowMsg, RepoCommandEffect,
    RepoCommandKind, RepoExternalChange,
};
use crate::store::repository_runtime::RepositoryRuntimes;
use gitcomet_core::error::{Error, ErrorKind};
use gitcomet_core::git_flow::config::FlowConfig;
use gitcomet_core::git_flow::facts::{FactsRequest, FlowFacts};
use gitcomet_core::git_flow::inputs::SHARED_FILE_NAME;
use gitcomet_core::git_flow::plan::FlowFetch;
use gitcomet_core::git_flow::snapshot::GitFlowSnapshot;
use std::path::Path;
use std::sync::Arc;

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

pub(super) fn reduce_msg(
    repos: &RepositoryRuntimes,
    state: &mut AppState,
    message: GitFlowMsg,
) -> Vec<Effect> {
    let (repo_id, command) = match message {
        GitFlowMsg::SaveSettings { repo_id, config } => {
            (repo_id, GitFlowCommandKind::SaveSettings { config })
        }
        GitFlowMsg::LoadFacts {
            repo_id,
            request,
            fetch,
        } => return load_facts(repos, state, repo_id, request, fetch),
        GitFlowMsg::Start {
            repo_id,
            options,
            plan,
        } => (repo_id, GitFlowCommandKind::Start { options, plan }),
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

fn flow_config(repo_state: &RepoState) -> Option<&FlowConfig> {
    match &repo_state.git_flow {
        Loadable::Ready(snapshot) => snapshot.config.as_ref(),
        _ => None,
    }
}

fn facts_effect(repo_state: &RepoState) -> Option<Effect> {
    let config = Box::new(flow_config(repo_state)?.clone());
    let request = repo_state.git_flow_facts.as_ref()?.request.clone();
    Some(Effect::GitFlow(GitFlowEffect::LoadFacts {
        repo_id: repo_state.id,
        config,
        request,
    }))
}

/// Starts the dialog's fetch, or reads the facts at once when there is none.
/// Facts already shown stay until the new ones arrive.
fn load_facts(
    repos: &RepositoryRuntimes,
    state: &mut AppState,
    repo_id: RepoId,
    request: FactsRequest,
    fetch: Option<FlowFetch>,
) -> Vec<Effect> {
    let Some(repo_state) = state.repos.iter_mut().find(|repo| repo.id == repo_id) else {
        return Vec::new();
    };
    if flow_config(repo_state).is_none() {
        return Vec::new();
    }
    let facts = match repo_state.git_flow_facts.take() {
        Some(GitFlowFacts {
            facts: shown @ Loadable::Ready(_),
            ..
        }) => shown,
        _ => Loadable::Loading,
    };
    let fetch_state = fetch
        .clone()
        .map_or(FlowFetchState::Skipped, FlowFetchState::Running);
    repo_state.set_git_flow_facts(Some(GitFlowFacts {
        request,
        fetch: fetch_state,
        facts,
    }));
    let Some(FlowFetch { remote, refspecs }) = fetch else {
        return facts_effect(repo_state).into_iter().collect();
    };
    super::actions_emit_effects::fetch_refspecs(repos, state, repo_id, remote, refspecs)
}

/// After any repo command: a Git Flow command reloads the snapshot, and the
/// dialog's fetch, failed or not, is followed by the facts. A failure the
/// sign-in prompt took keeps the fetch running, so its retry loads them again.
pub(super) fn after_command(
    repo_state: &mut RepoState,
    command: &RepoCommandKind,
    succeeded: bool,
    handled_by_prompt: bool,
) -> Vec<Effect> {
    if matches!(command, RepoCommandKind::GitFlow(_)) {
        return request_load(repo_state).into_iter().collect();
    }
    let RepoCommandKind::FetchRefspecs { remote, refspecs } = command else {
        return Vec::new();
    };
    let Some(pending) = repo_state.git_flow_facts.clone() else {
        return Vec::new();
    };
    match &pending.fetch {
        FlowFetchState::Running(fetch)
            if fetch.remote == *remote && fetch.refspecs == *refspecs => {}
        _ => return Vec::new(),
    }
    let fetch = match (succeeded, handled_by_prompt) {
        (true, _) => FlowFetchState::Succeeded,
        (false, true) => pending.fetch.clone(),
        (false, false) => FlowFetchState::Failed,
    };
    repo_state.set_git_flow_facts(Some(GitFlowFacts { fetch, ..pending }));
    facts_effect(repo_state).into_iter().collect()
}

pub(super) fn reduce(state: &mut AppState, message: GitFlowInternalMsg) -> Vec<Effect> {
    match message {
        GitFlowInternalMsg::Loaded { repo_id, result } => loaded(state, repo_id, result),
        GitFlowInternalMsg::FactsLoaded {
            repo_id,
            request,
            result,
        } => {
            facts_loaded(state, repo_id, request, result);
            Vec::new()
        }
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

/// Keeps the facts only for the request the dialog still shows.
fn facts_loaded(
    state: &mut AppState,
    repo_id: RepoId,
    request: FactsRequest,
    result: Result<FlowFacts, Error>,
) {
    let Some(repo_state) = state.repos.iter_mut().find(|repo| repo.id == repo_id) else {
        return;
    };
    let Some(current) = repo_state.git_flow_facts.clone() else {
        return;
    };
    if current.request != request {
        return;
    }
    let facts = match result {
        Ok(facts) => Loadable::Ready(Arc::new(facts)),
        Err(error) if matches!(error.kind(), ErrorKind::Cancelled) => return,
        Err(error) => Loadable::Error(error.to_string()),
    };
    repo_state.set_git_flow_facts(Some(GitFlowFacts { facts, ..current }));
}

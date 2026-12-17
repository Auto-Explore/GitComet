use super::prepared::ReducerInputs;
use crate::model::{
    AppState, CommandSource, FlowFetchState, FlowPreflight, GitFlowFacts, LoadKind, Loadable,
    RepoId, RepoState, RepositoryPreferenceUpdate,
};
use crate::msg::{
    Effect, GitFlowCommandKind, GitFlowEffect, GitFlowInternalMsg, GitFlowMsg, GitFlowRun,
    ReferenceEffect, RepoCommandEffect, RepoCommandKind, RepoExternalChange,
};
use crate::store::repository_runtime::RepositoryRuntimes;
use gitcomet_core::error::{Error, ErrorKind};
use gitcomet_core::git_flow::config::FlowConfig;
use gitcomet_core::git_flow::facts::{FactsRequest, FlowFacts};
use gitcomet_core::git_flow::finish::FinishOptions;
use gitcomet_core::git_flow::inputs::SHARED_FILE_NAME;
use gitcomet_core::git_flow::plan::FlowFetch;
use gitcomet_core::git_flow::preflight::{FlowCheck, FlowPrediction};
use gitcomet_core::git_flow::snapshot::GitFlowSnapshot;
use gitcomet_core::services::CancellationToken;
use std::path::Path;
use std::sync::Arc;
use std::sync::atomic::AtomicU64;

/// Ask for the Git Flow snapshot, coalescing with a running load.
pub(super) fn request_load(repo_state: &mut RepoState) -> Option<Effect> {
    repo_state.pending.git_flow_reload = false;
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
    inputs: &ReducerInputs,
    id_alloc: &AtomicU64,
    repos: &RepositoryRuntimes,
    state: &mut AppState,
    message: GitFlowMsg,
) -> Vec<Effect> {
    let (repo_id, command) = match message {
        GitFlowMsg::SaveSettings { repo_id, config } => {
            (repo_id, GitFlowCommandKind::SaveSettings { config })
        }
        GitFlowMsg::UseSharedSettings { repo_id, trust } => {
            (repo_id, GitFlowCommandKind::UseSharedSettings { trust })
        }
        GitFlowMsg::SaveSharedFile { repo_id } => (repo_id, GitFlowCommandKind::SaveSharedFile),
        GitFlowMsg::LoadFacts {
            repo_id,
            request,
            fetch,
        } => {
            let fetch = fetch.map_or(FlowFetchState::Skipped, |fetch| {
                let known = state
                    .repos
                    .iter()
                    .find(|repo| repo.id == repo_id)
                    .and_then(|repo| repo.remotes.ready())
                    .is_some_and(|remotes| {
                        remotes.iter().any(|remote| remote.name == fetch.remote)
                    });
                if known {
                    FlowFetchState::Running(fetch)
                } else {
                    FlowFetchState::CheckingRemote(fetch)
                }
            });
            return load_facts(repos, state, repo_id, request, fetch);
        }
        GitFlowMsg::ChangeStartPoint { repo_id, request } => {
            let Some(current) = state
                .repos
                .iter()
                .find(|repo| repo.id == repo_id)
                .and_then(|repo| repo.git_flow_facts.as_ref())
            else {
                return Vec::new();
            };
            if request == current.request {
                return Vec::new();
            }
            return load_facts(repos, state, repo_id, request, current.fetch.clone());
        }
        GitFlowMsg::CheckPlan {
            repo_id,
            revision,
            checks,
        } => {
            return check_plan(state, repo_id, revision, checks);
        }
        GitFlowMsg::CancelCheck { repo_id } => {
            if let Some(repo) = state.repos.iter_mut().find(|repo| repo.id == repo_id)
                && matches!(
                    repo.git_flow_preflight,
                    FlowPreflight::Checking { .. } | FlowPreflight::Refreshing { .. }
                )
            {
                repo.set_git_flow_preflight(FlowPreflight::Idle);
            }
            return Vec::new();
        }
        GitFlowMsg::Start {
            repo_id,
            options,
            plan,
        } => (repo_id, GitFlowCommandKind::Start { options, plan }),
        GitFlowMsg::Finish {
            repo_id,
            options,
            plan,
        } => return finish(inputs, id_alloc, state, repo_id, options, plan),
        GitFlowMsg::Update {
            repo_id,
            options,
            plan,
        } => (
            repo_id,
            GitFlowCommandKind::Update {
                options,
                plan,
                recorded: false,
            },
        ),
        GitFlowMsg::Integrate {
            repo_id,
            options,
            plan,
        } => (
            repo_id,
            GitFlowCommandKind::Integrate {
                recorded: false,
                options,
                plan,
                finished_locally: None,
            },
        ),
        GitFlowMsg::Continue { repo_id } => (
            repo_id,
            GitFlowCommandKind::Continue {
                worktree_cleanup: None,
                finished_locally: None,
            },
        ),
        GitFlowMsg::Abort { repo_id } => (repo_id, GitFlowCommandKind::Abort),
        GitFlowMsg::RetryPush { repo_id } => (
            repo_id,
            GitFlowCommandKind::RetryPush {
                finished_locally: None,
            },
        ),
        GitFlowMsg::DiscardRecord { repo_id } => (repo_id, GitFlowCommandKind::DiscardRecord),
        GitFlowMsg::Undo { repo_id } => (repo_id, GitFlowCommandKind::Undo),
    };
    command_effects(state, repo_id, command)
}

/// Counts the command in flight and runs it.
pub(super) fn command_effects(
    state: &mut AppState,
    repo_id: RepoId,
    command: GitFlowCommandKind,
) -> Vec<Effect> {
    if command.changes_head() {
        super::begin_head_changing_local_action(state, repo_id);
    } else {
        super::begin_local_action(state, repo_id);
    }
    vec![Effect::RepoCommand(RepoCommandEffect::GitFlow(
        GitFlowRun {
            repo_id,
            command,
            auth: None,
        },
    ))]
}

/// Runs the finish, and remembers the remote-delete choice when the dialog
/// showed that box.
fn finish(
    inputs: &ReducerInputs,
    id_alloc: &AtomicU64,
    state: &mut AppState,
    repo_id: RepoId,
    options: FinishOptions,
    plan: gitcomet_core::git_flow::plan::FlowPlan,
) -> Vec<Effect> {
    let Some(origin) = state.repos.iter().find(|repo| repo.id == repo_id) else {
        return Vec::new();
    };
    let remembered = remote_delete_choice(origin, &options);
    let mut effects = Vec::new();
    let target = match plan.command.finish_worktree() {
        Some(path) if path != &origin.spec.workdir => {
            effects.extend(super::repo_management::open_worktree_after_command(
                inputs,
                id_alloc,
                state,
                path.clone(),
            ));
            let Some(target) = state.repos.iter().find(|repo| repo.spec.workdir == *path) else {
                return effects;
            };
            target.id
        }
        _ => repo_id,
    };
    let command = GitFlowCommandKind::Finish {
        recorded: false,
        options: Box::new(options),
        plan,
        finished_locally: None,
    };
    if let Some(repo) = state.repos.iter_mut().find(|repo| repo.id == target)
        && (repo.backend_parked || !matches!(repo.open, Loadable::Ready(())))
    {
        if !repo.open.is_loading() {
            repo.set_open(Loadable::Loading);
            effects.push(Effect::OpenRepo {
                repo_id: target,
                path: repo.spec.workdir.clone(),
            });
        }
        repo.pending.git_flow_finish = Some(Box::new(command));
    } else {
        effects.extend(command_effects(state, target, command));
    }
    effects.extend(remembered);
    effects
}

/// The dialog offers "Also delete <remote>/<branch>" only when the facts it
/// planned from list that remote branch.
fn remote_delete_choice(repo: &RepoState, options: &FinishOptions) -> Option<Effect> {
    let asked = repo.git_flow_facts.as_ref()?;
    let Loadable::Ready(facts) = &asked.facts else {
        return None;
    };
    let dialog_request = FinishOptions::dialog_facts_request(&options.type_id, &options.branch);
    if asked.request != dialog_request || facts.remote_branch(&options.branch).is_none() {
        return None;
    }
    super::repository_preferences::update_effect(
        repo,
        RepositoryPreferenceUpdate::FlowDeleteRemote {
            type_id: options.type_id.clone(),
            delete: options.delete_remote,
        },
    )
}

/// A Git Flow command paused in this worktree that holds Git's operation in
/// progress, which Git's Continue and Abort then act on.
pub(super) fn holds_git_operation(state: &AppState, repo_id: RepoId) -> bool {
    state.repos.iter().any(|repo| {
        repo.id == repo_id
            && matches!(&repo.git_flow, Loadable::Ready(snapshot) if snapshot.holds_git_operation())
    })
}

fn flow_config(repo_state: &RepoState) -> Option<&FlowConfig> {
    match &repo_state.git_flow {
        Loadable::Ready(snapshot) => snapshot.config.as_ref(),
        _ => None,
    }
}

/// Reads the dialog's facts; a read while its fetch runs is preliminary.
fn facts_effect(repo_state: &RepoState) -> Option<Effect> {
    let config = Box::new(flow_config(repo_state)?.clone());
    let asked = repo_state.git_flow_facts.as_ref()?;
    let FlowPreflight::Refreshing { cancellation } = &repo_state.git_flow_preflight else {
        return None;
    };
    Some(Effect::GitFlow(GitFlowEffect::LoadFacts {
        cancellation: cancellation.clone(),
        repo_id: repo_state.id,
        revision: repo_state.git_flow_facts_rev,
        config,
        request: asked.request.clone(),
        preliminary: matches!(asked.fetch, FlowFetchState::Running(_)),
    }))
}

/// Reads the facts at once and starts the dialog's fetch, after which they
/// are read again. Never seed a Finish with another branch's cleanup choices.
fn load_facts(
    repos: &RepositoryRuntimes,
    state: &mut AppState,
    repo_id: RepoId,
    request: FactsRequest,
    fetch: FlowFetchState,
) -> Vec<Effect> {
    let Some(repo_state) = state.repos.iter_mut().find(|repo| repo.id == repo_id) else {
        return Vec::new();
    };
    if flow_config(repo_state).is_none() {
        return Vec::new();
    }
    let already_fetching = repo_state
        .git_flow_facts
        .as_ref()
        .is_some_and(|asked| asked.fetch == fetch);
    let facts = match repo_state.git_flow_facts.take() {
        Some(GitFlowFacts {
            request: previous,
            facts: shown @ Loadable::Ready(_),
            ..
        }) if !request.finish && !previous.finish => shown,
        _ => Loadable::Loading,
    };
    repo_state.set_git_flow_preflight(FlowPreflight::Refreshing {
        cancellation: CancellationToken::new(),
    });
    repo_state.set_git_flow_facts(Some(GitFlowFacts {
        request,
        fetch: fetch.clone(),
        facts,
    }));
    let mut effects: Vec<Effect> = facts_effect(repo_state).into_iter().collect();
    if let FlowFetchState::Running(fetch) = fetch
        && !already_fetching
    {
        effects.extend(super::actions_emit_effects::fetch_refspecs(
            repos,
            state,
            repo_id,
            fetch.remote,
            fetch.refspecs,
        ));
    }
    effects
}

/// After any repo command: a Git Flow command reloads the snapshot, and the
/// dialog's fetch, failed or not, is followed by the facts. Its log entry
/// raises no toast: the dialog shows a failure itself. A failure the sign-in
/// prompt took keeps the fetch running, so its retry loads them again.
pub(super) fn after_command(
    repo_state: &mut RepoState,
    command: &RepoCommandKind,
    succeeded: bool,
    handled_by_prompt: bool,
) -> Vec<Effect> {
    if let RepoCommandKind::GitFlow(command) = command {
        let mut effects: Vec<Effect> = request_load(repo_state).into_iter().collect();
        if command.changes_head() {
            // Finish can detach or remove another checkout before a push fails.
            effects.extend(super::effects::request_worktrees_effect(repo_state));
            if repo_state.loads_in_flight.request(LoadKind::Tags) {
                effects.push(Effect::References(ReferenceEffect::LoadTags {
                    repo_id: repo_state.id,
                }));
            }
        }
        return effects;
    }
    let Some(pending) = dialog_fetch(repo_state, command) else {
        return Vec::new();
    };
    if let Some(entry) = repo_state.feedback_mut().command_log.last_mut() {
        entry.source = CommandSource::Background;
        entry.announce_success = false;
    }
    let fetch = match (succeeded, handled_by_prompt) {
        (true, _) => FlowFetchState::Succeeded,
        (false, true) => pending.fetch.clone(),
        (false, false) => FlowFetchState::Failed,
    };
    repo_state.set_git_flow_facts(Some(GitFlowFacts { fetch, ..pending }));
    facts_effect(repo_state).into_iter().collect()
}

fn dialog_fetch(repo: &RepoState, command: &RepoCommandKind) -> Option<GitFlowFacts> {
    let RepoCommandKind::FetchRefspecs { remote, refspecs } = command else {
        return None;
    };
    let current = repo.git_flow_facts.as_ref()?;
    match &current.fetch {
        FlowFetchState::Running(fetch)
            if fetch.remote == *remote && fetch.refspecs == *refspecs =>
        {
            Some(current.clone())
        }
        _ => None,
    }
}

pub(super) fn cancel_fetch_auth(repo: &mut RepoState, command: &RepoCommandKind) -> Vec<Effect> {
    let Some(pending) = dialog_fetch(repo, command) else {
        return Vec::new();
    };
    repo.set_git_flow_facts(Some(GitFlowFacts {
        fetch: FlowFetchState::Failed,
        ..pending
    }));
    facts_effect(repo).into_iter().collect()
}

pub(super) fn reduce(
    repos: &RepositoryRuntimes,
    state: &mut AppState,
    message: GitFlowInternalMsg,
) -> Vec<Effect> {
    match message {
        GitFlowInternalMsg::Loaded { repo_id, result } => loaded(state, repo_id, result),
        GitFlowInternalMsg::FactsLoaded {
            repo_id,
            revision,
            request,
            result,
            preliminary,
        } => {
            let Some(fetch) = facts_loaded(state, repo_id, revision, request, result, preliminary)
            else {
                return Vec::new();
            };
            super::actions_emit_effects::fetch_refspecs(
                repos,
                state,
                repo_id,
                fetch.remote,
                fetch.refspecs,
            )
        }
        GitFlowInternalMsg::PlanChecked {
            repo_id,
            revision,
            result,
        } => {
            plan_checked(state, repo_id, revision, result);
            Vec::new()
        }
    }
}

fn loaded(
    state: &mut AppState,
    repo_id: RepoId,
    result: Result<Box<GitFlowSnapshot>, Error>,
) -> Vec<Effect> {
    let Some(repo_state) = state.repos.iter_mut().find(|repo| repo.id == repo_id) else {
        return Vec::new();
    };
    let mut auto_init = None;
    match result {
        Ok(snapshot) => {
            // Only the load that follows the repository's opening copies.
            if !matches!(repo_state.git_flow, Loadable::Ready(_)) {
                auto_init = snapshot.auto_init;
            }
            repo_state.set_git_flow(Loadable::Ready(*snapshot));
        }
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
    let mut effects: Vec<Effect> = replay
        .then_some(Effect::GitFlow(GitFlowEffect::Load { repo_id }))
        .into_iter()
        .collect();
    if let Some(trust) = auto_init {
        effects.extend(command_effects(
            state,
            repo_id,
            GitFlowCommandKind::UseSharedSettings { trust },
        ));
    }
    effects
}

/// Keeps the facts only for the request the dialog still shows, and a
/// preliminary read only while the fetch it stands in for still runs.
fn facts_loaded(
    state: &mut AppState,
    repo_id: RepoId,
    revision: u64,
    request: FactsRequest,
    result: Result<Arc<FlowFacts>, Error>,
    preliminary: bool,
) -> Option<FlowFetch> {
    let repo_state = state.repos.iter_mut().find(|repo| repo.id == repo_id)?;
    let mut current = repo_state.git_flow_facts.clone()?;
    if revision != repo_state.git_flow_facts_rev
        || current.request != request
        || preliminary != matches!(current.fetch, FlowFetchState::Running(_))
    {
        return None;
    }
    let facts = match result {
        Ok(facts) => Loadable::Ready(facts),
        Err(error) => Loadable::Error(error.to_string()),
    };
    let mut deferred = None;
    if let FlowFetchState::CheckingRemote(fetch) = current.fetch {
        current.fetch = if facts
            .ready()
            .is_some_and(|facts| facts.remote_branches.is_some())
        {
            deferred = Some(fetch.clone());
            FlowFetchState::Running(fetch)
        } else {
            FlowFetchState::Skipped
        };
    }
    repo_state.set_git_flow_facts(Some(GitFlowFacts { facts, ..current }));
    if !preliminary && deferred.is_none() {
        repo_state.set_git_flow_preflight(FlowPreflight::Idle);
    }
    deferred
}

fn check_plan(
    state: &mut AppState,
    repo_id: RepoId,
    revision: u64,
    checks: Arc<[FlowCheck]>,
) -> Vec<Effect> {
    let Some(repo) = state.repos.iter_mut().find(|repo| repo.id == repo_id) else {
        return Vec::new();
    };
    if repo.git_flow_facts_rev != revision
        || checks.is_empty()
        || matches!(repo.git_flow_preflight, FlowPreflight::Refreshing { .. })
        || !repo.git_flow_facts.as_ref().is_some_and(|asked| {
            asked.facts.ready().is_some() && !matches!(asked.fetch, FlowFetchState::Running(_))
        })
    {
        return Vec::new();
    }
    let cancellation = CancellationToken::new();
    repo.set_git_flow_preflight(FlowPreflight::Checking {
        checks: checks.clone(),
        cancellation: cancellation.clone(),
    });
    vec![Effect::GitFlow(GitFlowEffect::CheckPlan {
        repo_id,
        revision: repo.git_flow_facts_rev,
        checks,
        cancellation,
    })]
}

fn plan_checked(
    state: &mut AppState,
    repo_id: RepoId,
    revision: u64,
    result: Result<Arc<[FlowPrediction]>, Error>,
) {
    let Some(repo) = state
        .repos
        .iter_mut()
        .find(|repo| repo.id == repo_id && repo.git_flow_facts_rev == revision)
    else {
        return;
    };
    let FlowPreflight::Checking { checks, .. } = &repo.git_flow_preflight else {
        return;
    };
    let result = match result {
        Ok(predictions) if predictions.len() == checks.len() => Ok(predictions),
        Ok(_) => Err("Git returned an incomplete conflict check.".to_owned()),
        Err(error) => Err(error.to_string()),
    };
    repo.set_git_flow_preflight(FlowPreflight::Ready {
        checks: checks.clone(),
        result,
    });
}

//! The workspace overview: background reads for tabs without a live
//! repository, and the batch fetch queue. Live tabs fetch through the normal
//! fetch command, so credential prompts, progress and the automatic fetch's
//! arbitration work as for a fetch from the toolbar.

use super::actions_emit_effects;
use super::prepared::ReducerInputs;
use super::util::push_notification;
use crate::model::{AppNotificationKind, AppState, LoadKind, RepoId, RepoState};
use crate::msg::{Effect, ReferenceEffect};
use crate::store::repository_runtime::RepositoryRuntimes;
use crate::workspace_overview::{
    BatchTotals, FetchOutcome, LastFetch, MAX_IN_FLIGHT, WorkspaceFetch, WorkspaceOverviewEffect,
    WorkspaceOverviewMsg, WorkspaceOverviewReply, is_live, short_error,
};
use gitcomet_core::error::Error;
use gitcomet_core::services::CommandOutput;
use rustc_hash::FxHashMap;
use std::collections::VecDeque;

mod sync;

pub(super) fn reduce(
    inputs: &ReducerInputs,
    repos: &mut RepositoryRuntimes,
    state: &mut AppState,
    msg: WorkspaceOverviewMsg,
) -> Vec<Effect> {
    state.workspace_overview.rev = state.workspace_overview.rev.wrapping_add(1);
    if let Some(sync) = &state.workspace_overview.sync
        && matches!(
            msg,
            WorkspaceOverviewMsg::FetchAll | WorkspaceOverviewMsg::Fetch { .. }
        )
    {
        if sync.running() || state.workspace_overview.open {
            let reason = if sync.running() {
                "Workspace Synchronizer is busy. Wait for it to finish or cancel pending work."
            } else {
                "Return to the repository list in Workspace Synchronizer before fetching."
            };
            push_notification(inputs, state, AppNotificationKind::Warning, reason.into());
            return Vec::new();
        }
        state.workspace_overview.sync = None;
    }
    match msg {
        WorkspaceOverviewMsg::Sync(action) => sync::reduce(inputs, state, action),
        WorkspaceOverviewMsg::Open => open(state),
        WorkspaceOverviewMsg::Close => {
            state.workspace_overview.open = false;
            Vec::new()
        }
        WorkspaceOverviewMsg::FetchAll => {
            let order = state.repo_tab_order();
            start_fetch(inputs, repos, state, order)
        }
        WorkspaceOverviewMsg::Fetch { repo_id } => {
            let Some(repo) = state.repos.iter().find(|r| r.id == repo_id) else {
                return Vec::new();
            };
            let key = state.workspace_overview.fetch_key(repo);
            if let Some(fetch) = state.workspace_overview.fetch.as_mut() {
                let id = fetch.representatives.get(&key).copied().unwrap_or(repo_id);
                if !fetch.cancelling && !fetch.is_queued(id) && !fetch.is_fetching(id) {
                    fetch.representatives.insert(key, repo_id);
                    fetch.queue.push_back(repo_id);
                    fetch.totals.total += 1;
                }
                return pump_fetches(inputs, repos, state);
            }
            start_fetch(inputs, repos, state, vec![repo_id])
        }
        WorkspaceOverviewMsg::CancelFetch => {
            if let Some(fetch) = state.workspace_overview.fetch.as_mut() {
                fetch.cancelling = true;
                fetch.totals.skipped += fetch.queue.len();
                fetch.queue.clear();
            }
            finish_if_done(inputs, state);
            Vec::new()
        }
    }
}

/// Refreshes every row: a live tab reloads its tracking as usual; any other
/// tab is read through a throwaway handle, at most two at a time.
fn open(state: &mut AppState) -> Vec<Effect> {
    let AppState {
        repos,
        workspace_overview: overview,
        ..
    } = state;
    overview.open = true;
    if overview.sync.is_some() {
        return Vec::new();
    }
    let mut effects = Vec::new();
    for repo in repos.iter_mut() {
        if is_live(repo) {
            effects.extend(refresh_tracking(repo));
        } else if !overview.is_reading(repo.id) {
            overview.read_queue.push_back(repo.id);
        }
    }
    effects.extend(pump_reads(state));
    effects
}

fn pump_reads(state: &mut AppState) -> Vec<Effect> {
    let mut effects = Vec::new();
    let overview = &mut state.workspace_overview;
    while overview.reads_in_flight.len() < MAX_IN_FLIGHT {
        let Some(index) = overview
            .read_queue
            .iter()
            .position(|id| !overview.reads_in_flight.contains(id))
        else {
            break;
        };
        let Some(repo_id) = overview.read_queue.remove(index) else {
            break;
        };
        let Some(repo) = state.repos.iter().find(|repo| repo.id == repo_id) else {
            continue;
        };
        if is_live(repo) {
            continue;
        }
        let request = overview.next_request();
        overview.reads.entry(repo_id).or_default().request = request;
        overview.reads_in_flight.push(repo_id);
        effects.push(Effect::WorkspaceOverview(WorkspaceOverviewEffect::Read {
            repo_id,
            workdir: repo.spec.workdir.clone(),
            request,
        }));
    }
    effects
}

fn refresh_tracking(repo: &mut RepoState) -> Option<Effect> {
    repo.loads_in_flight
        .request_background(LoadKind::UpstreamDivergence)
        .then_some(Effect::References(
            ReferenceEffect::LoadUpstreamDivergence { repo_id: repo.id },
        ))
}

fn start_fetch(
    inputs: &ReducerInputs,
    repos: &mut RepositoryRuntimes,
    state: &mut AppState,
    candidates: Vec<RepoId>,
) -> Vec<Effect> {
    if let Some(fetch) = &state.workspace_overview.fetch {
        if fetch.cancelling {
            push_notification(
                inputs,
                state,
                AppNotificationKind::Warning,
                "Fetch all is still finishing the fetches it started".to_owned(),
            );
        }
        return Vec::new();
    }
    let mut order = Vec::new();
    let mut representatives = FxHashMap::default();
    for id in candidates {
        let Some(repo) = state.repos.iter().find(|r| r.id == id) else {
            continue;
        };
        let key = state.workspace_overview.fetch_key(repo);
        let representative = representatives.entry(key.clone()).or_insert_with(|| {
            order.push(key);
            id
        });
        if is_live(repo) && !repos.has_repository(representative) {
            *representative = id;
        }
    }
    let queue: VecDeque<_> = order.iter().map(|key| representatives[key]).collect();
    if queue.is_empty() {
        return Vec::new();
    }
    let overview = &mut state.workspace_overview;
    let generation = overview.next_request();
    overview.fetch = Some(WorkspaceFetch {
        generation,
        representatives,
        totals: BatchTotals {
            total: queue.len(),
            ..BatchTotals::default()
        },
        queue,
        in_flight: Vec::new(),
        cancelling: false,
    });
    pump_fetches(inputs, repos, state)
}

fn pump_fetches(
    inputs: &ReducerInputs,
    repos: &mut RepositoryRuntimes,
    state: &mut AppState,
) -> Vec<Effect> {
    let mut effects = Vec::new();
    let prune = state.remote_settings.prune_deleted_remote_branches_on_fetch;
    while let Some(fetch) = state.workspace_overview.fetch.as_mut() {
        if fetch.cancelling || fetch.in_flight.len() >= MAX_IN_FLIGHT {
            break;
        }
        let Some(repo_id) = fetch.queue.pop_front() else {
            break;
        };
        let generation = fetch.generation;
        let Some(repo) = state.repos.iter().find(|repo| repo.id == repo_id) else {
            fetch.totals.skipped += 1;
            continue;
        };
        fetch.in_flight.push(repo_id);
        if is_live(repo) && repos.has_repository(&repo_id) {
            effects.extend(actions_emit_effects::fetch_all(repos, state, repo_id));
        } else {
            effects.push(Effect::WorkspaceOverview(WorkspaceOverviewEffect::Fetch {
                repo_id,
                workdir: repo.spec.workdir.clone(),
                prune,
                generation,
            }));
        }
    }
    finish_if_done(inputs, state);
    effects
}

/// A fetch command of a live tab finished, from the batch or not.
pub(super) fn fetch_finished(
    inputs: &ReducerInputs,
    repos: &mut RepositoryRuntimes,
    state: &mut AppState,
    repo_id: RepoId,
    result: &Result<CommandOutput, Error>,
) -> Vec<Effect> {
    let mut effects = record_last_fetch(inputs, state, repo_id, result);
    let in_batch = state
        .workspace_overview
        .fetch
        .as_ref()
        .is_some_and(|fetch| fetch.is_fetching(repo_id));
    if in_batch {
        count(state, repo_id, result);
        effects.extend(pump_fetches(inputs, repos, state));
    }
    effects
}

fn record_last_fetch(
    inputs: &ReducerInputs,
    state: &mut AppState,
    repo_id: RepoId,
    result: &Result<CommandOutput, Error>,
) -> Vec<Effect> {
    let overview = &mut state.workspace_overview;
    let Some(repo) = state.repos.iter().find(|repo| repo.id == repo_id) else {
        return Vec::new();
    };
    let key = overview.fetch_key(repo);
    let last = LastFetch::from_result(inputs.now(), result);
    let mut effects = Vec::new();
    for repo in &mut state.repos {
        if overview.fetch_key(repo) != key {
            continue;
        }
        repo.last_fetch = Some(last.clone());
        if !is_live(repo) {
            if !overview.read_queue.contains(&repo.id) {
                overview.read_queue.push_back(repo.id);
            }
        } else if repo.id != repo_id {
            effects.extend(refresh_tracking(repo));
        }
    }
    overview.rev = overview.rev.wrapping_add(1);
    effects.extend(pump_reads(state));
    effects
}

fn count(state: &mut AppState, repo_id: RepoId, result: &Result<CommandOutput, Error>) {
    let Some(fetch) = state.workspace_overview.fetch.as_mut() else {
        return;
    };
    fetch.in_flight.retain(|id| *id != repo_id);
    let totals = &mut fetch.totals;
    match state
        .repos
        .iter()
        .find(|repo| repo.id == repo_id)
        .and_then(|repo| repo.last_fetch.as_ref())
        .map(|last| &last.outcome)
    {
        Some(FetchOutcome::Fetched(summary)) => {
            totals.fetched += 1;
            if summary.changed_anything() {
                totals.updated += 1;
            }
        }
        _ if result.is_ok() => totals.fetched += 1,
        _ => totals.failed += 1,
    }
}

fn finish_if_done(inputs: &ReducerInputs, state: &mut AppState) {
    let overview = &mut state.workspace_overview;
    let Some(fetch) = &overview.fetch else {
        return;
    };
    if !fetch.queue.is_empty() || !fetch.in_flight.is_empty() {
        return;
    }
    let totals = fetch.totals;
    overview.fetch = None;
    overview.last_batch = Some(totals);
    // One repository's fetch reports itself, in its row and its own toast.
    if totals.total <= 1 {
        return;
    }
    let kind = if totals.failed > 0 {
        AppNotificationKind::Warning
    } else {
        AppNotificationKind::Success
    };
    push_notification(
        inputs,
        state,
        kind,
        format!("Fetch all: {}", totals.label()),
    );
}

pub(super) fn reply(
    inputs: &ReducerInputs,
    repos: &mut RepositoryRuntimes,
    state: &mut AppState,
    reply: WorkspaceOverviewReply,
) -> Vec<Effect> {
    match reply {
        WorkspaceOverviewReply::Sync(reply) => sync::reply(inputs, state, reply),
        WorkspaceOverviewReply::Read {
            repo_id,
            request,
            result,
        } => {
            let overview = &mut state.workspace_overview;
            if let Some(read) = overview
                .reads
                .get_mut(&repo_id)
                .filter(|read| read.request == request)
            {
                overview.reads_in_flight.retain(|id| *id != repo_id);
                if result.is_ok() {
                    read.resolved_dir = None;
                }
                read.result = Some(result.map_err(|error| short_error(&error)));
                overview.rev = overview.rev.wrapping_add(1);
            }
            pump_reads(state)
        }
        WorkspaceOverviewReply::Fetched {
            repo_id,
            generation,
            result,
        } => {
            let current = state
                .workspace_overview
                .fetch
                .as_ref()
                .is_some_and(|fetch| fetch.generation == generation && fetch.is_fetching(repo_id));
            if !current {
                return Vec::new();
            }
            let mut effects = record_last_fetch(inputs, state, repo_id, &result);
            if let Some(repo) = state
                .repos
                .iter_mut()
                .find(|r| r.id == repo_id && is_live(r))
            {
                effects.extend(refresh_tracking(repo));
            }
            count(state, repo_id, &result);
            effects.extend(pump_fetches(inputs, repos, state));
            effects
        }
    }
}

pub(super) fn forget(
    inputs: &ReducerInputs,
    repos: &mut RepositoryRuntimes,
    state: &mut AppState,
    closed: impl IntoIterator<Item = RepoId>,
) -> Vec<Effect> {
    let overview = &mut state.workspace_overview;
    let mut batch = overview.fetch.take();
    for repo_id in closed {
        if let Some(sync) = &mut overview.sync {
            std::sync::Arc::make_mut(sync).forget(repo_id);
            overview.rev = overview.rev.wrapping_add(1);
        }
        overview.reads.remove(&repo_id);
        overview.read_queue.retain(|id| *id != repo_id);
        overview.reads_in_flight.retain(|id| *id != repo_id);
        let Some(fetch) = batch.as_mut() else {
            continue;
        };
        if let Some(index) = fetch.queue.iter().position(|&id| id == repo_id) {
            if let Some((key, representative)) = fetch
                .representatives
                .iter_mut()
                .find(|(_, id)| **id == repo_id)
                && let Some(other) = state
                    .repos
                    .iter()
                    .filter(|r| overview.fetch_key(r) == *key)
                    .max_by_key(|r| is_live(r))
            {
                *representative = other.id;
                fetch.queue[index] = other.id;
            } else {
                fetch.queue.remove(index);
                fetch.totals.skipped += 1;
            }
        } else if fetch.is_fetching(repo_id) {
            fetch.in_flight.retain(|id| *id != repo_id);
            fetch.totals.skipped += 1;
        }
    }
    overview.fetch = batch;
    let mut effects = pump_reads(state);
    effects.extend(pump_fetches(inputs, repos, state));
    effects
}

//! The workspace overview: background reads for tabs without a live
//! repository, and the batch fetch queue. Live tabs fetch through the normal
//! fetch command, so credential prompts, progress and the automatic fetch's
//! arbitration work as for a fetch from the toolbar.

use super::actions_emit_effects;
use super::effects::{TrackingSource, set_head_tracking};
use super::prepared::ReducerInputs;
use super::util::push_notification;
use crate::model::{AppNotificationKind, AppState, LoadKind, RepoId, RepositoryKey};
use crate::msg::{Effect, ReferenceEffect};
use crate::store::repository_runtime::RepositoryRuntimes;
use crate::workspace_overview::{
    BatchTotals, FetchOutcome, LastFetch, MAX_IN_FLIGHT, OverviewRead, WorkspaceFetch,
    WorkspaceOverviewEffect, WorkspaceOverviewMsg, WorkspaceOverviewReply, is_live, short_error,
};
use gitcomet_core::domain::HeadTracking;
use gitcomet_core::error::Error;
use gitcomet_core::services::CommandOutput;
use rustc_hash::FxHashSet;
use std::collections::VecDeque;

pub(super) fn reduce(
    inputs: &ReducerInputs,
    repos: &mut RepositoryRuntimes,
    state: &mut AppState,
    msg: WorkspaceOverviewMsg,
) -> Vec<Effect> {
    state.workspace_overview.rev = state.workspace_overview.rev.wrapping_add(1);
    match msg {
        WorkspaceOverviewMsg::Open => open(state),
        WorkspaceOverviewMsg::Close => {
            let overview = &mut state.workspace_overview;
            overview.open = false;
            overview.read_queue.clear();
            Vec::new()
        }
        WorkspaceOverviewMsg::FetchAll => {
            let order = state.repo_tab_order();
            start_fetch(inputs, repos, state, order)
        }
        WorkspaceOverviewMsg::Fetch { repo_id } => {
            if let Some(fetch) = state.workspace_overview.fetch.as_mut() {
                if !fetch.cancelling && !fetch.is_queued(repo_id) && !fetch.is_fetching(repo_id) {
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
    let mut effects = Vec::new();
    for repo in repos.iter_mut() {
        if is_live(repo) {
            if repo
                .loads_in_flight
                .request_background(LoadKind::UpstreamDivergence)
            {
                effects.push(Effect::References(
                    ReferenceEffect::LoadUpstreamDivergence { repo_id: repo.id },
                ));
            }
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
        let Some(repo_id) = overview.read_queue.pop_front() else {
            break;
        };
        let Some(repo) = state.repos.iter().find(|repo| repo.id == repo_id) else {
            continue;
        };
        if is_live(repo) {
            continue;
        }
        let request = overview.next_request();
        overview
            .reads
            .entry(repo_id)
            .and_modify(|read| {
                read.request = request;
                read.tracking_rev = repo.upstream_divergence_rev;
            })
            .or_insert(OverviewRead {
                request,
                tracking_rev: repo.upstream_divergence_rev,
                result: None,
            });
        overview.reads_in_flight.push(repo_id);
        effects.push(Effect::WorkspaceOverview(WorkspaceOverviewEffect::Read {
            repo_id,
            workdir: repo.spec.workdir.clone(),
            request,
        }));
    }
    effects
}

/// The key worktrees sharing a Git directory have in common.
fn fetch_key(state: &AppState, repo_id: RepoId) -> Option<RepositoryKey> {
    let repo = state.repos.iter().find(|repo| repo.id == repo_id)?;
    match state.workspace_overview.readout(repo_id) {
        Some(Ok(readout)) if repo.common_dir.is_none() => {
            Some(RepositoryKey::CommonDir(readout.common_dir.clone()))
        }
        _ => Some(repo.repository_key()),
    }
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
    let mut seen = FxHashSet::default();
    let queue: VecDeque<_> = candidates
        .into_iter()
        .filter(|repo_id| fetch_key(state, *repo_id).is_some_and(|key| seen.insert(key)))
        .collect();
    if queue.is_empty() {
        return Vec::new();
    }
    let overview = &mut state.workspace_overview;
    let generation = overview.next_request();
    overview.fetch = Some(WorkspaceFetch {
        generation,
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
    record_last_fetch(inputs, state, repo_id, result);
    let in_batch = state
        .workspace_overview
        .fetch
        .as_ref()
        .is_some_and(|fetch| fetch.is_fetching(repo_id));
    if !in_batch {
        return Vec::new();
    }
    count(state, repo_id, result);
    pump_fetches(inputs, repos, state)
}

fn record_last_fetch(
    inputs: &ReducerInputs,
    state: &mut AppState,
    repo_id: RepoId,
    result: &Result<CommandOutput, Error>,
) {
    if let Some(repo) = state.repos.iter_mut().find(|repo| repo.id == repo_id) {
        repo.last_fetch = Some(LastFetch::from_result(inputs.now(), result));
    }
    state.workspace_overview.rev = state.workspace_overview.rev.wrapping_add(1);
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
        WorkspaceOverviewReply::Read {
            repo_id,
            request,
            result,
        } => {
            let overview = &mut state.workspace_overview;
            overview.reads_in_flight.retain(|id| *id != repo_id);
            if let Some(read) = overview
                .reads
                .get_mut(&repo_id)
                .filter(|read| read.request == request)
            {
                let tracking = result.as_ref().ok().map(|read| read.tracking.clone());
                let tracking_rev = read.tracking_rev;
                read.result = Some(result.map_err(|error| short_error(&error)));
                overview.rev = overview.rev.wrapping_add(1);
                if let Some(tracking) = tracking {
                    mark_tab(inputs, state, repo_id, tracking, tracking_rev);
                }
            }
            pump_reads(state)
        }
        WorkspaceOverviewReply::Fetched {
            repo_id,
            generation,
            result,
        } => {
            record_last_fetch(inputs, state, repo_id, &result);
            let overview = &mut state.workspace_overview;
            // Read the new counts once this fetch is done.
            if state.repos.iter().any(|repo| repo.id == repo_id) && !overview.is_reading(repo_id) {
                overview.read_queue.push_back(repo_id);
            }
            let mut effects = pump_reads(state);
            let current = state
                .workspace_overview
                .fetch
                .as_ref()
                .is_some_and(|fetch| fetch.generation == generation && fetch.is_fetching(repo_id));
            if current {
                count(state, repo_id, &result);
                effects.extend(pump_fetches(inputs, repos, state));
            }
            effects
        }
    }
}

/// The tab's own pull and push marks show what the overview just read, so the
/// two agree, also after a batch fetched a tab without waking it. The selected
/// tab reads its own marks.
fn mark_tab(
    inputs: &ReducerInputs,
    state: &mut AppState,
    repo_id: RepoId,
    tracking: HeadTracking,
    tracking_rev: u64,
) {
    if state.active_repo == Some(repo_id) {
        return;
    }
    if let Some(repo) = state.repos.iter_mut().find(|repo| repo.id == repo_id)
        && repo.upstream_divergence_rev == tracking_rev
    {
        set_head_tracking(repo, tracking, inputs.now(), TrackingSource::Sweep);
    }
}

/// A closed tab leaves the overview; its place in a batch counts as skipped.
/// [`resume`] gives that place to the next tab once the closed ones are gone.
pub(super) fn forget(state: &mut AppState, repo_id: RepoId) {
    let overview = &mut state.workspace_overview;
    overview.rev = overview.rev.wrapping_add(1);
    overview.reads.remove(&repo_id);
    overview.read_queue.retain(|id| *id != repo_id);
    overview.reads_in_flight.retain(|id| *id != repo_id);
    let Some(fetch) = overview.fetch.as_mut() else {
        return;
    };
    let before = fetch.queue.len() + fetch.in_flight.len();
    fetch.queue.retain(|id| *id != repo_id);
    fetch.in_flight.retain(|id| *id != repo_id);
    fetch.totals.skipped += before - fetch.queue.len() - fetch.in_flight.len();
}

/// Goes on with the reads and the batch after tabs were closed. Nothing else
/// would: the reply of a closed tab no longer belongs to either.
pub(super) fn resume(
    inputs: &ReducerInputs,
    repos: &mut RepositoryRuntimes,
    state: &mut AppState,
) -> Vec<Effect> {
    let mut effects = pump_reads(state);
    effects.extend(pump_fetches(inputs, repos, state));
    effects
}

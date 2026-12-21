use super::{
    AppNotificationKind, AppState, Effect, FetchOutcome, LastFetch, ReducerInputs,
    WorkspaceOverviewEffect, is_live, pump_reads, push_notification,
};
use crate::model::{RepoId, RepoState};
use crate::msg::{ControlEffect, RepoExternalChange};
use crate::workspace_overview::WorkspaceOverviewState;
use crate::workspace_sync::{
    RepositoryStage, SyncAction, SyncEffect, SyncPhase, SyncReply, SyncTab, WorkspaceSync,
};
use gitcomet_core::workspace_sync::BranchSyncResult;
use rustc_hash::FxHashSet;
use std::sync::Arc;

fn effects(jobs: Vec<SyncEffect>) -> Vec<Effect> {
    jobs.into_iter()
        .map(|job| Effect::WorkspaceOverview(WorkspaceOverviewEffect::Sync(job)))
        .collect()
}

pub(super) fn reduce(
    inputs: &ReducerInputs,
    state: &mut AppState,
    action: SyncAction,
) -> Vec<Effect> {
    if matches!(action, SyncAction::Preview) {
        if state.workspace_overview.fetch.is_some()
            || state
                .workspace_overview
                .sync
                .as_ref()
                .is_some_and(|s| s.running())
            || state.repos.is_empty()
        {
            return Vec::new();
        }
        let generation = state.workspace_overview.next_request();
        state.workspace_overview.last_batch = None;
        let tabs = state.repo_tab_order().into_iter().filter_map(|id| {
            let repo = state.repos.iter().find(|r| r.id == id)?;
            Some(SyncTab {
                repo_id: id,
                workdir: repo.spec.workdir.clone(),
                live: is_live(repo),
            })
        });
        let mut sync = WorkspaceSync::new(generation, tabs);
        let jobs = sync.pump();
        state.workspace_overview.sync = Some(Arc::new(sync));
        return effects(jobs);
    }
    let Some(sync) = &mut state.workspace_overview.sync else {
        return Vec::new();
    };
    if let SyncAction::Back { generation } = action {
        if sync.generation == generation && !sync.running() {
            state.workspace_overview.sync = None;
            return super::open(state);
        }
        return Vec::new();
    }
    let sync = Arc::make_mut(sync);
    let was = sync.phase;
    let confirming = was == SyncPhase::Review
        && matches!(action, SyncAction::Apply {generation, ..} if generation == sync.generation);
    sync.change(action);
    if confirming && sync.phase == SyncPhase::Review {
        push_notification(
            inputs,
            state,
            AppNotificationKind::Warning,
            "The selection changed. Review the selected branches and confirm again.".into(),
        );
    }
    advance(inputs, state, was)
}

pub(super) fn reply(inputs: &ReducerInputs, state: &mut AppState, reply: SyncReply) -> Vec<Effect> {
    let Some(sync) = &mut state.workspace_overview.sync else {
        return Vec::new();
    };
    let sync = Arc::make_mut(sync);
    let was = sync.phase;
    let repo_id = reply.repo_id;
    if !sync.complete(reply) {
        return Vec::new();
    }
    let group = sync.repositories.iter().find(|r| r.id == repo_id);
    if let Some(RepositoryStage::Resolved(dir)) = group.map(|r| &r.stage)
        && state
            .repos
            .iter()
            .any(|r| r.id == repo_id && r.common_dir.is_none())
    {
        state
            .workspace_overview
            .reads
            .entry(repo_id)
            .or_default()
            .resolved_dir = Some(dir.clone());
    }
    if was == SyncPhase::Previewing
        && let Some(preview) = group.and_then(|r| r.preview())
        && let Some(fetch) = &preview.fetch
    {
        let outcome = match fetch {
            Ok(()) => FetchOutcome::Succeeded,
            Err(error) => FetchOutcome::Failed(error.clone()),
        };
        let last = LastFetch {
            at: inputs.now(),
            outcome,
        };
        let common = preview.common_dir.clone();
        for repo in &mut state.repos {
            if state.workspace_overview.common_dir(repo) == Some(&common) {
                repo.last_fetch = Some(last.clone());
            }
        }
    }
    state.workspace_overview.rev = state.workspace_overview.rev.wrapping_add(1);
    advance(inputs, state, was)
}

fn refresh_targets(
    overview: &WorkspaceOverviewState,
    repos: &[RepoState],
    applied: bool,
) -> Vec<(RepoId, bool)> {
    let Some(sync) = overview.sync.as_deref() else {
        return Vec::new();
    };
    let mut ids = FxHashSet::default();
    let mut shared = FxHashSet::default();
    let mut files = FxHashSet::default();
    for group in &sync.repositories {
        if applied {
            let mut changed = false;
            for (plan, row) in group.entries() {
                if matches!(
                    row.result,
                    Some(
                        BranchSyncResult::Updated
                            | BranchSyncResult::UpstreamFailed(_)
                            | BranchSyncResult::Recovered
                            | BranchSyncResult::RecoveryRequired(_)
                    )
                ) {
                    files.extend(plan.worktrees.iter().map(|path| path.as_path()));
                    changed = true;
                }
            }
            if !changed {
                continue;
            }
        }
        ids.extend(group.tabs.iter().map(|tab| tab.repo_id));
        if let Some(preview) = group.preview() {
            shared.insert(preview.common_dir.as_path());
        }
    }
    repos
        .iter()
        .filter_map(|tab| {
            let working_files = files.contains(tab.spec.workdir.as_path());
            (working_files
                || ids.contains(&tab.id)
                || overview
                    .common_dir(tab)
                    .is_some_and(|dir| shared.contains(dir)))
            .then_some((tab.id, working_files))
        })
        .collect()
}

fn advance(inputs: &ReducerInputs, state: &mut AppState, was: SyncPhase) -> Vec<Effect> {
    let Some(sync) = &mut state.workspace_overview.sync else {
        return Vec::new();
    };
    let sync = Arc::make_mut(sync);
    let jobs = sync.pump();
    if sync.running() || sync.phase == was {
        return effects(jobs);
    }
    let applied = sync.phase == SyncPhase::Finished
        && (was == SyncPhase::Applying || was == SyncPhase::Review);
    if applied {
        let totals = sync.totals();
        let kind = if totals.issues > 0 || totals.skipped > 0 {
            AppNotificationKind::Warning
        } else {
            AppNotificationKind::Success
        };
        push_notification(
            inputs,
            state,
            kind,
            format!("Workspace Synchronizer · {}", totals.label()),
        );
    }
    let mut effects = Vec::new();
    for (id, files) in refresh_targets(&state.workspace_overview, &state.repos, applied) {
        let Some(repo) = state.repos.iter().find(|r| r.id == id) else {
            continue;
        };
        if is_live(repo) {
            let change = if files {
                RepoExternalChange::all()
            } else {
                RepoExternalChange::git_state()
            };
            effects.push(Effect::Control(ControlEffect::RefreshRepository {
                repo_id: id,
                change,
            }));
        } else if !state.workspace_overview.read_queue.contains(&id) {
            state.workspace_overview.read_queue.push_back(id);
        }
    }
    effects.extend(pump_reads(state));
    effects
}

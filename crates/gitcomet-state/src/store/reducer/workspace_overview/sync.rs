use super::super::external_and_history::repo_externally_changed;
use super::{
    AppNotificationKind, AppState, Effect, ReducerInputs, WorkspaceOverviewEffect, is_live,
    pump_reads, push_notification,
};
use crate::msg::RepoExternalChange;
use crate::workspace_sync::{SyncAction, SyncEffect, SyncPhase, SyncReply, SyncTab, WorkspaceSync};
use gitcomet_core::workspace_sync::BranchSyncResult;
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
    if !sync.complete(reply) {
        return Vec::new();
    }
    state.workspace_overview.rev = state.workspace_overview.rev.wrapping_add(1);
    advance(inputs, state, was)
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
    let changed = |result: &Option<BranchSyncResult>| {
        matches!(
            result,
            Some(
                BranchSyncResult::Updated
                    | BranchSyncResult::UpstreamFailed(_)
                    | BranchSyncResult::Recovered
                    | BranchSyncResult::RecoveryRequired(_)
            )
        )
    };
    let mut refresh = Vec::new();
    for repo in &sync.repositories {
        if applied && !repo.rows.iter().any(|row| changed(&row.result)) {
            continue;
        }
        for tab in &repo.tabs {
            let files = applied
                && repo.entries().any(|(plan, row)| {
                    changed(&row.result) && plan.worktrees.contains(&tab.workdir)
                });
            refresh.push((tab.repo_id, files));
        }
    }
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
    for (id, files) in refresh {
        let Some(repo) = state.repos.iter().find(|r| r.id == id) else {
            continue;
        };
        if is_live(repo) {
            let change = if files {
                RepoExternalChange::all()
            } else {
                RepoExternalChange::git_state()
            };
            effects.extend(repo_externally_changed(inputs, state, id, change));
        } else if !state.workspace_overview.read_queue.contains(&id) {
            state.workspace_overview.read_queue.push_back(id);
        }
    }
    effects.extend(pump_reads(state));
    effects
}

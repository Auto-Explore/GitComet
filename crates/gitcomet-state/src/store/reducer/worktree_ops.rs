//! Reducer for linked worktrees against the main worktree: the counts, the
//! update preview, and the commands, which run as repo actions.

use super::{ReducerInputs, begin_local_action, effects, util};
use crate::model::{AppNotificationKind, AppState, Loadable, RepoId, RepoState};
use crate::msg::Effect;
use crate::worktree_ops::{
    MainDivergence, MainDivergenceKey, UpdatePreviewState, WorktreeOpsEffect, WorktreeOpsMsg,
    WorktreeOpsReply,
};
use gitcomet_core::error::Error;
use gitcomet_core::worktree_update::{WorktreeUpdateOutcome, WorktreeUpdatePreview};
use std::path::PathBuf;
use std::sync::Arc;
use std::sync::atomic::AtomicU64;

pub(super) fn reduce(
    inputs: &ReducerInputs,
    state: &mut AppState,
    msg: WorktreeOpsMsg,
) -> Vec<Effect> {
    match msg {
        WorktreeOpsMsg::Lock {
            repo_id,
            path,
            reason,
        } => command(
            inputs,
            state,
            WorktreeOpsEffect::Lock {
                repo_id,
                path,
                reason,
            },
        ),
        WorktreeOpsMsg::Unlock { repo_id, path } => {
            command(inputs, state, WorktreeOpsEffect::Unlock { repo_id, path })
        }
        WorktreeOpsMsg::Update { repo_id, update } => {
            command(inputs, state, WorktreeOpsEffect::Update { repo_id, update })
        }
        WorktreeOpsMsg::Preview { repo_id, path } => {
            let Some(repo) = state.repos.iter_mut().find(|repo| repo.id == repo_id) else {
                return Vec::new();
            };
            let request = repo.worktree_ops.next_request();
            repo.worktree_ops.preview = Some(UpdatePreviewState {
                path: path.clone(),
                preview: Loadable::Loading,
                request,
            });
            vec![Effect::WorktreeOps(WorktreeOpsEffect::Preview {
                repo_id,
                request,
                path,
            })]
        }
        WorktreeOpsMsg::ClosePreview { repo_id } => {
            if let Some(repo) = state.repos.iter_mut().find(|repo| repo.id == repo_id)
                && repo.worktree_ops.preview.take().is_some()
            {
                repo.worktree_ops.next_request();
            }
            Vec::new()
        }
        WorktreeOpsMsg::Refresh { repo_id } => {
            let mut out = effects::load_worktree_dirty(state, repo_id);
            if let Some(repo) = state.repos.iter_mut().find(|repo| repo.id == repo_id) {
                out.extend(effects::request_worktrees_effect(repo));
                // A refreshed preview shows where the worktree stands now.
                if let Some(preview) = &repo.worktree_ops.preview {
                    let path = preview.path.clone();
                    let request = repo.worktree_ops.next_request();
                    if let Some(preview) = &mut repo.worktree_ops.preview {
                        preview.request = request;
                    }
                    out.push(Effect::WorktreeOps(WorktreeOpsEffect::Preview {
                        repo_id,
                        request,
                        path,
                    }));
                }
            }
            out
        }
    }
}

/// Starts a worktree command, or refuses it while the repository is busy.
fn command(inputs: &ReducerInputs, state: &mut AppState, effect: WorktreeOpsEffect) -> Vec<Effect> {
    let repo_id = effect.repo_id();
    let Some(repo) = state.repos.iter().find(|repo| repo.id == repo_id) else {
        return Vec::new();
    };
    if repo.git_operation_in_flight() {
        util::push_notification(
            inputs,
            state,
            AppNotificationKind::Warning,
            "Wait for the running Git operation to finish, then try again.".into(),
        );
        return Vec::new();
    }
    begin_local_action(state, repo_id);
    vec![Effect::WorktreeOps(effect)]
}

/// Asks for counts against the main worktree when the list's heads differ
/// from the ones last read or being read.
pub(super) fn load_main_divergence(repo: &mut RepoState) -> Option<Effect> {
    let Loadable::Ready(worktrees) = &repo.worktrees else {
        return None;
    };
    let Some(key) = MainDivergenceKey::for_worktrees(worktrees) else {
        repo.worktree_ops.main_divergence = None;
        repo.worktree_ops.pending = None;
        return None;
    };
    let ops = &mut repo.worktree_ops;
    let current = ops.main_divergence.as_ref().map(|counts| &counts.key);
    let pending = ops.pending.as_ref().map(|(_, key)| key);
    if current == Some(&key) || pending == Some(&key) {
        return None;
    }
    let request = ops.next_request();
    ops.pending = Some((request, key.clone()));
    Some(Effect::WorktreeOps(WorktreeOpsEffect::LoadMainDivergence {
        repo_id: repo.id,
        request,
        key,
    }))
}

pub(super) fn reply(
    inputs: &ReducerInputs,
    id_alloc: &AtomicU64,
    state: &mut AppState,
    repo_id: RepoId,
    reply: WorktreeOpsReply,
) -> Vec<Effect> {
    match reply {
        WorktreeOpsReply::MainDivergence { request, result } => {
            main_divergence_loaded(state, repo_id, request, result)
        }
        WorktreeOpsReply::Preview { request, result } => {
            preview_loaded(state, repo_id, request, result)
        }
        WorktreeOpsReply::Updated { path, outcome } => {
            updated(inputs, id_alloc, state, repo_id, path, outcome)
        }
    }
}

fn main_divergence_loaded(
    state: &mut AppState,
    repo_id: RepoId,
    request: u64,
    result: Result<MainDivergence, Error>,
) -> Vec<Effect> {
    let Some(repo) = state.repos.iter_mut().find(|repo| repo.id == repo_id) else {
        return Vec::new();
    };
    let ops = &mut repo.worktree_ops;
    if ops.pending.as_ref().map(|(pending, _)| *pending) != Some(request) {
        return Vec::new();
    }
    ops.pending = None;
    // Counts are an extra: an unreadable pair leaves the rows without them.
    ops.main_divergence = result.ok().map(Arc::new);
    ops.rev = ops.rev.wrapping_add(1);
    Vec::new()
}

fn preview_loaded(
    state: &mut AppState,
    repo_id: RepoId,
    request: u64,
    result: Result<WorktreeUpdatePreview, Error>,
) -> Vec<Effect> {
    let Some(repo) = state.repos.iter_mut().find(|repo| repo.id == repo_id) else {
        return Vec::new();
    };
    let ops = &mut repo.worktree_ops;
    let Some(preview) = ops
        .preview
        .as_mut()
        .filter(|preview| preview.request == request)
    else {
        return Vec::new();
    };
    preview.preview = match result {
        Ok(preview) => Loadable::Ready(Arc::new(preview)),
        Err(error) => Loadable::Error(error.to_string()),
    };
    ops.rev = ops.rev.wrapping_add(1);
    Vec::new()
}

/// Closes the dialog after an update, and opens the worktree's own tab when
/// it stopped on a conflict, where the conflict tools take over.
fn updated(
    inputs: &ReducerInputs,
    id_alloc: &AtomicU64,
    state: &mut AppState,
    repo_id: RepoId,
    path: PathBuf,
    outcome: WorktreeUpdateOutcome,
) -> Vec<Effect> {
    let Some(repo) = state.repos.iter_mut().find(|repo| repo.id == repo_id) else {
        return Vec::new();
    };
    if repo
        .worktree_ops
        .preview
        .as_ref()
        .is_some_and(|preview| preview.path == path)
    {
        repo.worktree_ops.preview = None;
        repo.worktree_ops.next_request();
    }
    if outcome.needs_attention() {
        return super::repo_management::open_worktree_after_command(inputs, id_alloc, state, path);
    }
    util::push_notification(
        inputs,
        state,
        AppNotificationKind::Success,
        format!("{}: {}", path.display(), outcome.summary()),
    );
    Vec::new()
}

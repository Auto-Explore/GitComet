use crate::model::{AppState, LoadKind, Loadable, RepoId, RepoState};
use crate::msg::Effect;
use gitcomet_core::error::{Error, ErrorKind};
use gitcomet_core::worktree_merge::WorktreeMergeState;
use rustc_hash::FxHashMap;
use std::path::PathBuf;
use std::sync::Arc;

/// Asks for the listed worktrees' merge states while the sidebar's Worktrees
/// section is open; a request during a load runs once that load lands.
pub(super) fn request_worktree_merge_effect(repo_state: &mut RepoState) -> Option<Effect> {
    if !matches!(repo_state.open, Loadable::Ready(())) || !repo_state.sidebar_data_request.worktrees
    {
        return None;
    }
    let effect = worktree_merge_effect(repo_state)?;
    repo_state
        .loads_in_flight
        .request_background(LoadKind::WorktreeMerge)
        .then_some(effect)
}

pub(super) fn worktree_merge_loaded(
    state: &mut AppState,
    repo_id: RepoId,
    result: Result<Arc<FxHashMap<PathBuf, WorktreeMergeState>>, Error>,
) -> Vec<Effect> {
    let Some(repo_state) = state.repos.iter_mut().find(|repo| repo.id == repo_id) else {
        return Vec::new();
    };
    match result {
        Ok(states) => repo_state.set_worktree_merge(Loadable::Ready(states)),
        // A backend without it never gains it; settle rather than retry.
        Err(error) if matches!(error.kind(), ErrorKind::Unsupported(_)) => {
            repo_state.set_worktree_merge(Loadable::Ready(Arc::default()));
        }
        Err(error) if matches!(error.kind(), ErrorKind::Cancelled) => {}
        // Rows keep the last states they had; they only decorate.
        Err(error) => {
            if !matches!(repo_state.worktree_merge, Loadable::Ready(_)) {
                repo_state.set_worktree_merge(Loadable::Error(error.to_string()));
            }
        }
    }
    if !repo_state.loads_in_flight.finish(LoadKind::WorktreeMerge) {
        return Vec::new();
    }
    let replay = worktree_merge_effect(repo_state);
    if replay.is_none() {
        repo_state.loads_in_flight.finish(LoadKind::WorktreeMerge);
    }
    replay.into_iter().collect()
}

/// Built from the list in state when the load starts, so a replay reads the
/// list that is current then.
fn worktree_merge_effect(repo_state: &RepoState) -> Option<Effect> {
    let Loadable::Ready(worktrees) = &repo_state.worktrees else {
        return None;
    };
    Some(Effect::LoadWorktreeMerge {
        repo_id: repo_state.id,
        worktrees: Arc::clone(worktrees),
    })
}

use super::reduce;
use crate::model::{AppState, NavEntryId, RepoId, ViewNavDir};
use crate::msg::{Effect, Msg};
use crate::store::repository_runtime::RepositoryRuntimes;
use std::sync::atomic::AtomicU64;

/// The entry one step in `dir` from the cursor of `repo_id`'s global history,
/// or `None` at that end.
pub(in crate::store) fn global_nav_neighbour(
    state: &AppState,
    repo_id: RepoId,
    dir: ViewNavDir,
) -> Option<NavEntryId> {
    let mut history = state
        .repos
        .iter()
        .find(|repo| repo.id == repo_id)?
        .navigation
        .main_history
        .clone();
    history.step(dir)?;
    history.current_id()
}

/// Back or Forward within `repo_id`'s global history as the window sends
/// it: a seek to the entry beside the cursor, and nothing at either end.
pub(in crate::store) fn reduce_global_nav_step(
    repos: &mut RepositoryRuntimes,
    id_alloc: &AtomicU64,
    state: &mut AppState,
    repo_id: RepoId,
    dir: ViewNavDir,
) -> Vec<Effect> {
    match global_nav_neighbour(state, repo_id, dir) {
        Some(entry) => reduce(
            repos,
            id_alloc,
            state,
            Msg::GlobalNavSeek { repo_id, entry },
        ),
        None => Vec::new(),
    }
}

/// [`reduce_global_nav_step`] for a test that keeps no runtimes of its own.
pub(super) fn global_nav_step(
    state: &mut AppState,
    repo_id: RepoId,
    dir: ViewNavDir,
) -> Vec<Effect> {
    let mut repos = RepositoryRuntimes::default();
    reduce_global_nav_step(&mut repos, &AtomicU64::new(99), state, repo_id, dir)
}

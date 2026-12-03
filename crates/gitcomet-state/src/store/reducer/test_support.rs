use super::reduce;
use crate::model::{AppState, RepoId, ViewNavDir};
use crate::msg::{Effect, Msg};
use crate::store::repository_runtime::RepositoryRuntimes;
use std::sync::atomic::AtomicU64;

/// Back or Forward within `repo_id`'s global history as the window sends
/// it: a seek to the entry beside the cursor, and nothing at either end.
pub(in crate::store) fn reduce_global_nav_step(
    repos: &mut RepositoryRuntimes,
    id_alloc: &AtomicU64,
    state: &mut AppState,
    repo_id: RepoId,
    dir: ViewNavDir,
) -> Vec<Effect> {
    let entry = state
        .repos
        .iter()
        .find(|repo| repo.id == repo_id)
        .and_then(|repo| repo.navigation.main_history.step_id(dir));
    match entry {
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

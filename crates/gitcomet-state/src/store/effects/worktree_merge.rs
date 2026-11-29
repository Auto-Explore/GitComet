use crate::msg::{InternalMsg, Msg};
use gitcomet_core::domain::{CommitId, Worktree};
use gitcomet_core::services::{CancellationToken, GitRepository, Result};
use gitcomet_core::worktree_merge::{
    MergeBase, WorktreeMergeState, WorktreeMergeUnknown, resolve_merge_base,
};
use rustc_hash::FxHashMap;
use std::path::PathBuf;
use std::sync::{Arc, Mutex};

use super::super::{RepoId, executor::TaskExecutor, worker_channel::StoreWorkerSender};
use super::util::{missing_repo_error, send_or_log, spawn_with_repo_or_else};
use crate::store::repository_runtime::RepositoryRuntimes;

/// Known states by what decides them, kept by the repository's runtime so a
/// reload asks git only about worktrees whose head, branch or base moved.
#[derive(Default)]
pub(in crate::store) struct WorktreeMergeCache(FxHashMap<WorktreeMergeKey, WorktreeMergeState>);

#[derive(Clone, Eq, Hash, PartialEq)]
struct WorktreeMergeKey {
    head: Option<CommitId>,
    branch: Option<String>,
    base: MergeBase,
}

pub(super) fn schedule_load_worktree_merge(
    executor: &TaskExecutor,
    repos: &RepositoryRuntimes,
    msg_tx: StoreWorkerSender,
    repo_id: RepoId,
    worktrees: Arc<Vec<Worktree>>,
    cache: Arc<Mutex<WorktreeMergeCache>>,
    cancellation: CancellationToken,
) {
    spawn_with_repo_or_else(
        executor,
        repos,
        repo_id,
        msg_tx,
        move |repo, msg_tx| {
            let result = worktree_merge_states(&*repo, &worktrees, &cache, &cancellation);
            send_or_log(
                &msg_tx,
                Msg::Internal(InternalMsg::WorktreeMergeLoaded {
                    repo_id,
                    result: result.map(Arc::new),
                }),
            );
        },
        move |msg_tx| {
            send_or_log(
                &msg_tx,
                Msg::Internal(InternalMsg::WorktreeMergeLoaded {
                    repo_id,
                    result: Err(missing_repo_error(repo_id)),
                }),
            );
        },
    );
}

fn worktree_merge_states(
    repo: &dyn GitRepository,
    worktrees: &[Worktree],
    cache: &Mutex<WorktreeMergeCache>,
    cancellation: &CancellationToken,
) -> Result<FxHashMap<PathBuf, WorktreeMergeState>> {
    let listed = worktrees.iter().filter(|worktree| !worktree.bare);
    let base = resolve_merge_base(repo, cancellation);
    cancellation.check_cancelled()?;
    let Some(base) = base else {
        let unknown = WorktreeMergeState::Unknown(WorktreeMergeUnknown::NoDefaultBranch);
        return Ok(listed
            .map(|worktree| (worktree.path.clone(), unknown.clone()))
            .collect());
    };
    let mut states = FxHashMap::default();
    let mut known = FxHashMap::default();
    let mut misses = Vec::new();
    {
        let cache = cache.lock().unwrap_or_else(|error| error.into_inner());
        for worktree in listed {
            let key = WorktreeMergeKey {
                head: worktree.head.clone(),
                branch: worktree.branch.clone(),
                base: base.clone(),
            };
            match cache.0.get(&key) {
                Some(state) => {
                    states.insert(worktree.path.clone(), state.clone());
                    known.insert(key, state.clone());
                }
                None => misses.push((worktree.clone(), key)),
            }
        }
    }
    if !misses.is_empty() {
        let asked: Vec<Worktree> = misses
            .iter()
            .map(|(worktree, _)| worktree.clone())
            .collect();
        let answered = repo.worktree_merge_states(&asked, &base, cancellation)?;
        for ((worktree, key), state) in misses.into_iter().zip(answered) {
            if !matches!(state, WorktreeMergeState::Unknown(_)) {
                known.insert(key, state.clone());
            }
            states.insert(worktree.path, state);
        }
    }
    cache.lock().unwrap_or_else(|error| error.into_inner()).0 = known;
    Ok(states)
}

#[cfg(test)]
mod tests;

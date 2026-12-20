//! Runs the nested repository scan on the background worktree-scan workers,
//! so a large folder never holds up the foreground loads.

use super::util::{missing_repo_error, send_or_log, spawn_with_repo_or_else};
use crate::model::RepoId;
use crate::msg::{InternalMsg, Msg};
use crate::store::executor::TaskExecutor;
use crate::store::repository_runtime::RepositoryRuntimes;
use crate::store::worker_channel::StoreWorkerSender;
use gitcomet_core::error::Error;
use gitcomet_core::nested_repos::{NestedScan, NestedScanLimits, scan_nested_repos};
use gitcomet_core::services::{CancellationToken, GitRepository};
use std::path::{Path, PathBuf};

pub(super) fn schedule(
    executor: &TaskExecutor,
    repos: &RepositoryRuntimes,
    msg_tx: StoreWorkerSender,
    repo_id: RepoId,
    workdir: PathBuf,
    cancellation: CancellationToken,
) {
    spawn_with_repo_or_else(
        executor,
        repos,
        repo_id,
        msg_tx,
        move |repo, msg_tx| {
            let result = scan(repo.as_ref(), &workdir, &cancellation);
            send_or_log(
                &msg_tx,
                Msg::Internal(InternalMsg::NestedRepositoriesScanned { repo_id, result }),
            );
        },
        move |msg_tx| {
            send_or_log(
                &msg_tx,
                Msg::Internal(InternalMsg::NestedRepositoriesScanned {
                    repo_id,
                    result: Err(missing_repo_error(repo_id)),
                }),
            );
        },
    );
}

/// Scans `workdir`, leaving out the repository's registered submodules and
/// linked worktrees: they already have their own sidebar sections.
pub(super) fn scan(
    repo: &dyn GitRepository,
    workdir: &Path,
    cancellation: &CancellationToken,
) -> Result<NestedScan, Error> {
    let found = scan_nested_repos(workdir, NestedScanLimits::default(), cancellation);
    cancellation.check_cancelled()?;
    if found.repos.is_empty() {
        return Ok(found);
    }
    let submodules = repo
        .list_submodules(cancellation)
        .unwrap_or_default()
        .into_iter()
        .map(|submodule| workdir.join(submodule.path));
    let worktrees = repo
        .list_worktrees(cancellation)
        .unwrap_or_default()
        .into_iter()
        .map(|worktree| worktree.path);
    let excluded: Vec<PathBuf> = submodules.chain(worktrees).collect();
    cancellation.check_cancelled()?;
    Ok(found.without(excluded))
}

#[cfg(test)]
mod tests {
    use super::*;
    use gitcomet_core::test_support::UnconfiguredRepository;

    #[test]
    fn scan_reports_nested_repositories_and_stops_when_cancelled() {
        let temp = tempfile::tempdir().unwrap();
        std::fs::create_dir_all(temp.path().join("service/.git")).unwrap();
        let repo = UnconfiguredRepository::new(temp.path());
        let found = scan(&repo, temp.path(), &CancellationToken::new()).unwrap();
        assert_eq!(found.repos.len(), 1);
        assert_eq!(found.repos[0].relative_path, "service");

        let cancelled = CancellationToken::new();
        cancelled.cancel();
        assert!(scan(&repo, temp.path(), &cancelled).is_err());
    }
}

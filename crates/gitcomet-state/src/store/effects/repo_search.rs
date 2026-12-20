//! Runs cross-repository commit searches on the store's own small pool:
//! a slow repository must not hold up repository loads, and at most
//! [`REPO_SEARCH_WORKERS`](crate::repo_search::REPO_SEARCH_WORKERS) run at once.

use super::util::send_or_log;
use crate::msg::{InternalMsg, Msg};
use crate::repo_search::{
    REPO_SEARCH_TIMEOUT, RepoSearchEffect, RepoSearchOutcome, RepoSearchPreviewData,
};
use crate::store::executor::TaskExecutor;
use crate::store::repository_runtime::RepositoryRuntimes;
use crate::store::worker_channel::StoreWorkerSender;
use gitcomet_core::commit_search::CommitSearchQuery;
use gitcomet_core::error::{Error, ErrorKind};
use gitcomet_core::services::{CancellationToken, GitBackend, GitRepository, Result};
use std::path::Path;
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::Duration;

pub(super) fn schedule(
    executor: &TaskExecutor,
    backend: &Arc<dyn GitBackend>,
    repos: &RepositoryRuntimes,
    msg_tx: StoreWorkerSender,
    work: RepoSearchEffect,
) {
    let backend = Arc::clone(backend);
    match work {
        RepoSearchEffect::Search {
            request,
            target,
            open_repo,
            query,
            cancellation,
        } => {
            let handle = open_repo.and_then(|id| repos.repository(&id).cloned());
            executor.spawn(move || {
                let result = guarded(|| {
                    let repo = handle_for(backend.as_ref(), handle, &target, &cancellation)?;
                    search(repo.as_ref(), &query, &cancellation)
                });
                send_or_log(
                    &msg_tx,
                    Msg::Internal(InternalMsg::RepoSearchFinished {
                        request,
                        target,
                        result,
                    }),
                );
            });
        }
        RepoSearchEffect::Preview {
            request,
            repo,
            open_repo,
            commit,
            path,
            cancellation,
        } => {
            let handle = open_repo.and_then(|id| repos.repository(&id).cloned());
            executor.spawn(move || {
                let result = guarded(|| {
                    let handle = handle_for(backend.as_ref(), handle, &repo, &cancellation)?;
                    match &path {
                        None => handle
                            .commit_search_files(&commit, &cancellation)
                            .map(RepoSearchPreviewData::Files),
                        Some(file) => handle
                            .commit_search_file_patch(&commit, Path::new(file), &cancellation)
                            .map(|text| RepoSearchPreviewData::Patch {
                                path: file.clone(),
                                text,
                            }),
                    }
                });
                send_or_log(
                    &msg_tx,
                    Msg::Internal(InternalMsg::RepoSearchPreviewLoaded {
                        request,
                        path,
                        result,
                    }),
                );
            });
        }
    }
}

/// A panicking backend becomes a failed row instead of a row that searches
/// forever.
fn guarded<T>(work: impl FnOnce() -> Result<T>) -> Result<T> {
    std::panic::catch_unwind(std::panic::AssertUnwindSafe(work)).unwrap_or_else(|payload| {
        Err(Error::new(ErrorKind::Backend(format!(
            "Search panicked: {}",
            gitcomet_core::panic::payload_message(payload.as_ref()),
        ))))
    })
}

/// The open tab's handle, or a temporary one dropped when the work ends.
fn handle_for(
    backend: &dyn GitBackend,
    handle: Option<Arc<dyn GitRepository>>,
    path: &Path,
    cancellation: &CancellationToken,
) -> Result<Arc<dyn GitRepository>> {
    cancellation.check_cancelled()?;
    if let Some(handle) = handle {
        return Ok(handle);
    }
    if !path.is_dir() {
        return Err(Error::new(ErrorKind::Backend(format!(
            "The folder {} no longer exists.",
            path.display()
        ))));
    }
    backend.open(path)
}

/// Searches one repository, giving up after [`REPO_SEARCH_TIMEOUT`].
fn search(
    repo: &dyn GitRepository,
    query: &CommitSearchQuery,
    cancellation: &CancellationToken,
) -> Result<RepoSearchOutcome> {
    let page = with_deadline(cancellation, REPO_SEARCH_TIMEOUT, |deadline| {
        repo.search_commits(query, deadline)
    })?;
    Ok(RepoSearchOutcome {
        page,
        common_dir: repo.common_dir(),
    })
}

/// Runs `work` with a token that is also cancelled after `timeout`, which
/// kills its Git process; a timeout is reported as such.
fn with_deadline<T>(
    cancellation: &CancellationToken,
    timeout: Duration,
    work: impl FnOnce(&CancellationToken) -> Result<T>,
) -> Result<T> {
    let deadline = CancellationToken::new().with_parent(cancellation.clone());
    let timed_out = Arc::new(AtomicBool::new(false));
    let (done_tx, done_rx) = std::sync::mpsc::channel::<()>();
    {
        let deadline = deadline.clone();
        let timed_out = Arc::clone(&timed_out);
        // Ends as soon as the work does: dropping `done_tx` disconnects.
        std::thread::Builder::new()
            .name(format!(
                "{}-deadline",
                *crate::repo_search::REPO_SEARCH_THREAD
            ))
            .spawn(move || {
                if let Err(std::sync::mpsc::RecvTimeoutError::Timeout) =
                    done_rx.recv_timeout(timeout)
                {
                    timed_out.store(true, Ordering::Release);
                    deadline.cancel();
                }
            })
            .map_err(|error| Error::new(ErrorKind::Io(error.kind())))?;
    }
    let result = work(&deadline);
    drop(done_tx);
    result.map_err(|error| {
        if timed_out.load(Ordering::Acquire) && !cancellation.is_cancelled() {
            Error::new(ErrorKind::Backend(format!(
                "Timed out after {} seconds.",
                timeout.as_secs_f32()
            )))
        } else {
            error
        }
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn slow_work_times_out_and_fast_work_does_not() {
        let slow = with_deadline(
            &CancellationToken::new(),
            Duration::from_millis(50),
            |deadline| -> Result<()> {
                while !deadline.is_cancelled() {
                    std::thread::yield_now();
                }
                Err(Error::new(ErrorKind::Cancelled))
            },
        );
        let message = slow.unwrap_err().to_string();
        assert!(message.contains("Timed out"), "{message}");

        let fast = with_deadline(&CancellationToken::new(), Duration::from_secs(5), |_| Ok(7));
        assert_eq!(fast.unwrap(), 7);
    }

    #[test]
    fn a_users_cancel_is_not_reported_as_a_timeout() {
        let cancellation = CancellationToken::new();
        cancellation.cancel();
        let result = with_deadline(
            &cancellation,
            Duration::from_millis(1),
            |deadline| -> Result<()> { deadline.check_cancelled() },
        );
        assert!(matches!(result.unwrap_err().kind(), ErrorKind::Cancelled));
    }

    #[test]
    fn a_missing_folder_fails_before_git_runs() {
        struct NoBackend;
        impl GitBackend for NoBackend {
            fn open(&self, _workdir: &Path) -> Result<Arc<dyn GitRepository>> {
                panic!("must not open a missing folder");
            }
        }
        let missing = tempfile::tempdir().unwrap().path().join("gone");
        let error = match handle_for(&NoBackend, None, &missing, &CancellationToken::new()) {
            Err(error) => error,
            Ok(_) => panic!("opened a missing folder"),
        };
        assert!(error.to_string().contains("no longer exists"));
    }
}

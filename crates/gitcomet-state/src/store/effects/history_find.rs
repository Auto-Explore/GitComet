use super::*;
use crate::history_find::{FindCache, HistoryFindEffect, HistoryFindMsg, HistoryFindRequest};
use crate::store::repository_runtime::RepositoryRuntimes;
use gitcomet_core::services::Result;
use std::sync::{Mutex, MutexGuard, PoisonError};

/// Runs on the store's own find worker: a complete history scan must not
/// occupy interactive range-load workers, nor wait on another window's scan.
pub(super) fn schedule(
    executor: &TaskExecutor,
    repos: &RepositoryRuntimes,
    tx: StoreWorkerSender,
    work: HistoryFindEffect,
    parent: CancellationToken,
) {
    let failed = work.clone();
    util::spawn_detached_with_repo_or_else(
        executor,
        "history-find",
        repos,
        work.repo_id,
        tx,
        move |repo, tx| {
            let cancellation = work.cancellation.with_parent(parent);
            let send = |result| {
                util::send_or_log(
                    &tx,
                    Msg::HistoryFind(HistoryFindMsg::Found {
                        repo_id: work.repo_id,
                        seq: work.seq,
                        result,
                    }),
                )
            };
            let HistoryFindRequest {
                query,
                projection,
                stashes,
                ..
            } = &work.request;
            let found = match &work.cache {
                FindCache::Commits(cache) => with_cache(cache, |cache| {
                    cache.search(
                        projection,
                        query,
                        stashes,
                        &cancellation,
                        |range| repo.read_history_range(&projection.index, range, &cancellation),
                        |chunk| send(Ok(chunk)),
                    )
                }),
                FindCache::ChangedLines(cache) => with_cache(cache, |cache| {
                    let mut lines = repo.changed_line_search(query, &cancellation)?;
                    cache.search(
                        projection,
                        query,
                        &cancellation,
                        |commit, compare| lines.matches(commit, compare),
                        |chunk| send(Ok(chunk)),
                    )
                }),
            };
            if let Err(error) = found {
                send(Err(error));
            }
        },
        move |tx| {
            util::send_or_log(
                &tx,
                Msg::HistoryFind(
                    failed.failed(Error::new(ErrorKind::Backend("Repository closed".into()))),
                ),
            )
        },
    );
}

/// Runs a search on its cache. One that panicked leaves the cache empty, since
/// it may be half written, and the request still has to be answered.
fn with_cache<T: Default>(
    cache: &Mutex<T>,
    search: impl FnOnce(&mut T) -> Result<()>,
) -> Result<()> {
    let clear = |error: PoisonError<MutexGuard<'_, T>>| {
        *error.into_inner() = T::default();
        cache.clear_poison();
    };
    if let Err(poisoned) = cache.lock() {
        clear(poisoned);
    }
    let searched = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
        search(&mut cache.lock().unwrap())
    }));
    searched.unwrap_or_else(|payload| {
        if let Err(poisoned) = cache.lock() {
            clear(poisoned);
        }
        Err(Error::new(ErrorKind::Backend(format!(
            "History search panicked: {}",
            gitcomet_core::panic::payload_message(payload.as_ref()),
        ))))
    })
}

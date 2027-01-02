use super::*;
use crate::indexed_history::{
    HistoryReadPriority, IndexedHistoryEffect as Work, IndexedHistoryMsg as Event,
};
use crate::store::repository_runtime::RepositoryRuntimes;
use gitcomet_core::history_index::HISTORY_BLOCK_SIZE;
use std::sync::OnceLock;

pub(super) fn schedule(
    executors: EffectExecutors<'_>,
    repos: &RepositoryRuntimes,
    msg_tx: StoreWorkerSender,
    work: Work,
    parent: CancellationToken,
) {
    // These workers resolve/register requests and relay progress. The backend
    // coalesces matching queries before its single shared build queue. Keep
    // waiting requesters off the interactive repo-load and range workers.
    static INDEX_EXECUTOR: OnceLock<TaskExecutor> = OnceLock::new();
    let executor = match &work {
        Work::Build { .. } => {
            INDEX_EXECUTOR.get_or_init(|| TaskExecutor::named("gitcomet-history-request", 8))
        }
        Work::Range {
            priority: HistoryReadPriority::Visible,
            ..
        } => executors.interactive_executor,
        Work::Range {
            priority: HistoryReadPriority::Prefetch,
            ..
        } => executors.repo_load_executor,
    };
    let repo_id = work.repo_id();
    let on_missing = work.clone();
    util::spawn_detached_with_repo_or_else(
        executor,
        "indexed-history",
        repos,
        repo_id,
        msg_tx,
        move |repo, tx| {
            let reply = match work {
                Work::Build {
                    repo_id,
                    seq,
                    walk,
                    author,
                    focus,
                    cancellation,
                } => {
                    let cancellation = cancellation.with_parent(parent);
                    let result = repo.build_history_index(
                        &walk,
                        author.as_deref(),
                        &focus,
                        &cancellation,
                        &mut |progress| {
                            util::send_or_log(
                                &tx,
                                Msg::IndexedHistory(Event::Progress {
                                    repo_id,
                                    seq,
                                    progress,
                                }),
                            );
                        },
                    );
                    Event::Built {
                        repo_id,
                        seq,
                        result,
                    }
                }
                Work::Range {
                    repo_id,
                    seq,
                    index,
                    start,
                    body_previews,
                    cancellation,
                    ..
                } => {
                    let cancellation = cancellation.with_parent(parent);
                    if cancellation.is_cancelled() {
                        return;
                    }
                    let end = (start + HISTORY_BLOCK_SIZE).min(index.len());
                    let result = if body_previews {
                        repo.read_history_range_with_previews(&index, start..end, &cancellation)
                    } else {
                        repo.read_history_range_shared(&index, start..end, &cancellation)
                    };
                    if cancellation.is_cancelled() {
                        return;
                    }
                    Event::RangeLoaded {
                        repo_id,
                        seq,
                        start,
                        snapshot: index.snapshot.clone(),
                        result,
                    }
                }
            };
            util::send_or_log(&tx, Msg::IndexedHistory(reply));
        },
        move |tx| {
            util::send_or_log(
                &tx,
                Msg::IndexedHistory(
                    on_missing.failed(Error::new(ErrorKind::Backend("Repository closed".into()))),
                ),
            );
        },
    );
}

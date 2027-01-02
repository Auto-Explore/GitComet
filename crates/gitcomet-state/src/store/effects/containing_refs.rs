use super::{StoreWorkerSender, TaskExecutor, util};
use crate::containing_refs::ContainingRefsEffect;
use crate::msg::Msg;
use crate::store::repository_runtime::RepositoryRuntimes;
use gitcomet_core::error::{Error, ErrorKind};
use gitcomet_core::services::CancellationToken;
use std::sync::OnceLock;

pub(super) fn schedule(
    repos: &RepositoryRuntimes,
    tx: StoreWorkerSender,
    work: ContainingRefsEffect,
    parent: CancellationToken,
) {
    // Without a commit-graph file this walks the whole history, which must not
    // occupy the workers that load what is on screen.
    static EXECUTOR: OnceLock<TaskExecutor> = OnceLock::new();
    let failed = work.clone();
    util::spawn_detached_with_repo_or_else(
        EXECUTOR.get_or_init(|| TaskExecutor::named("gitcomet-containing-refs", 1)),
        "containing-refs",
        repos,
        work.repo_id,
        tx,
        move |repo, tx| {
            let cancellation = work.cancellation.clone().with_parent(parent);
            let result = repo.tips_containing(&work.commit_id, &cancellation);
            util::send_or_log(&tx, Msg::ContainingRefs(work.finished(result)));
        },
        move |tx| {
            let closed = Error::new(ErrorKind::Backend("Repository closed".into()));
            util::send_or_log(&tx, Msg::ContainingRefs(failed.finished(Err(closed))));
        },
    );
}

use super::super::{executor::TaskExecutor, worker_channel::StoreWorkerSender};
use super::util::{send_or_log, spawn_with_repo};
use crate::model::AppState;
use crate::msg::{FileHistoryPageRequest, Msg};
use crate::store::repository_runtime::RepositoryRuntimes;
use gitcomet_core::domain::HistorySubject;
use std::sync::{Arc, RwLock};

pub(super) fn schedule(
    executor: &TaskExecutor,
    thread_state: &Arc<RwLock<Arc<AppState>>>,
    repos: &mut RepositoryRuntimes,
    msg_tx: StoreWorkerSender,
    page: FileHistoryPageRequest,
) {
    let FileHistoryPageRequest {
        repo_id,
        request,
        cancellation,
        subject,
        limit,
        cursor,
    } = page;
    let Some((msg_tx, parent)) = super::repo_load_context(thread_state, repos, msg_tx, repo_id)
    else {
        return;
    };
    let cancellation = cancellation.with_parent(parent);
    spawn_with_repo(executor, repos, repo_id, msg_tx, move |repo, msg_tx| {
        if cancellation.is_cancelled() {
            return;
        }
        let cursor_ref = cursor.as_ref();
        let result = match &subject {
            HistorySubject::File(path) => {
                repo.log_file_page_cancellable(path, limit, cursor_ref, &cancellation)
            }
            HistorySubject::Folder { path, from } => repo.log_folder_page_cancellable(
                path,
                from.as_ref(),
                limit,
                cursor_ref,
                &cancellation,
            ),
        };
        if cancellation.is_cancelled() {
            return;
        }
        send_or_log(
            &msg_tx,
            Msg::Internal(crate::msg::InternalMsg::FileHistoryLoaded {
                request,
                repo_id,
                subject,
                cursor,
                result,
            }),
        );
    });
}

use crate::msg::{InternalMsg, Msg, RepoTabRead, RepoTabTracking};
use crate::store::{executor::TaskExecutor, worker_channel::StoreWorkerSender};
use gitcomet_core::services::GitBackend;
use std::sync::Arc;

use super::util::send_or_log;

/// Reads each tab's folder and branch tracking by path, and answers with one
/// message for the batch.
pub(super) fn schedule_read(
    executor: &TaskExecutor,
    backend: &Arc<dyn GitBackend>,
    msg_tx: StoreWorkerSender,
    tabs: Vec<RepoTabRead>,
) {
    let backend = Arc::clone(backend);
    executor.spawn(move || {
        let mut reply = Reply {
            msg_tx,
            tracked: Vec::with_capacity(tabs.len()),
        };
        let cancellation = &reply.msg_tx.tab_read_cancellation;
        for read in tabs {
            if cancellation.is_cancelled() {
                break;
            }
            let tracking = backend.repository_tab_tracking(&read.workdir, cancellation);
            reply.tracked.push(RepoTabTracking { read, tracking });
        }
    });
}

/// The sweep hands out its next batch on this reply, so it is sent even when
/// a read panics.
struct Reply {
    msg_tx: StoreWorkerSender,
    tracked: Vec<RepoTabTracking>,
}

impl Drop for Reply {
    fn drop(&mut self) {
        let tracked = std::mem::take(&mut self.tracked);
        send_or_log(
            &self.msg_tx,
            Msg::Internal(InternalMsg::RepoTabsTracked(tracked)),
        );
    }
}

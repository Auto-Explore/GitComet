use super::repository_registry::subscribers;
use super::worker_channel::StoreWorkerCommand;
use crate::msg::{InternalMsg, Msg};
use gitcomet_core::domain::BareModeDisabled;
use gitcomet_core::error::Error;
use std::path::Path;
use std::sync::mpsc;

pub(super) fn quiesce(
    common_dir: &Path,
    cancellation: &gitcomet_core::services::CancellationToken,
) -> Result<(), Error> {
    let request_cancellation =
        gitcomet_core::services::CancellationToken::new().with_parent(cancellation.clone());
    let mut acknowledgements = Vec::new();
    for (_, sender) in subscribers() {
        let (reply, acknowledgement) = mpsc::channel();
        if sender
            .send(StoreWorkerCommand::Msg(Box::new(Msg::Internal(
                InternalMsg::QuiesceRepository {
                    common_dir: common_dir.to_path_buf(),
                    cancellation: request_cancellation.clone(),
                    reply,
                },
            ))))
            .is_ok()
        {
            acknowledgements.push(acknowledgement);
        }
    }
    let result = (|| {
        for acknowledgement in acknowledgements {
            loop {
                cancellation.check_cancelled()?;
                // A window that closes instead of answering has nothing left to
                // pause, like one that closed just before and was not asked.
                match acknowledgement.recv_timeout(std::time::Duration::from_millis(50)) {
                    Ok(()) | Err(mpsc::RecvTimeoutError::Disconnected) => break,
                    Err(mpsc::RecvTimeoutError::Timeout) => {}
                }
            }
        }
        Ok(())
    })();
    request_cancellation.cancel();
    result
}

pub(super) fn finished(
    common_dir: &Path,
    result: &Result<BareModeDisabled, Error>,
    source_store: u64,
) {
    for (id, sender) in subscribers() {
        if id == source_store {
            continue;
        }
        let _ = sender.send(StoreWorkerCommand::Msg(Box::new(Msg::Internal(
            InternalMsg::BareModeDisabled {
                common_dir: common_dir.to_path_buf(),
                result: result.clone(),
            },
        ))));
    }
}

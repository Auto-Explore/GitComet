use super::*;
use gitcomet_core::filesystem::{
    Cancellation, Operation, OperationId, OutboundReceipt, Request, TransferIntent,
};
use std::collections::BTreeMap;

#[derive(Default)]
struct NativeTransfers {
    clipboard: std::collections::BTreeSet<u64>,
    preparing: Registrations,
    ready: BTreeMap<u64, (OutboundReceipt, bool)>,
}
impl gpui::Global for NativeTransfers {}

pub(super) fn active(cx: &gpui::App) -> bool {
    if cx.has_pending_native_file_transfers() {
        return true;
    }
    cx.try_global::<NativeTransfers>().is_some_and(|t| {
        !t.preparing.borrow().is_empty() || t.ready.keys().any(|id| !t.clipboard.contains(id))
    })
}

pub(super) fn cancel_preparing(cx: &mut gpui::App) {
    cx.update_default_global::<NativeTransfers, _>(|transfers, _| {
        for cancellation in transfers.preparing.borrow().values() {
            cancellation.cancel();
        }
    });
}

pub(super) fn mark_handled(paths: &[std::path::PathBuf], cx: &mut gpui::App) -> bool {
    cx.update_default_global::<NativeTransfers, _>(|transfers, _| {
        let Some((_, handled)) = transfers
            .ready
            .iter_mut()
            .filter(|(id, _)| !transfers.clipboard.contains(id))
            .map(|(_, transfer)| transfer)
            .find(|(receipt, _)| {
                !paths.is_empty()
                    && paths
                        .iter()
                        .all(|p| receipt.paths.iter().any(|source| p.starts_with(source)))
            })
        else {
            return false;
        };
        *handled = true;
        true
    })
}

type Registrations = std::rc::Rc<std::cell::RefCell<BTreeMap<u64, Cancellation>>>;

/// Own the registration from submission, even if a drag task is dropped
/// before it is first polled or while the background read is still running.
struct Preparation {
    id: OperationId,
    registrations: Registrations,
}

impl Preparation {
    fn start(cx: &mut gpui::App) -> (Self, Cancellation) {
        let id = OperationId::allocate();
        let cancellation = Cancellation::default();
        let registrations = cx.default_global::<NativeTransfers>().preparing.clone();
        registrations
            .borrow_mut()
            .insert(id.0, cancellation.clone());
        (Self { id, registrations }, cancellation)
    }

    fn finish(
        self,
        result: std::io::Result<OutboundReceipt>,
    ) -> Option<std::io::Result<OutboundReceipt>> {
        // Cancellation can arrive after the worker finishes, before the UI
        // gets to publish its receipt or report an error.
        self.registrations
            .borrow_mut()
            .remove(&self.id.0)
            .filter(|handle| !handle.is_cancelled())
            .map(|_| result)
    }
}

impl Drop for Preparation {
    fn drop(&mut self) {
        if let Some(handle) = self.registrations.borrow_mut().remove(&self.id.0) {
            handle.cancel();
        }
    }
}

impl GitCometView {
    fn prepare_outbound(
        &self,
        paths: Vec<std::path::PathBuf>,
        cx: &mut gpui::Context<Self>,
    ) -> impl Future<Output = Option<std::io::Result<OutboundReceipt>>> + use<> {
        let (preparation, cancellation) = Preparation::start(cx);
        let id = preparation.id;
        let filesystem = self.store.filesystem();
        async move {
            let result = crate::ui_runtime::background_compute(move || {
                filesystem
                    .lock()
                    .unwrap_or_else(|e| e.into_inner())
                    .prepare_outbound(id, paths, &cancellation)
            })
            .await;
            preparation.finish(result)
        }
    }

    #[cfg(any(test, target_os = "windows"))]
    pub(in crate::view) fn prepare_native_cut(
        &mut self,
        paths: Vec<std::path::PathBuf>,
        cx: &mut gpui::Context<Self>,
    ) {
        let clipboard_before = crate::clipboard::snapshot(cx);
        let preparation = self.prepare_outbound(paths, cx);
        cx.spawn(async move |view, cx| {
            let Some(result) = preparation.await else {
                return;
            };
            let _ = view.update(cx, |this, cx| {
                if !clipboard_before.is_current(cx) {
                    return;
                }
                match result {
                    Ok(receipt) => {
                        if !crate::clipboard::copy_files(
                            this.window_handle.window_id(),
                            receipt.paths.clone(),
                            gpui::FileTransferOperation::Move,
                            Some(receipt.id.0),
                            cx,
                        ) {
                            return;
                        }
                        cx.update_default_global::<NativeTransfers, _>(|transfers, _| {
                            transfers.clipboard.insert(receipt.id.0);
                            transfers.ready.insert(receipt.id.0, (receipt, false));
                        });
                    }
                    Err(error) => {
                        this.push_toast(components::ToastKind::Error, error.to_string(), cx)
                    }
                }
            });
        })
        .detach();
    }

    pub(in crate::view) fn prepare_native_drag(
        &mut self,
        paths: Vec<std::path::PathBuf>,
        intent: gpui::FileTransferOperation,
        cx: &mut gpui::Context<Self>,
    ) -> gpui::Task<Option<gpui::ExternalDragPayload>> {
        let preparation = self.prepare_outbound(paths, cx);
        cx.spawn(async move |view, cx| {
            let result = preparation.await?;
            view.update(cx, |this, cx| match result {
                Ok(receipt) => {
                    let payload = gpui::FileDragPaths::new(
                        receipt
                            .paths
                            .iter()
                            .cloned()
                            .zip(receipt.directories.iter().copied()),
                    )
                    .with_transfer(intent, receipt.id.0);
                    cx.update_default_global::<NativeTransfers, _>(|transfers, _| {
                        transfers.ready.insert(receipt.id.0, (receipt, false));
                    });
                    Some(gpui::ExternalDragPayload::Files(payload))
                }
                Err(error) => {
                    this.push_toast(components::ToastKind::Error, error.to_string(), cx);
                    None
                }
            })
            .ok()
            .flatten()
        })
    }

    pub(super) fn process_native_transfers(
        &mut self,
        window: &mut Window,
        cx: &mut gpui::Context<Self>,
    ) {
        for completion in cx.take_file_transfer_completions() {
            let receipt = cx.update_default_global::<NativeTransfers, _>(|transfers, _| {
                transfers.clipboard.remove(&completion.files.ownership);
                transfers.ready.remove(&completion.files.ownership)
            });
            let Some((receipt, handled)) = receipt else {
                continue;
            };
            let intent = completion.operation.map(|operation| {
                if operation == gpui::FileTransferOperation::Move {
                    TransferIntent::Move
                } else {
                    TransferIntent::Copy
                }
            });
            self.submit_filesystem_operation(
                Request::new(Operation::CompleteOutbound {
                    receipt,
                    intent,
                    source_removed: completion.source_removed || handled,
                }),
                Some(completion.files.ownership),
                window,
                cx,
            );
        }
    }
}

#[cfg(test)]
mod tests;

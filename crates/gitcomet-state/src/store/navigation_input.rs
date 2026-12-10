use super::{AppStore, StoreWorkerSender};
use crate::model::{NavRequestId, NavigationTarget, RepoId};
use crate::msg::{Msg, NavigationMsg};
use gitcomet_core::services::CancellationToken;
use std::sync::MutexGuard;

#[derive(Default)]
pub(super) struct NavigationInput {
    epoch: u64,
    armed: Option<ArmedNavigation>,
}

struct ArmedNavigation {
    request: NavRequestId,
    cancellation: CancellationToken,
    origin: Option<(RepoId, u64, NavigationTarget)>,
}

impl ArmedNavigation {
    fn interrupt(self, sender: &StoreWorkerSender) {
        self.cancellation.cancel();
        sender.dispatch(
            NavigationMsg::Cancel {
                request: self.request,
                origin: self.origin,
            }
            .into(),
        );
    }
}

impl AppStore {
    fn navigation_input(&self) -> MutexGuard<'_, NavigationInput> {
        self.public_lifetime
            .navigation_input
            .lock()
            .unwrap_or_else(|e| e.into_inner())
    }

    /// Counts deliberate public inputs even when the reducer leaves the view in place.
    pub fn navigation_input_epoch(&self) -> u64 {
        self.navigation_input().epoch
    }

    /// Arm before checking an owner. The same request can attach its origin before dispatching a restore.
    pub fn arm_navigation_input(
        &self,
        request: NavRequestId,
        cancellation: CancellationToken,
        origin: Option<(RepoId, u64, NavigationTarget)>,
    ) {
        let mut current = self.navigation_input();
        if cancellation.is_cancelled() {
            return;
        }
        if let Some(pending) = &current.armed
            && pending.request > request
        {
            cancellation.cancel();
            return;
        }
        if let Some(pending) = current.armed.take()
            && pending.request != request
        {
            pending.interrupt(&self.msg_tx);
        }
        current.armed = Some(ArmedNavigation {
            request,
            cancellation,
            origin,
        });
    }

    pub fn disarm_navigation_input(&self, request: NavRequestId) -> bool {
        self.navigation_input()
            .armed
            .take_if(|pending| pending.request == request)
            .is_some()
    }

    pub fn interrupt_navigation_input(&self, request: NavRequestId) {
        let mut current = self.navigation_input();
        if let Some(pending) = current.armed.take_if(|pending| pending.request == request) {
            pending.interrupt(&self.msg_tx);
        }
    }

    pub(super) fn dispatch_navigation_input(&self, msg: Msg) {
        if !msg.interrupts_navigation_input() {
            self.msg_tx.dispatch(msg);
            return;
        }
        let mut current = self.navigation_input();
        current.epoch = current
            .epoch
            .checked_add(1)
            .expect("navigation input sequence exhausted");
        if let Some(pending) = current.armed.take() {
            pending.interrupt(&self.msg_tx);
        }
        self.msg_tx.dispatch_input(msg, current.epoch);
    }
}

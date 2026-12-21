//! Ready control commands can pass completions up to the next ordering barrier.
//! Only completions and barriers are deferred. Returning controls immediately
//! means no subsequent read needs to search this queue.
use super::{RepoId, StoreWorkerCommand as Command};
use crate::msg::Msg;
use std::collections::VecDeque;
use std::sync::mpsc;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Order {
    Control,
    Completion,
    Barrier,
}

#[derive(Default)]
pub(super) struct DeferredCommands {
    waiting: VecDeque<(Command, Order)>,
    barriers: usize,
    #[cfg(test)]
    pub(super) classifications: usize,
}

impl DeferredCommands {
    fn classify(&mut self, command: &Command) -> Order {
        #[cfg(test)]
        {
            self.classifications += 1;
        }
        match command {
            Command::Msg(msg) | Command::Traced(msg, _) | Command::Input { msg, .. } => {
                let class = msg.class();
                if class.control {
                    Order::Control
                } else if class.completion {
                    Order::Completion
                } else {
                    Order::Barrier
                }
            }
            Command::Shutdown | Command::SetAutoFetchAllowed(_) | Command::Repository { .. } => {
                Order::Control
            }
            Command::NavigationReply { .. }
            | Command::ActivationRefresh(_)
            | Command::WatchCoverage { .. } => Order::Completion,
            Command::Barrier(_) | Command::ForgetRecent(_) => Order::Barrier,
            #[cfg(any(test, feature = "test-support"))]
            Command::InsertRepoForTest { .. } | Command::DisableRepoMonitorsForTest => {
                Order::Control
            }
            #[cfg(any(test, feature = "test-support"))]
            Command::PauseForTest { .. } => Order::Barrier,
            #[cfg(test)]
            Command::RepoMonitorBarrierForTest { .. } => Order::Barrier,
        }
    }

    /// The activation follow-up precedes even a barrier already read from the channel.
    pub(super) fn refresh_worktree(&mut self, repo_id: RepoId) {
        let command = Command::Msg(Box::new(Msg::LoadWorktreeDirty { repo_id }));
        let order = self.classify(&command);
        debug_assert_eq!(order, Order::Barrier);
        self.barriers += 1;
        self.waiting.push_front((command, order));
    }

    pub(super) fn len(&self) -> usize {
        self.waiting.len()
    }

    pub(super) fn recv(
        &mut self,
        channel: &mpsc::Receiver<Command>,
    ) -> Result<Command, mpsc::RecvError> {
        while self.barriers == 0 {
            let command = if self.waiting.is_empty() {
                channel.recv()?
            } else if let Ok(ready) = channel.try_recv() {
                ready
            } else {
                break;
            };
            let order = self.classify(&command);
            if order == Order::Control {
                return Ok(command);
            }
            self.barriers += usize::from(order == Order::Barrier);
            self.waiting.push_back((command, order));
        }
        let (command, order) = self.waiting.pop_front().expect("pending command");
        self.barriers -= usize::from(order == Order::Barrier);
        Ok(command)
    }
}

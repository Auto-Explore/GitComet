//! Files that other processes hand to the merge window.
//!
//! Git starts `gitcomet mergetool` once for every file. A process that finds
//! the window of its repository open hands its file over and waits here for
//! the answer, so all files of one run are merged in one window.

use crate::FocusedMergetoolConfig;
use std::time::Duration;

/// How a merge ended. Git reads it as the exit code of the tool.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum MergeOutcome {
    Saved,
    Cancelled,
    Failed,
}

impl MergeOutcome {
    pub fn exit_code(self) -> i32 {
        match self {
            Self::Saved => 0,
            Self::Cancelled => 1,
            Self::Failed => 2,
        }
    }
}

/// The process that asked for a merge, waiting for how it ends.
pub trait MergeCaller: Send + 'static {
    /// The window has the file now, so the caller only has to wait.
    fn taken(&mut self) {}

    /// The merge ended. Called at most once; a caller dropped without an
    /// answer was not served.
    fn answer(self: Box<Self>, outcome: MergeOutcome);

    /// Tells when the caller stopped waiting, for example after Ctrl+C in the
    /// terminal. `None` for a caller that cannot leave. Asked once.
    fn gone(&mut self) -> Option<CallerGone> {
        None
    }
}

/// Held while a caller waits. Dropping it tells the window that nobody does
/// any more.
pub struct CallerPresence {
    _held: smol::channel::Sender<()>,
}

/// The window's end of a [`CallerPresence`].
pub struct CallerGone(smol::channel::Receiver<()>);

/// Creates both ends for a caller that can leave.
pub fn caller_presence() -> (CallerPresence, CallerGone) {
    let (held, gone) = smol::channel::bounded(1);
    (CallerPresence { _held: held }, CallerGone(gone))
}

impl CallerGone {
    /// Ends when the caller does not wait any more.
    pub async fn wait(self) {
        // Nothing is ever sent, so this only ends with the other end.
        let _ = self.0.recv().await;
    }
}

/// A file to merge, and who waits for it.
pub struct MergeRequest {
    pub file: FocusedMergetoolConfig,
    pub caller: Box<dyn MergeCaller>,
}

/// Sends requests from the process that takes them to the merge window.
#[derive(Clone)]
pub struct MergeRequestSender(smol::channel::Sender<MergeRequest>);

/// The merge window's end of the channel.
pub struct MergeRequestReceiver(pub(crate) smol::channel::Receiver<MergeRequest>);

/// Creates a channel without exposing the host's executor or transport.
pub fn merge_request_channel() -> (MergeRequestSender, MergeRequestReceiver) {
    let (sender, receiver) = smol::channel::unbounded();
    (MergeRequestSender(sender), MergeRequestReceiver(receiver))
}

impl MergeRequestSender {
    /// Queues a request without blocking. `false` when no window takes requests
    /// any more; the caller is then dropped without an answer.
    pub fn send(&self, request: MergeRequest) -> bool {
        self.0.try_send(request).is_ok()
    }
}

impl MergeRequestReceiver {
    /// Blocks until a request comes, at most for `timeout`. For the time
    /// before the window that takes them is open.
    pub fn recv_timeout(&self, timeout: Duration) -> Option<MergeRequest> {
        smol::block_on(smol::future::or(
            async { self.0.recv().await.ok() },
            async {
                smol::Timer::after(timeout).await;
                None
            },
        ))
    }
}

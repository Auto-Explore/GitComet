use super::GixRepo;
use gitcomet_core::agent::{
    PROTOCOL, Reply, Request, Session, read_frame, write_frame, wsl_launcher,
};
use gitcomet_core::domain::{BlameSource, RepoStatus, UncommittedLineStats};
use gitcomet_core::services::{BlameLine, CancellationToken};
use std::path::Path;
use std::sync::{Mutex, mpsc};
use std::time::Duration;

#[derive(Default)]
pub(super) struct Reader(Mutex<State>);

#[derive(Default)]
struct State {
    worker: Option<Worker>,
    unavailable: bool,
}

struct Worker {
    _session: Session,
    requests: mpsc::Sender<Request>,
    replies: mpsc::Receiver<Reply>,
}

impl Worker {
    fn start(command: std::process::Command) -> Option<Self> {
        let mut session = Session::spawn(command).ok()?;
        let mut input = session.0.stdout.take()?;
        let mut output = session.0.stdin.take()?;
        let (requests, rx) = mpsc::channel::<Request>();
        let (tx, replies) = mpsc::channel();
        std::thread::Builder::new()
            .name("repo-agent-read".into())
            .spawn(move || {
                if read_frame::<String>(&mut input).as_deref().ok() != Some(PROTOCOL) {
                    return;
                }
                for request in rx {
                    if write_frame(&mut output, &request).is_err() {
                        break;
                    }
                    let Ok(reply) = read_frame(&mut input) else {
                        break;
                    };
                    if tx.send(reply).is_err() {
                        break;
                    }
                }
            })
            .ok()?;
        Some(Self {
            _session: session,
            requests,
            replies,
        })
    }

    fn call(&self, request: Request, cancel: &CancellationToken) -> Option<Reply> {
        self.requests.send(request).ok()?;
        // Allow 30 seconds in short waits so cancellation is responsive.
        for _ in 0..600 {
            if cancel.is_cancelled() {
                break;
            }
            match self.replies.recv_timeout(Duration::from_millis(50)) {
                Ok(reply) => return Some(reply),
                Err(mpsc::RecvTimeoutError::Disconnected) => break,
                Err(mpsc::RecvTimeoutError::Timeout) => (),
            }
        }
        None
    }
}

impl GixRepo {
    fn agent_request(
        &self,
        request: impl FnOnce() -> Option<Request>,
        cancel: &CancellationToken,
    ) -> Option<Reply> {
        let location = self.wsl_location()?;
        let command = wsl_launcher(&location, "read")?;
        // Never queue a refresh behind an expensive blame. A cancelled call
        // discards the whole stream so its late reply cannot be reused.
        let mut state = self.agent.0.try_lock().ok()?;
        if cancel.is_cancelled() || state.unavailable {
            return None;
        }
        let request = request()?;
        if state.worker.is_none() {
            state.worker = Worker::start(command);
        }
        let result = state.worker.as_ref().and_then(|w| w.call(request, cancel));
        if result.is_none() {
            state.worker = None;
            // A missing or incompatible binary should cost one failed launch per open.
            state.unavailable = !cancel.is_cancelled();
        }
        result
    }

    pub(super) fn agent_stats(
        &self,
        status: Option<&RepoStatus>,
        cancel: &CancellationToken,
    ) -> Option<UncommittedLineStats> {
        let request = || {
            let mut entries = status.map(|s| s.unstaged.as_ref().clone());
            if let Some(entries) = &mut entries {
                for entry in entries {
                    entry.path = entry.path.to_str()?.replace('\\', "/").into();
                }
            }
            Some(Request::Stats(entries))
        };
        match self.agent_request(request, cancel)? {
            Reply::Stats(stats) => Some(stats),
            _ => None,
        }
    }

    pub(super) fn agent_blame(
        &self,
        path: &Path,
        source: impl FnOnce() -> BlameSource,
    ) -> Option<Vec<BlameLine>> {
        let request = || {
            Some(Request::Blame(
                path.to_str()?.replace('\\', "/").into(),
                source(),
            ))
        };
        match self.agent_request(request, &CancellationToken::new())? {
            Reply::Blame(lines) => Some(lines),
            _ => None,
        }
    }
}

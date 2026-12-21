use super::GixRepo;
use gitcomet_core::agent::{
    Launcher, Mode, Reply, Request, Session, read_frame, write_frame, wsl_launcher,
};
use gitcomet_core::domain::{BlameSource, RepoStatus, UncommittedLineStats};
use gitcomet_core::services::{BlameLine, CancellationToken};
use std::path::{Component, Path};
use std::sync::{Mutex, mpsc};
use std::time::Duration;

/// Read-only endpoint for the out-of-process agent. The host holds the
/// operation lease around each RPC. Do not initialize a second set of
/// coordination files in the distribution or expose mutation methods.
pub struct AgentReader(GixRepo);

fn relative(path: &Path) -> bool {
    !path.as_os_str().is_empty() && path.components().all(|c| matches!(c, Component::Normal(_)))
}

impl AgentReader {
    pub fn open(root: &Path) -> gitcomet_core::services::Result<Self> {
        let root = root.canonicalize()?;
        let repo = crate::open::open_worktree_repo(&root)
            .map_err(|error| crate::open::map_open_error(error, "agent open", &root))?;
        let repo = GixRepo::new(root, repo.into_sync())?;
        repo.ensure_current()?;
        Ok(Self(repo))
    }

    pub fn execute(&self, request: Request) -> Reply {
        let repo = &self.0;
        if repo.require_working_tree().is_err() {
            return Reply::Unavailable;
        }
        let token = CancellationToken::new();
        let result = match request {
            Request::Stats(None) => repo.uncommitted_line_stats_impl(&token).map(Reply::Stats),
            Request::Stats(Some(entries)) if entries.iter().all(|e| relative(&e.path)) => repo
                .line_stats_for_entries_impl(&entries, &token)
                .map(Reply::Stats),
            Request::Blame(path, source) if relative(&path) => match source {
                BlameSource::Revision(rev) => repo.blame_file_impl(&path, rev.as_deref()),
                BlameSource::WorkingTree(area) => repo.blame_worktree_file_impl(&path, area),
            }
            .map(Reply::Blame),
            _ => return Reply::Unavailable,
        };
        // A separate native application could have replaced the repository.
        result
            .and_then(|reply| repo.ensure_current().map(|()| reply))
            .unwrap_or(Reply::Unavailable)
    }
}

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
    fn start(command: Launcher) -> Option<Self> {
        let (session, connection) = command.spawn().ok()?;
        let (requests, rx) = mpsc::channel::<Request>();
        let (tx, replies) = mpsc::channel();
        std::thread::Builder::new()
            .name("repo-agent-read".into())
            .spawn(move || {
                let Ok((mut input, mut output)) = connection.connect() else {
                    return;
                };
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
        // Never queue a refresh behind an expensive blame. A cancelled call
        // discards the whole stream so its late reply cannot be reused.
        let mut state = self.agent.0.try_lock().ok()?;
        if cancel.is_cancelled() || state.unavailable {
            return None;
        }
        let starting = state.worker.is_none();
        if starting {
            state.worker = Worker::start(wsl_launcher(&location, Mode::Read)?);
        } else if gitcomet_core::wsl::git_program(&location) != "git" {
            state.worker = None;
            return None;
        }
        let request = request()?;
        let result = state.worker.as_ref().and_then(|w| w.call(request, cancel));
        if result.is_none() {
            state.worker = None;
            // A missing or incompatible binary should cost one failed launch per open.
            // A previously healthy pipe can disappear on a WSL restart.
            // Let the next request attempt a fresh handshake once.
            state.unavailable = starting && !cancel.is_cancelled();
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

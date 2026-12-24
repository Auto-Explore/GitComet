use super::{GixRepo, operation_guards::relative};
use gitcomet_core::agent::{
    Launcher, Mode, Reply, Request, Session, read_reply, write_frame, wsl_launcher,
};
use gitcomet_core::domain::{BlameSource, RepoStatus, UncommittedLineStats};
use gitcomet_core::git_ops_trace::{self, GitOpTraceKind};
use gitcomet_core::services::{BlameLine, CancellationToken};
use std::path::Path;
use std::sync::{Mutex, mpsc};
use std::time::Duration;

/// Read-only endpoint for the out-of-process agent. The host holds the
/// operation lease around each RPC. Do not initialize a second set of
/// coordination files in the distribution or expose mutation methods.
pub struct AgentReader(GixRepo);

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
            Request::Blame(path, source) if relative(&path) => {
                let revision = match &source {
                    BlameSource::Revision(rev) => Some(rev.as_deref().unwrap_or("HEAD")),
                    BlameSource::WorkingTree(_) => None,
                };
                let path = repo.windows_joined_path(&path, revision).unwrap_or(path);
                match source {
                    BlameSource::Revision(rev) => repo.blame_file_impl(&path, rev.as_deref()),
                    BlameSource::WorkingTree(area) => repo.blame_worktree_file_impl(&path, area),
                }
                .map(Reply::Blame)
            }
            _ => return Reply::Unavailable,
        };
        // A separate native application could have replaced the repository.
        result
            .and_then(|reply| repo.ensure_current().map(|()| reply))
            .unwrap_or(Reply::Unavailable)
    }
}

/// Most tabs need one pipe. Open at most one more on contention so a
/// refresh during blame doesn't traverse the worktree over the share.
#[derive(Default)]
pub(super) struct Reader {
    primary: Mutex<State>,
    concurrent: Mutex<State>,
}

impl Reader {
    fn try_acquire(&self) -> Option<std::sync::MutexGuard<'_, State>> {
        match self.primary.try_lock() {
            Ok(state) => Some(state),
            Err(std::sync::TryLockError::WouldBlock) => self.concurrent.try_lock().ok(),
            Err(std::sync::TryLockError::Poisoned(_)) => None,
        }
    }
}

#[derive(Default)]
struct State {
    worker: Option<Worker>,
    unavailable: bool,
}

struct Worker {
    _session: Session,
    requests: mpsc::Sender<Request>,
    replies: mpsc::Receiver<Reply>,
    /// Set once the agent answered the handshake: a later timeout is a slow
    /// request, not a missing or incompatible binary.
    connected: std::sync::Arc<std::sync::atomic::AtomicBool>,
}

impl Worker {
    fn start(command: Launcher) -> Option<Self> {
        let (session, connection) = command.spawn().ok()?;
        let (requests, rx) = mpsc::channel::<Request>();
        let (tx, replies) = mpsc::channel();
        let connected = std::sync::Arc::new(std::sync::atomic::AtomicBool::new(false));
        let handshake = std::sync::Arc::clone(&connected);
        std::thread::Builder::new()
            .name("repo-agent-read".into())
            .spawn(move || {
                let Ok((mut input, mut output)) = connection.connect() else {
                    return;
                };
                handshake.store(true, std::sync::atomic::Ordering::Release);
                for request in rx {
                    if write_frame(&mut output, &request).is_err() {
                        break;
                    }
                    let Ok(reply) = read_reply(&mut input) else {
                        break;
                    };
                    if !request.accepts(&reply) || tx.send(reply).is_err() {
                        break;
                    }
                }
            })
            .ok()?;
        Some(Self {
            _session: session,
            requests,
            replies,
            connected,
        })
    }

    fn call(&self, request: Request, cancel: &CancellationToken) -> Option<Reply> {
        self.requests.send(request).ok()?;
        let deadline = gitcomet_core::process::Deadline::after(Duration::from_secs(30));
        while let Some(remaining) = deadline.remaining() {
            if cancel.is_cancelled() {
                break;
            }
            match self
                .replies
                .recv_timeout(remaining.min(Duration::from_millis(10)))
            {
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
        // Never queue a refresh behind an expensive blame. Only discard
        // the stream if the response was not fully consumed.
        let mut state = self.agent.try_acquire()?;
        if cancel.is_cancelled() || state.unavailable {
            return None;
        }
        let starting = state.worker.is_none();
        let launch = if starting {
            Some(wsl_launcher(&location, Mode::Read)?)
        } else if gitcomet_core::wsl::git_program(&location) != "git" {
            state.worker = None;
            return None;
        } else {
            None
        };
        let request = request()?;
        if cancel.is_cancelled() {
            return None;
        }
        // A cancelled or unrepresentable snapshot must not leave a worker
        // waiting indefinitely for its first handshake.
        if let Some(command) = launch {
            state.worker = Worker::start(command);
        }
        let result = state.worker.as_ref().and_then(|w| w.call(request, cancel));
        if result.is_none() {
            let connected = state
                .worker
                .as_ref()
                .is_some_and(|worker| worker.connected.load(std::sync::atomic::Ordering::Acquire));
            state.worker = None;
            // A missing or incompatible binary costs one failed launch per pipe.
            // A previously healthy pipe can disappear on a WSL restart, and
            // one that answered the handshake was only slow or refused the
            // request: let the next request attempt a fresh handshake once.
            state.unavailable = starting && !connected && !cancel.is_cancelled();
        }
        result
    }

    pub(super) fn agent_stats(
        &self,
        status: Option<&RepoStatus>,
        cancel: &CancellationToken,
    ) -> gitcomet_core::services::Result<Option<UncommittedLineStats>> {
        let request = || {
            let Some(status) = status else {
                return Some(Request::Stats(None));
            };
            let mut entries = Vec::with_capacity(status.unstaged.len());
            for entry in status.unstaged.iter() {
                if entries.len().is_multiple_of(256) && cancel.is_cancelled() {
                    return None;
                }
                // Routed status already contains Git's repository-relative
                // names. A backslash here is part of a Linux filename.
                entry.path.to_str()?;
                entries.push(entry.clone());
            }
            Some(Request::Stats(Some(entries)))
        };
        Ok(
            match finish_reply(self.agent_request(request, cancel), cancel)? {
                Some(Reply::Stats(stats)) => Some(stats),
                _ => None,
            },
        )
    }

    /// Blames `source` through the agent when one serves this repository, and
    /// locally otherwise. The caller holds the operation lease.
    pub(super) fn blame_source_impl(
        &self,
        path: &Path,
        source: &BlameSource,
        cancellation: &CancellationToken,
    ) -> gitcomet_core::services::Result<Vec<BlameLine>> {
        let combined;
        let cancel = if let Some(op) = gitcomet_core::git_operation::current() {
            combined = op.cancellation().clone().with_parent(cancellation.clone());
            &combined
        } else {
            cancellation
        };
        cancel.check_cancelled()?;
        let _scope = git_ops_trace::scope(GitOpTraceKind::Blame);
        if let Some(lines) = self.agent_blame(path, source, cancel)? {
            return Ok(lines);
        }
        let result = match source {
            BlameSource::Revision(rev) => self.blame_file_impl(path, rev.as_deref()),
            BlameSource::WorkingTree(area) => self.blame_worktree_file_impl(path, *area),
        };
        cancel.check_cancelled()?;
        result
    }

    fn agent_blame(
        &self,
        path: &Path,
        source: &BlameSource,
        cancel: &CancellationToken,
    ) -> gitcomet_core::services::Result<Option<Vec<BlameLine>>> {
        // As with status, preserve Git's exact repository-relative name.
        // Rewriting a literal backslash can blame a different tracked file.
        let request = || Some(Request::Blame(path.to_str()?.into(), source.clone()));
        Ok(
            match finish_reply(self.agent_request(request, cancel), cancel)? {
                Some(Reply::Blame(lines)) => Some(lines),
                _ => None,
            },
        )
    }
}

fn finish_reply(
    reply: Option<Reply>,
    cancel: &CancellationToken,
) -> gitcomet_core::services::Result<Option<Reply>> {
    // Cancellation may arrive while recv_timeout is waiting, including
    // just before a successful response or a request for local fallback.
    cancel.check_cancelled()?;
    Ok(reply)
}

#[cfg(test)]
mod tests {
    use super::{CancellationToken, Reader, Reply, finish_reply};

    #[test]
    fn overlapping_reads_have_two_independent_bounded_slots() {
        let reader = Reader::default();
        let mut first = reader.try_acquire().unwrap();
        let second = reader.try_acquire().unwrap();
        assert!(reader.try_acquire().is_none());
        first.unavailable = true;
        assert!(!second.unavailable);
        drop(first);
        assert!(reader.try_acquire().unwrap().unavailable);
    }

    #[test]
    fn cancelled_reads_never_publish_or_start_fallback() {
        let parent = CancellationToken::new();
        let token = CancellationToken::new().with_parent(parent.clone());
        let ready = || Some(Reply::Stats(Default::default()));
        assert!(finish_reply(ready(), &token).unwrap().is_some());
        assert!(finish_reply(None, &token).unwrap().is_none());
        parent.cancel();
        for result in [
            ready(),
            Some(Reply::Blame(vec![])),
            Some(Reply::Unavailable),
            None,
        ] {
            assert!(finish_reply(result, &token).is_err());
        }
    }
}

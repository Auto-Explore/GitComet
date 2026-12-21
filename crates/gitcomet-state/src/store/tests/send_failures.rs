use super::*;
use std::path::{Path, PathBuf};
use std::sync::{
    Arc, Barrier, Condvar, LazyLock, Mutex, MutexGuard, RwLock,
    atomic::{AtomicBool, Ordering},
    mpsc,
};
use std::time::{Duration, Instant};

static SEND_FAILURE_COUNTER_TEST_LOCK: LazyLock<Mutex<()>> = LazyLock::new(|| Mutex::new(()));
const STORE_WAIT_TIMEOUT: Duration = Duration::from_secs(10);

fn send_failure_counter_test_lock() -> MutexGuard<'static, ()> {
    SEND_FAILURE_COUNTER_TEST_LOCK
        .lock()
        .unwrap_or_else(|e| e.into_inner())
}

fn store_event_failure_count() -> u64 {
    super::send_diagnostics::send_failure_count(
        super::send_diagnostics::SendFailureKind::StoreEvent,
    )
}

fn wait_for_store_snapshot(
    store: &AppStore,
    event_rx: &smol::channel::Receiver<StoreEvent>,
    label: &str,
    predicate: impl Fn(&AppState) -> bool,
) -> Arc<AppState> {
    let deadline = Instant::now() + STORE_WAIT_TIMEOUT;
    loop {
        let snapshot = store.snapshot();
        if predicate(&snapshot) {
            return snapshot;
        }
        assert!(Instant::now() < deadline, "timed out waiting for {label}");
        let _ = event_rx.try_recv();
        std::thread::sleep(Duration::from_millis(10));
    }
}

struct ReadyOpenRepo {
    spec: RepoSpec,
    tag_blocker: Option<Arc<BlockingTagLoad>>,
}

impl ReadyOpenRepo {
    fn new(workdir: PathBuf) -> Self {
        Self {
            spec: RepoSpec { workdir },
            tag_blocker: None,
        }
    }

    fn with_blocking_tags(workdir: PathBuf, tag_blocker: Arc<BlockingTagLoad>) -> Self {
        Self {
            spec: RepoSpec { workdir },
            tag_blocker: Some(tag_blocker),
        }
    }
}

impl GitRepository for ReadyOpenRepo {
    fn spec(&self) -> &RepoSpec {
        &self.spec
    }

    fn log_head_page(
        &self,
        _limit: usize,
        _cursor: Option<&LogCursor>,
        cancellation: &gitcomet_core::services::CancellationToken,
    ) -> Result<std::sync::Arc<LogPage>> {
        cancellation.check_cancelled()?;
        let result: Result<std::sync::Arc<LogPage>> = {
            Ok(std::sync::Arc::new(LogPage {
                commits: Vec::new(),
                next_cursor: None,
            }))
        };
        let result = result?;
        cancellation.check_cancelled()?;
        Ok(result)
    }

    fn commit_details(&self, id: &CommitId) -> Result<CommitDetails> {
        Ok(CommitDetails {
            id: id.clone(),
            message: String::new(),
            author_name: String::new(),
            author_email: String::new(),
            authored_at_unix: 0,
            committed_at: String::new(),
            committed_at_unix: 0,
            parent_ids: Vec::new(),
            files: Vec::new(),
        })
    }

    fn reflog_head(&self, _limit: usize) -> Result<Vec<ReflogEntry>> {
        Ok(Vec::new())
    }

    fn current_branch(
        &self,
        cancellation: &gitcomet_core::services::CancellationToken,
    ) -> Result<String> {
        cancellation.check_cancelled()?;
        let result: Result<String> = { Ok("main".to_string()) };
        let result = result?;
        cancellation.check_cancelled()?;
        Ok(result)
    }

    fn list_branches(
        &self,
        cancellation: &gitcomet_core::services::CancellationToken,
    ) -> Result<Vec<Branch>> {
        cancellation.check_cancelled()?;
        let result: Result<Vec<Branch>> = { Ok(Vec::new()) };
        let result = result?;
        cancellation.check_cancelled()?;
        Ok(result)
    }

    fn list_tags(
        &self,
        _cancellation: &CancellationToken,
    ) -> Result<Vec<gitcomet_core::domain::Tag>> {
        if let Some(tag_blocker) = &self.tag_blocker {
            tag_blocker.wait();
        }
        Ok(Vec::new())
    }

    fn list_remotes(
        &self,
        cancellation: &gitcomet_core::services::CancellationToken,
    ) -> Result<Vec<Remote>> {
        cancellation.check_cancelled()?;
        let result: Result<Vec<Remote>> = { Ok(Vec::new()) };
        let result = result?;
        cancellation.check_cancelled()?;
        Ok(result)
    }

    fn list_remote_branches(
        &self,
        cancellation: &gitcomet_core::services::CancellationToken,
    ) -> Result<Vec<RemoteBranch>> {
        cancellation.check_cancelled()?;
        let result: Result<Vec<RemoteBranch>> = { Ok(Vec::new()) };
        let result = result?;
        cancellation.check_cancelled()?;
        Ok(result)
    }

    fn status(
        &self,
        cancellation: &gitcomet_core::services::CancellationToken,
    ) -> Result<RepoStatus> {
        cancellation.check_cancelled()?;
        let result: Result<RepoStatus> = { Ok(RepoStatus::default()) };
        let result = result?;
        cancellation.check_cancelled()?;
        Ok(result)
    }

    fn diff_unified(&self, _target: &DiffTarget) -> Result<String> {
        Ok(String::new())
    }

    fn create_branch(&self, _name: &str, _target: &CommitId) -> Result<()> {
        Ok(())
    }
    fn delete_branch(&self, _name: &str) -> Result<()> {
        Ok(())
    }
    fn checkout_branch(&self, _name: &str) -> Result<()> {
        Ok(())
    }
    fn checkout_commit(&self, _id: &CommitId) -> Result<()> {
        Ok(())
    }
    fn stash_create(&self, _message: &str, _include_untracked: bool) -> Result<()> {
        Ok(())
    }
    fn stash_list(
        &self,
        cancellation: &gitcomet_core::services::CancellationToken,
    ) -> Result<Vec<StashEntry>> {
        cancellation.check_cancelled()?;
        let result: Result<Vec<StashEntry>> = { Ok(Vec::new()) };
        let result = result?;
        cancellation.check_cancelled()?;
        Ok(result)
    }
    fn stash_apply(&self, _commit: &CommitId) -> Result<()> {
        Ok(())
    }
    fn stash_drop(&self, _index: usize) -> Result<()> {
        Ok(())
    }
    fn stage(&self, _paths: &[&Path]) -> Result<()> {
        Ok(())
    }
    fn unstage(&self, _paths: &[&Path]) -> Result<()> {
        Ok(())
    }
    fn commit_with_outcome(
        &self,
        _message: &str,
    ) -> Result<gitcomet_core::services::CommitOperationOutcome> {
        Ok(gitcomet_core::services::CommitOperationOutcome::default())
    }
    fn fetch_all(&self, _prune: bool) -> Result<gitcomet_core::services::CommandOutput> {
        let result: Result<()> = { Ok(()) };
        result.map(|()| gitcomet_core::services::CommandOutput::empty_success("git fetch --all"))
    }
    fn pull(
        &self,
        _mode: PullMode,
        _scope: gitcomet_core::services::PullFetchScope,
    ) -> Result<gitcomet_core::services::CommandOutput> {
        let result: Result<()> = { Ok(()) };
        result.map(|()| gitcomet_core::services::CommandOutput::empty_success("git pull"))
    }
    fn push_with_output(&self) -> Result<CommandOutput> {
        Ok(CommandOutput::empty_success("git push"))
    }
    fn discard_worktree_changes_with_submodules(
        &self,
        _paths: &[&Path],
        _policy: gitcomet_core::submodule_checkout::SubmoduleCheckoutPolicy,
        _target: gitcomet_core::submodule_checkout::DiscardTarget,
    ) -> Result<gitcomet_core::submodule_checkout::SubmoduleCheckoutReport> {
        Ok(Default::default())
    }
}

struct BlockingTagLoad {
    started_tx: mpsc::Sender<()>,
    release: Arc<(Mutex<bool>, Condvar)>,
}

impl BlockingTagLoad {
    fn wait(&self) {
        let _ = self.started_tx.send(());
        let (lock, condvar) = &*self.release;
        let mut released = lock.lock().unwrap_or_else(|e| e.into_inner());
        while !*released {
            released = condvar.wait(released).unwrap_or_else(|e| e.into_inner());
        }
    }
}

struct BlockingOpenBackend {
    started_tx: mpsc::Sender<()>,
    release_rx: Mutex<mpsc::Receiver<()>>,
}

impl GitBackend for BlockingOpenBackend {
    fn open(&self, _path: &Path) -> std::result::Result<Arc<dyn GitRepository>, Error> {
        let _ = self.started_tx.send(());
        let _ = self
            .release_rx
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .recv_timeout(Duration::from_secs(60));
        Err(Error::new(ErrorKind::Unsupported("blocking open released")))
    }
}

struct SelectiveBlockingOpenBackend {
    started_tx: mpsc::Sender<(PathBuf, CancellationToken)>,
    allow_cancellation: Arc<AtomicBool>,
    release: Arc<(Mutex<bool>, Condvar)>,
}

impl SelectiveBlockingOpenBackend {
    fn should_block(path: &Path) -> bool {
        path.file_name()
            .and_then(|name| name.to_str())
            .is_some_and(|name| name.starts_with("blocked-"))
    }
}

impl GitBackend for SelectiveBlockingOpenBackend {
    fn open(&self, path: &Path) -> std::result::Result<Arc<dyn GitRepository>, Error> {
        self.open_cancellable(path, &CancellationToken::new())
    }

    fn open_cancellable(
        &self,
        path: &Path,
        cancellation: &CancellationToken,
    ) -> std::result::Result<Arc<dyn GitRepository>, Error> {
        cancellation.check_cancelled()?;
        let workdir = path.to_path_buf();
        let _ = self
            .started_tx
            .send((workdir.clone(), cancellation.clone()));
        if Self::should_block(&workdir) {
            let (lock, condvar) = &*self.release;
            let mut released = lock.lock().unwrap_or_else(|e| e.into_inner());
            while !*released {
                // Hold every worker until the test has saturated the pool and
                // queued the next open, even if an earlier tab is cancelled.
                if self.allow_cancellation.load(Ordering::Acquire) {
                    cancellation.check_cancelled()?;
                }
                let (next_released, _) = condvar
                    .wait_timeout(released, Duration::from_millis(10))
                    .unwrap_or_else(|e| e.into_inner());
                released = next_released;
            }
        }
        cancellation.check_cancelled()?;
        Ok(Arc::new(ReadyOpenRepo::new(workdir)))
    }
}

struct BlockingTagsBackend {
    opened_tx: mpsc::Sender<PathBuf>,
    tag_blocker: Arc<BlockingTagLoad>,
}

impl GitBackend for BlockingTagsBackend {
    fn open(&self, path: &Path) -> std::result::Result<Arc<dyn GitRepository>, Error> {
        let workdir = path.to_path_buf();
        let _ = self.opened_tx.send(workdir.clone());
        Ok(Arc::new(ReadyOpenRepo::with_blocking_tags(
            workdir,
            Arc::clone(&self.tag_blocker),
        )))
    }
}

struct BlockingOpenReleaseGuard {
    release: Arc<(Mutex<bool>, Condvar)>,
}

impl Drop for BlockingOpenReleaseGuard {
    fn drop(&mut self) {
        let (lock, condvar) = &*self.release;
        let mut released = lock.lock().unwrap_or_else(|e| e.into_inner());
        *released = true;
        condvar.notify_all();
    }
}

struct BlockingDiffRepo {
    spec: RepoSpec,
    started_tx: mpsc::Sender<&'static str>,
    release: Arc<(Mutex<bool>, Condvar)>,
}

impl BlockingDiffRepo {
    fn wait_for_release(&self, name: &'static str) {
        let _ = self.started_tx.send(name);
        let (lock, condvar) = &*self.release;
        let mut released = lock.lock().unwrap_or_else(|e| e.into_inner());
        while !*released {
            released = condvar.wait(released).unwrap_or_else(|e| e.into_inner());
        }
    }
}

impl GitRepository for BlockingDiffRepo {
    fn spec(&self) -> &RepoSpec {
        &self.spec
    }

    fn log_head_page(
        &self,
        _limit: usize,
        _cursor: Option<&LogCursor>,
        cancellation: &gitcomet_core::services::CancellationToken,
    ) -> Result<std::sync::Arc<LogPage>> {
        cancellation.check_cancelled()?;
        let result: Result<std::sync::Arc<LogPage>> = {
            Ok(std::sync::Arc::new(LogPage {
                commits: Vec::new(),
                next_cursor: None,
            }))
        };
        let result = result?;
        cancellation.check_cancelled()?;
        Ok(result)
    }

    fn commit_details(&self, id: &CommitId) -> Result<CommitDetails> {
        Ok(CommitDetails {
            id: id.clone(),
            message: String::new(),
            author_name: String::new(),
            author_email: String::new(),
            authored_at_unix: 0,
            committed_at: String::new(),
            committed_at_unix: 0,
            parent_ids: Vec::new(),
            files: Vec::new(),
        })
    }

    fn reflog_head(&self, _limit: usize) -> Result<Vec<ReflogEntry>> {
        Ok(Vec::new())
    }

    fn current_branch(
        &self,
        cancellation: &gitcomet_core::services::CancellationToken,
    ) -> Result<String> {
        cancellation.check_cancelled()?;
        let result: Result<String> = { Ok("main".to_string()) };
        let result = result?;
        cancellation.check_cancelled()?;
        Ok(result)
    }

    fn list_branches(
        &self,
        cancellation: &gitcomet_core::services::CancellationToken,
    ) -> Result<Vec<Branch>> {
        cancellation.check_cancelled()?;
        let result: Result<Vec<Branch>> = { Ok(Vec::new()) };
        let result = result?;
        cancellation.check_cancelled()?;
        Ok(result)
    }

    fn list_remotes(
        &self,
        cancellation: &gitcomet_core::services::CancellationToken,
    ) -> Result<Vec<Remote>> {
        cancellation.check_cancelled()?;
        let result: Result<Vec<Remote>> = { Ok(Vec::new()) };
        let result = result?;
        cancellation.check_cancelled()?;
        Ok(result)
    }

    fn list_remote_branches(
        &self,
        cancellation: &gitcomet_core::services::CancellationToken,
    ) -> Result<Vec<RemoteBranch>> {
        cancellation.check_cancelled()?;
        let result: Result<Vec<RemoteBranch>> = { Ok(Vec::new()) };
        let result = result?;
        cancellation.check_cancelled()?;
        Ok(result)
    }

    fn status(
        &self,
        cancellation: &gitcomet_core::services::CancellationToken,
    ) -> Result<RepoStatus> {
        cancellation.check_cancelled()?;
        let result: Result<RepoStatus> = { Ok(RepoStatus::default()) };
        let result = result?;
        cancellation.check_cancelled()?;
        Ok(result)
    }

    fn diff_unified(&self, _target: &DiffTarget) -> Result<String> {
        self.wait_for_release("diff_unified");
        Ok("diff --git a/tracked.txt b/tracked.txt\n--- a/tracked.txt\n+++ b/tracked.txt\n@@ -1 +1 @@\n-old\n+new\n".to_string())
    }

    fn diff_file_text(
        &self,
        _target: &DiffTarget,
        _encoding: Option<gitcomet_core::text_format::TextEncoding>,
        cancellation: &gitcomet_core::services::CancellationToken,
    ) -> Result<Option<gitcomet_core::domain::FileDiffText>> {
        cancellation.check_cancelled()?;
        let result: Result<Option<gitcomet_core::domain::FileDiffText>> = {
            self.wait_for_release("diff_file_text");
            Ok(Some(gitcomet_core::domain::FileDiffText::new(
                PathBuf::from("tracked.txt"),
                Some("old\n".to_string()),
                Some("new\n".to_string()),
            )))
        };
        let result = result?;
        cancellation.check_cancelled()?;
        Ok(result)
    }

    fn create_branch(&self, _name: &str, _target: &CommitId) -> Result<()> {
        Ok(())
    }
    fn delete_branch(&self, _name: &str) -> Result<()> {
        Ok(())
    }
    fn checkout_branch(&self, _name: &str) -> Result<()> {
        Ok(())
    }
    fn checkout_commit(&self, _id: &CommitId) -> Result<()> {
        Ok(())
    }
    fn stash_create(&self, _message: &str, _include_untracked: bool) -> Result<()> {
        Ok(())
    }
    fn stash_list(
        &self,
        cancellation: &gitcomet_core::services::CancellationToken,
    ) -> Result<Vec<StashEntry>> {
        cancellation.check_cancelled()?;
        let result: Result<Vec<StashEntry>> = { Ok(Vec::new()) };
        let result = result?;
        cancellation.check_cancelled()?;
        Ok(result)
    }
    fn stash_apply(&self, _commit: &CommitId) -> Result<()> {
        Ok(())
    }
    fn stash_drop(&self, _index: usize) -> Result<()> {
        Ok(())
    }
    fn stage(&self, _paths: &[&Path]) -> Result<()> {
        Ok(())
    }
    fn unstage(&self, _paths: &[&Path]) -> Result<()> {
        Ok(())
    }
    fn commit_with_outcome(
        &self,
        _message: &str,
    ) -> Result<gitcomet_core::services::CommitOperationOutcome> {
        Ok(gitcomet_core::services::CommitOperationOutcome::default())
    }
    fn fetch_all(&self, _prune: bool) -> Result<gitcomet_core::services::CommandOutput> {
        let result: Result<()> = { Ok(()) };
        result.map(|()| gitcomet_core::services::CommandOutput::empty_success("git fetch --all"))
    }
    fn pull(
        &self,
        _mode: PullMode,
        _scope: gitcomet_core::services::PullFetchScope,
    ) -> Result<gitcomet_core::services::CommandOutput> {
        let result: Result<()> = { Ok(()) };
        result.map(|()| gitcomet_core::services::CommandOutput::empty_success("git pull"))
    }
    fn push_with_output(&self) -> Result<CommandOutput> {
        Ok(CommandOutput::empty_success("git push"))
    }
    fn discard_worktree_changes_with_submodules(
        &self,
        _paths: &[&Path],
        _policy: gitcomet_core::submodule_checkout::SubmoduleCheckoutPolicy,
        _target: gitcomet_core::submodule_checkout::DiscardTarget,
    ) -> Result<gitcomet_core::submodule_checkout::SubmoduleCheckoutReport> {
        Ok(Default::default())
    }
}

#[test]
fn dispatch_increments_failure_counter_when_channel_is_disconnected() {
    let _guard = send_failure_counter_test_lock();
    let before = super::send_diagnostics::send_failure_count(
        super::send_diagnostics::SendFailureKind::StoreDispatch,
    );

    let (command_tx, command_rx) = mpsc::channel::<super::worker_channel::StoreWorkerCommand>();
    drop(command_rx);
    let msg_tx = super::worker_channel::StoreWorkerSender::new(
        command_tx,
        Arc::new(std::sync::atomic::AtomicBool::new(true)),
        super::worker_channel::StoreInstanceId::next(),
        crate::store::repository_preferences::PreferenceHub::new(None),
        crate::store::auto_fetch::AutoFetchCoordinator::new(),
        crate::store::isolated_filesystem(),
    );

    let store = AppStore {
        commit_identity: Arc::new(RwLock::new(None)),
        backend: Arc::new(FailingBackend),
        state: Arc::new(RwLock::new(Arc::new(AppState::test_default()))),
        publication: Default::default(),
        msg_tx: msg_tx.clone(),
        public_lifetime: Arc::new(StorePublicLifetime::new(msg_tx)),
    };

    store.dispatch(Msg::OpenRepo(PathBuf::from("/tmp/repo")));

    let after = super::send_diagnostics::send_failure_count(
        super::send_diagnostics::SendFailureKind::StoreDispatch,
    );
    assert!(after > before);
}

#[test]
fn concurrent_last_app_store_drops_shutdown_worker_once() {
    let (command_tx, command_rx) = mpsc::channel::<super::worker_channel::StoreWorkerCommand>();
    let alive = Arc::new(AtomicBool::new(true));
    let msg_tx = super::worker_channel::StoreWorkerSender::new(
        command_tx,
        Arc::clone(&alive),
        super::worker_channel::StoreInstanceId::next(),
        crate::store::repository_preferences::PreferenceHub::new(None),
        crate::store::auto_fetch::AutoFetchCoordinator::new(),
        crate::store::isolated_filesystem(),
    );
    let store = AppStore {
        commit_identity: Arc::new(RwLock::new(None)),
        backend: Arc::new(FailingBackend),
        state: Arc::new(RwLock::new(Arc::new(AppState::test_default()))),
        publication: Default::default(),
        msg_tx: msg_tx.clone(),
        public_lifetime: Arc::new(StorePublicLifetime::new(msg_tx)),
    };
    let store_a = store.clone();
    let store_b = store.clone();
    drop(store);

    let barrier = Arc::new(Barrier::new(3));
    let thread_a_barrier = Arc::clone(&barrier);
    let thread_a = std::thread::spawn(move || {
        thread_a_barrier.wait();
        drop(store_a);
    });
    let thread_b_barrier = Arc::clone(&barrier);
    let thread_b = std::thread::spawn(move || {
        thread_b_barrier.wait();
        drop(store_b);
    });

    barrier.wait();
    thread_a.join().expect("first store drop thread panicked");
    thread_b.join().expect("second store drop thread panicked");

    match command_rx
        .recv_timeout(Duration::from_secs(30))
        .expect("expected final AppStore drop to send worker shutdown")
    {
        super::worker_channel::StoreWorkerCommand::Shutdown => {}
        super::worker_channel::StoreWorkerCommand::ForgetRecent(_)
        | super::worker_channel::StoreWorkerCommand::Barrier(_)
        | super::worker_channel::StoreWorkerCommand::PauseForTest { .. }
        | super::worker_channel::StoreWorkerCommand::RepoMonitorBarrierForTest { .. } => {
            panic!("expected shutdown command, got worker barrier")
        }
        super::worker_channel::StoreWorkerCommand::Repository { .. } => {
            panic!("expected shutdown command, got repository read")
        }
        super::worker_channel::StoreWorkerCommand::ActivationRefresh(_) => {
            panic!("expected shutdown command, got checked repository activation")
        }
        super::worker_channel::StoreWorkerCommand::Msg(_)
        | super::worker_channel::StoreWorkerCommand::Input { .. }
        | super::worker_channel::StoreWorkerCommand::NavigationReply { .. }
        | super::worker_channel::StoreWorkerCommand::WatchCoverage { .. }
        | super::worker_channel::StoreWorkerCommand::SetAutoFetchAllowed(_)
        | super::worker_channel::StoreWorkerCommand::Traced(..) => {
            panic!("expected shutdown command, got message command")
        }
        #[cfg(any(test, feature = "test-support"))]
        super::worker_channel::StoreWorkerCommand::InsertRepoForTest { .. } => {
            panic!("expected shutdown command, got test repo insertion command")
        }
        #[cfg(any(test, feature = "test-support"))]
        super::worker_channel::StoreWorkerCommand::DisableRepoMonitorsForTest => {
            panic!("expected shutdown command, got test monitor switch command")
        }
    }
    assert!(
        !alive.load(Ordering::Acquire),
        "expected final AppStore drop to close the store worker sender"
    );
}

#[test]
fn executor_increments_failure_counter_when_worker_queue_disconnects() {
    let _guard = send_failure_counter_test_lock();
    let before = super::send_diagnostics::send_failure_count(
        super::send_diagnostics::SendFailureKind::ExecutorQueue,
    );

    // A pool with no workers drops the shared receiver as soon as `new` returns,
    // so the very first send observes a disconnected queue. This used to be
    // provoked by panicking a task to kill its worker, which no longer works —
    // `worker_loop` catches the unwind and keeps the thread serving, covered by
    // `executor::tests::worker_keeps_serving_tasks_after_one_panics`. Going
    // through an empty pool also removes the sleep-and-retry race this test
    // needed when it depended on a panic landing first.
    let executor = super::executor::TaskExecutor::new(0);
    executor.spawn(|| {});

    let after = super::send_diagnostics::send_failure_count(
        super::send_diagnostics::SendFailureKind::ExecutorQueue,
    );
    assert!(
        after > before,
        "expected executor queue send failure count to increase"
    );
}

#[test]
fn effect_message_send_increments_failure_counter_when_disconnected() {
    let _guard = send_failure_counter_test_lock();
    let before = super::send_diagnostics::send_failure_count(
        super::send_diagnostics::SendFailureKind::EffectMessage,
    );

    let (msg_tx, msg_rx) = mpsc::channel::<Msg>();
    drop(msg_rx);

    super::send_diagnostics::send_or_log(
        &msg_tx,
        Msg::RefreshBranches { repo_id: RepoId(1) },
        super::send_diagnostics::SendFailureKind::EffectMessage,
        "test effect pipeline send",
    );

    let after = super::send_diagnostics::send_failure_count(
        super::send_diagnostics::SendFailureKind::EffectMessage,
    );
    assert!(after > before);
}

#[test]
fn store_event_send_increments_failure_counter_when_receiver_closed() {
    let _guard = send_failure_counter_test_lock();
    let before = store_event_failure_count();

    let (event_tx, event_rx) = smol::channel::bounded::<StoreEvent>(1);
    drop(event_rx);

    let (msg_tx, _msg_rx) = mpsc::channel::<Msg>();
    super::send_diagnostics::try_send_state_changed_or_log(
        &event_tx,
        "test state event send",
        &super::worker_channel::StoreWorkerSender::for_test_msg_sender(msg_tx),
    );

    let after = store_event_failure_count();
    assert!(after > before);
}

#[test]
fn closed_receiver_while_store_is_alive_increments_store_event_failure_counter() {
    let backend: Arc<dyn GitBackend> = Arc::new(FailingBackend);
    let (store, event_rx) = AppStore::new_test(backend);
    drop(event_rx);

    store.dispatch(Msg::ReportError {
        repo_id: None,
        message: "probe".to_string(),
    });

    store.barrier_for_test().recv().unwrap();
    assert!(
        store
            .msg_tx
            .test_tasks
            .event_failures
            .load(Ordering::Relaxed)
            > 0
    );
}

#[test]
fn dropping_receiver_then_last_store_suppresses_late_open_result_store_event_failures() {
    let (started_tx, started_rx) = mpsc::channel::<()>();
    let (release_tx, release_rx) = mpsc::channel::<()>();
    let backend: Arc<dyn GitBackend> = Arc::new(BlockingOpenBackend {
        started_tx,
        release_rx: Mutex::new(release_rx),
    });
    let (store, event_rx) = AppStore::new_test(backend);
    let tasks = Arc::clone(&store.msg_tx.test_tasks);
    let done = tasks.completion();

    store.dispatch(Msg::OpenRepo(PathBuf::from("/tmp/gitcomet-blocking-open")));
    started_rx
        .recv_timeout(Duration::from_secs(30))
        .expect("open effect did not start");
    // Let the worker finish the passes that notify before the receiver goes.
    store
        .barrier_for_test()
        .recv_timeout(Duration::from_secs(30))
        .expect("store worker barrier");

    drop(event_rx);
    drop(store);
    let _ = release_tx.send(());
    done.recv().unwrap();
    assert_eq!(tasks.event_failures.load(Ordering::Relaxed), 0);
}

#[test]
fn switching_away_from_saturated_open_repos_does_not_block_next_open() {
    let temp = tempfile::tempdir().expect("create tempdir for open cancellation test");
    let repo_a = temp.path().join("repo-a");
    let repo_c = temp.path().join("repo-c");
    let blocked_count = super::executor::repo_load_worker_threads();
    let blocked_paths: Vec<PathBuf> = (0..blocked_count)
        .map(|ix| temp.path().join(format!("blocked-{ix}")))
        .collect();
    for path in [&repo_a, &repo_c].into_iter().chain(&blocked_paths) {
        std::fs::create_dir_all(path).expect("create mock repo directory");
    }
    let expected_repo_c = canonicalize_or_original(repo_c.clone());

    let (started_tx, started_rx) = mpsc::channel::<(PathBuf, CancellationToken)>();
    let allow_cancellation = Arc::new(AtomicBool::new(false));
    let release = Arc::new((Mutex::new(false), Condvar::new()));
    let _release_guard = BlockingOpenReleaseGuard {
        release: Arc::clone(&release),
    };
    let backend: Arc<dyn GitBackend> = Arc::new(SelectiveBlockingOpenBackend {
        started_tx,
        allow_cancellation: Arc::clone(&allow_cancellation),
        release: Arc::clone(&release),
    });
    let (store, event_rx) = AppStore::new_test(backend);
    // Native watcher startup and refreshes are unrelated to executor cancellation.
    store.disable_repo_monitors_for_test();

    store.dispatch(Msg::OpenRepo(repo_a));
    started_rx
        .recv_timeout(STORE_WAIT_TIMEOUT)
        .expect("initial repo open did not start");
    wait_for_store_snapshot(&store, &event_rx, "repo A to open", |state| {
        state
            .repos
            .iter()
            .any(|repo| repo.id == RepoId(1) && matches!(repo.open, Loadable::Ready(())))
    });

    let mut cancellations = Vec::with_capacity(blocked_count);
    for path in &blocked_paths {
        store.dispatch(Msg::OpenRepo(path.clone()));
        let (started, cancellation) = started_rx
            .recv_timeout(STORE_WAIT_TIMEOUT)
            .expect("blocked repo open did not start");
        assert_eq!(started, canonicalize_or_original(path.clone()));
        cancellations.push(cancellation);
    }

    store.dispatch(Msg::SetActiveRepo { repo_id: RepoId(1) });
    // Published state precedes effect dispatch. The barrier also waits for the
    // cancellation effects, while the mock still occupies every repo-load worker.
    store
        .barrier_for_test()
        .recv_timeout(STORE_WAIT_TIMEOUT)
        .expect("switching repos was blocked by the saturated repo-load pool");
    assert_eq!(store.snapshot().active_repo, Some(RepoId(1)));
    assert!(
        cancellations.iter().all(CancellationToken::is_cancelled),
        "switching away must cancel every blocked repo open"
    );

    store.dispatch(Msg::OpenRepo(repo_c));
    store
        .barrier_for_test()
        .recv_timeout(STORE_WAIT_TIMEOUT)
        .expect("queueing the next open was blocked by the saturated repo-load pool");
    // Only cancellation may free the workers: the release guard remains armed
    // for panic cleanup. The timeout is a deadlock guard, not a latency assertion.
    allow_cancellation.store(true, Ordering::Release);
    release.1.notify_all();
    let (started, _) = started_rx
        .recv_timeout(STORE_WAIT_TIMEOUT)
        .expect("next repo open was blocked behind cancelled opening repos");
    assert_eq!(started, expected_repo_c);
    wait_for_store_snapshot(&store, &event_rx, "repo C to open", |state| {
        state.repos.iter().any(|repo| {
            repo.spec.workdir == expected_repo_c && matches!(repo.open, Loadable::Ready(()))
        })
    });
    store
        .shutdown_for_test()
        .recv_timeout(STORE_WAIT_TIMEOUT)
        .expect("store tasks did not stop after the cancelled opens");
}

#[test]
fn switching_and_closing_tabs_do_not_wait_for_blocked_tag_loading() {
    let temp = tempfile::tempdir().expect("create tempdir for tag cancellation test");
    let repo_a = temp.path().join("repo-a");
    let repo_b = temp.path().join("repo-b");
    std::fs::create_dir_all(&repo_a).expect("create repo-a");
    std::fs::create_dir_all(&repo_b).expect("create repo-b");
    let expected_repo_a = canonicalize_or_original(repo_a.clone());
    let expected_repo_b = canonicalize_or_original(repo_b.clone());

    let (tag_started_tx, tag_started_rx) = mpsc::channel::<()>();
    let release = Arc::new((Mutex::new(false), Condvar::new()));
    let _release_guard = BlockingOpenReleaseGuard {
        release: Arc::clone(&release),
    };
    let tag_blocker = Arc::new(BlockingTagLoad {
        started_tx: tag_started_tx,
        release: Arc::clone(&release),
    });
    let (opened_tx, opened_rx) = mpsc::channel::<PathBuf>();
    let backend: Arc<dyn GitBackend> = Arc::new(BlockingTagsBackend {
        opened_tx,
        tag_blocker,
    });
    let (store, event_rx) = AppStore::new_test(backend);

    store.dispatch(Msg::RestoreSession {
        open_repos: vec![repo_a, repo_b],
        active_repo: Some(expected_repo_a.clone()),
    });
    opened_rx
        .recv_timeout(Duration::from_secs(30))
        .expect("active repo open did not start");
    tag_started_rx
        .recv_timeout(Duration::from_secs(30))
        .expect("tag load did not start");
    wait_for_store_snapshot(&store, &event_rx, "restored tabs", |state| {
        state.repos.len() == 2
            && state
                .repos
                .iter()
                .any(|repo| repo.spec.workdir == expected_repo_b)
    });

    store.dispatch(Msg::SetActiveRepo { repo_id: RepoId(2) });
    wait_for_store_snapshot(&store, &event_rx, "repo B to become active", |state| {
        state.active_repo == Some(RepoId(2))
    });

    store.dispatch(Msg::CloseRepo { repo_id: RepoId(2) });
    wait_for_store_snapshot(
        &store,
        &event_rx,
        "repo B to close before tag load releases",
        |state| {
            state.active_repo == Some(RepoId(1))
                && state.repos.len() == 1
                && state
                    .repos
                    .iter()
                    .all(|repo| repo.spec.workdir == expected_repo_a)
        },
    );
}

#[test]
fn selected_diff_results_after_store_drop_do_not_emit_store_event_failures() {
    let backend: Arc<dyn GitBackend> = Arc::new(FailingBackend);
    let (store, event_rx) = AppStore::new_test(backend);
    let tasks = Arc::clone(&store.msg_tx.test_tasks);
    let done = tasks.completion();

    let repo_id = RepoId(1);
    let spec = RepoSpec {
        workdir: PathBuf::from("/tmp/gitcomet-blocking-diff"),
    };
    let mut state = AppState {
        active_repo: Some(repo_id),
        ..AppState::test_default()
    };
    state
        .repos
        .push(RepoState::new_opening(repo_id, spec.clone()));
    store.replace_snapshot_for_test(Arc::new(state));

    let (started_tx, started_rx) = mpsc::channel::<&'static str>();
    let release = Arc::new((Mutex::new(false), Condvar::new()));
    let repo: Arc<dyn GitRepository> = Arc::new(BlockingDiffRepo {
        spec,
        started_tx,
        release: Arc::clone(&release),
    });
    store.insert_repo_for_test(repo_id, repo);

    store.dispatch(Msg::SelectDiff {
        repo_id,
        target: DiffTarget::working_tree(PathBuf::from("tracked.txt"), DiffArea::Unstaged),
    });

    started_rx
        .recv_timeout(Duration::from_secs(30))
        .expect("selected diff load did not start");

    // Store first: the unblocked text-attributes result can still reach the
    // worker, and a closed receiver under a live store is a real failure.
    drop(store);
    drop(event_rx);
    {
        let (lock, condvar) = &*release;
        let mut released = lock.lock().unwrap_or_else(|e| e.into_inner());
        *released = true;
        condvar.notify_all();
    }
    done.recv().unwrap();
    assert_eq!(tasks.event_failures.load(Ordering::Relaxed), 0);
}

#[test]
fn background_repository_reader_checks_the_lifetime_and_does_not_select_a_repository() {
    let (store, _events) = AppStore::new_test(Arc::new(FailingBackend));
    let repo_id = RepoId(17);
    let mut state = AppState::test_default();
    state.repos.push(RepoState::new_opening(
        repo_id,
        RepoSpec {
            workdir: "/tmp/reader".into(),
        },
    ));
    let lifetime = state.repos[0].lifetime();
    store.replace_snapshot_for_test(Arc::new(state.clone()));
    store.insert_repo_for_test(repo_id, Arc::new(DummyRepo::new("/tmp/reader")));
    let reader = store.clone();
    let backend = std::thread::spawn(move || reader.repository(repo_id, lifetime))
        .join()
        .unwrap();
    assert!(backend.is_some());
    assert_eq!(store.snapshot().active_repo, None);
    state.repos[0] = RepoState::new_opening(
        repo_id,
        RepoSpec {
            workdir: "/tmp/reader".into(),
        },
    );
    let reopened = state.repos[0].lifetime();
    store.replace_snapshot_for_test(Arc::new(state));
    assert!(store.repository(repo_id, lifetime).is_none());
    assert!(store.repository(repo_id, reopened).is_some());
}

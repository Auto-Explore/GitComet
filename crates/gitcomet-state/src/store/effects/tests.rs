use super::*;
use crate::msg::ControlEffect;
use crate::store::repository_runtime::RepoTaskScope;
use gitcomet_core::services::GitRepository;

#[test]
fn shutdown_cancels_the_current_tab_read_and_skips_the_rest_of_the_batch() {
    use crate::model::RepoLifetime;
    use crate::msg::RepoTabRead;
    use gitcomet_core::services::{RepositoryTabSnapshot, Result};
    use std::path::Path;
    use std::sync::mpsc;

    struct ClosingBackend {
        store: StoreWorkerSender,
        reads: mpsc::Sender<CancellationToken>,
    }

    impl GitBackend for ClosingBackend {
        fn open(&self, _: &Path) -> Result<Arc<dyn GitRepository>> {
            unreachable!()
        }

        fn repository_tab_tracking(
            &self,
            _: &Path,
            cancellation: &CancellationToken,
        ) -> Result<RepositoryTabSnapshot> {
            self.reads.send(cancellation.clone()).unwrap();
            self.store.shutdown();
            Err(gitcomet_core::error::Error::new(
                gitcomet_core::error::ErrorKind::Cancelled,
            ))
        }
    }

    let executor = TaskExecutor::new(1);
    let store = StoreWorkerSender::for_test_msg_sender(mpsc::channel().0);
    let (reads, started) = mpsc::channel();
    let backend: Arc<dyn GitBackend> = Arc::new(ClosingBackend {
        store: store.clone(),
        reads,
    });
    let tabs = ["first", "second"]
        .map(|path| RepoTabRead {
            lifetime: RepoLifetime::allocate(),
            workdir: path.into(),
            tracking_rev: 0,
        })
        .into();
    repo_tabs::schedule_read(&executor, &backend, store, tabs);
    executor.join();
    assert!(started.try_recv().unwrap().is_cancelled());
    assert!(started.try_recv().is_err());
}

#[test]
fn selecting_a_new_diff_cancels_only_the_previous_diff() {
    let mut token = RepoTaskScope::new(crate::model::RepoLoadEpoch(1));
    let a = DiffTarget::working_tree("a".into(), gitcomet_core::domain::DiffArea::Unstaged);
    let b = DiffTarget::working_tree("b".into(), gitcomet_core::domain::DiffArea::Unstaged);
    let first = token.selected_diff_cancellation(&a, 1);
    let same = token.selected_diff_cancellation(&a, 1);
    // Unrelated store messages must not acquire a task's mutex. Holding
    // the shared slot here would deadlock the old per-message check.
    let slot = token.selected_diff.clone();
    let held = slot.lock().unwrap();
    let (tx, rx) = std::sync::mpsc::channel();
    let same_target = a.clone();
    let worker = std::thread::spawn(move || {
        token.cancel_stale_selected_diff(Some((&same_target, 1)));
        let _ = tx.send(token);
    });
    let unlocked = rx.recv_timeout(std::time::Duration::from_secs(30));
    drop(held);
    worker.join().unwrap();
    let mut token = unlocked.expect("unchanged selection must not lock the task slot");
    assert!(!first.is_cancelled());
    token.cancel_stale_selected_diff(Some((&a, 2)));
    assert!(
        first.is_cancelled(),
        "refreshing the same path cancels the old revision"
    );
    let log = token.take_over_log();
    let next = token.selected_diff_cancellation(&b, 2);
    assert!(first.is_cancelled());
    assert!(same.is_cancelled());
    assert!(!next.is_cancelled());
    assert!(!token.cancellation.is_cancelled());
    assert!(!log.is_cancelled());
    token.cancel_stale_selected_diff(None);
    assert!(next.is_cancelled());
    let last = token.selected_diff_cancellation(&a, 3);
    token.cancel();
    assert!(last.is_cancelled());
    assert!(log.is_cancelled());
}

/// Status polls, progress events and log pages all pass through the store
/// worker. With no selected-diff load in flight there is nothing to cancel,
/// so they must not index every repo's selection.
#[test]
fn messages_without_selected_diff_work_skip_the_selection_index() {
    use super::super::{RepoMonitorManager, WorkerLoopContext, selection_index_builds_for_test};
    use crate::model::RepoState;
    use gitcomet_core::domain::{DiffArea, RepoSpec};

    struct NoBackend;
    impl GitBackend for NoBackend {
        fn open(
            &self,
            _: &std::path::Path,
        ) -> gitcomet_core::services::Result<Arc<dyn GitRepository>> {
            Err(Error::new(ErrorKind::Unsupported("test backend")))
        }
    }

    let target = DiffTarget::working_tree("a".into(), DiffArea::Unstaged);
    let ids = [RepoId(1), RepoId(2), RepoId(3)];
    let repos_state = ids
        .iter()
        .map(|&id| {
            let workdir = format!("/tmp/gitcomet-selection-index-{}", id.0).into();
            let mut repo = RepoState::new_opening(id, RepoSpec { workdir });
            repo.diff_state.diff_target = Some(target.clone());
            repo.diff_state.diff_target_rev = 1;
            repo
        })
        .collect();
    let thread_state = Arc::new(RwLock::new(Arc::new(AppState {
        repos: repos_state,
        ..AppState::test_default()
    })));
    let active_repo_id = Arc::new(std::sync::atomic::AtomicU64::new(0));
    let (event_tx, _event_rx) = smol::channel::bounded(1);
    let (msg_tx, _msg_rx) = std::sync::mpsc::channel::<Msg>();
    let thread_msg_tx = StoreWorkerSender::for_test_msg_sender(msg_tx);
    let executor = TaskExecutor::new(1);
    let backend: Arc<dyn GitBackend> = Arc::new(NoBackend);
    let mut repo_monitors = RepoMonitorManager::new();
    let mut repos = RepositoryRuntimes::default();
    for repo in &thread_state.read().unwrap().repos {
        repos.start_load_scope(repo.id, repo.lifetime_id(), repo.load_epoch);
    }
    let id_alloc = std::sync::atomic::AtomicU64::new(1);
    let mut ctx = WorkerLoopContext {
        dispatch_epoch: None,
        commit_identity: &crate::store::EMPTY_TEST_COMMIT_IDENTITY,
        thread_state: &thread_state,
        active_repo_id: &active_repo_id,
        event_tx: &event_tx,
        repo_monitors: &mut repo_monitors,
        thread_msg_tx: &thread_msg_tx,
        executors: crate::store::effects::EffectExecutors {
            executor: &executor,
            repo_load_executor: &executor,
            interactive_executor: &crate::store::executor::interactive_queue(),
            worktree_scan_executor: &std::sync::LazyLock::new(|| TaskExecutor::new(1)),
            tab_read_executor: &std::sync::LazyLock::new(|| TaskExecutor::new(1)),
            metadata_executor: &executor,
            signature_executor: &executor,
            history_find_executor: &std::sync::LazyLock::new(|| TaskExecutor::new(1)),
            repo_search_executor: &std::sync::LazyLock::new(|| TaskExecutor::new(1)),
            session_persist_executor: &executor,
            filesystem_executor: &crate::store::executor::FILESYSTEM_QUEUE,
        },
        backend: &backend,
        publication: &std::sync::atomic::AtomicU64::new(0),
        deferred_acknowledgements: &mut Vec::new(),
        auto_fetch_inputs: &mut None,
    };

    let builds = selection_index_builds_for_test();
    ctx.reduce_and_handle(&mut repos, &id_alloc, |_, _, _| Vec::<Effect>::new());
    assert_eq!(
        selection_index_builds_for_test(),
        builds,
        "no task token holds selected-diff work"
    );

    // Tokens holding work are still checked against the new state.
    let refreshed = repos
        .load_scope_mut(&RepoId(2))
        .unwrap()
        .selected_diff_cancellation(&target, 1);
    let closed = repos
        .load_scope_mut(&RepoId(3))
        .unwrap()
        .selected_diff_cancellation(&target, 1);
    ctx.reduce_and_handle(&mut repos, &id_alloc, |_, _, _| Vec::<Effect>::new());
    assert!(!refreshed.is_cancelled() && !closed.is_cancelled());
    ctx.reduce_and_handle(&mut repos, &id_alloc, |state, _, _| {
        state.repos[1].diff_state.diff_target_rev = 2;
        state.repos.remove(2);
        Vec::<Effect>::new()
    });
    assert!(refreshed.is_cancelled(), "a new revision cancels the load");
    assert!(closed.is_cancelled(), "a closed repo cancels the load");

    // Cancelling released the work, so the index is skipped again.
    let builds = selection_index_builds_for_test();
    ctx.reduce_and_handle(&mut repos, &id_alloc, |_, _, _| Vec::<Effect>::new());
    assert_eq!(selection_index_builds_for_test(), builds);
}

#[test]
fn abort_clone_repo_does_not_require_available_git() {
    assert!(
        !Effect::Control(ControlEffect::AbortCloneRepo {
            dest: std::path::PathBuf::from("/tmp/example"),
        })
        .requires_available_git()
    );
}

#[test]
fn cancel_git_operation_does_not_require_available_git() {
    assert!(
        !Effect::Control(ControlEffect::CancelGitOperation {
            repo_id: RepoId(1),
            operation_id: gitcomet_core::git_operation::GitOperationId(7),
        })
        .requires_available_git()
    );
}

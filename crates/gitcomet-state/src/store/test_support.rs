//! Store fixtures and completion tracking for each store's own workers.
use super::{
    AppState, AppStore, FilesystemScope, RepoId, StoreEvent, auto_fetch, reducer,
    repository_preferences,
};
use gitcomet_core::services::{GitBackend, GitRepository};
use std::cell::RefCell;
use std::sync::atomic::Ordering;
use std::sync::{Arc, Mutex, mpsc};

#[derive(Default)]
pub(super) struct TestTasks {
    #[cfg(test)]
    pub(super) event_failures: std::sync::atomic::AtomicU64,
    #[cfg(test)]
    pub(super) after_publication: Mutex<Option<Box<dyn FnOnce() + Send>>>,
    state: Mutex<(usize, Vec<mpsc::Sender<()>>)>,
}

impl TestTasks {
    pub(super) fn task(self: &Arc<Self>) -> TestTask {
        self.state.lock().unwrap_or_else(|e| e.into_inner()).0 += 1;
        TestTask(Arc::clone(self))
    }

    pub(super) fn completion(&self) -> mpsc::Receiver<()> {
        let (send, receive) = mpsc::channel();
        let mut state = self.state.lock().unwrap_or_else(|e| e.into_inner());
        if state.0 == 0 {
            let _ = send.send(());
        } else {
            state.1.push(send);
        }
        receive
    }
}

pub(super) struct TestTask(Arc<TestTasks>);

impl Drop for TestTask {
    fn drop(&mut self) {
        let mut state = self.0.state.lock().unwrap_or_else(|e| e.into_inner());
        state.0 -= 1;
        if state.0 == 0 {
            for sender in state.1.drain(..) {
                let _ = sender.send(());
            }
        }
    }
}

thread_local! {
    static CURRENT: RefCell<Option<Arc<TestTasks>>> = const { RefCell::new(None) };
}

pub(super) struct TestTaskScope(Option<Arc<TestTasks>>);

impl TestTaskScope {
    pub(super) fn enter(tasks: Arc<TestTasks>) -> Self {
        Self(CURRENT.with(|current| current.replace(Some(tasks))))
    }
}

impl Drop for TestTaskScope {
    fn drop(&mut self) {
        CURRENT.with(|current| current.replace(self.0.take()));
    }
}

pub(super) fn track_task(task: impl FnOnce() + Send + 'static) -> impl FnOnce() + Send {
    let owner = CURRENT.with(|current| current.borrow().clone());
    let receipt = owner.as_ref().map(TestTasks::task);
    move || {
        let _scope = owner.map(TestTaskScope::enter);
        let _receipt = receipt;
        task();
    }
}

impl AppStore {
    /// Acknowledge queued reductions and return their publication sequence.
    /// Effects scheduled by those reductions can still finish afterwards.
    pub fn barrier_for_test(&self) -> mpsc::Receiver<u64> {
        self.msg_tx.barrier()
    }

    /// Pause the FIFO worker without taking a state lock. Dropping the guard resumes it.
    #[must_use]
    pub fn pause_worker_for_test(&self) -> impl Drop + use<> {
        self.msg_tx.pause_worker_for_test()
    }

    /// Hold the state write lock on another thread, as a reduce in progress
    /// does. The holder lets go when the next [`Self::snapshot`] would wait
    /// for it, or when the guard drops.
    #[must_use]
    pub fn hold_state_for_test(&self) -> impl Drop + use<> {
        let (release, released) = mpsc::channel();
        *self
            .public_lifetime
            .state_hold
            .lock()
            .unwrap_or_else(|e| e.into_inner()) = Some(release.clone());
        let (held, holding) = mpsc::channel();
        let state = Arc::clone(&self.state);
        let holder = std::thread::spawn(move || {
            let _reducing = state.write().unwrap_or_else(|e| e.into_inner());
            held.send(()).expect("the test waits for the hold");
            let _ = released.recv();
        });
        holding.recv().expect("the holder took the state lock");
        StateHold {
            release,
            holder: Some(holder),
        }
    }

    pub(super) fn release_state_hold_for_test(&self) {
        let hold = self
            .public_lifetime
            .state_hold
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .take();
        if let Some(release) = hold {
            let _ = release.send(());
        }
    }

    /// Stop this store and acknowledge its worker, private pools, and effects.
    /// This stops all clones of the store; shared pools remain available.
    pub fn shutdown_for_test(&self) -> mpsc::Receiver<()> {
        let completion = self.msg_tx.test_tasks.completion();
        self.msg_tx.shutdown();
        completion
    }

    pub fn new_test(backend: Arc<dyn GitBackend>) -> (Self, smol::channel::Receiver<StoreEvent>) {
        let preferences = repository_preferences::PreferenceHub::for_backend(&*backend, || {
            repository_preferences::PreferenceHub::new(crate::session::default_session_file_path())
        });
        Self::with_initial_state(
            backend,
            AppState::test_default(),
            preferences,
            auto_fetch::AutoFetchCoordinator::new(),
            FilesystemScope::Store,
        )
    }

    pub fn new_test_sharing_preferences(
        backend: Arc<dyn GitBackend>,
        other: &Self,
    ) -> (Self, smol::channel::Receiver<StoreEvent>) {
        Self::with_initial_state(
            backend,
            AppState::test_default(),
            Arc::clone(&other.msg_tx.preferences),
            Arc::clone(&other.msg_tx.auto_fetch),
            FilesystemScope::Store,
        )
    }

    #[doc(hidden)]
    pub fn history_find_dispatch_count_for_test(&self) -> u64 {
        self.public_lifetime
            .history_find_dispatches
            .load(Ordering::Relaxed)
    }

    #[doc(hidden)]
    pub fn record_planned_one_sided_sides_for_test(state: &mut AppState) {
        reducer::record_planned_one_sided_sides(state);
    }

    #[doc(hidden)]
    pub fn replace_snapshot_for_test(&self, state: Arc<AppState>) {
        self.reduce_queued_for_test();
        self.set_test_snapshot(state);
    }

    /// Drain earlier reductions and keep the worker parked until the caller
    /// has read this exact snapshot. The guard does not hold a state lock.
    #[must_use]
    pub fn pause_with_snapshot_for_test(&self, state: Arc<AppState>) -> impl Drop + use<> {
        let paused = self.pause_worker_for_test();
        self.set_test_snapshot(state);
        paused
    }

    fn set_test_snapshot(&self, state: Arc<AppState>) {
        *self.state.write().unwrap_or_else(|e| e.into_inner()) = state;
    }

    /// Changes the state in place. A test that replaces it with a changed copy
    /// loses whatever the worker reduced after the copy was made.
    #[doc(hidden)]
    pub fn update_snapshot_for_test(&self, change: impl FnOnce(&mut AppState)) {
        self.reduce_queued_for_test();
        let mut current = self.state.write().unwrap_or_else(|e| e.into_inner());
        change(Arc::make_mut(&mut current));
    }

    /// Reduces what is already queued (a new view's settings bootstrap), so a
    /// slow worker cannot apply it over the state a test sets next.
    fn reduce_queued_for_test(&self) {
        self.barrier_for_test()
            .recv()
            .expect("store worker acknowledged the queued reductions");
    }

    #[doc(hidden)]
    pub fn insert_repo_for_test(&self, repo_id: RepoId, repo: Arc<dyn GitRepository>) {
        self.msg_tx.insert_repo_for_test(repo_id, repo);
    }

    /// Never starts a filesystem monitor for any repository. For tests over
    /// real repositories whose assertions a watcher refresh would disturb.
    #[doc(hidden)]
    pub fn disable_repo_monitors_for_test(&self) {
        self.msg_tx.disable_repo_monitors_for_test();
    }
}

struct StateHold {
    release: mpsc::Sender<()>,
    holder: Option<std::thread::JoinHandle<()>>,
}

impl Drop for StateHold {
    fn drop(&mut self) {
        let _ = self.release.send(());
        if let Some(holder) = self.holder.take() {
            let _ = holder.join();
        }
    }
}

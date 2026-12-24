use super::send_diagnostics::{SendFailureKind, send_or_log};
use gitcomet_core::panic::payload_message;
use gitcomet_core::remote_url::{ScopedRemoteUrlPolicy, current_remote_url_policy};
use gitcomet_core::{mergetool_trace, op_trace};
use std::any::Any;
use std::panic::{self, AssertUnwindSafe};
use std::sync::OnceLock;
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Arc, mpsc};
use std::thread;

type Task = Box<dyn FnOnce() + Send + 'static>;

/// One replaceable queue entry. Already-running work owns its cancellation
/// token; obsolete requests that haven't started release their captures here.
#[derive(Clone, Default)]
pub(super) struct LatestTaskSlot(Arc<std::sync::Mutex<Option<Task>>>);

/// One slot per selected-diff load kind. Sharing a slot would let complementary
/// results replace each other before running, so each kind gets its own field.
#[derive(Clone, Default)]
pub(super) struct SelectedDiffSlots {
    pub(super) patch: LatestTaskSlot,
    pub(super) file_text: LatestTaskSlot,
    pub(super) submodule_summary: LatestTaskSlot,
    pub(super) file_image: LatestTaskSlot,
    pub(super) preview_text: LatestTaskSlot,
    pub(super) text_attributes: LatestTaskSlot,
}

static WORKER_TASK_PANICS: AtomicU64 = AtomicU64::new(0);

/// Mirrors [`super::send_diagnostics::send_failure_count`] so a recovered task
/// panic is observable rather than only logged. Gated like that sibling: the
/// lib target has no caller, and CI runs clippy with `-D warnings`.
#[cfg(test)]
pub(super) fn worker_task_panic_count() -> u64 {
    WORKER_TASK_PANICS.load(Ordering::Relaxed)
}

pub(super) fn default_worker_threads() -> usize {
    std::thread::available_parallelism()
        .map(|n| n.get().clamp(1, 8))
        .unwrap_or(2)
}

pub(super) fn repo_load_worker_threads() -> usize {
    default_worker_threads().saturating_sub(1).clamp(1, 2)
}

pub(super) fn interactive_queue() -> std::sync::LazyLock<TaskExecutor> {
    std::sync::LazyLock::new(|| {
        static NAME: std::sync::LazyLock<String> = std::sync::LazyLock::new(|| {
            format!(
                "{}-interactive",
                gitcomet_core::identity::current().executable_name()
            )
        });
        TaskExecutor::named(&NAME, 1)
    })
}

/// One worker each for scans of other worktrees and for the tab sweep's
/// reads, started on first use: neither may wait behind the other or occupy
/// a foreground load worker.
pub(super) fn background_queues() -> (
    std::sync::LazyLock<TaskExecutor>,
    std::sync::LazyLock<TaskExecutor>,
) {
    // Executor trace labels need a static name, derived from the product identity.
    static NAMES: std::sync::LazyLock<[String; 2]> = std::sync::LazyLock::new(|| {
        ["worktree-scan", "tab-read"].map(|queue| {
            format!(
                "{}-{queue}",
                gitcomet_core::identity::current().executable_name()
            )
        })
    });
    (
        std::sync::LazyLock::new(|| TaskExecutor::named(&NAMES[0], 1)),
        std::sync::LazyLock::new(|| TaskExecutor::named(&NAMES[1], 1)),
    )
}

pub(super) fn metadata_worker_threads() -> usize {
    2
}

#[derive(Clone, Copy)]
pub(super) enum StoreExecutorPool {
    Primary,
    Metadata,
    /// Optional network discovery must not queue ahead of local metadata.
    RemoteMetadata,
    Signatures,
    SessionPersist,
    /// `git maintenance`, which can run for hours; one thread of its own.
    Maintenance,
}

pub(super) struct TaskExecutor {
    tx: mpsc::Sender<Task>,
    /// Thread-name prefix, also the pool label in operation traces.
    name: &'static str,
    _threads: Vec<thread::JoinHandle<()>>,
}

/// Disk writes and explorer mutations run on one thread, in submission order.
pub(super) fn filesystem_queue() -> TaskExecutor {
    TaskExecutor::named("gitcomet-filesystem", 1)
}

/// The queue every window's store shares.
pub(super) static FILESYSTEM_QUEUE: std::sync::LazyLock<TaskExecutor> =
    std::sync::LazyLock::new(filesystem_queue);

/// Worktree removals take a repository's mutation gate exclusively, so they run
/// one at a time on a thread every store shares: a batch of them waits here
/// instead of parking the primary pool's workers on the gate.
pub(super) static WORKTREE_REMOVAL_QUEUE: std::sync::LazyLock<TaskExecutor> =
    std::sync::LazyLock::new(|| {
        static NAME: std::sync::LazyLock<String> = std::sync::LazyLock::new(|| {
            format!(
                "{}-worktree-removal",
                gitcomet_core::identity::current().executable_name()
            )
        });
        TaskExecutor::named(&NAME, 1)
    });

/// A panicking task must not take its worker thread with it. These pools are
/// small — [`repo_load_worker_threads`] caps at two — so a thread lost to an
/// unwind shrinks the pool for the rest of the process and can leave repo
/// loading with no worker at all. Letting the unwind escape is also how a
/// second panic in a `Drop`, or a non-unwindable frame on the way out, turns a
/// recoverable bug into a process abort.
///
fn worker_loop(rx: Arc<std::sync::Mutex<mpsc::Receiver<Task>>>) {
    // These long-lived workers run unrelated jobs across repositories. Mark
    // each worker once, before its first task, for mimalloc's locality heuristics.
    rustfs_mimalloc::set_current_thread_in_threadpool();
    loop {
        let task = {
            let rx = rx.lock().unwrap_or_else(|e| e.into_inner());
            rx.recv()
        };
        match task {
            Ok(task) => {
                if let Err(payload) = panic::catch_unwind(AssertUnwindSafe(task)) {
                    record_worker_task_panic(payload.as_ref());
                }
            }
            Err(_) => break,
        }
    }
}

fn record_worker_task_panic(payload: &(dyn Any + Send)) {
    let count = WORKER_TASK_PANICS.fetch_add(1, Ordering::Relaxed) + 1;
    let thread = thread::current();
    let thread = thread.name().unwrap_or("<unnamed>");
    let message = payload_message(payload);
    gitcomet_core::process::write_stderr_line(format_args!(
        "gitcomet-state: executor task panicked on worker thread {thread}: {message}; total_panics={count}"
    ));
}

impl TaskExecutor {
    /// Coalesce queued work without occupying a worker for every obsolete request.
    /// `Some` means a queue entry already owns this slot. Taking it before running
    /// allows a concurrent replacement to enqueue its own entry; do not hold the
    /// slot lock across `task()`. Running work still needs cooperative cancellation.
    /// Returns `true` when this replaced a queued request that had not started.
    pub(super) fn spawn_latest(
        &self,
        slot: &LatestTaskSlot,
        task: impl FnOnce() + Send + 'static,
    ) -> bool {
        let context = mergetool_trace::current_capture_context();
        #[cfg(any(test, feature = "test-support"))]
        let task = super::test_support::track_task(task);
        // Traced at request time: a replacement also replaces the operation
        // the running task is attributed to.
        let task = op_trace::wrap_task(self.name, task);
        let remote_url_policy = current_remote_url_policy();
        let task: Task = Box::new(move || {
            let _remote_url_policy = ScopedRemoteUrlPolicy::set(remote_url_policy);
            let _trace = context.as_ref().map(mergetool_trace::attach_capture);
            task();
        });
        let already_queued = slot
            .0
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .replace(task)
            .is_some();
        if !already_queued {
            let queued = slot.clone();
            let sent = self.try_spawn_untraced(move || {
                let task = queued.0.lock().unwrap_or_else(|e| e.into_inner()).take();
                if let Some(task) = task {
                    task();
                }
            });
            // No queue entry owns the slot, so later requests must not wait on one.
            if !sent {
                slot.0.lock().unwrap_or_else(|e| e.into_inner()).take();
            }
        }
        already_queued
    }

    #[cfg(test)]
    pub(super) fn new(threads: usize) -> Self {
        Self::named("gitcomet-store-worker", threads)
    }

    #[cfg_attr(feature = "test-support", allow(dead_code))]
    pub(super) fn named(name: &'static str, threads: usize) -> Self {
        let (tx, rx) = mpsc::channel::<Task>();
        let rx = Arc::new(std::sync::Mutex::new(rx));

        // Named so profilers and per-thread CPU samples can attribute work.
        let mut worker_threads = Vec::with_capacity(threads);
        for ix in 0..threads {
            let rx = Arc::clone(&rx);
            worker_threads.push(
                thread::Builder::new()
                    .name(format!("{name}-{ix}"))
                    .spawn(move || worker_loop(rx))
                    .expect("spawn store executor thread"),
            );
        }

        Self {
            tx,
            name,
            _threads: worker_threads,
        }
    }

    pub(super) fn shared_for_store(pool: StoreExecutorPool, threads: usize) -> Self {
        fn sender_for(
            cell: &'static OnceLock<mpsc::Sender<Task>>,
            thread_name: &'static str,
            threads: usize,
        ) -> mpsc::Sender<Task> {
            cell.get_or_init(|| {
                let (tx, rx) = mpsc::channel::<Task>();
                let rx = Arc::new(std::sync::Mutex::new(rx));
                for ix in 0..threads.max(1) {
                    let rx = Arc::clone(&rx);
                    let _ = thread::Builder::new()
                        .name(format!("{thread_name}-{ix}"))
                        .spawn(move || worker_loop(rx));
                }
                tx
            })
            .clone()
        }

        static PRIMARY: OnceLock<mpsc::Sender<Task>> = OnceLock::new();
        static SIGNATURES: OnceLock<mpsc::Sender<Task>> = OnceLock::new();
        static METADATA: OnceLock<mpsc::Sender<Task>> = OnceLock::new();
        static REMOTE_METADATA: OnceLock<mpsc::Sender<Task>> = OnceLock::new();
        static REMOTE_METADATA_NAME: std::sync::LazyLock<String> = std::sync::LazyLock::new(|| {
            format!(
                "{}-store-remote-metadata",
                gitcomet_core::identity::current().executable_name()
            )
        });
        static SESSION_PERSIST: OnceLock<mpsc::Sender<Task>> = OnceLock::new();
        static MAINTENANCE: OnceLock<mpsc::Sender<Task>> = OnceLock::new();

        let (cell, name) = match pool {
            StoreExecutorPool::Primary => (&PRIMARY, "gitcomet-store-primary"),
            StoreExecutorPool::Signatures => (&SIGNATURES, "gitcomet-store-signatures"),
            StoreExecutorPool::Metadata => (&METADATA, "gitcomet-store-metadata"),
            StoreExecutorPool::RemoteMetadata => (&REMOTE_METADATA, REMOTE_METADATA_NAME.as_str()),
            StoreExecutorPool::SessionPersist => {
                (&SESSION_PERSIST, "gitcomet-store-session-persist")
            }
            StoreExecutorPool::Maintenance => (&MAINTENANCE, "gitcomet-store-maintenance"),
        };

        Self {
            tx: sender_for(cell, name, threads),
            name,
            _threads: Vec::new(),
        }
    }

    /// Closes the queue and waits for the workers, so a test process never
    /// exits with store workers still running.
    #[cfg(test)]
    pub(super) fn join(mut self) {
        self.join_workers();
    }

    #[cfg(any(test, feature = "test-support"))]
    pub(super) fn join_workers(&mut self) {
        // Only private pools own handles. Never close a shared pool's sender.
        if self._threads.is_empty() {
            return;
        }
        let (disconnected, _) = mpsc::channel();
        drop(std::mem::replace(&mut self.tx, disconnected));
        for thread in self._threads.drain(..) {
            thread.join().expect("store executor worker panicked");
        }
    }

    pub(super) fn spawn(&self, task: impl FnOnce() + Send + 'static) {
        self.try_spawn(task);
    }

    /// `false` when the worker queue is disconnected (the failure is recorded).
    fn try_spawn(&self, task: impl FnOnce() + Send + 'static) -> bool {
        self.try_spawn_untraced(op_trace::wrap_task(self.name, task))
    }

    fn try_spawn_untraced(&self, task: impl FnOnce() + Send + 'static) -> bool {
        #[cfg(any(test, feature = "test-support"))]
        let task = super::test_support::track_task(task);
        let mergetool_trace_context = mergetool_trace::current_capture_context();
        let remote_url_policy = current_remote_url_policy();
        send_or_log(
            &self.tx,
            Box::new(move || {
                let _remote_url_policy = ScopedRemoteUrlPolicy::set(remote_url_policy);
                let _mergetool_trace = mergetool_trace_context
                    .as_ref()
                    .map(mergetool_trace::attach_capture);
                task();
            }),
            SendFailureKind::ExecutorQueue,
            "TaskExecutor::spawn",
        )
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::time::Duration;

    #[test]
    #[ignore = "manual find worker startup measurement"]
    fn history_find_worker_startup_measurement() {
        let start = std::time::Instant::now();
        let workers: Vec<_> = (0..32)
            .map(|_| {
                std::sync::LazyLock::new(|| {
                    TaskExecutor::named(crate::history_find::HISTORY_FIND_THREAD, 1)
                })
            })
            .collect();
        eprintln!(
            "32 find executors: {:?}, started threads={}",
            start.elapsed(),
            workers
                .iter()
                .filter_map(std::sync::LazyLock::get)
                .map(|worker| worker._threads.len())
                .sum::<usize>()
        );
    }

    #[test]
    fn worker_uses_the_remote_policy_from_submission() {
        let executor = TaskExecutor::new(1);
        let initial = gitcomet_core::remote_url::RemoteUrlPolicy::none();
        let changed = gitcomet_core::remote_url::RemoteUrlPolicy::default();
        let _initial = ScopedRemoteUrlPolicy::set(Some(initial));
        let (policy_tx, policy_rx) = mpsc::channel();
        executor.spawn(move || policy_tx.send(current_remote_url_policy()).unwrap());
        let _changed = ScopedRemoteUrlPolicy::set(Some(changed));
        assert_eq!(policy_rx.recv().unwrap(), Some(initial));
        assert_eq!(current_remote_url_policy(), Some(changed));
    }

    #[test]
    fn latest_slot_replaces_pending_work_without_blocking_other_slots() {
        let executor = TaskExecutor::new(1);
        let (release_tx, release_rx) = mpsc::channel();
        executor.spawn(move || {
            release_rx.recv().unwrap();
        });
        let slot = LatestTaskSlot::default();
        let (done_tx, done_rx) = mpsc::channel();
        for value in 0..100 {
            let tx = done_tx.clone();
            executor.spawn_latest(&slot, move || {
                tx.send(value).unwrap();
            });
        }
        let other = LatestTaskSlot::default();
        executor.spawn_latest(&other, move || {
            done_tx.send(100).unwrap();
        });
        release_tx.send(()).unwrap();
        assert_eq!(done_rx.recv_timeout(Duration::from_secs(5)).unwrap(), 99);
        assert_eq!(done_rx.recv_timeout(Duration::from_secs(5)).unwrap(), 100);
        assert!(done_rx.recv_timeout(Duration::from_secs(5)).is_err());
    }

    #[test]
    fn latest_slot_is_released_when_the_queue_is_disconnected() {
        // No workers: the shared receiver is dropped, so every send fails.
        let executor = TaskExecutor::new(0);
        let slot = LatestTaskSlot::default();
        executor.spawn_latest(&slot, || {});
        assert!(
            slot.0.lock().unwrap().is_none(),
            "a failed enqueue must not leave the slot claiming a queued entry"
        );
    }

    #[test]
    fn worker_keeps_serving_tasks_after_one_panics() {
        // The panic is deliberate, so the process panic hook prints it: this
        // test is noisy on stderr even when it passes.
        let before = worker_task_panic_count();
        let executor = TaskExecutor::new(1);
        let (done_tx, done_rx) = mpsc::channel();

        executor.spawn(|| panic!("deliberate task panic"));
        executor.spawn(move || {
            let _ = done_tx.send(());
        });

        done_rx
            .recv_timeout(Duration::from_secs(10))
            .expect("the sole worker should still run queued tasks after one panics");

        // Recovering must not mean swallowing: the panic is still counted.
        // Both tasks ran on the same worker, so by the time the second one has
        // reported, the first one's panic has already been recorded.
        assert!(
            worker_task_panic_count() > before,
            "expected the recovered task panic to be counted"
        );
    }

    #[test]
    fn repo_load_pool_is_capped_below_primary_pool() {
        let primary = default_worker_threads();
        let repo_load = repo_load_worker_threads();

        assert!(repo_load >= 1);
        assert!(repo_load <= 2);
        if primary > 1 {
            assert!(repo_load < primary);
        }
    }

    #[test]
    fn metadata_pool_supports_parallel_metadata_tasks() {
        assert!(metadata_worker_threads() >= 2);
    }
}

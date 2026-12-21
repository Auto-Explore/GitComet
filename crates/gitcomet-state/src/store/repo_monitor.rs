use crate::model::{RepoId, RepoWatchCoverage, WatchDisabledReason};
use crate::msg::{Msg, RepoExternalChange, RepoWatchDegradedReason};
use gitcomet_core::services::{GitBackend, WorktreeIgnoreMatcher, WorktreePathKind};
#[cfg(all(target_os = "macos", test))]
use notify::Watcher;
#[cfg(any(not(target_os = "macos"), test))]
use notify::event::EventKindMask;
use notify::event::{AccessKind, AccessMode};
#[cfg(not(target_os = "macos"))]
use notify::{Config as NotifyConfig, RecommendedWatcher, RecursiveMode, Watcher};
use rustc_hash::{FxHashMap, FxHashSet};
use std::fs;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::mpsc;
use std::sync::{Arc, Mutex};
use std::thread;
use std::time::{Duration, Instant};

use super::repo_load_trace;
use super::send_diagnostics::{SendFailureKind, send_or_log};
use super::worker_channel::StoreWorkerSender;
use gitcomet_core::panic::payload_message;

mod activation;
mod agent;
pub(super) use activation::{ActivationContext, CheckedActivation};
mod ignore_rules;
mod monitor;
mod native_watcher;
mod plan;
mod policy;
#[cfg(test)]
mod test_sync;
use ignore_rules::IgnoreRules;
#[cfg(test)]
use monitor::{EventEffect, MAX_WORKTREE_WATCH_DIRS, MonitorState, summarize};
use monitor::{MonitorConfig, WatchSetupOutcome, repo_monitor_thread};
#[cfg(test)]
use monitor::{StartupProgress, WatchSetup};
use native_watcher::MonitorWatcher;
use plan::WatchPlan;
use policy::{
    PathClass, PolicyCell, PolicySnapshot, Triage, WatchInputs, normalized, structural_event,
    triage,
};
#[cfg(test)]
use test_sync::{DrainRequest, NativeCheckpoint, NativeObservations, NativeTestState, SyncError};

enum MonitorMsg {
    Event(notify::Result<notify::Event>),
    #[cfg(test)]
    Revalidate,
    RefreshOnActivation(ActivationContext),
    Stop,
    #[cfg(test)]
    Barrier(mpsc::Sender<()>),
    /// Finish delivered work, not notifications still pending inside the OS.
    #[cfg(test)]
    Drain(DrainRequest),
    #[cfg(test)]
    NativeCheckpoint(mpsc::Sender<Result<NativeCheckpoint, SyncError>>),
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub(super) enum MonitorFailureKind {
    Start,
    Stop,
    Join,
}

static REPO_MONITOR_START_FAILURES: AtomicU64 = AtomicU64::new(0);
static REPO_MONITOR_STOP_FAILURES: AtomicU64 = AtomicU64::new(0);
static REPO_MONITOR_JOIN_FAILURES: AtomicU64 = AtomicU64::new(0);
static REPO_MONITOR_IGNORE_LOOKUP_REQUESTS: AtomicU64 = AtomicU64::new(0);
static REPO_MONITOR_IGNORE_LOOKUP_CACHE_HITS: AtomicU64 = AtomicU64::new(0);
static REPO_MONITOR_IGNORE_LOOKUP_CACHE_MISSES: AtomicU64 = AtomicU64::new(0);
static REPO_MONITOR_IGNORE_LOOKUP_FALLBACKS: AtomicU64 = AtomicU64::new(0);
static REPO_MONITOR_IGNORE_LOOKUP_TOTAL_NANOS: AtomicU64 = AtomicU64::new(0);
static REPO_MONITOR_IGNORE_LOOKUP_MAX_NANOS: AtomicU64 = AtomicU64::new(0);

fn duration_nanos_saturating(duration: Duration) -> u64 {
    duration.as_nanos().min(u64::MAX as u128) as u64
}

fn record_ignore_lookup_cache_outcome(hit: bool) {
    REPO_MONITOR_IGNORE_LOOKUP_REQUESTS.fetch_add(1, Ordering::Relaxed);
    if hit {
        REPO_MONITOR_IGNORE_LOOKUP_CACHE_HITS.fetch_add(1, Ordering::Relaxed);
    } else {
        REPO_MONITOR_IGNORE_LOOKUP_CACHE_MISSES.fetch_add(1, Ordering::Relaxed);
    }
}

fn record_ignore_lookup_latency(duration: Duration, used_fallback: bool) {
    let nanos = duration_nanos_saturating(duration);
    REPO_MONITOR_IGNORE_LOOKUP_TOTAL_NANOS.fetch_add(nanos, Ordering::Relaxed);
    if used_fallback {
        REPO_MONITOR_IGNORE_LOOKUP_FALLBACKS.fetch_add(1, Ordering::Relaxed);
    }

    let mut current = REPO_MONITOR_IGNORE_LOOKUP_MAX_NANOS.load(Ordering::Relaxed);
    while nanos > current {
        match REPO_MONITOR_IGNORE_LOOKUP_MAX_NANOS.compare_exchange_weak(
            current,
            nanos,
            Ordering::Relaxed,
            Ordering::Relaxed,
        ) {
            Ok(_) => break,
            Err(observed) => current = observed,
        }
    }
}

fn monitor_failure_counter(kind: MonitorFailureKind) -> &'static AtomicU64 {
    match kind {
        MonitorFailureKind::Start => &REPO_MONITOR_START_FAILURES,
        MonitorFailureKind::Stop => &REPO_MONITOR_STOP_FAILURES,
        MonitorFailureKind::Join => &REPO_MONITOR_JOIN_FAILURES,
    }
}

fn record_path_failure(operation: &'static str, path: &Path, error: impl std::fmt::Display) {
    record_monitor_failure(
        MonitorFailureKind::Start,
        operation,
        format_args!("{}: {error}", path.display()),
    );
}

fn record_discovery_failure(
    incomplete: &mut bool,
    operation: &'static str,
    path: &Path,
    cause: impl std::fmt::Display,
) {
    if !*incomplete {
        record_path_failure(operation, path, cause);
    }
    *incomplete = true;
}

fn record_monitor_failure(
    kind: MonitorFailureKind,
    context: &'static str,
    detail: impl std::fmt::Display,
) {
    let count = monitor_failure_counter(kind).fetch_add(1, Ordering::Relaxed) + 1;
    // This runs on threads with no unwind guard (see
    // process::write_stderr_line).
    gitcomet_core::process::write_stderr_line(format_args!(
        "gitcomet-state: repo monitor failure ({kind:?}) in {context}: {detail}; total_failures={count}"
    ));
}

fn send_stop_or_log(tx: &mpsc::Sender<MonitorMsg>, repo_id: RepoId, context: &'static str) {
    if let Err(error) = tx.send(MonitorMsg::Stop) {
        record_monitor_failure(
            MonitorFailureKind::Stop,
            context,
            format!("repo_id={repo_id:?}; send failed: {error}"),
        );
    }
}

fn send_watcher_event_or_log(
    repo_id: RepoId,
    tx: &mpsc::Sender<MonitorMsg>,
    event: notify::Result<notify::Event>,
    monitor_enabled: &AtomicBool,
) -> bool {
    if !monitor_enabled.load(Ordering::Relaxed) {
        repo_load_trace::trace!("repo_monitor_drop_event_after_stop repo_id={:?}", repo_id);
        return false;
    }

    send_or_log(
        tx,
        MonitorMsg::Event(event),
        SendFailureKind::RepoMonitorMessage,
        "repo monitor watcher callback",
    );
    true
}

pub(super) fn join_monitor_or_log(
    join: thread::JoinHandle<()>,
    repo_id: RepoId,
    context: &'static str,
) {
    if let Err(error) = join.join() {
        record_monitor_failure(
            MonitorFailureKind::Join,
            context,
            format!(
                "repo_id={repo_id:?}; join failed: {}",
                payload_message(error.as_ref())
            ),
        );
    }
}

fn spawn_monitor_join(repo_id: RepoId, join: thread::JoinHandle<()>, context: &'static str) {
    let thread_name = format!("gitcomet-repo-monitor-join-{}", repo_id.0);
    if let Err(error) = thread::Builder::new().name(thread_name).spawn(move || {
        repo_load_trace::trace!(
            "repo_monitor_async_join_start repo_id={:?} context={}",
            repo_id,
            context
        );
        join_monitor_or_log(join, repo_id, context);
        repo_load_trace::trace!(
            "repo_monitor_async_join_finish repo_id={:?} context={}",
            repo_id,
            context
        );
    }) {
        record_monitor_failure(
            MonitorFailureKind::Join,
            context,
            format!("repo_id={repo_id:?}; failed to spawn async join thread: {error}"),
        );
    }
}

#[cfg(test)]
pub(super) fn monitor_failure_count(kind: MonitorFailureKind) -> u64 {
    monitor_failure_counter(kind).load(Ordering::Relaxed)
}

#[cfg(test)]
#[derive(Clone, Copy, Debug, Default, Eq, PartialEq)]
pub(super) struct RepoMonitorIgnoreLookupStats {
    pub(super) request_count: u64,
    pub(super) cache_hits: u64,
    pub(super) cache_misses: u64,
    pub(super) fallback_count: u64,
    pub(super) average_lookup_nanos: u64,
    pub(super) max_lookup_nanos: u64,
}

#[cfg(test)]
pub(super) fn repo_monitor_ignore_lookup_stats() -> RepoMonitorIgnoreLookupStats {
    let request_count = REPO_MONITOR_IGNORE_LOOKUP_REQUESTS.load(Ordering::Relaxed);
    let cache_hits = REPO_MONITOR_IGNORE_LOOKUP_CACHE_HITS.load(Ordering::Relaxed);
    let cache_misses = REPO_MONITOR_IGNORE_LOOKUP_CACHE_MISSES.load(Ordering::Relaxed);
    let fallback_count = REPO_MONITOR_IGNORE_LOOKUP_FALLBACKS.load(Ordering::Relaxed);
    let total_lookup_nanos = REPO_MONITOR_IGNORE_LOOKUP_TOTAL_NANOS.load(Ordering::Relaxed);
    let max_lookup_nanos = REPO_MONITOR_IGNORE_LOOKUP_MAX_NANOS.load(Ordering::Relaxed);
    let average_lookup_nanos = total_lookup_nanos.checked_div(cache_misses).unwrap_or(0);

    RepoMonitorIgnoreLookupStats {
        request_count,
        cache_hits,
        cache_misses,
        fallback_count,
        average_lookup_nanos,
        max_lookup_nanos,
    }
}

#[cfg(test)]
pub(super) fn record_stop_send_failure(repo_id: RepoId, context: &'static str) {
    let (tx, rx) = mpsc::channel::<MonitorMsg>();
    drop(rx);
    send_stop_or_log(&tx, repo_id, context);
}

#[derive(Clone, Debug, Eq, PartialEq)]
struct DebouncedChange {
    pending: Option<RepoExternalChange>,
    first_event_at: Option<Instant>,
    last_event_at: Option<Instant>,
    debounce: Duration,
    max_delay: Duration,
    /// The shorter wait for a lone working-tree change, and how long nothing
    /// may have changed before one.
    lone_change: Option<(Duration, Duration)>,
    /// The last event of all, flushed or not.
    last_activity: Option<Instant>,
    /// Whether the pending changes began after a quiet spell.
    after_quiet: bool,
}

impl DebouncedChange {
    fn new(debounce: Duration, max_delay: Duration) -> Self {
        Self {
            pending: None,
            first_event_at: None,
            last_event_at: None,
            debounce,
            max_delay,
            lone_change: None,
            last_activity: None,
            after_quiet: false,
        }
    }

    /// A file saved in an editor is an event or two with nothing before
    /// them: waiting `debounce` for more only delays the status. Such a
    /// change waits `wait` when nothing changed for `quiet` before it.
    fn with_lone_change(mut self, wait: Duration, quiet: Duration) -> Self {
        self.lone_change = Some((wait, quiet));
        self
    }

    fn for_monitor(config: &MonitorConfig) -> Self {
        let (wait, quiet) = config.lone_change;
        Self::new(config.debounce, config.max_delay).with_lone_change(wait, quiet)
    }

    /// How long after the last event the pending changes are flushed.
    ///
    /// The shorter wait is for the working tree alone: Git writes its own
    /// files in steps, and a flush between two of them loads a state that is
    /// about to change. Events that keep arriving are a tool at work.
    fn wait(&self) -> Duration {
        let (Some((wait, _)), Some(first), Some(last), Some(change)) = (
            self.lone_change,
            self.first_event_at,
            self.last_event_at,
            &self.pending,
        ) else {
            return self.debounce;
        };
        if self.after_quiet && only_worktree(change) && last.duration_since(first) < wait * 2 {
            wait.min(self.debounce)
        } else {
            self.debounce
        }
    }

    fn is_pending(&self) -> bool {
        self.pending.is_some()
    }

    fn push(&mut self, change: RepoExternalChange, now: Instant) -> Option<RepoExternalChange> {
        if self.pending.is_none() {
            self.after_quiet = self.lone_change.is_some_and(|(_, quiet)| {
                self.last_activity
                    .is_none_or(|last| now.saturating_duration_since(last) >= quiet)
            });
        }
        self.last_activity = Some(now);
        self.pending = Some(match self.pending.take() {
            Some(pending) => merge_change(pending, change),
            None => change,
        });
        self.first_event_at.get_or_insert(now);
        self.last_event_at = Some(now);
        self.take_if_max_delay_elapsed(now)
    }

    fn take_if_max_delay_elapsed(&mut self, now: Instant) -> Option<RepoExternalChange> {
        let first = self.first_event_at?;
        if now.duration_since(first) >= self.max_delay {
            self.take()
        } else {
            None
        }
    }

    fn next_timeout(&self, now: Instant) -> Option<Duration> {
        let (first, last) = (self.first_event_at?, self.last_event_at?);
        let due_by_debounce = last + self.wait();
        let due_by_max = first + self.max_delay;
        let due = if due_by_debounce <= due_by_max {
            due_by_debounce
        } else {
            due_by_max
        };
        Some(due.saturating_duration_since(now))
    }

    /// The pending changes once they are due. The shorter wait gives way
    /// while `git_busy`: a checkout holds the index lock from its first file
    /// until the new index is in place.
    fn take_due(
        &mut self,
        now: Instant,
        git_busy: impl FnOnce() -> bool,
    ) -> Option<RepoExternalChange> {
        if !self.is_pending() {
            return None;
        }
        let due = |this: &Self| {
            this.next_timeout(now)
                .is_none_or(|timeout| timeout.is_zero())
        };
        if self.wait() < self.debounce && due(self) && git_busy() {
            self.after_quiet = false;
        }
        if due(self) { self.take() } else { None }
    }

    #[cfg(test)]
    fn take_if_due(&mut self, now: Instant) -> Option<RepoExternalChange> {
        self.take_due(now, || false)
    }

    fn take(&mut self) -> Option<RepoExternalChange> {
        let pending = self.pending.take();
        self.first_event_at = None;
        self.last_event_at = None;
        pending
    }
}

pub(super) struct RepoMonitorManager {
    handles: FxHashMap<RepoId, RepoMonitorHandle>,
    worktree_handles: FxHashMap<(RepoId, u64, PathBuf), RepoMonitorHandle>,
    /// Change count of each running monitor when its repository last stopped
    /// being active; see [`Self::unchanged_since_inactive`].
    inactive_marks: FxHashMap<RepoId, u64>,
    /// Set by tests: no monitor is ever started.
    disabled: bool,
}

impl RepoMonitorManager {
    pub(super) fn new() -> Self {
        Self {
            handles: FxHashMap::default(),
            worktree_handles: FxHashMap::default(),
            inactive_marks: FxHashMap::default(),
            disabled: false,
        }
    }

    /// Records that `repo_id` is about to stop being active while its monitor
    /// keeps running. Call before the switch is reduced: a change flushed
    /// after this mark, even one delivered while the repository was still
    /// active, makes [`Self::unchanged_since_inactive`] false.
    pub(super) fn mark_inactive(&mut self, repo_id: RepoId) {
        match self.handles.get(&repo_id) {
            Some(handle) if handle.has_full_coverage() => {
                self.inactive_marks
                    .insert(repo_id, handle.change_generation.load(Ordering::SeqCst));
            }
            _ => {
                self.inactive_marks.remove(&repo_id);
            }
        }
    }

    pub(super) fn enter_repository(
        &mut self,
        active: &AtomicU64,
        previous: Option<RepoId>,
        next: RepoId,
    ) -> bool {
        if let Some(previous) = previous {
            self.mark_inactive(previous);
        }
        // A racing flush has either advanced the generation or sees the new active tab.
        active.store(next.0, Ordering::SeqCst);
        self.unchanged_since_inactive(next)
    }

    /// Whether `repo_id`'s monitor ran with full coverage and flushed nothing
    /// since [`Self::mark_inactive`]. Consumes the mark.
    pub(super) fn unchanged_since_inactive(&mut self, repo_id: RepoId) -> bool {
        let Some(mark) = self.inactive_marks.remove(&repo_id) else {
            return false;
        };
        self.handles.get(&repo_id).is_some_and(|handle| {
            handle.has_full_coverage() && handle.change_generation.load(Ordering::SeqCst) == mark
        })
    }

    #[cfg(any(test, feature = "test-support"))]
    pub(super) fn disable(&mut self) {
        self.disabled = true;
        self.stop_all();
    }

    /// The metadata walk belongs on the monitor thread, never the store
    /// worker: repositories on slow filesystems must not block UI commands.
    pub(super) fn refresh_on_activation(
        &self,
        repo_id: RepoId,
        context: ActivationContext,
    ) -> bool {
        self.handles.get(&repo_id).is_some_and(|handle| {
            gitcomet_core::wsl::routing_location(&handle.workdir).is_none()
                && handle.monitor_enabled.load(Ordering::Relaxed)
                && !handle.join.is_finished()
                && handle.coverage.get().disabled_reason().is_none()
                && handle
                    .msg_tx
                    .send(MonitorMsg::RefreshOnActivation(context))
                    .is_ok()
        })
    }

    pub(super) fn stop_all(&mut self) {
        for ((repo_id, _, _), handle) in self.worktree_handles.drain() {
            stop_monitor_handle(repo_id, handle, "RepoMonitorManager::stop_all worktree");
        }
        for (repo_id, handle) in self.handles.drain() {
            stop_monitor_handle(repo_id, handle, "RepoMonitorManager::stop_all");
        }
        self.inactive_marks.clear();
    }

    pub(super) fn stop(&mut self, repo_id: RepoId) {
        self.inactive_marks.remove(&repo_id);
        let Some(handle) = self.handles.remove(&repo_id) else {
            return;
        };
        stop_monitor_handle(repo_id, handle, "RepoMonitorManager::stop");
    }

    pub(super) fn running_repo_ids(&self) -> Vec<RepoId> {
        self.handles.keys().copied().collect()
    }

    pub(super) fn is_running(&self, repo_id: RepoId) -> bool {
        self.handles
            .get(&repo_id)
            .is_some_and(|handle| handle.monitor_enabled.load(Ordering::Relaxed))
    }

    #[cfg(test)]
    pub(super) fn barrier_for_test(&self, repo_id: RepoId, reply: mpsc::Sender<()>) {
        if let Some(handle) = self.handles.get(&repo_id) {
            let _ = handle.msg_tx.send(MonitorMsg::Barrier(reply));
        }
    }

    pub(super) fn start(
        &mut self,
        repo_id: RepoId,
        lifetime: u64,
        workdir: PathBuf,
        msg_tx: StoreWorkerSender,
        active_repo_id: Arc<AtomicU64>,
        backend: Arc<dyn GitBackend>,
    ) {
        if self
            .handles
            .get(&repo_id)
            .is_some_and(|handle| handle.lifetime != lifetime || handle.workdir != workdir)
        {
            self.stop(repo_id);
        }
        if self.disabled
            || (WatchDisabledReason::for_path(&workdir).is_some()
                && agent::launcher(&workdir).is_none())
        {
            return;
        }
        let std::collections::hash_map::Entry::Vacant(entry) = self.handles.entry(repo_id) else {
            return;
        };
        entry.insert(spawn_monitor(
            repo_id,
            workdir,
            msg_tx,
            active_repo_id,
            backend,
            MonitorConfig {
                lifetime,
                ..Default::default()
            },
        ));
    }

    pub(super) fn reconcile_worktrees(
        &mut self,
        wanted: Vec<(RepoId, u64, PathBuf)>,
        msg_tx: StoreWorkerSender,
        active_repo_id: Arc<AtomicU64>,
        backend: Arc<dyn GitBackend>,
    ) {
        if self.disabled {
            return;
        }
        let obsolete: Vec<_> = self
            .worktree_handles
            .keys()
            .filter(|key| !wanted.contains(key))
            .cloned()
            .collect();
        for key in obsolete {
            if let Some(handle) = self.worktree_handles.remove(&key) {
                stop_monitor_handle(key.0, handle, "worktree watch closed");
            }
        }
        for key in wanted {
            if WatchDisabledReason::for_path(&key.2).is_some() {
                continue;
            }
            let std::collections::hash_map::Entry::Vacant(entry) =
                self.worktree_handles.entry(key.clone())
            else {
                continue;
            };
            let (repo_id, lifetime, workdir) = key;
            let config = MonitorConfig {
                lifetime,
                leased: Arc::new(AtomicBool::new(true)),
                linked_worktree: Some(workdir.clone()),
                ..Default::default()
            };
            entry.insert(spawn_monitor(
                repo_id,
                workdir,
                msg_tx.clone(),
                active_repo_id.clone(),
                backend.clone(),
                config,
            ));
        }
    }

    /// Whether a watch lease holds `repo_id`, so its changes are delivered
    /// while another repository is active.
    pub(super) fn set_leased(&self, repo_id: RepoId, leased: bool) {
        if let Some(handle) = self.handles.get(&repo_id) {
            handle.leased.store(leased, Ordering::Relaxed);
        }
    }

    pub(super) fn linked_needs_activation(&self, key: &(RepoId, u64, PathBuf)) -> bool {
        // A partial watch can miss edits to an open linked pane even when
        // the checkout's dirty counts haven't changed.
        !self
            .worktree_handles
            .get(key)
            .is_some_and(RepoMonitorHandle::has_full_coverage)
    }

    #[cfg(test)]
    pub(super) fn thread_name_for_test(&self, repo_id: RepoId) -> Option<String> {
        let handle = self.handles.get(&repo_id)?;
        handle.join.thread().name().map(str::to_owned)
    }

    #[cfg(test)]
    pub(super) fn thread_id_for_test(&self, repo_id: RepoId) -> Option<thread::ThreadId> {
        Some(self.handles.get(&repo_id)?.join.thread().id())
    }

    #[cfg(test)]
    pub(super) fn worktree_thread_name_for_test(
        &self,
        key: &(RepoId, u64, PathBuf),
    ) -> Option<String> {
        let handle = self.worktree_handles.get(key)?;
        handle.join.thread().name().map(str::to_owned)
    }

    #[cfg(test)]
    pub(super) fn insert_blocked_monitor_for_test(
        &mut self,
        repo_id: RepoId,
        release_rx: mpsc::Receiver<()>,
        exited_tx: mpsc::Sender<()>,
    ) -> Arc<AtomicBool> {
        let (monitor_tx, monitor_rx) = mpsc::channel::<MonitorMsg>();
        let monitor_enabled = Arc::new(AtomicBool::new(true));
        let join = thread::spawn(move || {
            let _ = monitor_rx.recv();
            let _ = release_rx.recv();
            let _ = exited_tx.send(());
        });
        self.handles.insert(
            repo_id,
            RepoMonitorHandle {
                lifetime: 0,
                workdir: PathBuf::new(),
                msg_tx: monitor_tx,
                join,
                monitor_enabled: Arc::clone(&monitor_enabled),
                leased: Arc::default(),
                change_generation: Arc::default(),
                coverage: Arc::new(MonitorCoverage(Mutex::new(RepoWatchCoverage::Full))),
            },
        );
        monitor_enabled
    }

    #[cfg(test)]
    pub(super) fn bump_change_generation_for_test(&self, repo_id: RepoId) {
        if let Some(handle) = self.handles.get(&repo_id) {
            handle.change_generation.fetch_add(1, Ordering::SeqCst);
        }
    }

    #[cfg(test)]
    pub(super) fn set_coverage_for_test(&self, repo_id: RepoId, coverage: RepoWatchCoverage) {
        if let Some(handle) = self.handles.get(&repo_id) {
            handle.coverage.replace(coverage);
        }
    }
}

struct RepoMonitorHandle {
    lifetime: u64,
    workdir: PathBuf,
    msg_tx: mpsc::Sender<MonitorMsg>,
    join: thread::JoinHandle<()>,
    monitor_enabled: Arc<AtomicBool>,
    leased: Arc<AtomicBool>,
    change_generation: Arc<AtomicU64>,
    coverage: Arc<MonitorCoverage>,
}

impl RepoMonitorHandle {
    fn has_full_coverage(&self) -> bool {
        self.monitor_enabled.load(Ordering::Relaxed)
            && !self.join.is_finished()
            && self.coverage.get() == RepoWatchCoverage::Full
    }
}

#[derive(Default)]
struct MonitorCoverage(Mutex<RepoWatchCoverage>);

impl MonitorCoverage {
    fn get(&self) -> RepoWatchCoverage {
        *self.0.lock().unwrap_or_else(|e| e.into_inner())
    }

    fn replace(&self, next: RepoWatchCoverage) -> RepoWatchCoverage {
        std::mem::replace(&mut *self.0.lock().unwrap_or_else(|e| e.into_inner()), next)
    }
}

/// Named, or the thread shows under its creator's name (the store worker)
/// in profiles and per-thread CPU samples.
fn spawn_monitor(
    repo_id: RepoId,
    workdir: PathBuf,
    msg_tx: StoreWorkerSender,
    active_repo_id: Arc<AtomicU64>,
    backend: Arc<dyn GitBackend>,
    config: MonitorConfig,
) -> RepoMonitorHandle {
    let (monitor_tx, monitor_rx) = mpsc::channel::<MonitorMsg>();
    let monitor_enabled = Arc::new(AtomicBool::new(true));
    let leased = Arc::clone(&config.leased);
    let change_generation = Arc::clone(&config.change_generation);
    let coverage = Arc::clone(&config.coverage);
    let lifetime = config.lifetime;
    let monitored_path = workdir.clone();
    let join = {
        let monitor_tx = monitor_tx.clone();
        let monitor_enabled = Arc::clone(&monitor_enabled);
        thread::Builder::new()
            .name("gitcomet-watch".into())
            .spawn(move || {
                if gitcomet_core::wsl::routing_location(&workdir).is_some() {
                    if let Some(command) = agent::launcher(&workdir) {
                        agent::watch(
                            command,
                            repo_id,
                            msg_tx,
                            active_repo_id,
                            monitor_enabled,
                            config,
                        );
                    }
                    return;
                }
                repo_monitor_thread(
                    repo_id,
                    workdir,
                    msg_tx,
                    monitor_rx,
                    monitor_tx,
                    active_repo_id,
                    monitor_enabled,
                    backend,
                    config,
                )
            })
            .expect("spawn repo monitor thread")
    };
    RepoMonitorHandle {
        lifetime,
        workdir: monitored_path,
        msg_tx: monitor_tx,
        join,
        monitor_enabled,
        leased,
        change_generation,
        coverage,
    }
}

fn stop_monitor_handle(repo_id: RepoId, handle: RepoMonitorHandle, context: &'static str) {
    repo_load_trace::trace!(
        "repo_monitor_stop_requested repo_id={:?} context={}",
        repo_id,
        context
    );
    handle.monitor_enabled.store(false, Ordering::Relaxed);
    send_stop_or_log(&handle.msg_tx, repo_id, context);
    spawn_monitor_join(repo_id, handle.join, context);
}

impl WatchSetupOutcome {
    fn coverage(self) -> RepoWatchCoverage {
        let reason = match self {
            Self::Unavailable => {
                return RepoWatchCoverage::Disabled(WatchDisabledReason::NativeUnavailable);
            }
            Self::Watching { failed_dirs: 0 } => return RepoWatchCoverage::Full,
            Self::Watching { failed_dirs } => RepoWatchDegradedReason::WatchLimitReached {
                unwatched_dirs: failed_dirs,
            },
            Self::PolicyFailed => RepoWatchDegradedReason::IgnorePolicyFailed,
            Self::DiscoveryIncomplete => RepoWatchDegradedReason::DiscoveryIncomplete,
            Self::WorktreeSubdirsSkipped { dir_count } => {
                RepoWatchDegradedReason::TooManyFolders { dir_count }
            }
        };
        RepoWatchCoverage::Partial(reason)
    }

    fn degraded(self) -> bool {
        self.coverage() != RepoWatchCoverage::Full
    }
}

impl MonitorConfig {
    fn publish_coverage(
        &self,
        tx: &StoreWorkerSender,
        repo_id: RepoId,
        outcome: WatchSetupOutcome,
    ) {
        let coverage = outcome.coverage();
        let previous = self.coverage.replace(coverage);
        if previous != coverage {
            tx.send_watch_coverage(
                repo_id,
                self.lifetime,
                &self.enabled,
                self.linked_worktree.is_some(),
                previous,
                coverage,
            );
        }
    }

    /// The watcher is gone until the rebuild publishes again, so neither its
    /// coverage nor an unchanged count can vouch for this gap.
    fn begin_rebuild(&self, outcome: WatchSetupOutcome) {
        if !outcome.degraded() {
            self.coverage.replace(RepoWatchCoverage::Unknown);
        }
        self.change_generation.fetch_add(1, Ordering::SeqCst);
    }
}

/// While degraded (worktree over budget), re-check for recovery at most this often rather than on
/// every idle tick: each re-check rebuilds the backend matcher, which is wasteful to do every 30s
/// for a repo that stays over budget.
const DEGRADED_WATCH_RECHECK_INTERVAL: Duration = Duration::from_secs(120);

/// Whether a degraded-watch recovery re-check is due, given when one was last attempted.
fn recovery_recheck_due(last_attempt: Option<Instant>, now: Instant, interval: Duration) -> bool {
    match last_attempt {
        None => true,
        Some(last) => now.duration_since(last) >= interval,
    }
}

fn trace_repo_monitor_flush(
    source: &'static str,
    repo_id: RepoId,
    change: &RepoExternalChange,
    active_repo: u64,
) {
    repo_load_trace::trace!(
        "repo_monitor_flush source={} repo_id={:?} change_worktree={} change_index={} change_git_state={} active_repo={}",
        source,
        repo_id,
        change.worktree,
        change.index,
        change.git_state,
        active_repo
    );
}

fn resolve_git_dir(workdir: &Path) -> Option<PathBuf> {
    let dot_git = workdir.join(".git");
    let md = fs::metadata(&dot_git).ok()?;

    if md.is_dir() {
        return Some(dot_git);
    }

    if !md.is_file() {
        return None;
    }

    let contents = fs::read_to_string(&dot_git).ok()?;
    let line = contents.lines().next()?.trim();
    let gitdir = line.strip_prefix("gitdir:")?.trim();
    if gitdir.is_empty() {
        return None;
    }

    let path = PathBuf::from(gitdir);
    if path.is_absolute() {
        Some(path)
    } else {
        Some(workdir.join(path))
    }
}

fn merge_change(a: RepoExternalChange, b: RepoExternalChange) -> RepoExternalChange {
    a.union(b)
}

/// Whether nothing but working-tree files changed.
fn only_worktree(change: &RepoExternalChange) -> bool {
    change.worktree
        && !(change.index
            || change.git_state
            || change.tags
            || change.large_file_support
            || change.verification_context
            || change.text_attributes)
}

/// Which event kinds the kernel is asked to deliver.
///
/// `notify::Config::default()` is `EventKindMask::ALL`, which on Linux adds
/// `IN_OPEN` and `IN_CLOSE_NOWRITE` to the inotify mask. `should_ignore_event_kind`
/// discards those — but only after the kernel has queued each one and woken the
/// monitor thread. A repo this app is actively reading (status, diffs, `git blame`)
/// makes its own reads generate them, so they routinely account for well over 99%
/// of all delivered events. Ask for only the kinds `classify_repo_event` can act
/// on; `ACCESS_CLOSE` (`IN_CLOSE_WRITE`) is the one access kind that signals a
/// completed write, and `should_ignore_event_kind` still keeps exactly that one.
#[cfg(any(not(target_os = "macos"), test))]
const WATCHED_EVENT_KINDS: EventKindMask = EventKindMask::CORE.union(EventKindMask::ACCESS_CLOSE);

fn should_ignore_event_kind(event: &notify::Event) -> bool {
    match &event.kind {
        // Reading repo state should not cause a refresh loop; ignore access events except
        // close-after-write which indicates a write has completed. Backends that
        // honour `WATCHED_EVENT_KINDS` no longer deliver the ignored kinds at all;
        // this stays as the portable backstop.
        notify::EventKind::Access(AccessKind::Close(AccessMode::Write)) => false,
        notify::EventKind::Access(_) => true,
        _ => false,
    }
}

fn path_dir_hint(event: &notify::Event) -> Option<bool> {
    match &event.kind {
        notify::EventKind::Create(kind) => match kind {
            notify::event::CreateKind::Folder => Some(true),
            notify::event::CreateKind::File => Some(false),
            _ => None,
        },
        notify::EventKind::Remove(kind) => match kind {
            notify::event::RemoveKind::Folder => Some(true),
            notify::event::RemoveKind::File => Some(false),
            _ => None,
        },
        _ => None,
    }
}

#[cfg(test)]
mod tests;

#[cfg(feature = "benchmarks")]
pub(crate) fn watcher_startup_for_bench(
    root: &Path,
    backend: &dyn GitBackend,
    cancel_during_setup: bool,
) -> (Duration, usize, bool) {
    let enabled = Arc::new(AtomicBool::new(true));
    let cancel = Arc::clone(&enabled);
    let mut config = MonitorConfig::default();
    if cancel_during_setup {
        config.before_registration = Some(Box::new(move || cancel.store(false, Ordering::Relaxed)));
    }
    let (tx, _rx) = mpsc::channel();
    let mut state = monitor::MonitorState::default();
    let started = Instant::now();
    let result = state.setup(root, backend, RepoId(1), &tx, &enabled, &mut config, true);
    let elapsed = started.elapsed();
    let directories = state.plan.dirs.len();
    let ready = matches!(result, monitor::WatchSetup::Ready(..));
    drop(result);
    (elapsed, directories, ready)
}

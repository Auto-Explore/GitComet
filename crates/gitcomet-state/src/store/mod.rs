use crate::model::{AppState, RepoId};
use crate::msg::{Msg, RepoExternalChange, StoreEvent, WatchReport};
use gitcomet_core::path_utils::canonicalize_or_original;
use gitcomet_core::services::{GitBackend, GitRepository};
use rustc_hash::FxHashMap;
use std::hash::{Hash, Hasher};
use std::path::PathBuf;
use std::sync::atomic::AtomicU64;
use std::sync::atomic::Ordering;
use std::sync::{Arc, RwLock, mpsc};
use std::thread;
use std::time::Instant;

mod auto_fetch;
mod auto_fetch_admission;
mod bare_conversion;
mod effects;
mod executor;
mod mutation_gate;
mod navigation_input;
mod reducer;
mod reducer_diagnostics;
mod repo_load_trace;
mod repo_monitor;
mod repository_budget;
mod repository_preferences;
mod repository_registry;
mod repository_requirement;
mod repository_runtime;
pub mod repository_settings;
mod send_diagnostics;
#[cfg(any(test, feature = "test-support"))]
mod test_support;
mod ui_settings;
mod worker_channel;
mod worker_queue;
use worker_queue::DeferredCommands;

use effects::{EffectExecutors, schedule_effect};
use executor::StoreExecutorPool;
use executor::{
    TaskExecutor, default_worker_threads, metadata_worker_threads, repo_load_worker_threads,
};
#[cfg(feature = "benchmarks")]
use reducer::fill_select_diff_inline;
use reducer::prepared::PreparedReduction;
#[cfg(any(test, feature = "benchmarks"))]
use reducer::reduce;
use reducer::{
    fill_path_action_inline, fill_set_active_repo_inline, reduce_prepared,
    reset_conflict_resolutions_inline, set_conflict_region_choice_inline,
};
use repo_monitor::RepoMonitorManager;
use repository_runtime::RepositoryRuntimes;
use send_diagnostics::try_send_state_changed_or_log;
use worker_channel::{StoreInstanceId, StoreWorkerCommand, StoreWorkerSender};

pub use reducer_diagnostics::StoreReducerDiagnostics;
pub use ui_settings::{UiSettingsDraft, UiSettingsWrites};

/// Which filesystem engine and submission queue a store's file operations use.
#[derive(Clone, Copy)]
enum FilesystemScope {
    /// Windows share the process's, so undo history and write order span windows.
    Process,
    /// Tests run concurrently in one process; one must not undo, or queue
    /// behind, another's file operations.
    #[cfg(any(test, feature = "test-support"))]
    Store,
}

impl FilesystemScope {
    fn engine(self) -> &'static std::sync::Mutex<gitcomet_core::filesystem::Filesystem> {
        match self {
            Self::Process => gitcomet_core::filesystem::global(),
            #[cfg(any(test, feature = "test-support"))]
            Self::Store => isolated_filesystem(),
        }
    }

    fn own_queue(self) -> Option<std::sync::LazyLock<TaskExecutor>> {
        match self {
            Self::Process => None,
            #[cfg(any(test, feature = "test-support"))]
            Self::Store => Some(std::sync::LazyLock::new(executor::filesystem_queue)),
        }
    }
}

/// Leaked like the process-wide engine, which is never dropped either.
#[cfg(any(test, feature = "test-support"))]
fn isolated_filesystem() -> &'static std::sync::Mutex<gitcomet_core::filesystem::Filesystem> {
    Box::leak(Box::default())
}

/// Inactive repositories whose file monitors keep running, most recently
/// active first. A macOS FSEvents stream is one recursive registration per
/// root, so a warm monitor costs little; inotify registers every directory,
/// so elsewhere only the active repository is watched.
#[cfg(target_os = "macos")]
const WARM_INACTIVE_REPO_MONITORS: usize = 2;

#[cfg(target_os = "macos")]
fn warm_inactive_repo_monitors(warm_backends: usize) -> usize {
    WARM_INACTIVE_REPO_MONITORS.min(warm_backends)
}

#[cfg(not(target_os = "macos"))]
fn warm_inactive_repo_monitors(_warm_backends: usize) -> usize {
    0
}

/// The `count` most recent open tabs by `recency` that are neither active
/// nor leased, most recent first.
fn warm_inactive_repos(
    state: &AppState,
    count: usize,
    recency: fn(&crate::model::RepoState) -> Option<std::time::SystemTime>,
) -> Vec<RepoId> {
    if count == 0 {
        return Vec::new();
    }
    let mut recent: Vec<_> = state
        .repos
        .iter()
        .filter(|repo| {
            state.active_repo != Some(repo.id)
                && !state.watch_leases.contains_key(&repo.id)
                && matches!(repo.open, crate::model::Loadable::Ready(()))
                && !repo.backend_parked
                && recency(repo).is_some()
        })
        .collect();
    recent.sort_by_key(|repo| std::cmp::Reverse(recency(repo)));
    recent.truncate(count);
    recent.into_iter().map(|repo| repo.id).collect()
}

fn canonicalize_path(path: PathBuf) -> PathBuf {
    canonicalize_or_original(path)
}

fn wanted_worktree_monitors(
    state: &AppState,
    repos: &RepositoryRuntimes,
) -> Vec<(RepoId, u64, PathBuf)> {
    let mut wanted: Vec<_> = state
        .worktree_watch_leases
        .keys()
        .filter(|(id, lifetime, _)| {
            repos.has_repository(id)
                && state
                    .repos
                    .iter()
                    .any(|repo| repo.id == *id && repo.lifetime() == *lifetime)
        })
        .cloned()
        .collect();
    if let Some(repo) = state
        .repos
        .iter()
        .find(|repo| state.active_repo == Some(repo.id))
        && repos.has_repository(&repo.id)
        && let Some(path) = &repo.history_state.worktree_selection
        && path != &repo.spec.workdir
    {
        let selected = (repo.id, repo.lifetime(), path.clone());
        if !wanted.contains(&selected) {
            wanted.push(selected);
        }
    }
    wanted
}

fn activation_refresh_msg(
    state: &AppState,
    refresh: repo_monitor::CheckedActivation,
    deferred_commands: &mut DeferredCommands,
) -> Option<Msg> {
    let repo_id = refresh.repo_id;
    let repo = state.repos.iter().find(|repo| repo.id == repo_id)?;
    let refresh = refresh.into_refresh(repo)?;
    if refresh.refresh_worktree_dirty && state.active_repo == Some(repo_id) {
        deferred_commands.refresh_worktree(repo_id);
    }
    Some(Msg::RepoExternallyChanged {
        repo_id,
        change: refresh.change,
    })
}

fn watch_report_msg(
    state: &AppState,
    repo_id: RepoId,
    lifetime: u64,
    report: WatchReport,
) -> Option<Msg> {
    let repo = state
        .repos
        .iter()
        .find(|repo| repo.id == repo_id && repo.lifetime() == lifetime)?;
    let repeated = match report {
        WatchReport::Coverage(coverage) => coverage == repo.watch_coverage,
        WatchReport::Degraded(_) => false,
    };
    (!repeated).then_some(Msg::RepoWatchReport { repo_id, report })
}

fn make_mut_state_with_diagnostics(state: &mut Arc<AppState>) -> &mut AppState {
    let shared_state_handles = Arc::strong_count(state).saturating_sub(1);
    if shared_state_handles > 0 {
        let clone_started = Instant::now();
        let state = Arc::make_mut(state);
        reducer_diagnostics::record_clone_on_write(shared_state_handles, clone_started.elapsed());
        state
    } else {
        Arc::make_mut(state)
    }
}

fn is_feedback_acknowledgement(msg: &Msg) -> bool {
    msg.class().feedback_acknowledgement
}

#[cfg(test)]
thread_local! {
    static SELECTION_INDEX_BUILDS: std::cell::Cell<usize> = const { std::cell::Cell::new(0) };
}

/// Selected-diff indexes built by `reduce_and_handle` on this thread.
#[cfg(test)]
fn selection_index_builds_for_test() -> usize {
    SELECTION_INDEX_BUILDS.with(std::cell::Cell::get)
}

/// Per-message scratch context for the store worker loop: the shared handles
/// for the reduce-then-handle skeleton plus the effect dispatch machinery.
#[cfg(test)]
static EMPTY_TEST_COMMIT_IDENTITY: std::sync::LazyLock<
    Arc<RwLock<Option<gitcomet_core::commit_identity::CommitIdentityResolver>>>,
> = std::sync::LazyLock::new(|| Arc::new(RwLock::new(None)));

struct WorkerLoopContext<'a> {
    dispatch_epoch: Option<u64>,
    commit_identity:
        &'a Arc<RwLock<Option<gitcomet_core::commit_identity::CommitIdentityResolver>>>,
    thread_state: &'a Arc<RwLock<Arc<AppState>>>,
    active_repo_id: &'a Arc<AtomicU64>,
    event_tx: &'a smol::channel::Sender<StoreEvent>,
    repo_monitors: &'a mut RepoMonitorManager,
    thread_msg_tx: &'a StoreWorkerSender,
    executors: EffectExecutors<'a>,
    backend: &'a Arc<dyn GitBackend>,
    publication: &'a AtomicU64,
    /// Feedback acknowledgements held for the next reducer pass; see
    /// [`is_feedback_acknowledgement`].
    deferred_acknowledgements: &'a mut Vec<(Msg, reducer::prepared::ReducerInputs)>,
    /// Hash of what the last automatic-fetch sync read.
    auto_fetch_inputs: &'a mut Option<u64>,
}

impl WorkerLoopContext<'_> {
    fn sync_auto_fetch(&mut self, repos: &RepositoryRuntimes) {
        let (registrations, settings, sign_in_open) = {
            let state = self
                .thread_state
                .read()
                .unwrap_or_else(|error| error.into_inner());
            let mut settings = state.remote_settings;
            settings.auto_fetch.enabled &= state.git_runtime.is_available();
            let allowed = self
                .thread_msg_tx
                .auto_fetch_allowed
                .load(Ordering::Acquire);
            let registered = state
                .repos
                .iter()
                .filter(|repo| allowed && !repo.is_provisional_external_drop_open());
            // This runs after every message and a coordinator sync is
            // O(tabs), so skip it while nothing it reads has changed.
            let sign_in_open = state.auth_prompt.is_some();
            let mut inputs = rustc_hash::FxHasher::default();
            (allowed, settings, sign_in_open).hash(&mut inputs);
            for repo in registered.clone() {
                repo.id.hash(&mut inputs);
                repo.lifetime_id().hash(&mut inputs);
                repo.spec.workdir.hash(&mut inputs);
                repo.opened_or_swept_common_dir().hash(&mut inputs);
                repos
                    .repository(&repo.id)
                    .map(|repository| Arc::as_ptr(repository).cast::<()>())
                    .hash(&mut inputs);
                (state.active_repo == Some(repo.id)).hash(&mut inputs);
                repo.needs_auto_fetch_refresh().hash(&mut inputs);
            }
            let inputs = inputs.finish();
            if *self.auto_fetch_inputs == Some(inputs) && self.thread_msg_tx.is_alive() {
                return;
            }
            *self.auto_fetch_inputs = Some(inputs);
            let registrations = registered
                .map(|repo| auto_fetch::Registration {
                    repo_id: repo.id,
                    lifetime: repo.lifetime_id(),
                    workdir: repo.spec.workdir.clone(),
                    common_dir: repo
                        .opened_or_swept_common_dir()
                        .map(std::path::Path::to_path_buf),
                    repository: repos.repository(&repo.id).cloned(),
                    active: state.active_repo == Some(repo.id),
                    needs_refresh: repo.needs_auto_fetch_refresh(),
                })
                .collect();
            (registrations, settings, sign_in_open)
        };
        self.thread_msg_tx
            .sync_auto_fetch(registrations, settings, sign_in_open, self.backend);
    }

    /// Native notifications can be lost (including across sandbox mounts).
    /// Always check working changes, but compare Git metadata before making
    /// every focus event reload the same history and reference lists.
    fn refresh_activated_repo(
        &mut self,
        repos: &mut RepositoryRuntimes,
        id_alloc: &AtomicU64,
        repo_id: RepoId,
    ) {
        let (context, unwatched_linked) = {
            let state = self.thread_state.read().unwrap_or_else(|e| e.into_inner());
            let unwatched_linked: Vec<_> = wanted_worktree_monitors(&state, repos)
                .into_iter()
                .filter(|key| key.0 == repo_id && self.repo_monitors.linked_needs_activation(key))
                .collect();
            let context = state
                .repos
                .iter()
                .find(|repo| repo.id == repo_id)
                .map(repo_monitor::ActivationContext::for_repo);
            (context, unwatched_linked)
        };
        let refresh_message = if context
            .is_some_and(|context| self.repo_monitors.refresh_on_activation(repo_id, context))
        {
            // The monitor will report the checked change.
            Msg::RepoActivated { repo_id }
        } else {
            Msg::RepoExternallyChanged {
                repo_id,
                change: RepoExternalChange::all(),
            }
        };
        let (message, inputs) =
            PreparedReduction::for_worker(refresh_message, self.thread_state, repos).into_parts();
        self.reduce_and_handle(repos, id_alloc, |app_state, repos, _| {
            let mut effects = reduce_prepared(&inputs, repos, id_alloc, app_state, message);
            // The activation's own scan of every checkout covers their dirty
            // state and reloads an open diff of theirs when it lands.
            for (_, lifetime, path) in &unwatched_linked {
                effects.extend(reducer::repo_watch::reload_linked_worktree_sessions(
                    app_state,
                    repo_id,
                    *lifetime,
                    path,
                    &RepoExternalChange::all(),
                ));
            }
            effects.push(crate::msg::Effect::Control(
                crate::msg::ControlEffect::RefreshRepositoryMode { repo_id },
            ));
            // A day-long session gets its daily check on focus; the reducer
            // throttles it hourly.
            effects.extend(reducer::maintenance::request_check(
                &inputs, app_state, repo_id,
            ));
            effects
        });
    }

    /// Runs one reducer under the write lock, records its pass, and dispatches
    /// its effects.
    ///
    /// Every reducer funnels through this so the lock/timing/effect-dispatch
    /// skeleton lives in one place. Inline reducers keep their canonical
    /// wrappers; active-repo switching specifically continues through
    /// [`fill_set_active_repo_inline`] and its navigation/finalization logic.
    fn reduce_and_handle<I>(
        &mut self,
        repos: &mut RepositoryRuntimes,
        id_alloc: &AtomicU64,
        reduce_with: impl FnOnce(&mut AppState, &mut RepositoryRuntimes, &mut RepoMonitorManager) -> I,
    ) where
        I: IntoIterator<Item = crate::msg::Effect>,
    {
        let (effects, state, reduce_duration, publication) = {
            let mut app_state = self.thread_state.write().unwrap_or_else(|e| e.into_inner());
            let mutable = make_mut_state_with_diagnostics(&mut app_state);
            let reduce_started = Instant::now();
            for (acknowledgement, inputs) in self.deferred_acknowledgements.drain(..) {
                reduce_prepared(&inputs, repos, id_alloc, mutable, acknowledgement);
            }
            let effects = reduce_with(mutable, repos, self.repo_monitors);
            if let Some(epoch) = self.dispatch_epoch {
                mutable.nav_dispatch_ack = epoch;
            }
            repository_registry::update_repositories(
                self.thread_msg_tx.store_id().get(),
                mutable,
                repos,
            );
            let reduce_duration = reduce_started.elapsed();
            reducer_diagnostics::record_reducer_pass(reduce_duration);
            // Bumped under the write lock, so a reader holding the read lock
            // sees the sequence number of exactly the state it cloned.
            let publication = self.publication.fetch_add(1, Ordering::Relaxed) + 1;
            (
                effects,
                Arc::clone(&app_state),
                reduce_duration,
                publication,
            )
        };
        gitcomet_core::op_trace::record_current(
            gitcomet_core::op_trace::Stage::Reduced,
            "reduce",
            gitcomet_core::op_trace::duration_ns(reduce_duration),
            publication,
        );
        #[cfg(test)]
        if let Some(after_publication) = self
            .thread_msg_tx
            .test_tasks
            .after_publication
            .lock()
            .unwrap()
            .take()
        {
            after_publication();
        }
        // Reducers also close repositories indirectly (for example, after
        // removing a worktree). Dispose the retired owners here,
        // outside the state lock and before any replacement work is scheduled.
        repos.release_retired();
        // Cancel changed/cleared selections before dispatching their effects,
        // outside the state write lock. Index selections once, including absent
        // repos as cleared selections, instead of scanning all repos per token.
        // Most messages arrive with no selected-diff load in flight, so build
        // the index only for the first token that has one.
        let mut selections: Option<FxHashMap<_, _>> = None;
        for (id, token) in repos.load_scopes_mut() {
            if !token.has_selected_diff_work() {
                continue;
            }
            let selections = selections.get_or_insert_with(|| {
                #[cfg(test)]
                SELECTION_INDEX_BUILDS.with(|builds| builds.set(builds.get() + 1));
                state
                    .repos
                    .iter()
                    .map(|repo| {
                        (
                            repo.id,
                            repo.diff_state
                                .diff_target
                                .as_ref()
                                .map(|target| (target, repo.diff_state.diff_target_rev)),
                        )
                    })
                    .collect()
            });
            token.cancel_stale_selected_diff(selections.get(id).copied().flatten());
        }
        drop(selections);
        drop(state);
        self.handle_effects(repos, effects);
        self.park_cold_repositories(repos);
    }

    /// With no window left to notify, apply accepted tab commands in order
    /// solely to produce their session updates. Keep the normal reducers,
    /// but do not open backends, start watchers or schedule fresh Git work.
    fn persist_retiring_tabs(
        &self,
        repos: &mut RepositoryRuntimes,
        id_alloc: &AtomicU64,
        msg: Msg,
    ) {
        let (msg, inputs) =
            PreparedReduction::for_worker(msg, self.thread_state, repos).into_parts();
        let effects = {
            let mut state = self.thread_state.write().unwrap_or_else(|e| e.into_inner());
            reduce_prepared(&inputs, repos, id_alloc, Arc::make_mut(&mut state), msg)
        };
        repos.release_retired();
        for effect in effects {
            if matches!(effect, crate::msg::Effect::Persistence(_)) {
                schedule_effect(
                    self.executors,
                    self.thread_state,
                    self.backend,
                    repos,
                    self.thread_msg_tx.clone(),
                    effect,
                );
            }
        }
    }

    fn prepare_repo_loads(&mut self, repos: &mut RepositoryRuntimes, msg: &Msg) {
        match msg {
            Msg::RestoreSession { .. } => {
                repo_load_trace::trace!(
                    "restore_session cancelling_all_repo_load_tokens count={}",
                    repos.load_scope_count()
                );
                self.repo_monitors.stop_all();
                repos.cancel_all_loads();
            }
            Msg::CloseRepo { repo_id } | Msg::MoveRepoOut { repo_id } => {
                self.repo_monitors.stop(*repo_id);
                if let Some(token) = repos.take_load_scope(repo_id) {
                    repo_load_trace::trace!(
                        "close_repo cancelling_repo_load_token repo_id={:?} load_epoch={}",
                        repo_id,
                        token.load_epoch
                    );
                    token.cancel();
                }
            }
            Msg::CloseRepos { repo_ids, .. } => {
                for repo_id in repo_ids {
                    self.repo_monitors.stop(*repo_id);
                    if let Some(token) = repos.take_load_scope(repo_id) {
                        repo_load_trace::trace!(
                            "close_repos cancelling_repo_load_token repo_id={:?} load_epoch={}",
                            repo_id,
                            token.load_epoch
                        );
                        token.cancel();
                    }
                }
            }
            Msg::RepoActivated { repo_id } => {
                repo_load_trace::trace!(
                    "repo_activated repo_id={:?} monitor_running={}",
                    repo_id,
                    self.repo_monitors.is_running(*repo_id)
                );
            }
            Msg::Internal(crate::msg::InternalMsg::RepoLoadFinished {
                repo_id,
                load_epoch,
                message,
            }) if matches!(
                message.as_ref(),
                crate::msg::InternalMsg::RepoOpenedErr { .. }
            ) && repos
                .load_scope(repo_id)
                .is_some_and(|token| token.load_epoch == *load_epoch) =>
            {
                repo_load_trace::trace!(
                    "repo_opened_err removing_repo_load_token repo_id={:?} load_epoch={}",
                    repo_id,
                    load_epoch
                );
                repos.take_load_scope(repo_id);
            }
            _ => {}
        }
    }

    fn reduce_message(&mut self, repos: &mut RepositoryRuntimes, id_alloc: &AtomicU64, msg: Msg) {
        let (msg, inputs) =
            PreparedReduction::for_worker(msg, self.thread_state, repos).into_parts();
        let active = self.active_repo_id;
        self.reduce_and_handle(repos, id_alloc, |state, repos, monitors| match msg {
            Msg::Navigation(message) => {
                reducer::navigation::reduce(&inputs, state, message, |previous, next| {
                    monitors.enter_repository(active, previous, next)
                })
            }
            message => reduce_prepared(&inputs, repos, id_alloc, state, message),
        });
    }

    /// Runs once the pass's effects hold their backends: parking then
    /// cancels that work instead of failing it on a missing handle.
    fn park_cold_repositories(&mut self, repos: &mut RepositoryRuntimes) {
        let now = std::time::SystemTime::now();
        let cold = repository_budget::cold_repositories(
            &self.thread_state.read().unwrap_or_else(|e| e.into_inner()),
            repos,
            now,
        );
        if cold.is_empty() {
            return;
        }
        {
            let mut app_state = self.thread_state.write().unwrap_or_else(|e| e.into_inner());
            let mutable = make_mut_state_with_diagnostics(&mut app_state);
            repository_budget::park(mutable, repos, &cold);
            repository_registry::update_repositories(
                self.thread_msg_tx.store_id().get(),
                mutable,
                repos,
            );
            self.publication.fetch_add(1, Ordering::Relaxed);
        }
        repos.release_retired();
        self.handle_effects(repos, std::iter::empty());
    }

    fn handle_effects<I>(&mut self, repos: &mut RepositoryRuntimes, effects: I)
    where
        I: IntoIterator<Item = crate::msg::Effect>,
    {
        self.sync_auto_fetch(repos);
        let active_value = self
            .thread_state
            .read()
            .unwrap_or_else(|e| e.into_inner())
            .active_repo
            .map(|id| id.0)
            .unwrap_or(0);
        self.active_repo_id.store(active_value, Ordering::SeqCst);

        try_send_state_changed_or_log(
            self.event_tx,
            "store worker loop state notification",
            self.thread_msg_tx,
        );

        // Keep filesystem monitoring scoped to the active repository, plus any
        // a watch lease holds, to minimize OS watcher load in large multi-repo
        // sessions. Where watching is cheap, the most recently active tabs stay
        // watched too: switching back then needs neither a watcher rebuild nor
        // a refresh when nothing changed (`unchanged_since_inactive`).
        let (active_repo, watched) = {
            let state = self.thread_state.read().unwrap_or_else(|e| e.into_inner());
            let warm = warm_inactive_repos(
                &state,
                warm_inactive_repo_monitors(
                    repos.warm_repository_count(std::time::SystemTime::now()),
                ),
                |repo| repo.last_active_at,
            );
            let watched = state
                .repos
                .iter()
                .filter(|repo| {
                    state.active_repo == Some(repo.id)
                        || state.watch_leases.contains_key(&repo.id)
                        || warm.contains(&repo.id)
                })
                .map(|repo| {
                    let leased = state.watch_leases.contains_key(&repo.id);
                    (repo.id, repo.lifetime(), repo.spec.workdir.clone(), leased)
                })
                .collect::<Vec<_>>();
            (state.active_repo, watched)
        };

        for repo_id in self.repo_monitors.running_repo_ids() {
            if !repos.has_repository(&repo_id)
                || !watched
                    .iter()
                    .any(|(watched_id, ..)| *watched_id == repo_id)
            {
                self.repo_monitors.stop(repo_id);
            }
        }

        for (repo_id, lifetime, workdir, leased) in watched {
            if repos.has_repository(&repo_id) {
                self.repo_monitors.start(
                    repo_id,
                    lifetime,
                    workdir,
                    self.thread_msg_tx.clone(),
                    Arc::clone(self.active_repo_id),
                    Arc::clone(self.backend),
                );
                self.repo_monitors.set_leased(repo_id, leased);
            }
        }

        let worktrees = {
            let state = self
                .thread_state
                .read()
                .unwrap_or_else(|error| error.into_inner());
            wanted_worktree_monitors(&state, repos)
        };
        self.repo_monitors.reconcile_worktrees(
            worktrees,
            self.thread_msg_tx.clone(),
            Arc::clone(self.active_repo_id),
            Arc::clone(self.backend),
        );

        let mut effects = effects.into_iter().peekable();
        while let Some(mut effect) = effects.next() {
            // A recording commit takes the identity configured for the parent.
            if let crate::msg::Effect::Commit {
                repo_id, identity, ..
            }
            | crate::msg::Effect::RecordSubmoduleCommit {
                repo_id, identity, ..
            } = &mut effect
            {
                let resolver = self
                    .commit_identity
                    .read()
                    .unwrap_or_else(|e| e.into_inner())
                    .clone();
                if let (Some(resolver), Some(repo)) = (resolver, repos.repository(repo_id)) {
                    *identity = resolver(&repo.spec().workdir);
                }
            }
            gitcomet_core::op_trace::record_current(
                gitcomet_core::op_trace::Stage::EffectQueued,
                repo_load_trace::effect_name(&effect),
                0,
                0,
            );
            if repo_load_trace::enabled() {
                let effect_repo_id = repo_load_trace::effect_repo_id(&effect);
                let (load_epoch, workdir) = effect_repo_id.map_or((None, None), |repo_id| {
                    let state = self.thread_state.read().unwrap_or_else(|e| e.into_inner());
                    state
                        .repos
                        .iter()
                        .find(|repo| repo.id == repo_id)
                        .map_or((None, None), |repo| {
                            (Some(repo.load_epoch), Some(repo.spec.workdir.clone()))
                        })
                });
                repo_load_trace::trace!(
                    "scheduling_effect effect={} repo_id={:?} load_epoch={:?} active_repo={:?} workdir={}",
                    repo_load_trace::effect_name(&effect),
                    effect_repo_id,
                    load_epoch,
                    active_repo,
                    workdir.as_ref().map_or("<unknown>", |workdir| workdir
                        .to_str()
                        .unwrap_or("<non-utf8>"))
                );
            }
            let _label =
                gitcomet_core::op_trace::label_scope(repo_load_trace::effect_name(&effect));
            schedule_effect(
                self.executors,
                self.thread_state,
                self.backend,
                repos,
                self.thread_msg_tx.clone(),
                effects::ScheduledEffect::collect(effect, &mut effects),
            );
        }
    }
}

/// Keeps a repository's file watcher running while it is not the active
/// repository. Leases count: the watcher stops when the last is dropped
/// (unless the repository is active). A lease never keeps the store alive.
#[must_use = "dropping the lease releases the watch"]
pub struct WorktreeWatchLease {
    msg_tx: StoreWorkerSender,
    repo_id: RepoId,
    lifetime: u64,
    path: std::path::PathBuf,
}

impl Drop for WorktreeWatchLease {
    fn drop(&mut self) {
        self.msg_tx.dispatch(Msg::WatchWorktree {
            repo_id: self.repo_id,
            lifetime: self.lifetime,
            path: self.path.clone(),
            watch: false,
        });
    }
}

/// A counted watch of one open repository lifetime.
#[must_use = "dropping the lease releases the watch"]
pub struct WatchLease {
    msg_tx: StoreWorkerSender,
    repo_id: RepoId,
    lifetime: u64,
}

impl WatchLease {
    pub fn repo_id(&self) -> RepoId {
        self.repo_id
    }
}

impl Drop for WatchLease {
    fn drop(&mut self) {
        self.msg_tx.dispatch(Msg::ReleaseWatchLease {
            repo_id: self.repo_id,
            lifetime: self.lifetime,
        });
    }
}

impl std::fmt::Debug for WatchLease {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("WatchLease")
            .field("repo_id", &self.repo_id)
            .field("lifetime", &self.lifetime)
            .finish()
    }
}

pub struct AppStore {
    commit_identity: Arc<RwLock<Option<gitcomet_core::commit_identity::CommitIdentityResolver>>>,
    state: Arc<RwLock<Arc<AppState>>>,
    /// Count of reducer passes that published state; see
    /// [`AppStore::snapshot_with_publication`].
    publication: Arc<AtomicU64>,
    msg_tx: StoreWorkerSender,
    public_lifetime: Arc<StorePublicLifetime>,
    backend: Arc<dyn GitBackend>,
}

struct StorePublicLifetime {
    msg_tx: StoreWorkerSender,
    navigation_input: std::sync::Mutex<navigation_input::NavigationInput>,
    removal_barrier: std::sync::Mutex<Option<mpsc::Receiver<u64>>>,
    #[cfg(any(test, feature = "test-support"))]
    history_find_dispatches: AtomicU64,
    /// Lets a test's state hold go; see [`AppStore::hold_state_for_test`].
    #[cfg(any(test, feature = "test-support"))]
    state_hold: std::sync::Mutex<Option<std::sync::mpsc::Sender<()>>>,
}

impl StorePublicLifetime {
    fn new(msg_tx: StoreWorkerSender) -> Self {
        Self {
            msg_tx,
            navigation_input: Default::default(),
            removal_barrier: Default::default(),
            #[cfg(any(test, feature = "test-support"))]
            history_find_dispatches: AtomicU64::new(0),
            #[cfg(any(test, feature = "test-support"))]
            state_hold: Default::default(),
        }
    }
}

impl Drop for StorePublicLifetime {
    fn drop(&mut self) {
        self.msg_tx.shutdown();
    }
}

impl Clone for AppStore {
    fn clone(&self) -> Self {
        Self {
            state: Arc::clone(&self.state),
            commit_identity: Arc::clone(&self.commit_identity),
            publication: Arc::clone(&self.publication),
            msg_tx: self.msg_tx.clone(),
            public_lifetime: Arc::clone(&self.public_lifetime),
            backend: Arc::clone(&self.backend),
        }
    }
}

fn flush_session_updates(
    workers: impl Iterator<Item = mpsc::Sender<StoreWorkerCommand>>,
    writer: &TaskExecutor,
) {
    // A worker barrier accounts for publication and scheduling, not I/O.
    let (reply, responses) = mpsc::channel();
    for sender in workers {
        let _ = sender.send(StoreWorkerCommand::Barrier(reply.clone()));
    }
    drop(reply);
    for _ in responses {}

    let (done, wait) = mpsc::channel();
    writer.spawn(move || {
        let _ = done.send(());
    });
    let _ = wait.recv();
}

impl AppStore {
    /// On exit, let live and retiring stores schedule their accepted tab changes,
    /// then drain the shared session writer, including work from closed windows.
    pub fn flush_session_updates() {
        let workers = repository_registry::workers()
            .into_iter()
            .map(|(_, sender)| sender);
        let writer = TaskExecutor::shared_for_store(StoreExecutorPool::SessionPersist, 1);
        flush_session_updates(workers, &writer);
    }

    pub fn shutdown_background_fetches() {
        auto_fetch::AutoFetchCoordinator::shared().shutdown();
    }

    /// Order an explicit removal after this window's queued tab changes,
    /// leaving any open tabs saved by other windows untouched.
    pub fn forget_recent_repo(&self, workdir: &std::path::Path) {
        self.msg_tx.forget_recent_repo(workdir);
    }

    pub fn set_auto_fetch_allowed(&self, allowed: bool) {
        self.msg_tx.set_auto_fetch_allowed(allowed);
    }

    pub fn reducer_diagnostics() -> StoreReducerDiagnostics {
        reducer_diagnostics::snapshot()
    }

    pub fn new(backend: Arc<dyn GitBackend>) -> (Self, smol::channel::Receiver<StoreEvent>) {
        Self::with_initial_state(
            backend,
            AppState::default(),
            repository_preferences::PreferenceHub::shared(),
            auto_fetch::AutoFetchCoordinator::shared(),
            FilesystemScope::Process,
        )
    }

    fn with_initial_state(
        backend: Arc<dyn GitBackend>,
        initial: AppState,
        preferences: Arc<repository_preferences::PreferenceHub>,
        auto_fetch: Arc<auto_fetch::AutoFetchCoordinator>,
        scope: FilesystemScope,
    ) -> (Self, smol::channel::Receiver<StoreEvent>) {
        let discovery_backend = Arc::clone(&backend);
        let state = Arc::new(RwLock::new(Arc::new(initial)));
        let (command_tx, command_rx) = mpsc::channel::<StoreWorkerCommand>();
        let store_id = StoreInstanceId::next();
        let store_alive = Arc::new(std::sync::atomic::AtomicBool::new(true));
        let registration = repository_registry::subscribe(
            store_id.get(),
            Arc::downgrade(&store_alive),
            command_tx.clone(),
        );
        let msg_tx = StoreWorkerSender::new(
            command_tx,
            Arc::clone(&store_alive),
            store_id,
            preferences,
            auto_fetch,
            scope.engine(),
        );
        // Coalesced "state changed" notifications: at most one pending.
        let (event_tx, event_rx) = smol::channel::bounded::<StoreEvent>(1);

        let commit_identity = Arc::new(RwLock::new(None));
        let thread_commit_identity = Arc::clone(&commit_identity);
        let thread_state = Arc::clone(&state);
        let thread_msg_tx = msg_tx.clone();
        let publication = Arc::new(AtomicU64::new(0));
        let thread_publication = Arc::clone(&publication);
        #[cfg(any(test, feature = "test-support"))]
        let worker_receipt = thread_msg_tx.test_tasks.task();

        let worker = thread::Builder::new().name("gitcomet-store".into()).spawn(move || {
            #[cfg(any(test, feature = "test-support"))]
            let _worker_receipt = worker_receipt;
            // General effects share process-wide workers. Repository loads
            // need a bounded pool per window: blocking opens and filesystem
            // scans in one window must not consume another window's capacity.
            let executor = TaskExecutor::shared_for_store(
                StoreExecutorPool::Primary,
                default_worker_threads(),
            );
            #[allow(unused_mut)]
            let mut repo_load_executor =
                TaskExecutor::named("gitcomet-repo-load", repo_load_worker_threads());
            #[allow(unused_mut)]
            let mut interactive_executor = executor::interactive_queue();
            #[allow(unused_mut)]
            let (mut worktree_scan_executor, mut tab_read_executor) = executor::background_queues();
            let metadata_executor = TaskExecutor::shared_for_store(
                StoreExecutorPool::Metadata,
                metadata_worker_threads(),
            );
            let signature_executor =
                TaskExecutor::shared_for_store(StoreExecutorPool::Signatures, 1);
            let session_persist_executor =
                TaskExecutor::shared_for_store(StoreExecutorPool::SessionPersist, 1);
            // Find scans read all of history, so each window gets its own.
            #[allow(unused_mut)]
            let mut history_find_executor: std::sync::LazyLock<TaskExecutor> =
                std::sync::LazyLock::new(|| {
                    TaskExecutor::named(crate::history_find::HISTORY_FIND_THREAD, 1)
                });
            #[allow(unused_mut)]
            let mut repo_search_executor: std::sync::LazyLock<TaskExecutor> =
                std::sync::LazyLock::new(|| {
                    TaskExecutor::named(
                        &crate::repo_search::REPO_SEARCH_THREAD,
                        crate::repo_search::REPO_SEARCH_WORKERS,
                    )
                });
            #[allow(unused_mut)]
            let mut store_filesystem_executor = scope.own_queue();
            let filesystem_executor = match store_filesystem_executor.as_ref() {
                Some(own) => own,
                None => &executor::FILESYSTEM_QUEUE,
            };
            let mut repos: RepositoryRuntimes = Default::default();
            let mut repo_monitors = RepoMonitorManager::new();
            let id_alloc = AtomicU64::new(1);
            let active_repo_id = Arc::new(AtomicU64::new(0));
            let mut deferred_commands = DeferredCommands::default();
            let mut deferred_acknowledgements = Vec::new();
            let mut auto_fetch_inputs = None;

            while let Ok(command) = deferred_commands.recv(&command_rx) {
                let mut dispatch_epoch = None;
                let (mut msg, stamp) = match command {
                    StoreWorkerCommand::Input { msg, epoch, stamp } => {
                        dispatch_epoch = Some(epoch);
                        (*msg, stamp)
                    }
                    StoreWorkerCommand::Msg(msg) => (*msg, None),
                    StoreWorkerCommand::ForgetRecent(removal) => {
                        effects::forget_recent(&session_persist_executor, thread_msg_tx.clone(), removal);
                        continue;
                    }
                    StoreWorkerCommand::SetAutoFetchAllowed(allowed) => {
                        thread_msg_tx.auto_fetch_allowed.store(allowed, Ordering::Release);
                        let settings = thread_state.read().unwrap_or_else(|error| error.into_inner()).remote_settings;
                        (Msg::SetRemoteSettings(settings), None)
                    }
                    StoreWorkerCommand::Traced(msg, stamp) => (*msg, Some(stamp)),
                    StoreWorkerCommand::WatchCoverage { repo_id, lifetime, enabled, report } => {
                        if !enabled.load(Ordering::Acquire) {
                            continue;
                        }
                        let state = thread_state.read().unwrap_or_else(|e| e.into_inner());
                        let Some(msg) = watch_report_msg(&state, repo_id, lifetime, report) else {
                            continue;
                        };
                        (msg, None)
                    }
                    StoreWorkerCommand::ActivationRefresh(refresh) => {
                        let state = thread_state.read().unwrap_or_else(|e| e.into_inner());
                        let Some(msg) = activation_refresh_msg(&state, *refresh, &mut deferred_commands) else {
                            continue;
                        };
                        (msg, None)
                    }
                    StoreWorkerCommand::Shutdown => break,
                    StoreWorkerCommand::Repository {
                        repo_id,
                        lifetime,
                        reply,
                    } => {
                        let state = thread_state.read().unwrap_or_else(|e| e.into_inner());
                        let repository = state
                            .repos
                            .iter()
                            .any(|repo| repo.id == repo_id && repo.lifetime() == lifetime)
                            .then(|| repos.repository(&repo_id).cloned())
                            .flatten();
                        let _ = reply.send(repository);
                        continue;
                    }
                    #[cfg(any(test, feature = "test-support"))]
                    StoreWorkerCommand::InsertRepoForTest { repo_id, repo } => {
                        let lifetime = thread_state.read().unwrap_or_else(|error| error.into_inner())
                            .repos.iter().find(|repo| repo.id == repo_id)
                            .expect("seed the repository snapshot before inserting its test backend")
                            .lifetime_id();
                        repos.opened(repo_id, lifetime, repo);
                        repos.release_retired();
                        continue;
                    }
                    #[cfg(any(test, feature = "test-support"))]
                    StoreWorkerCommand::DisableRepoMonitorsForTest => {
                        repo_monitors.disable();
                        continue;
                    }
                    StoreWorkerCommand::Barrier(reply) => {
                        let _ = reply.send(thread_publication.load(Ordering::Acquire));
                        continue;
                    }
                    #[cfg(any(test, feature = "test-support"))]
                    StoreWorkerCommand::PauseForTest { parked, release } => {
                        let _ = parked.send(());
                        let _ = release.recv();
                        continue;
                    }
                    #[cfg(test)]
                    StoreWorkerCommand::RepoMonitorBarrierForTest { repo_id, reply } => {
                        repo_monitors.barrier_for_test(repo_id, reply);
                        continue;
                    }
                };

                let retiring = !thread_msg_tx.is_alive();
                if retiring && !msg.activates_repository() && !matches!(msg, Msg::RepoTabs(_) | Msg::RestoreSession { .. }) {
                    continue;
                }
                if is_feedback_acknowledgement(&msg) {
                    deferred_acknowledgements.push(
                        PreparedReduction::for_worker(msg, &thread_state, &repos).into_parts(),
                    );
                    continue;
                }

                thread_msg_tx.refresh_open_preferences(&mut msg);

                // Effects scheduled while handling this message inherit its
                // operation, and so do the messages their tasks send back.
                let _op_scope = stamp.map(|stamp| {
                    gitcomet_core::op_trace::record(
                        gitcomet_core::op_trace::Stage::Received,
                        stamp.op,
                        repo_load_trace::stage_label(&msg),
                        stamp.waited_ns(),
                        deferred_commands.len() as u64,
                    );
                    gitcomet_core::op_trace::scope(stamp.op)
                });

                if repo_load_trace::enabled() {
                    let msg_repo_id = repo_load_trace::msg_repo_id(&msg);
                    let change_flags = repo_load_trace::msg_external_change(&msg).map(|change| {
                        format!(
                            "worktree={},index={},git_state={}",
                            change.worktree, change.index, change.git_state
                        )
                    });
                    repo_load_trace::trace!(
                        "worker received msg={} repo_id={:?} change={} active_repo={:?} queued_tokens={}",
                        repo_load_trace::msg_name(&msg),
                        msg_repo_id,
                        change_flags.as_deref().unwrap_or("-"),
                        thread_state
                            .read()
                            .unwrap_or_else(|e| e.into_inner())
                            .active_repo,
                        repos.load_scope_count()
                    );
                }

                let mut worker_ctx = WorkerLoopContext {
                    dispatch_epoch,
                    commit_identity: &thread_commit_identity,
                    thread_state: &thread_state,
                    active_repo_id: &active_repo_id,
                    event_tx: &event_tx,
                    repo_monitors: &mut repo_monitors,
                    thread_msg_tx: &thread_msg_tx,
                    executors: EffectExecutors {
                        executor: &executor,
                        repo_load_executor: &repo_load_executor,
                        interactive_executor: &interactive_executor,
                        worktree_scan_executor: &worktree_scan_executor,
                        tab_read_executor: &tab_read_executor,
                        metadata_executor: &metadata_executor,
                        signature_executor: &signature_executor,
                        history_find_executor: &history_find_executor,
                        repo_search_executor: &repo_search_executor,
                        session_persist_executor: &session_persist_executor,
                        filesystem_executor,
                    },
                    backend: &backend,
                    publication: &thread_publication,
                    deferred_acknowledgements: &mut deferred_acknowledgements,
                    auto_fetch_inputs: &mut auto_fetch_inputs,
                };

                if retiring {
                    worker_ctx.persist_retiring_tabs(&mut repos, &id_alloc, msg);
                    continue;
                }
                worker_ctx.prepare_repo_loads(&mut repos, &msg);

                match msg {
                    Msg::SetActiveRepo { repo_id } => {
                        let (previous, switching) = {
                            let state = worker_ctx
                                .thread_state
                                .read()
                                .unwrap_or_else(|e| e.into_inner());
                            let known = state.repos.iter().any(|repo| repo.id == repo_id);
                            (state.active_repo, known && state.active_repo != Some(repo_id))
                        };
                        let unchanged = switching && worker_ctx.repo_monitors.enter_repository(&active_repo_id, previous, repo_id);
                        let (_, inputs) = PreparedReduction::for_repo_switch(
                            repo_id, worker_ctx.thread_state, &repos, unchanged,
                        ).into_parts();
                        worker_ctx.reduce_and_handle(
                            &mut repos,
                            &id_alloc,
                            |app_state, _, _| {
                                let mut effects = reducer::SetActiveRepoEffects::new();
                                fill_set_active_repo_inline(
                                    &inputs,
                                    app_state,
                                    repo_id,
                                    unchanged,
                                    &mut effects,
                                );
                                effects
                            },
                        );
                    }
                    Msg::RepoTabs(message) => {
                        worker_ctx.reduce_and_handle(&mut repos, &id_alloc, |app_state, _, _| {
                            reducer::update_repo_tabs(app_state, message)
                        });
                    }
                    Msg::StagePath { repo_id, path } => {
                        worker_ctx.reduce_and_handle(&mut repos, &id_alloc, |app_state, _, _| {
                            let mut effects = reducer::PathActionEffects::new();
                            let effect = crate::msg::Effect::Stage { repo_id, request: crate::msg::StageRequest::path(path) };
                            fill_path_action_inline(app_state, repo_id, effect, &mut effects);
                            effects
                        });
                    }
                    Msg::StagePaths { repo_id, paths } => {
                        worker_ctx.reduce_and_handle(&mut repos, &id_alloc, |app_state, _, _| {
                            let mut effects = reducer::PathActionEffects::new();
                            let effect = crate::msg::Effect::Stage { repo_id, request: paths };
                            fill_path_action_inline(app_state, repo_id, effect, &mut effects);
                            effects
                        });
                    }
                    Msg::UnstagePath { repo_id, path } => {
                        worker_ctx.reduce_and_handle(&mut repos, &id_alloc, |app_state, _, _| {
                            let mut effects = reducer::PathActionEffects::new();
                            let effect = crate::msg::Effect::UnstagePath { repo_id, path };
                            fill_path_action_inline(app_state, repo_id, effect, &mut effects);
                            effects
                        });
                    }
                    Msg::UnstagePaths { repo_id, paths } => {
                        worker_ctx.reduce_and_handle(&mut repos, &id_alloc, |app_state, _, _| {
                            let mut effects = reducer::PathActionEffects::new();
                            let effect = crate::msg::Effect::UnstagePaths { repo_id, paths };
                            fill_path_action_inline(app_state, repo_id, effect, &mut effects);
                            effects
                        });
                    }
                    Msg::ConflictSetRegionChoice {
                        repo_id,
                        path,
                        region_index,
                        choice,
                    } => {
                        worker_ctx.reduce_and_handle(&mut repos, &id_alloc, |app_state, _, _| {
                            set_conflict_region_choice_inline(
                                app_state,
                                repo_id,
                                path,
                                region_index,
                                choice,
                            );
                            Vec::<crate::msg::Effect>::new()
                        });
                    }
                    Msg::ConflictResetResolutions { repo_id, path } => {
                        worker_ctx.reduce_and_handle(&mut repos, &id_alloc, |app_state, _, _| {
                            reset_conflict_resolutions_inline(app_state, repo_id, path);
                            Vec::<crate::msg::Effect>::new()
                        });
                    }
                    Msg::RepoActivated { repo_id } => {
                        worker_ctx.refresh_activated_repo(&mut repos, &id_alloc, repo_id);
                    }
                    msg => worker_ctx.reduce_message(&mut repos, &id_alloc, msg),
                }
            }

            // A flush concurrent with Shutdown either observes no worker
            // (all writes queued), or waits for the receiver to release its
            // barrier before draining the writer.
            drop(registration);
            drop(command_rx);
            repos.clear();
            for repo in &thread_state.read().unwrap_or_else(|e| e.into_inner()).repos {
                repo.history_state.cancel_pending_reads();
            }
            repo_monitors.stop_all();
            #[cfg(any(test, feature = "test-support"))]
            {
                repo_load_executor.join_workers();
                for executor in [&mut interactive_executor, &mut worktree_scan_executor, &mut tab_read_executor, &mut history_find_executor, &mut repo_search_executor]
                    .into_iter()
                    .chain(store_filesystem_executor.as_mut())
                    .filter_map(std::sync::LazyLock::get_mut)
                {
                    executor.join_workers();
                }
                match scope {
                    // Production releases the shared engine at exit (cleanup_on_shutdown).
                    FilesystemScope::Process => {}
                    // Otherwise a test store's engine would leave its staging folders behind.
                    FilesystemScope::Store => thread_msg_tx
                        .filesystem
                        .lock()
                        .unwrap_or_else(|e| e.into_inner())
                        .shutdown(),
                }
            }
        });
        worker.expect("spawn store worker thread");

        (
            Self {
                commit_identity,
                state,
                publication,
                msg_tx: msg_tx.clone(),
                public_lifetime: Arc::new(StorePublicLifetime::new(msg_tx)),
                backend: discovery_backend,
            },
            event_rx,
        )
    }

    /// Installs a resolver for this store only. Resolved identities are copied
    /// into effects, so a queued operation cannot inherit a later window's
    /// selection. Calling this does not write Git configuration.
    pub fn set_commit_identity_resolver(
        &self,
        resolver: Option<gitcomet_core::commit_identity::CommitIdentityResolver>,
    ) {
        let installed = resolver.is_some();
        *self
            .commit_identity
            .write()
            .unwrap_or_else(|e| e.into_inner()) = resolver;
        self.dispatch(Msg::CommitIdentityResolverChanged { installed });
    }

    pub fn dispatch(&self, msg: impl Into<Msg>) {
        let msg = msg.into();
        #[cfg(any(test, feature = "test-support"))]
        if matches!(
            &msg,
            Msg::HistoryFind(crate::history_find::HistoryFindMsg::Find { .. })
        ) {
            self.public_lifetime
                .history_find_dispatches
                .fetch_add(1, Ordering::Relaxed);
        }
        if matches!(
            &msg,
            Msg::RemoveWorktree { .. }
                | Msg::ForceRemoveWorktree { .. }
                | Msg::AnswerForceRemoveWorktreePrompt { force: true, .. }
        ) {
            // A close can arrive before the worker publishes the removal.
            // The latest barrier covers earlier requests in this queue too.
            let mut receipt = self
                .public_lifetime
                .removal_barrier
                .lock()
                .unwrap_or_else(|e| e.into_inner());
            self.dispatch_navigation_input(msg);
            *receipt = Some(self.msg_tx.barrier());
        } else {
            self.dispatch_navigation_input(msg);
        }
    }

    /// True until the worker has either published or rejected all requested
    /// worktree removals. Does not wait for Git to finish running them.
    pub fn has_unpublished_worktree_removal(&self) -> bool {
        let mut receipt = self
            .public_lifetime
            .removal_barrier
            .lock()
            .unwrap_or_else(|e| e.into_inner());
        if receipt
            .as_ref()
            .is_some_and(|reply| matches!(reply.try_recv(), Err(mpsc::TryRecvError::Empty)))
        {
            return true;
        }
        *receipt = None;
        false
    }

    /// Probe the closest repository boundary, including nested repos and .git
    /// files used by linked worktrees. Backend opening validates the boundary.
    pub fn discover_file_repository(
        &self,
        file: &std::path::Path,
    ) -> gitcomet_core::services::Result<Option<PathBuf>> {
        let file = gitcomet_core::filesystem::absolute_identity(file).map_err(|error| {
            gitcomet_core::error::Error::from(error)
                .with_context("resolve file path for repository discovery", Some(file))
        })?;
        for parent in file.parent().into_iter().flat_map(|p| p.ancestors()) {
            if parent.join(".git").symlink_metadata().is_ok() {
                match self.backend.open(parent) {
                    Ok(repository) => return Ok(Some(repository.spec().workdir.clone())),
                    Err(error)
                        if matches!(
                            error.kind(),
                            gitcomet_core::error::ErrorKind::NotARepository
                        ) =>
                    {
                        continue;
                    }
                    Err(error) => return Err(error),
                }
            }
        }
        Ok(None)
    }

    /// Watches this lifetime of `repo_id` until the lease is dropped. Closing
    /// and reopening the repository never transfers an outstanding lease.
    pub fn watch_worktree(
        &self,
        repo_id: RepoId,
        lifetime: u64,
        path: std::path::PathBuf,
    ) -> WorktreeWatchLease {
        self.msg_tx.dispatch(Msg::WatchWorktree {
            repo_id,
            lifetime,
            path: path.clone(),
            watch: true,
        });
        WorktreeWatchLease {
            msg_tx: self.msg_tx.clone(),
            repo_id,
            lifetime,
            path,
        }
    }

    pub fn watch_repository(&self, repo_id: RepoId, lifetime: u64) -> WatchLease {
        self.msg_tx
            .dispatch(Msg::AcquireWatchLease { repo_id, lifetime });
        WatchLease {
            msg_tx: self.msg_tx.clone(),
            repo_id,
            lifetime,
        }
    }

    /// The filesystem engine this store's file operations journal into.
    pub fn filesystem(&self) -> &'static std::sync::Mutex<gitcomet_core::filesystem::Filesystem> {
        self.msg_tx.filesystem
    }

    pub fn snapshot(&self) -> Arc<AppState> {
        #[cfg(any(test, feature = "test-support"))]
        self.release_state_hold_for_test();
        let state = self.state.read().unwrap_or_else(|e| e.into_inner());
        Arc::clone(&state)
    }

    /// Get this lifetime's currently open backend. Waits for the store worker.
    pub fn attached_repository(
        &self,
        repo_id: RepoId,
        lifetime: u64,
    ) -> Option<Arc<dyn GitRepository>> {
        self.msg_tx.repository(repo_id, lifetime)
    }

    /// Reads a backend handle for this repository lifetime on a worker thread.
    /// This waits for the store worker; do not call from the UI thread or a reducer.
    /// An old handle never resolves to a reopened repository with the same id.
    /// A parked tab is read through a handle opened for the caller, which
    /// leaves the tab parked.
    pub fn repository(&self, repo_id: RepoId, lifetime: u64) -> Option<Arc<dyn GitRepository>> {
        self.attached_repository(repo_id, lifetime).or_else(|| {
            let workdir = self
                .snapshot()
                .repos
                .iter()
                .find(|repo| {
                    repo.id == repo_id
                        && repo.lifetime() == lifetime
                        && repo.is_backend_parked()
                        && matches!(repo.open, crate::model::Loadable::Ready(()))
                })?
                .spec
                .workdir
                .clone();
            self.backend.open(&workdir).ok()
        })
    }

    /// [`Self::snapshot`] without blocking: `None` while the reducer holds
    /// the write lock, so a UI thread can take the common uncontended case
    /// inline and fall back to a background hop only when it would wait.
    pub fn try_snapshot(&self) -> Option<Arc<AppState>> {
        match self.state.try_read() {
            Ok(state) => Some(Arc::clone(&state)),
            Err(std::sync::TryLockError::Poisoned(poisoned)) => {
                Some(Arc::clone(&poisoned.into_inner()))
            }
            Err(std::sync::TryLockError::WouldBlock) => None,
        }
    }

    /// [`Self::try_snapshot`] plus the publication sequence number of that
    /// exact state, for correlating UI application with reducer passes.
    pub fn try_snapshot_with_publication(&self) -> Option<(Arc<AppState>, u64)> {
        let state = match self.state.try_read() {
            Ok(state) => state,
            Err(std::sync::TryLockError::Poisoned(poisoned)) => poisoned.into_inner(),
            Err(std::sync::TryLockError::WouldBlock) => return None,
        };
        Some((Arc::clone(&state), self.publication.load(Ordering::Relaxed)))
    }

    /// [`Self::snapshot`] plus its publication sequence number.
    pub fn snapshot_with_publication(&self) -> (Arc<AppState>, u64) {
        let state = self.state.read().unwrap_or_else(|e| e.into_inner());
        (Arc::clone(&state), self.publication.load(Ordering::Relaxed))
    }
}

#[cfg(feature = "benchmarks")]
pub fn dispatch_sync_for_bench(state: &mut AppState, msg: Msg) -> Vec<crate::msg::Effect> {
    let mut repos: RepositoryRuntimes = Default::default();
    let id_alloc = AtomicU64::new(1);
    let reduce_started = Instant::now();
    let effects = reduce(&mut repos, &id_alloc, state, msg);
    reducer_diagnostics::record_reducer_pass(reduce_started.elapsed());
    effects
}

#[cfg(feature = "benchmarks")]
pub(crate) fn with_set_active_repo_inline_for_bench<T>(
    state: &mut AppState,
    repo_id: RepoId,
    f: impl FnOnce(&AppState, &[crate::msg::Effect]) -> T,
) -> T {
    let repos = RepositoryRuntimes::default();
    let mut effects = reducer::SetActiveRepoEffects::new();
    let (_, inputs) =
        PreparedReduction::new(Msg::SetActiveRepo { repo_id }, state, &repos).into_parts();
    fill_set_active_repo_inline(&inputs, state, repo_id, false, &mut effects);
    f(state, &effects)
}

#[cfg(feature = "benchmarks")]
pub(crate) fn with_reorder_repo_tabs_inline_for_bench<T>(
    state: &mut AppState,
    repo_id: RepoId,
    insert_before: Option<RepoId>,
    f: impl FnOnce(&AppState, &[crate::msg::Effect]) -> T,
) -> T {
    let effects = reducer::update_repo_tabs(
        state,
        crate::msg::RepoTabsMsg::Reorder {
            source: crate::msg::RepoTabSource::Standalone(repo_id),
            insert_before,
        },
    );
    f(state, &effects)
}

#[cfg(feature = "benchmarks")]
pub(crate) fn with_select_diff_inline_for_bench<T>(
    state: &mut AppState,
    repo_id: RepoId,
    target: gitcomet_core::domain::DiffTarget,
    f: impl FnOnce(&AppState, &[crate::msg::Effect]) -> T,
) -> T {
    let repos = RepositoryRuntimes::default();
    let mut effects = reducer::SelectDiffEffects::new();
    let (message, inputs) =
        PreparedReduction::new(Msg::SelectDiff { repo_id, target }, state, &repos).into_parts();
    let Msg::SelectDiff { target, .. } = message else {
        unreachable!("prepared selection retains its message")
    };
    fill_select_diff_inline(&inputs, state, repo_id, target, false, &mut effects);
    f(state, &effects)
}

#[cfg(feature = "benchmarks")]
#[inline]
pub(crate) fn with_path_action_inline_for_bench<T>(
    state: &mut AppState,
    repo_id: RepoId,
    effect: crate::msg::Effect,
    f: impl FnOnce(&AppState, &[crate::msg::Effect]) -> T,
) -> T {
    let mut effects = reducer::PathActionEffects::new();
    fill_path_action_inline(state, repo_id, effect, &mut effects);
    f(state, &effects)
}

#[cfg(feature = "benchmarks")]
#[inline]
pub(crate) fn set_conflict_region_choice_inline_for_bench(
    state: &mut AppState,
    repo_id: RepoId,
    path: crate::msg::RepoPath,
    region_index: usize,
    choice: crate::msg::ConflictRegionChoice,
) {
    set_conflict_region_choice_inline(state, repo_id, path, region_index, choice);
}

#[cfg(feature = "benchmarks")]
#[inline]
pub(crate) fn reset_conflict_resolutions_inline_for_bench(
    state: &mut AppState,
    repo_id: RepoId,
    path: crate::msg::RepoPath,
) {
    reset_conflict_resolutions_inline(state, repo_id, path);
}

#[cfg(test)]
mod path_tests {
    use super::canonicalize_path;
    use std::fs;
    use std::path::PathBuf;
    use std::time::{SystemTime, UNIX_EPOCH};

    fn unique_temp_path(label: &str) -> PathBuf {
        let suffix = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .unwrap_or_default()
            .as_nanos();
        std::env::temp_dir().join(format!(
            "gitcomet-state-{label}-{}-{suffix}",
            std::process::id()
        ))
    }

    #[test]
    fn canonicalize_path_keeps_missing_path() {
        let missing = unique_temp_path("missing");
        let _ = fs::remove_file(&missing);
        let _ = fs::remove_dir_all(&missing);

        assert_eq!(canonicalize_path(missing.clone()), missing);
    }

    #[test]
    fn canonicalize_path_resolves_existing_path() {
        let root = unique_temp_path("existing");
        let nested = root.join("nested");
        fs::create_dir_all(&nested).expect("test directory to be created");

        let input = nested.join("..");
        let actual = canonicalize_path(input);

        #[cfg(not(windows))]
        {
            let expected = fs::canonicalize(&root).expect("canonical path for existing directory");
            assert_eq!(actual, expected);
        }

        #[cfg(windows)]
        {
            use std::path::{Component, Prefix};

            assert_eq!(actual.file_name(), root.file_name());
            let has_verbatim_prefix = matches!(
                actual.components().next(),
                Some(Component::Prefix(prefix))
                    if matches!(
                        prefix.kind(),
                        Prefix::Verbatim(_)
                            | Prefix::VerbatimDisk(_)
                            | Prefix::VerbatimUNC(_, _)
                    )
            );
            assert!(!has_verbatim_prefix);
        }

        let _ = fs::remove_dir_all(&root);
    }
}

#[cfg(test)]
mod tests;

#[cfg(feature = "benchmarks")]
pub(crate) use repo_monitor::watcher_startup_for_bench;

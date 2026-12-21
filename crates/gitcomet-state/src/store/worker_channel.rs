use crate::msg::{Msg, WatchReport};
use gitcomet_core::op_trace;
use gitcomet_core::services::CancellationToken;
use gitcomet_core::services::GitRepository;
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::{Arc, mpsc};

use super::RepoId;
use super::repo_load_trace;
use super::send_diagnostics::{self, SendFailureKind};

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub(super) struct StoreInstanceId(u64);

impl StoreInstanceId {
    pub(super) fn next() -> Self {
        static NEXT_STORE_ID: AtomicU64 = AtomicU64::new(1);
        Self(NEXT_STORE_ID.fetch_add(1, Ordering::Relaxed))
    }

    pub(super) fn get(self) -> u64 {
        self.0
    }
}

pub(super) enum StoreWorkerCommand {
    Msg(Box<Msg>),
    SetAutoFetchAllowed(bool),
    ForgetRecent(Arc<crate::session::PendingRecentRemoval>),
    /// A message sent while operation tracing is on, carrying the sender's
    /// operation and enqueue time. Handled exactly like [`Self::Msg`].
    Traced(Box<Msg>, op_trace::Stamp),
    Input {
        msg: Box<Msg>,
        epoch: u64,
        stamp: Option<op_trace::Stamp>,
    },
    /// An asynchronous selection, valid only for the input that requested it.
    NavigationReply {
        msg: Box<Msg>,
        epoch: u64,
        stamp: Option<op_trace::Stamp>,
    },
    ActivationRefresh(Box<super::repo_monitor::CheckedActivation>),
    WatchCoverage {
        repo_id: RepoId,
        lifetime: u64,
        enabled: Arc<AtomicBool>,
        report: WatchReport,
    },
    Shutdown,
    Repository {
        repo_id: RepoId,
        lifetime: u64,
        reply: mpsc::Sender<Option<Arc<dyn GitRepository>>>,
    },
    #[cfg(any(test, feature = "test-support"))]
    InsertRepoForTest {
        repo_id: RepoId,
        repo: Arc<dyn GitRepository>,
    },
    /// Keeps the worker from starting repository monitors: tests over real
    /// repositories that do not test watching stay free of watcher refreshes.
    #[cfg(any(test, feature = "test-support"))]
    DisableRepoMonitorsForTest,
    /// An ordering barrier, never a priority control command.
    Barrier(mpsc::Sender<u64>),
    #[cfg(any(test, feature = "test-support"))]
    PauseForTest {
        parked: mpsc::Sender<()>,
        release: mpsc::Receiver<()>,
    },
    #[cfg(test)]
    RepoMonitorBarrierForTest {
        repo_id: RepoId,
        reply: mpsc::Sender<()>,
    },
}

#[cfg(any(test, feature = "test-support"))]
struct WorkerPause(mpsc::Sender<()>);

#[cfg(any(test, feature = "test-support"))]
impl Drop for WorkerPause {
    fn drop(&mut self) {
        let _ = self.0.send(());
    }
}

#[derive(Clone)]
enum StoreWorkerSenderInner {
    Command(mpsc::Sender<StoreWorkerCommand>),
    #[cfg(test)]
    MsgForTest(mpsc::Sender<Msg>),
}

#[derive(Clone)]
pub(super) struct StoreWorkerSender {
    inner: StoreWorkerSenderInner,
    pub(super) preferences: Arc<super::repository_preferences::PreferenceHub>,
    pub(super) auto_fetch: Arc<super::auto_fetch::AutoFetchCoordinator>,
    pub(super) auto_fetch_allowed: Arc<AtomicBool>,
    pub(super) filesystem: &'static std::sync::Mutex<gitcomet_core::filesystem::Filesystem>,
    alive: Arc<AtomicBool>,
    pub(super) tab_read_cancellation: CancellationToken,
    store_id: StoreInstanceId,
    repo_load_guard: Option<RepoLoadGuard>,
    pub(super) navigation_epoch: Option<u64>,
    cancellation: Option<CancellationToken>,
    #[cfg(any(test, feature = "test-support"))]
    pub(super) test_tasks: Arc<super::test_support::TestTasks>,
}

#[derive(Clone)]
struct RepoLoadGuard {
    repo_id: RepoId,
    load_epoch: crate::model::RepoLoadEpoch,
}

impl StoreWorkerSender {
    pub(super) fn refresh_other_tracking(&self, repo_id: RepoId, repo: &dyn GitRepository) {
        self.auto_fetch.refresh_other_subscribers(
            self.store_id.get(),
            repo_id,
            &repo.spec().workdir,
            &super::auto_fetch::repository_key(repo),
        );
    }

    pub(super) fn forget_recent_repo(&self, path: &std::path::Path) {
        let Some(session_file) = self.preferences.session_path.as_deref() else {
            return;
        };
        match &self.inner {
            StoreWorkerSenderInner::Command(tx) => {
                let removal = crate::session::PendingRecentRemoval::new(session_file, path);
                send_diagnostics::send_or_log(
                    tx,
                    StoreWorkerCommand::ForgetRecent(removal),
                    SendFailureKind::StoreDispatch,
                    "AppStore::forget_recent_repo",
                );
            }
            #[cfg(test)]
            StoreWorkerSenderInner::MsgForTest(_) => {}
        }
    }

    pub(super) fn set_auto_fetch_allowed(&self, allowed: bool) {
        match &self.inner {
            StoreWorkerSenderInner::Command(tx) => {
                let _ = tx.send(StoreWorkerCommand::SetAutoFetchAllowed(allowed));
            }
            #[cfg(test)]
            StoreWorkerSenderInner::MsgForTest(_) => {}
        }
    }

    pub(super) fn sync_auto_fetch(
        &self,
        registrations: Vec<super::auto_fetch::Registration>,
        settings: crate::model::RemoteSettings,
        sign_in_open: bool,
        backend: &Arc<dyn gitcomet_core::services::GitBackend>,
    ) {
        if !self.is_alive() {
            self.auto_fetch.unsubscribe(self.store_id.get());
            return;
        }
        let inner = self.inner.clone();
        let alive = Arc::downgrade(&self.alive);
        let sink = Arc::new(move |event| {
            if !alive
                .upgrade()
                .is_some_and(|alive| alive.load(Ordering::Acquire))
            {
                return;
            }
            let message = match event {
                super::auto_fetch::Event::Updated {
                    repo_id,
                    lifetime,
                    revision,
                    snapshot,
                    result,
                } => crate::msg::InternalMsg::AutoFetchUpdated {
                    repo_id,
                    lifetime,
                    revision,
                    snapshot,
                    result,
                },
                super::auto_fetch::Event::Refresh { repo_id, lifetime } => {
                    crate::msg::InternalMsg::AutoFetchRefresh { repo_id, lifetime }
                }
            };
            match &inner {
                StoreWorkerSenderInner::Command(tx) => {
                    let _ = tx.send(StoreWorkerCommand::Msg(Box::new(Msg::Internal(message))));
                }
                #[cfg(test)]
                StoreWorkerSenderInner::MsgForTest(tx) => {
                    let _ = tx.send(Msg::Internal(message));
                }
            }
        });
        self.auto_fetch
            .set_sign_in_open(self.store_id.get(), sign_in_open);
        self.auto_fetch
            .sync(self.store_id.get(), registrations, settings, backend, sink);
    }

    pub(super) fn repository(
        &self,
        repo_id: RepoId,
        lifetime: u64,
    ) -> Option<Arc<dyn GitRepository>> {
        if !self.is_alive() {
            return None;
        }
        let (reply, receive) = mpsc::channel();
        match &self.inner {
            StoreWorkerSenderInner::Command(sender) => {
                sender
                    .send(StoreWorkerCommand::Repository {
                        repo_id,
                        lifetime,
                        reply,
                    })
                    .ok()?;
                receive.recv().ok().flatten()
            }
            #[cfg(test)]
            StoreWorkerSenderInner::MsgForTest(_) => None,
        }
    }
    pub(super) fn new(
        tx: mpsc::Sender<StoreWorkerCommand>,
        alive: Arc<AtomicBool>,
        store_id: StoreInstanceId,
        preferences: Arc<super::repository_preferences::PreferenceHub>,
        auto_fetch: Arc<super::auto_fetch::AutoFetchCoordinator>,
        filesystem: &'static std::sync::Mutex<gitcomet_core::filesystem::Filesystem>,
    ) -> Self {
        let subscriber_tx = tx.clone();
        let subscriber_alive = Arc::downgrade(&alive);
        preferences.subscribe(
            store_id.get(),
            Box::new(move |snapshot| {
                subscriber_alive
                    .upgrade()
                    .is_some_and(|alive| alive.load(Ordering::Acquire))
                    && subscriber_tx
                        .send(StoreWorkerCommand::Msg(Box::new(
                            Msg::ApplyRepositoryPreferences(snapshot),
                        )))
                        .is_ok()
            }),
        );
        Self {
            preferences,
            auto_fetch,
            auto_fetch_allowed: Arc::new(AtomicBool::new(true)),
            filesystem,
            inner: StoreWorkerSenderInner::Command(tx),
            alive,
            tab_read_cancellation: CancellationToken::new(),
            store_id,
            repo_load_guard: None,
            navigation_epoch: None,
            cancellation: None,
            #[cfg(any(test, feature = "test-support"))]
            test_tasks: Arc::default(),
        }
    }

    #[cfg(test)]
    pub(super) fn for_test_msg_sender(tx: mpsc::Sender<Msg>) -> Self {
        Self {
            inner: StoreWorkerSenderInner::MsgForTest(tx),
            preferences: super::repository_preferences::PreferenceHub::new(
                crate::session::default_session_file_path(),
            ),
            auto_fetch: super::auto_fetch::AutoFetchCoordinator::new(),
            auto_fetch_allowed: Arc::new(AtomicBool::new(true)),
            filesystem: super::isolated_filesystem(),
            alive: Arc::new(AtomicBool::new(true)),
            tab_read_cancellation: CancellationToken::new(),
            store_id: StoreInstanceId(0),
            repo_load_guard: None,
            navigation_epoch: None,
            cancellation: None,
            test_tasks: Arc::default(),
        }
    }

    pub(super) fn refresh_open_preferences(&self, msg: &mut Msg) {
        fn refresh(
            message: &mut crate::msg::InternalMsg,
            hub: &super::repository_preferences::PreferenceHub,
        ) {
            match message {
                crate::msg::InternalMsg::RepoLoadFinished { message, .. } => refresh(message, hub),
                crate::msg::InternalMsg::RepoOpenedOk {
                    preferences: Some(snapshot),
                    ..
                } => {
                    if let Some(latest) = hub.latest(&snapshot.key) {
                        *snapshot = latest;
                    }
                }
                _ => {}
            }
        }
        if let Msg::Internal(message) = msg {
            refresh(message, &self.preferences);
        }
    }

    pub(super) fn store_id(&self) -> StoreInstanceId {
        self.store_id
    }

    pub(super) fn is_alive(&self) -> bool {
        self.alive.load(Ordering::Acquire)
    }

    pub(super) fn is_cancelled(&self) -> bool {
        self.cancellation
            .as_ref()
            .is_some_and(CancellationToken::is_cancelled)
    }

    pub(super) fn with_repo_load_guard(
        &self,
        repo_id: RepoId,
        load_epoch: crate::model::RepoLoadEpoch,
        cancellation: CancellationToken,
    ) -> Self {
        let mut guarded = self.clone();
        guarded.repo_load_guard = Some(RepoLoadGuard {
            repo_id,
            load_epoch,
        });
        guarded.cancellation = Some(cancellation);
        guarded
    }

    pub(super) fn dispatch(&self, msg: Msg) {
        self.send_or_log(
            msg,
            SendFailureKind::StoreDispatch,
            "AppStore::dispatch",
            false,
            None,
        );
    }

    pub(super) fn dispatch_input(&self, msg: Msg, epoch: u64) {
        self.send_or_log(
            msg,
            SendFailureKind::StoreDispatch,
            "AppStore::dispatch",
            false,
            Some(epoch),
        );
    }

    pub(super) fn send_effect_or_log(&self, msg: Msg, context: &'static str) {
        if self.is_cancelled() {
            repo_load_trace::trace!(
                "suppress_effect_message_cancelled msg={} context={}",
                repo_load_trace::msg_name(&msg),
                context
            );
            return;
        }
        repo_load_trace::trace!(
            "send_effect_message msg={} context={}",
            repo_load_trace::msg_name(&msg),
            context
        );
        let msg = self.wrap_effect_message(msg);
        self.send_or_log(msg, SendFailureKind::EffectMessage, context, true, None);
    }

    pub(super) fn send_repo_monitor_or_log(&self, msg: Msg, context: &'static str) {
        self.send_or_log(
            msg,
            SendFailureKind::RepoMonitorMessage,
            context,
            true,
            None,
        );
    }

    pub(super) fn send_watch_coverage(
        &self,
        repo_id: RepoId,
        lifetime: u64,
        enabled: &Arc<AtomicBool>,
        linked: bool,
        previous: crate::model::RepoWatchCoverage,
        coverage: crate::model::RepoWatchCoverage,
    ) {
        if !self.is_alive() {
            return;
        }
        let warning = coverage.warning_since(previous, linked);
        match &self.inner {
            StoreWorkerSenderInner::Command(tx) => {
                let report = match (linked, warning) {
                    (false, _) => WatchReport::Coverage(coverage),
                    (true, Some(warning)) => WatchReport::Degraded(warning),
                    (true, None) => return,
                };
                send_diagnostics::send_or_log(
                    tx,
                    StoreWorkerCommand::WatchCoverage {
                        repo_id,
                        lifetime,
                        enabled: enabled.clone(),
                        report,
                    },
                    SendFailureKind::RepoMonitorMessage,
                    "repository watch coverage",
                );
            }
            #[cfg(test)]
            StoreWorkerSenderInner::MsgForTest(_) => {
                if let Some(warning) = warning {
                    self.send_repo_monitor_or_log(
                        Msg::RepoWatchReport {
                            repo_id,
                            report: WatchReport::Degraded(warning),
                        },
                        "repository watch coverage",
                    );
                }
            }
        }
    }

    pub(super) fn send_activation_refresh_or_log(
        &self,
        refresh: super::repo_monitor::CheckedActivation,
    ) {
        if !self.is_alive() {
            return;
        }
        match &self.inner {
            StoreWorkerSenderInner::Command(tx) => {
                send_diagnostics::send_or_log(
                    tx,
                    StoreWorkerCommand::ActivationRefresh(Box::new(refresh)),
                    SendFailureKind::RepoMonitorMessage,
                    "checked repository activation",
                );
            }
            #[cfg(test)]
            StoreWorkerSenderInner::MsgForTest(_) => self.send_repo_monitor_or_log(
                Msg::RepoExternallyChanged {
                    repo_id: refresh.repo_id,
                    change: refresh.change,
                },
                "checked repository activation test",
            ),
        }
    }

    fn wrap_effect_message(&self, msg: Msg) -> Msg {
        #[cfg(test)]
        if matches!(&self.inner, StoreWorkerSenderInner::MsgForTest(_)) {
            return msg;
        }

        let Some(guard) = &self.repo_load_guard else {
            return msg;
        };
        match msg {
            Msg::Internal(message) => match message {
                crate::msg::InternalMsg::RepoLoadFinished { .. } => Msg::Internal(message),
                message => {
                    repo_load_trace::trace!(
                        "wrap_repo_load_message repo_id={:?} load_epoch={} inner={}",
                        guard.repo_id,
                        guard.load_epoch,
                        repo_load_trace::internal_msg_name(&message)
                    );
                    Msg::Internal(crate::msg::InternalMsg::RepoLoadFinished {
                        repo_id: guard.repo_id,
                        load_epoch: guard.load_epoch,
                        message: Box::new(message),
                    })
                }
            },
            msg => msg,
        }
    }

    fn send_or_log(
        &self,
        msg: Msg,
        kind: SendFailureKind,
        context: &'static str,
        suppress_after_shutdown: bool,
        epoch: Option<u64>,
    ) {
        if suppress_after_shutdown && !self.is_alive() {
            return;
        }

        match &self.inner {
            StoreWorkerSenderInner::Command(tx) => {
                let stamp = op_trace::Stamp::capture();
                if let Some(stamp) = &stamp {
                    op_trace::record(
                        op_trace::Stage::Dispatch,
                        stamp.op,
                        repo_load_trace::stage_label(&msg),
                        0,
                        0,
                    );
                }
                let msg = Box::new(msg);
                let command = match (epoch, self.navigation_epoch, stamp) {
                    (Some(epoch), _, stamp) => StoreWorkerCommand::Input { msg, epoch, stamp },
                    (_, Some(epoch), stamp) => {
                        StoreWorkerCommand::NavigationReply { msg, epoch, stamp }
                    }
                    (_, _, Some(stamp)) => StoreWorkerCommand::Traced(msg, stamp),
                    (_, _, None) => StoreWorkerCommand::Msg(msg),
                };
                send_diagnostics::send_or_log(tx, command, kind, context)
            }
            #[cfg(test)]
            StoreWorkerSenderInner::MsgForTest(tx) => {
                send_diagnostics::send_or_log(tx, msg, kind, context)
            }
        };
    }

    pub(super) fn shutdown(&self) {
        if !self.alive.swap(false, Ordering::AcqRel) {
            return;
        }
        self.tab_read_cancellation.cancel();
        self.preferences.unsubscribe(self.store_id.get());
        self.auto_fetch.unsubscribe(self.store_id.get());

        match &self.inner {
            StoreWorkerSenderInner::Command(tx) => {
                let _ = tx.send(StoreWorkerCommand::Shutdown);
            }
            #[cfg(test)]
            StoreWorkerSenderInner::MsgForTest(_) => {}
        }
    }

    /// Ordered with ordinary messages. A reply means all earlier reductions
    /// have published, including ones which refused to start an operation.
    pub(super) fn barrier(&self) -> mpsc::Receiver<u64> {
        let (reply, receive) = mpsc::channel();
        if self.is_alive() {
            match &self.inner {
                StoreWorkerSenderInner::Command(sender) => {
                    let _ = sender.send(StoreWorkerCommand::Barrier(reply));
                }
                #[cfg(test)]
                StoreWorkerSenderInner::MsgForTest(_) => {}
            }
        }
        receive
    }

    #[cfg(any(test, feature = "test-support"))]
    pub(super) fn pause_worker_for_test(&self) -> impl Drop + use<> {
        let (parked, wait) = mpsc::channel();
        let (guard, release) = mpsc::channel();
        if self.is_alive()
            && let StoreWorkerSenderInner::Command(sender) = &self.inner
        {
            sender
                .send(StoreWorkerCommand::PauseForTest { parked, release })
                .expect("store worker is live");
        } else {
            panic!("a live store worker is required");
        }
        wait.recv().expect("store worker parked");
        WorkerPause(guard)
    }

    #[cfg(test)]
    pub(super) fn repo_monitor_barrier_for_test(&self, repo_id: RepoId) -> mpsc::Receiver<()> {
        let (reply, receive) = mpsc::channel();
        if self.is_alive()
            && let StoreWorkerSenderInner::Command(sender) = &self.inner
        {
            let _ = sender.send(StoreWorkerCommand::RepoMonitorBarrierForTest { repo_id, reply });
        }
        receive
    }

    #[cfg(any(test, feature = "test-support"))]
    pub(super) fn insert_repo_for_test(&self, repo_id: RepoId, repo: Arc<dyn GitRepository>) {
        if !self.is_alive() {
            return;
        }

        match &self.inner {
            StoreWorkerSenderInner::Command(tx) => {
                let _ = tx.send(StoreWorkerCommand::InsertRepoForTest { repo_id, repo });
            }
            #[cfg(test)]
            StoreWorkerSenderInner::MsgForTest(_) => {}
        }
    }

    #[cfg(any(test, feature = "test-support"))]
    pub(super) fn disable_repo_monitors_for_test(&self) {
        if !self.is_alive() {
            return;
        }

        match &self.inner {
            StoreWorkerSenderInner::Command(tx) => {
                let _ = tx.send(StoreWorkerCommand::DisableRepoMonitorsForTest);
            }
            #[cfg(test)]
            StoreWorkerSenderInner::MsgForTest(_) => {}
        }
    }
}

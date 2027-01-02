//! Monitor orchestration: input reloads and coverage decisions meet at one flush.
use super::native_watcher::WATCH_MODE;
use super::*;
use crate::msg::ChangedPaths;

pub(super) const MAX_WORKTREE_WATCH_DIRS: usize = 4096;

#[cfg(windows)]
fn metadata_discovery_required(policy: &PolicySnapshot) -> bool {
    // Recursive native roots already cover metadata descendants. Preserve the
    // old cross-pass deduplication when a Git root also contains the worktree.
    policy
        .git_roots
        .iter()
        .any(|root| policy.workdir.starts_with(root))
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub(super) enum WatchSetupOutcome {
    Unavailable,
    DiscoveryIncomplete,
    Watching { failed_dirs: usize },
    WorktreeSubdirsSkipped { dir_count: usize },
    PolicyFailed,
}

pub(super) enum WatchSetup {
    Ready(MonitorWatcher, WatchSetupOutcome),
    Unavailable,
    Cancelled,
}

#[cfg(test)]
#[derive(Debug)]
pub(super) struct StartupProgress {
    pub phase: &'static str,
    pub attempt: usize,
    pub directories: usize,
}

#[cfg(test)]
impl Default for StartupProgress {
    fn default() -> Self {
        Self {
            phase: "worker-start",
            attempt: 0,
            directories: 0,
        }
    }
}

struct SetupPhase {
    name: &'static str,
    attempt: usize,
    started: Option<Instant>,
}
impl SetupPhase {
    fn new(config: &MonitorConfig, name: &'static str, attempt: usize) -> Self {
        #[cfg(test)]
        if let Some(progress) = &config.startup_progress {
            let mut progress = progress.lock().unwrap_or_else(|e| e.into_inner());
            progress.phase = name;
            progress.attempt = attempt + 1;
        }
        let _ = config;
        Self {
            name,
            attempt: attempt + 1,
            started: repo_load_trace::enabled().then(Instant::now),
        }
    }
}
impl Drop for SetupPhase {
    fn drop(&mut self) {
        if let Some(started) = self.started {
            repo_load_trace::trace!(
                "repo_monitor_setup phase={} attempt={} elapsed_us={}",
                self.name,
                self.attempt,
                started.elapsed().as_micros()
            );
        }
    }
}

pub(super) struct MonitorConfig {
    pub debounce: Duration,
    pub max_delay: Duration,
    /// The wait for a lone working-tree change, in place of `debounce`, and
    /// how long nothing may have changed before one.
    pub lone_change: (Duration, Duration),
    pub idle_tick: Duration,
    pub recovery_interval: Duration,
    pub setup_passes: usize,
    pub dir_limit: usize,
    pub enabled: Arc<AtomicBool>,
    #[cfg(test)]
    pub startup_progress: Option<Arc<std::sync::Mutex<StartupProgress>>>,
    pub before_registration: Option<Box<dyn FnMut() + Send>>,
    /// Set while a watch lease holds this repository: its changes are
    /// delivered even when another repository is active.
    pub leased: Arc<AtomicBool>,
    /// Counts every change this monitor flushes, delivered or not. A monitor
    /// kept running for an inactive repository drops its changes; an unchanged
    /// count across the inactive stretch proves nothing changed meanwhile.
    pub change_generation: Arc<AtomicU64>,
    pub coverage: Arc<MonitorCoverage>,
    pub lifetime: u64,
    pub linked_worktree: Option<PathBuf>,
    #[cfg(test)]
    pub native_events: Option<Arc<AtomicU64>>,
    #[cfg(test)]
    pub native_observations: Option<Arc<NativeObservations>>,
}
impl Default for MonitorConfig {
    fn default() -> Self {
        Self {
            debounce: Duration::from_millis(250),
            max_delay: Duration::from_secs(2),
            lone_change: (Duration::from_millis(50), Duration::from_secs(1)),
            idle_tick: Duration::from_secs(30),
            recovery_interval: DEGRADED_WATCH_RECHECK_INTERVAL,
            setup_passes: 3,
            dir_limit: MAX_WORKTREE_WATCH_DIRS,
            enabled: Arc::new(AtomicBool::new(true)),
            #[cfg(test)]
            startup_progress: None,
            before_registration: None,
            leased: Arc::default(),
            change_generation: Arc::default(),
            coverage: Arc::default(),
            lifetime: 0,
            linked_worktree: None,
            #[cfg(test)]
            native_events: None,
            #[cfg(test)]
            native_observations: None,
        }
    }
}

#[derive(Default)]
pub(super) struct MonitorState {
    pub inputs: WatchInputs,
    pub rules: IgnoreRules,
    pub policy: PolicyCell,
    pub plan: WatchPlan,
    /// Registration can see a missing checkout even when discovery succeeded.
    workdir_unavailable: bool,
}
impl MonitorState {
    pub fn index_locked(&self) -> bool {
        self.snapshot().index_locked()
    }
    pub fn snapshot(&self) -> Arc<PolicySnapshot> {
        self.policy
            .read()
            .unwrap_or_else(|error| error.into_inner())
            .clone()
    }
    pub fn publish(&self, snapshot: PolicySnapshot) {
        *self
            .policy
            .write()
            .unwrap_or_else(|error| error.into_inner()) = Arc::new(snapshot);
    }
    pub fn reload(&mut self, workdir: &Path, backend: &dyn GitBackend, index_only: bool) -> bool {
        repo_load_trace::trace!(
            "repo_monitor_reload scope={} workdir={}",
            if index_only { "index" } else { "all" },
            workdir.display()
        );
        // Bracket failed discovery too. Capturing after an error can record a
        // replacement that arrived during the failed read as already loaded,
        // delaying its recovery until the throttled retry. An unchanged broken
        // policy still waits for that retry instead of reloading on every tick.
        self.inputs.stamps.recapture();
        self.inputs.indexes.recapture();
        match WatchInputs::load(workdir, backend) {
            Ok(mut inputs) => {
                // Retain discovered nested .gitignore inputs between index-only
                // reloads. Link targets are resolved again from those spellings.
                if index_only {
                    inputs.add_inputs(
                        self.inputs
                            .inputs
                            .iter()
                            .filter(|path| {
                                path.starts_with(workdir)
                                    && path.file_name().is_some_and(|name| name == ".gitignore")
                            })
                            .cloned()
                            .collect(),
                    );
                }
                let loaded = self.rules.reload(workdir, backend, &inputs.info);
                self.inputs = inputs;
                loaded
            }
            Err(error) => {
                self.rules.failed = true;
                record_path_failure("discover watch inputs", workdir, error);
                false
            }
        }
    }

    // A checkout can return between the index and policy probes. An index-only
    // reload would accept new stamps without replacing the lost watcher. Even
    // moving the same directory back unchanged must trigger registration.
    fn policy_changed(&self, workdir: &Path) -> bool {
        self.inputs.stamps.changed() || (self.workdir_unavailable && workdir.is_dir())
    }

    fn prepare_registration(&mut self, workdir: &Path, config: &mut MonitorConfig, attempt: usize) {
        #[cfg(test)]
        if let Some(progress) = &config.startup_progress {
            progress
                .lock()
                .unwrap_or_else(|e| e.into_inner())
                .directories = 0;
        }
        self.plan = WatchPlan {
            #[cfg(test)]
            discovery_work: self.plan.discovery_work,
            ..WatchPlan::default()
        };
        self.publish(PolicySnapshot::new(workdir, &self.inputs));
        let _phase = SetupPhase::new(config, "before-registration", attempt);
        if let Some(hook) = &mut config.before_registration {
            hook();
        }
    }

    pub fn setup(
        &mut self,
        workdir: &Path,
        backend: &dyn GitBackend,
        repo_id: RepoId,
        tx: &mpsc::Sender<MonitorMsg>,
        enabled: &Arc<AtomicBool>,
        config: &mut MonitorConfig,
        mut reload: bool,
    ) -> WatchSetup {
        #[cfg(test)]
        let _timing = test_sync::WaitTiming::new("registration");
        config.enabled = Arc::clone(enabled);
        for attempt in 0..config.setup_passes.max(1) {
            if !enabled.load(Ordering::Relaxed) {
                return WatchSetup::Cancelled;
            }
            if reload {
                let _phase = SetupPhase::new(config, "input-reload", attempt);
                self.reload(workdir, backend, false);
            }
            if !enabled.load(Ordering::Relaxed) {
                return WatchSetup::Cancelled;
            }
            self.prepare_registration(workdir, config, attempt);
            if !enabled.load(Ordering::Relaxed) {
                return WatchSetup::Cancelled;
            }
            let root = fs::metadata(workdir);
            self.workdir_unavailable = !root.as_ref().is_ok_and(fs::Metadata::is_dir);
            if self.workdir_unavailable {
                if !enabled.load(Ordering::Relaxed) {
                    return WatchSetup::Cancelled;
                }
                let error = root
                    .err()
                    .unwrap_or_else(|| std::io::ErrorKind::NotADirectory.into());
                record_path_failure("create watcher", workdir, error);
                return WatchSetup::Unavailable;
            }
            // Linux registers each directory in the BFS. Windows establishes
            // recursive root coverage first. macOS needs the final boundaries
            // before creating its streams; recursive coverage includes any
            // directories created during that scan as well.
            #[cfg(not(target_os = "macos"))]
            let _phase = SetupPhase::new(config, "native-registration", attempt);
            #[cfg(not(target_os = "macos"))]
            let (mut watcher, failures) = match MonitorWatcher::new(
                repo_id,
                tx,
                enabled,
                &self.policy,
                &[],
                #[cfg(test)]
                config.native_events.clone(),
                #[cfg(test)]
                config.native_observations.clone(),
            ) {
                Ok(result) => result,
                Err(error) => {
                    if !enabled.load(Ordering::Relaxed) {
                        return WatchSetup::Cancelled;
                    }
                    record_path_failure("create watcher", workdir, error);
                    return WatchSetup::Unavailable;
                }
            };
            #[cfg(not(target_os = "macos"))]
            {
                self.plan.failures += failures;
            }
            #[cfg(not(target_os = "macos"))]
            drop(_phase);
            if !enabled.load(Ordering::Relaxed) {
                return WatchSetup::Cancelled;
            }
            let snapshot = self.snapshot();
            let mut roots: Vec<_> = snapshot.git_roots.iter().cloned().collect();
            roots.sort();
            {
                let _phase = SetupPhase::new(config, "directory-discovery", attempt);
                for (roots, worktree) in [(roots, false), (vec![workdir.to_path_buf()], true)] {
                    #[cfg(windows)]
                    if !worktree && !metadata_discovery_required(&snapshot) {
                        continue;
                    }
                    let complete = self.plan.walk_while(
                        roots,
                        worktree,
                        &snapshot,
                        &mut self.rules,
                        &mut self.inputs,
                        config.dir_limit,
                        |path| {
                            #[cfg(test)]
                            if let Some(progress) = &config.startup_progress {
                                progress
                                    .lock()
                                    .unwrap_or_else(|e| e.into_inner())
                                    .directories += 1;
                            }
                            #[cfg(not(target_os = "macos"))]
                            {
                                watcher.add(path)
                            }
                            #[cfg(target_os = "macos")]
                            {
                                let _ = path;
                                Ok(())
                            }
                        },
                        || enabled.load(Ordering::Relaxed),
                    );
                    if !complete {
                        return WatchSetup::Cancelled;
                    }
                }
            }
            if !enabled.load(Ordering::Relaxed) {
                return WatchSetup::Cancelled;
            }
            let mut snapshot = PolicySnapshot::new(workdir, &self.inputs);
            snapshot
                .excluded_roots
                .extend(self.plan.boundaries.iter().cloned());
            self.publish(snapshot);
            #[cfg(target_os = "macos")]
            let _phase = SetupPhase::new(config, "native-registration", attempt);
            #[cfg(target_os = "macos")]
            let watcher = match MonitorWatcher::new(
                repo_id,
                tx,
                enabled,
                &self.policy,
                &self.plan.boundaries,
                #[cfg(test)]
                config.native_events.clone(),
                #[cfg(test)]
                config.native_observations.clone(),
            ) {
                Ok((watcher, failures)) => {
                    self.plan.failures += failures;
                    watcher
                }
                Err(error) => {
                    if !enabled.load(Ordering::Relaxed) {
                        return WatchSetup::Cancelled;
                    }
                    record_path_failure("create watcher", workdir, error);
                    return WatchSetup::Unavailable;
                }
            };
            #[cfg(target_os = "macos")]
            drop(_phase);
            if !enabled.load(Ordering::Relaxed) {
                return WatchSetup::Cancelled;
            }
            let _phase = SetupPhase::new(config, "policy-revalidation", attempt);
            let stable = !self.inputs.stamps.changed() && !self.inputs.indexes.changed();
            if !enabled.load(Ordering::Relaxed) {
                return WatchSetup::Cancelled;
            }
            if stable || attempt + 1 == config.setup_passes.max(1) {
                if !stable {
                    record_path_failure(
                        "revalidate watch inputs",
                        workdir,
                        "inputs changed during every setup attempt",
                    );
                    self.plan.discovery_incomplete = true;
                }
                let outcome = self.watch_outcome(&watcher, workdir);
                return WatchSetup::Ready(watcher, outcome);
            }
            drop(watcher);
            reload = true;
        }
        unreachable!()
    }

    fn watch_outcome(&self, watcher: &MonitorWatcher, workdir: &Path) -> WatchSetupOutcome {
        if native_watcher::has_worktree_watch(
            WATCH_MODE,
            &watcher.watched,
            workdir,
            &self.plan.worktree_dirs,
        ) {
            self.plan.outcome(&self.rules, &self.inputs, WATCH_MODE)
        } else {
            WatchSetupOutcome::Unavailable
        }
    }

    pub(super) fn apply_directories(
        &mut self,
        effect: &EventEffect,
        watcher: &mut MonitorWatcher,
        config: &MonitorConfig,
    ) {
        let snapshot = self.snapshot();
        let previous_boundaries = self.plan.boundaries.len();
        for path in &effect.dir_removed {
            if !self.plan.dirs.contains(path) && !snapshot.excluded_roots.contains(path) {
                continue;
            }
            watcher.remove_tree(path);
            self.plan.dirs.retain(|dir| !dir.starts_with(path));
            self.plan.worktree_dirs.retain(|dir| !dir.starts_with(path));
            self.plan.boundaries.retain(|dir| !dir.starts_with(path));
        }
        self.plan
            .boundaries
            .extend(effect.new_ignored_dirs.iter().cloned());
        for (path, worktree) in &effect.dir_added {
            if !config.enabled.load(Ordering::Relaxed) {
                return;
            }
            #[cfg(windows)]
            if !worktree && !metadata_discovery_required(&snapshot) {
                continue;
            }
            if !self.plan.walk_while(
                [path.clone()],
                *worktree,
                &snapshot,
                &mut self.rules,
                &mut self.inputs,
                config.dir_limit,
                |dir| watcher.add(dir),
                || config.enabled.load(Ordering::Relaxed),
            ) {
                return;
            }
        }
        if !config.enabled.load(Ordering::Relaxed) {
            return;
        }
        if self.plan.boundaries.len() != previous_boundaries
            || !effect.dir_added.is_empty()
            || !effect.new_ignored_dirs.is_empty()
        {
            let mut next = PolicySnapshot::new(&snapshot.workdir, &self.inputs);
            // Publish once per batch, deduplicating boundaries discovered both
            // by an event and by traversal of its newly added parent.
            self.plan
                .boundaries
                .retain(|dir| next.excluded_roots.insert(dir.clone()));
            self.publish(next);
        }
    }
}

#[derive(Default, Debug, Eq, PartialEq)]
pub(super) struct EventEffect {
    pub change: Option<RepoExternalChange>,
    pub index_dirty: bool,
    pub policy_dirty: bool,
    pub dir_added: Vec<(PathBuf, bool)>,
    pub dir_removed: Vec<PathBuf>,
    pub new_ignored_dirs: Vec<PathBuf>,
}

pub(super) fn summarize(
    snapshot: &PolicySnapshot,
    rules: &mut IgnoreRules,
    event: &notify::Event,
) -> EventEffect {
    let mut effect = EventEffect::default();
    if should_ignore_event_kind(event) {
        return effect;
    }
    if event.need_rescan() || event.paths.is_empty() {
        effect.change = Some(RepoExternalChange::all());
        return effect;
    }
    let mut change = RepoExternalChange {
        worktree: false,
        index: false,
        git_state: false,
        tags: false,
        verification_context: false,
        large_file_support: false,
        text_attributes: false,
        paths: ChangedPaths::none(),
    };
    // The worktree paths behind `change.worktree`; `None` once a change here
    // cannot be pinned to paths (a rule or control file moved).
    let mut worktree_paths: Option<Vec<PathBuf>> = Some(Vec::new());
    let structural = structural_event(event);
    for path in &event.paths {
        let class = snapshot.classify(path);
        // One stat per path, taken lazily: only structural events describe an
        // entry whose kind matters, and every reader below must see the same
        // entry, not whatever replaced it between two calls.
        let mut lstat: Option<Option<fs::Metadata>> = None;
        if class == PathClass::Cache || snapshot.is_git_directory_modify(path, event) {
            continue;
        }
        if class != PathClass::Outside
            && (path
                .file_name()
                .is_some_and(|name| name == ".gitattributes")
                || snapshot
                    .git_roots
                    .iter()
                    .any(|root| path == &root.join("info/attributes")))
        {
            change.text_attributes = true;
        }
        // A regular file holds no inputs. Any input that vanished when it
        // replaced a directory changed its stamp, checked at the same flush;
        // FSEvents can repeat that replacement's flags on later edits.
        if structural
            && snapshot.input_below(path)
            && path != &snapshot.workdir
            && !fs::symlink_metadata(path).is_ok_and(|metadata| metadata.is_file())
        {
            effect.policy_dirty = true;
        }
        // A directory-only ignore rule need not match its replacement file.
        // Rebuild only when the boundary becomes eligible; ignored directory
        // deletion/recreation and events deeper inside it remain quiet.
        if class == PathClass::Excluded
            && structural
            && snapshot.excluded_roots.contains(path)
            && let Ok(relative) = path.strip_prefix(&snapshot.workdir)
        {
            match fs::symlink_metadata(path) {
                Ok(metadata) if !rules.is_ignored_rel(relative, Some(metadata.is_dir())) => {
                    effect.policy_dirty = true;
                    change.worktree = true;
                    worktree_paths = None;
                }
                Err(error) if error.kind() == std::io::ErrorKind::NotFound => {
                    effect.dir_removed.push(path.clone());
                }
                _ => {} // A delayed removal must not unexclude a recreated directory.
            }
        }
        if matches!(class, PathClass::Excluded | PathClass::Outside) {
            continue;
        }
        // A removed watch must be pruned even if its directory became ignored
        // after the last tracked exception was removed from the index.
        if matches!(
            event.kind,
            notify::EventKind::Remove(_)
                | notify::EventKind::Modify(notify::event::ModifyKind::Name(_))
        ) {
            effect.dir_removed.push(path.clone());
        }
        match class {
            PathClass::Control => {
                effect.policy_dirty = true;
                change.worktree = true;
                worktree_paths = None;
            }
            PathClass::ControlEntry => {
                effect.policy_dirty |= structural;
                change.git_state = true;
            }
            PathClass::Index => {
                effect.index_dirty = true;
                change.index = true;
            }
            PathClass::Git { tags } => {
                change.git_state = true;
                change.tags |= tags;
                change.large_file_support |= snapshot.git_roots.iter().any(|root| {
                    path.strip_prefix(root).is_ok_and(|relative| {
                        relative == Path::new("info/attributes")
                            || relative == Path::new("packed-refs")
                            || (relative.starts_with("refs")
                                && relative.file_name().is_some_and(|name| name == "git-annex"))
                    })
                });
            }
            // A directory's own timestamp moves with every lock file inside it.
            PathClass::AnnexSupport { directory } => {
                change.large_file_support |= !directory || structural;
            }
            PathClass::Worktree => {
                let relative = path.strip_prefix(&snapshot.workdir).unwrap();
                if path
                    .file_name()
                    .is_some_and(|name| name == ".gitattributes")
                {
                    // Git reads attributes even when the file itself is ignored.
                    // Excluded parent directories have already been filtered.
                    change.worktree = true;
                    change.large_file_support = true;
                    continue;
                }
                if path.file_name().is_some_and(|name| name == ".gitignore") {
                    if !rules.is_ignored_rel(relative.parent().unwrap_or(Path::new("")), Some(true))
                    {
                        effect.policy_dirty = true;
                        change.worktree = true;
                        // New ignore rules can reveal or hide any path.
                        worktree_paths = None;
                    }
                    continue;
                }
                // A removal describes the old entry, not a directory that may
                // already have replaced a previously visible file at this path.
                // So can a rename source; FSEvents never says which side it was.
                // The ignore matcher treats an unknown kind like a file, so a
                // plain modification needs no stat: its hint is `None` either way.
                let metadata = if structural {
                    lstat
                        .get_or_insert_with(|| fs::symlink_metadata(path).ok())
                        .as_ref()
                } else {
                    None
                };
                let directory = structural
                    && !matches!(
                        event.kind,
                        notify::EventKind::Remove(_)
                            | notify::EventKind::Modify(notify::event::ModifyKind::Name(
                                notify::event::RenameMode::From
                                    | notify::event::RenameMode::Any
                                    | notify::event::RenameMode::Other
                            ))
                    )
                    && path_dir_hint(event) != Some(false)
                    && metadata.is_some_and(|metadata| metadata.is_dir());
                // Backends may type a new entry by following its link (Windows
                // reports a directory symlink as a created folder), but Git
                // sees the link itself, which a directory-only rule never hides.
                let dir_hint = if directory {
                    Some(true)
                } else if metadata.is_some_and(|metadata| metadata.file_type().is_symlink()) {
                    Some(false)
                } else {
                    path_dir_hint(event)
                };
                if rules.is_ignored_rel(relative, dir_hint) {
                    if directory {
                        effect.new_ignored_dirs.push(path.clone());
                    }
                    continue;
                }
                change.worktree = true;
                if let Some(paths) = worktree_paths.as_mut() {
                    paths.push(relative.to_path_buf());
                }
            }
            _ => {}
        }
        if structural
            && path_dir_hint(event) != Some(false)
            && lstat
                .get_or_insert_with(|| fs::symlink_metadata(path).ok())
                .as_ref()
                .is_some_and(|metadata| metadata.is_dir())
        {
            effect
                .dir_added
                .push((path.clone(), class == PathClass::Worktree));
        }
    }
    change.paths = match worktree_paths {
        Some(paths) => ChangedPaths::known(paths),
        None => ChangedPaths::Unknown,
    };
    effect.change = (!change.is_empty()).then_some(change);
    effect
}

pub(super) fn repo_monitor_thread(
    repo_id: RepoId,
    workdir: PathBuf,
    msg_tx: StoreWorkerSender,
    monitor_rx: mpsc::Receiver<MonitorMsg>,
    monitor_tx: mpsc::Sender<MonitorMsg>,
    active_repo_id: Arc<AtomicU64>,
    monitor_enabled: Arc<AtomicBool>,
    backend: Arc<dyn GitBackend>,
    mut config: MonitorConfig,
) {
    let workdir = super::super::canonicalize_path(workdir);
    if !monitor_enabled.load(Ordering::Relaxed) {
        return;
    }
    let mut state = MonitorState::default();
    let initial = state.setup(
        &workdir,
        &*backend,
        repo_id,
        &monitor_tx,
        &monitor_enabled,
        &mut config,
        true,
    );
    let (mut watcher, mut outcome) = match initial {
        WatchSetup::Ready(watcher, outcome) => (Some(watcher), outcome),
        WatchSetup::Unavailable => (None, WatchSetupOutcome::Unavailable),
        WatchSetup::Cancelled => return,
    };
    if !monitor_enabled.load(Ordering::Relaxed) {
        return;
    }
    let change_generation = Arc::clone(&config.change_generation);
    config.publish_coverage(&msg_tx, repo_id, outcome);
    // Watching starts here: a change made during the setup walk is never
    // reported, so a tab left before this point must not count as unchanged.
    change_generation.fetch_add(1, Ordering::SeqCst);
    let registered_at = Instant::now();
    let mut last_recovery = outcome.degraded().then_some(registered_at);
    let mut debouncer = DebouncedChange::for_monitor(&config);
    #[cfg(test)]
    let mut drains = Vec::new();
    let (mut policy_dirty, mut index_dirty) = (false, false);
    let mut rebuild = None;
    let mut idle_at = registered_at + config.idle_tick;
    let mut activation_refresh = super::activation::ActivationRefresh::default();
    let leased = Arc::clone(&config.leased);
    let lifetime = config.lifetime;
    let linked_worktree = config.linked_worktree.clone();
    let flush = |change, activation_context: Option<ActivationContext>| {
        change_generation.fetch_add(1, Ordering::SeqCst);
        let active = active_repo_id.load(Ordering::SeqCst);
        if active == repo_id.0 || leased.load(Ordering::Relaxed) {
            trace_repo_monitor_flush("flush", repo_id, &change, active);
            if let Some(context) = activation_context
                && linked_worktree.is_none()
            {
                msg_tx.send_activation_refresh_or_log(CheckedActivation {
                    repo_id,
                    context,
                    change,
                });
                return;
            }
            msg_tx.send_repo_monitor_or_log(
                match &linked_worktree {
                    Some(path) => Msg::WorktreeExternallyChanged {
                        repo_id,
                        lifetime,
                        path: path.clone(),
                        change,
                    },
                    None => Msg::RepoExternallyChanged { repo_id, change },
                },
                "repo monitor flush",
            );
        }
    };
    loop {
        if !monitor_enabled.load(Ordering::Relaxed) {
            break;
        }
        let now = Instant::now();
        let timeout = debouncer
            .next_timeout(now)
            .unwrap_or(config.idle_tick)
            .min(idle_at.saturating_duration_since(now));
        let mut due_change = None;
        let mut revalidate = false;
        let mut refresh_on_activation = None;
        match monitor_rx.recv_timeout(timeout) {
            Ok(MonitorMsg::Stop) | Err(mpsc::RecvTimeoutError::Disconnected) => break,
            #[cfg(test)]
            Ok(MonitorMsg::Barrier(tx)) => {
                if !monitor_enabled.load(Ordering::Relaxed) {
                    break;
                }
                let _ = tx.send(());
            }
            #[cfg(test)]
            Ok(MonitorMsg::Drain(tx)) => drains.push(tx),
            #[cfg(test)]
            Ok(MonitorMsg::NativeCheckpoint(reply)) => {
                let result = if outcome.degraded() {
                    Err(SyncError::Unavailable("native coverage is degraded"))
                } else if let Some(watcher) = &watcher {
                    watcher.checkpoint()
                } else {
                    Err(SyncError::Unavailable("no native watcher"))
                };
                let _ = reply.send(result);
            }
            #[cfg(test)]
            Ok(MonitorMsg::Revalidate) => revalidate = true,
            Ok(MonitorMsg::RefreshOnActivation(context)) => {
                revalidate = true;
                refresh_on_activation = Some(context);
            }
            Ok(MonitorMsg::Event(result)) => {
                if !monitor_enabled.load(Ordering::Relaxed) {
                    break;
                }
                let snapshot = state.snapshot();
                match result {
                    Ok(event) => match triage(&snapshot, &event) {
                        Triage::Drop => {}
                        Triage::Rescan => {
                            // Lost lifecycle events can invalidate exclusions
                            // even when recursive native roots remain intact.
                            rebuild = Some("rescan");
                            due_change = debouncer.push(RepoExternalChange::all(), Instant::now());
                        }
                        Triage::Relevant => {
                            let effect = summarize(&snapshot, &mut state.rules, &event);
                            policy_dirty |= effect.policy_dirty;
                            index_dirty |= effect.index_dirty;
                            if let Some(watcher) = &mut watcher {
                                if watcher.root_lost(&event, &snapshot) {
                                    rebuild = Some("root-lost");
                                }
                                state.apply_directories(&effect, watcher, &config);
                                // Incremental registration can lose coverage too.
                                // Report it once and let the usual throttled retry
                                // recover, without turning directory events into
                                // immediate full rebuilds.
                                if !state.rules.failed
                                    && (!effect.dir_added.is_empty()
                                        || !effect.dir_removed.is_empty())
                                {
                                    let next = state.watch_outcome(watcher, &workdir);
                                    if next != outcome {
                                        let was_degraded = outcome.degraded();
                                        outcome = next;
                                        config.publish_coverage(&msg_tx, repo_id, outcome);
                                        if outcome.degraded() && !was_degraded {
                                            last_recovery = Some(Instant::now());
                                        }
                                    }
                                }
                            }
                            repo_load_trace::trace!(
                                "monitor_event repo_id={:?} kind={:?} paths={} first={:?} change={:?}",
                                repo_id,
                                event.kind,
                                event.paths.len(),
                                event.paths.first(),
                                effect.change
                            );
                            if let Some(change) = effect.change {
                                due_change = debouncer.push(change, Instant::now());
                            }
                        }
                    },
                    Err(error) => {
                        record_monitor_failure(
                            MonitorFailureKind::Start,
                            "native watcher event",
                            error,
                        );
                        rebuild = Some("native-error");
                        due_change = debouncer.push(RepoExternalChange::all(), Instant::now());
                    }
                }
                if state.rules.failed
                    && !matches!(
                        outcome,
                        WatchSetupOutcome::PolicyFailed | WatchSetupOutcome::Unavailable
                    )
                {
                    outcome = WatchSetupOutcome::PolicyFailed;
                    config.publish_coverage(&msg_tx, repo_id, outcome);
                    rebuild = Some("ignore-lookup");
                    due_change = debouncer
                        .push(RepoExternalChange::all(), Instant::now())
                        .or(due_change);
                }
            }
            Err(mpsc::RecvTimeoutError::Timeout) => {}
        }
        if !monitor_enabled.load(Ordering::Relaxed) {
            break;
        }
        let now = Instant::now();
        due_change = due_change.or_else(|| debouncer.take_due(now, || state.index_locked()));
        let idle = now >= idle_at;
        if idle {
            idle_at = now + config.idle_tick;
        }
        // A test drain can finish already-known work without waiting 30 seconds
        // for an idle tick. It does not manufacture work or advance debounce.
        #[cfg(test)]
        let drain_work = !drains.is_empty()
            && !debouncer.is_pending()
            && (policy_dirty || index_dirty || rebuild.is_some());
        #[cfg(not(test))]
        let drain_work = false;
        if due_change.is_some() || revalidate || idle || drain_work {
            // Reuse the monitor's discovered inputs. Exact control contents
            // complement its cheap metadata stamps when timestamps were kept.
            let activation_probe = refresh_on_activation
                .as_ref()
                .map(|_| super::activation::ActivationRefresh::prepare(&workdir, &state.inputs));
            if let Some(probe) = &activation_probe
                && activation_refresh.needs_discovery(probe.as_ref())
            {
                policy_dirty = true;
            }
            let mut activation_snapshot = activation_probe.and_then(Result::ok);
            index_dirty |= state.inputs.indexes.changed();
            policy_dirty |= state.policy_changed(&workdir);
            if !drain_work
                && outcome.degraded()
                && recovery_recheck_due(last_recovery, now, config.recovery_interval)
            {
                rebuild = Some("recovery");
            }
            let mut loaded = false;
            if policy_dirty {
                rebuild = Some("policy");
            } else if index_dirty && rebuild.is_none() {
                let old_info = state.inputs.info.clone();
                let succeeded = state.reload(&workdir, &*backend, true);
                loaded = true;
                if !succeeded
                    || old_info != state.inputs.info
                    || state.rules.any_boundary_unignored(&state.plan.boundaries)
                    || state.rules.failed
                {
                    rebuild = Some("index-coverage");
                }
                // The index is not a worktree path: no paths are added.
                due_change = Some(merge_change(
                    due_change.unwrap_or(RepoExternalChange {
                        paths: ChangedPaths::none(),
                        ..RepoExternalChange::default()
                    }),
                    RepoExternalChange {
                        index: true,
                        paths: ChangedPaths::none(),
                        ..RepoExternalChange::default()
                    },
                ));
            }
            if let Some(reason) = rebuild.take() {
                repo_load_trace::trace!(
                    "repo_monitor_rebuild reason={} repo_id={:?}",
                    reason,
                    repo_id
                );
                config.begin_rebuild(outcome);
                drop(watcher.take());
                last_recovery = Some(now);
                match state.setup(
                    &workdir,
                    &*backend,
                    repo_id,
                    &monitor_tx,
                    &monitor_enabled,
                    &mut config,
                    !loaded,
                ) {
                    WatchSetup::Ready(new, result) => {
                        watcher = Some(new);
                        outcome = result;
                    }
                    WatchSetup::Unavailable => outcome = WatchSetupOutcome::Unavailable,
                    WatchSetup::Cancelled => break,
                }
                loaded = true;
                config.publish_coverage(&msg_tx, repo_id, outcome);
                debouncer.take();
                due_change = Some(RepoExternalChange {
                    verification_context: policy_dirty,
                    ..RepoExternalChange::all()
                });
            }
            policy_dirty = false;
            index_dirty = false;
            if let Some(context) = &refresh_on_activation {
                if loaded
                    && !activation_snapshot
                        .as_ref()
                        .is_some_and(|snapshot| snapshot.covers(&state.inputs))
                {
                    let current =
                        super::activation::ActivationRefresh::prepare(&workdir, &state.inputs).ok();
                    // Newly discovered paths need a snapshot too. Do not cache
                    // a configuration that changed during that discovery as
                    // though its new include/topology inputs were inspected.
                    activation_snapshot = match (activation_snapshot, current) {
                        (Some(previous), Some(current))
                            if !previous.discovery_still_matches(&current) =>
                        {
                            None
                        }
                        (_, current) => current,
                    };
                }
                if state.rules.failed || outcome == WatchSetupOutcome::Unavailable {
                    activation_snapshot = None;
                }
                let change = activation_refresh.complete(activation_snapshot, context.clone());
                if !monitor_enabled.load(Ordering::Relaxed) {
                    break;
                }
                repo_load_trace::trace!(
                    "repo_activated_refresh repo_id={:?} git_state={} tags={}",
                    repo_id,
                    change.git_state,
                    change.tags,
                );
                // The store validates this reply against current state before
                // deciding whether linked checkouts need a dirty scan.
                due_change = Some(
                    due_change.map_or(change.clone(), |pending| merge_change(pending, change)),
                );
            }
            if let Some(change) = due_change {
                flush(change, refresh_on_activation);
            }
        }
        #[cfg(test)]
        if !debouncer.is_pending() && !policy_dirty && !index_dirty && rebuild.is_none() {
            for request in drains.drain(..) {
                request.finish(
                    watcher
                        .as_ref()
                        .map(|watcher| watcher.test_state.generation),
                    !outcome.degraded() && watcher.is_some(),
                );
            }
        }
    }
    monitor_enabled.store(false, Ordering::Relaxed);
    #[cfg(test)]
    for request in drains {
        let _ = request.reply.send(Err(SyncError::Stopped));
    }
}

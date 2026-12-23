use super::*;

fn counted_monitor(root: &Path) -> (RunningMonitor, Arc<AtomicU64>, Arc<AtomicU64>) {
    let reloads = Arc::new(AtomicU64::new(0));
    let builds = Arc::new(AtomicU64::new(0));
    let count = builds.clone();
    let monitor = RunningMonitor::start_custom(
        root,
        Arc::new(FaultyBackend {
            reloads: reloads.clone(),
            ..Default::default()
        }),
        MonitorConfig {
            before_registration: Some(Box::new(move || {
                count.fetch_add(1, Ordering::Relaxed);
            })),
            ..Default::default()
        },
    );
    // Guarded settling already ended with a complete three-second quiet
    // observation. Only the native-fence fast path still needs that check.
    // There is no intervening mutation here; retain the reload/build counters.
    if monitor.settle() == Settled::NativeFence {
        monitor.quiet();
    }
    (monitor, reloads, builds)
}

#[test]
fn stable_setup_reloads_once() {
    let (_temp, root) = repository();
    let (_monitor, reloads, builds) = counted_monitor(&root);
    assert_eq!(
        reloads.load(Ordering::Relaxed),
        1,
        "stable startup reloaded the backend twice"
    );
    assert_eq!(builds.load(Ordering::Relaxed), 1);
}

#[test]
fn external_commit_refreshes_git_state_without_rebuild() {
    let (_temp, root) = repository();
    let (monitor, _, builds) = counted_monitor(&root);
    builds.store(0, Ordering::Relaxed);
    run_git(&root, &["commit", "--allow-empty", "-m", "External commit"]);
    match monitor.rx.recv_timeout(Duration::from_secs(10)).unwrap() {
        Msg::RepoExternallyChanged { change, .. } => {
            assert!(change.git_state);
            assert_ne!(change, RepoExternalChange::all());
        }
        other => panic!("unexpected message: {other:?}"),
    }
    monitor.settle();
    assert_eq!(
        builds.load(Ordering::Relaxed),
        0,
        "commit replaced native watches"
    );
}

#[test]
fn external_git_add_refreshes_index_without_rebuild() {
    let (_temp, root) = repository();
    fs::write(root.join("file.txt"), "before").unwrap();
    let (monitor, reloads, builds) = counted_monitor(&root);
    reloads.store(0, Ordering::Relaxed);
    builds.store(0, Ordering::Relaxed);
    run_git(&root, &["add", "file.txt"]);
    match monitor.rx.recv_timeout(Duration::from_secs(10)).unwrap() {
        Msg::RepoExternallyChanged { change, .. } => {
            assert!(change.index);
            assert!(!change.worktree && !change.tags);
        }
        other => panic!("unexpected message: {other:?}"),
    }
    monitor.settle();
    assert_eq!(
        builds.load(Ordering::Relaxed),
        0,
        "staging replaced native watches"
    );
    assert_eq!(
        reloads.load(Ordering::Relaxed),
        1,
        "index change loaded multiple snapshots"
    );
}

#[test]
fn staging_in_other_worktree_refreshes_dirty_status() {
    let (_temp, root) = repository();
    let linked_temp = unique_temp_dir("gitcomet-other-worktree-staging");
    let linked = linked_temp.path().join("checkout");
    run_git(
        &root,
        &["worktree", "add", "-b", "linked", linked.to_str().unwrap()],
    );
    fs::write(linked.join("file.txt"), "staged in another checkout").unwrap();
    let (monitor, reloads, builds) = counted_monitor(&root);
    let loaded = reloads.load(Ordering::Relaxed);
    run_git(&linked, &["add", "file.txt"]);
    match monitor.rx.recv_timeout(Duration::from_secs(10)).unwrap() {
        Msg::RepoExternallyChanged { change, .. } => assert!(
            change.git_state,
            "other worktree dirty status requires a Git-state refresh: {change:?}"
        ),
        other => panic!("unexpected message: {other:?}"),
    }
    monitor.settle();
    assert_eq!(reloads.load(Ordering::Relaxed), loaded + 1);
    assert_eq!(builds.load(Ordering::Relaxed), 1);
}

#[cfg(target_os = "linux")]
#[test]
fn recreated_newly_ignored_directory_keeps_native_coverage() {
    let (_temp, root) = repository();
    fs::write(root.join(".gitignore"), "generated/\n").unwrap();
    let relative = "generated/nested/source.txt";
    let file = root.join(relative);
    fs::create_dir_all(file.parent().unwrap()).unwrap();
    fs::write(&file, "tracked exception").unwrap();
    run_git(&root, &["add", "-f", relative]);
    run_git(&root, &["commit", "-m", "Track ignored file"]);
    let (monitor, _, builds) = counted_monitor(&root);
    run_git(&root, &["rm", "--cached", relative]);
    monitor.refresh();
    fs::remove_dir_all(root.join("generated")).unwrap();
    monitor.quiet();
    run_git(&root, &["reset", "HEAD", "--", relative]);
    monitor.refresh();
    fs::create_dir_all(file.parent().unwrap()).unwrap();
    fs::write(&file, "recreated").unwrap();
    monitor.refresh();
    // The parent watch sees recreation even when stale plan entries suppress
    // registration. A later in-place edit proves nested coverage was restored.
    fs::write(&file, "later edit").unwrap();
    monitor.refresh();
    assert_eq!(builds.load(Ordering::Relaxed), 1);
}

#[test]
fn removing_and_recreating_ignored_dir_does_not_rebuild() {
    let (_temp, root) = repository();
    fs::write(root.join(".gitignore"), "node_modules/\n").unwrap();
    fs::create_dir_all(root.join("node_modules/pkg")).unwrap();
    let (monitor, _, builds) = counted_monitor(&root);
    builds.store(0, Ordering::Relaxed);
    fs::remove_dir_all(root.join("node_modules")).unwrap();
    fs::create_dir_all(root.join("node_modules/pkg")).unwrap();
    monitor.quiet();
    assert_eq!(builds.load(Ordering::Relaxed), 0);
}

#[test]
fn ignored_directory_replaced_by_file_keeps_creation_and_edits_visible() {
    let (_temp, root) = repository();
    fs::write(root.join(".gitignore"), "build/\n").unwrap();
    let boundary = root.join("build");
    fs::create_dir(&boundary).unwrap();
    let (monitor, _, builds) = counted_monitor(&root);
    for cycle in 0..2 {
        fs::remove_dir_all(&boundary).unwrap();
        monitor.quiet(); // Removing an ignored directory alone is still noise.
        // Each expect_change below awaits `build` once after a quiet window or
        // settle, so a late event for an earlier write cannot satisfy it.
        let created = if cycle == 0 {
            monitor.expect_change(&boundary, || {
                fs::write(&boundary, "now an untracked file").unwrap()
            })
        } else {
            let replacement = root.join("replacement");
            assert!(
                monitor
                    .expect_change(&replacement, || {
                        fs::write(&replacement, "renamed into the excluded boundary").unwrap()
                    })
                    .worktree
            );
            monitor.expect_change(&boundary, || fs::rename(&replacement, &boundary).unwrap())
        };
        assert!(created.worktree);
        let status = gitcomet_core::test_support::git_fixture::git_command()
            .arg("-C")
            .arg(&root)
            .args([
                "--no-optional-locks",
                "status",
                "--porcelain",
                "--",
                "build",
            ])
            .output()
            .unwrap();
        assert!(status.status.success());
        assert_eq!(String::from_utf8_lossy(&status.stdout).trim(), "?? build");
        monitor.settle();
        assert!(
            monitor
                .expect_change(&boundary, || {
                    fs::write(&boundary, "later in-place edit").unwrap()
                })
                .worktree
        );
        monitor.settle();
        // The previously visible file was removed.
        assert!(
            monitor
                .expect_change(&boundary, || {
                    fs::remove_file(&boundary).unwrap();
                    fs::create_dir(&boundary).unwrap();
                })
                .worktree
        );
        monitor.settle();
        let before = builds.load(Ordering::Relaxed);
        fs::write(boundary.join(format!("ignored-{cycle}")), "ignored again").unwrap();
        monitor.quiet();
        assert_eq!(builds.load(Ordering::Relaxed), before);
    }
}

#[cfg(windows)]
#[test]
fn null_device_global_config_keeps_coverage_healthy() {
    const CHILD: &str = "GITCOMET_TEST_NULL_DEVICE_CONFIG";
    if std::env::var_os(CHILD).is_none() {
        // A child process keeps this valid Git configuration isolated from
        // other tests without mutating their environment.
        let name = concat!(
            module_path!(),
            "::null_device_global_config_keeps_coverage_healthy"
        );
        let output = std::process::Command::new(std::env::current_exe().unwrap())
            .args(["--exact", name.split_once("::").unwrap().1, "--nocapture"])
            .env(CHILD, "1")
            .env("GIT_CONFIG_GLOBAL", "NUL")
            .env("GIT_CONFIG_NOSYSTEM", "1")
            .output()
            .unwrap();
        assert!(
            output.status.success(),
            "{}\n{}",
            String::from_utf8_lossy(&output.stdout),
            String::from_utf8_lossy(&output.stderr)
        );
        assert!(String::from_utf8_lossy(&output.stdout).contains("1 passed"));
        return;
    }
    let (_temp, root) = repository();
    fs::create_dir(root.join("source")).unwrap();
    let builds = Arc::new(AtomicU64::new(0));
    let count = builds.clone();
    let monitor = RunningMonitor::start_custom(
        &root,
        Arc::new(gitcomet_git_gix::GixBackend),
        MonitorConfig {
            idle_tick: Duration::from_millis(50),
            recovery_interval: Duration::from_millis(200),
            before_registration: Some(Box::new(move || {
                count.fetch_add(1, Ordering::Relaxed);
            })),
            ..Default::default()
        },
    );
    monitor.settle(); // Reject degraded warnings and repeated recovery refreshes.
    assert_eq!(builds.load(Ordering::Relaxed), 1);
    fs::write(root.join("source/file.txt"), "observed").unwrap();
    monitor.refresh();
    assert_eq!(builds.load(Ordering::Relaxed), 1);
}

#[test]
fn new_nested_directory_is_watched_without_full_rebuild() {
    let (_temp, root) = repository();
    let (monitor, _, builds) = counted_monitor(&root);
    builds.store(0, Ordering::Relaxed);
    fs::create_dir_all(root.join("source/nested")).unwrap();
    fs::write(root.join("source/nested/file.txt"), "created").unwrap();
    monitor.refresh();
    fs::write(root.join("source/nested/file.txt"), "later edit").unwrap();
    monitor.refresh();
    assert_eq!(
        builds.load(Ordering::Relaxed),
        0,
        "new directory replaced existing coverage"
    );
}

#[test]
fn force_adding_file_under_ignored_dir_starts_watching_it() {
    let (_temp, root) = repository();
    fs::write(root.join(".gitignore"), "generated/\n").unwrap();
    fs::create_dir_all(root.join("generated/nested")).unwrap();
    let source = root.join("generated/nested/source.txt");
    fs::write(&source, "initial").unwrap();
    let (monitor, reloads, builds) = counted_monitor(&root);
    reloads.store(0, Ordering::Relaxed);
    builds.store(0, Ordering::Relaxed);
    run_git(&root, &["add", "-f", "generated/nested/source.txt"]);
    monitor.refresh();
    assert_eq!(
        reloads.load(Ordering::Relaxed),
        1,
        "coverage reused the refreshed index snapshot"
    );
    assert_eq!(builds.load(Ordering::Relaxed), 1);
    // `source` has not been written since the fixture, so this awaits only the edit.
    assert!(
        monitor
            .expect_change(&source, || fs::write(&source, "tracked edit").unwrap())
            .worktree
    );
}

#[test]
fn dot_git_directory_timestamp_echo_does_not_reload_or_refresh() {
    let (_temp, root) = repository();
    let mut rules = load_gitignore_rules(&root);
    let effect = summarize_event(
        &root,
        Some(&root.join(".git")),
        &mut rules,
        &notify::Event::new(EventKind::Modify(ModifyKind::Any)).add_path(root.join(".git")),
    );
    assert!(!effect.policy_dirty && !effect.index_dirty);
    assert_eq!(effect.change, None);
}

#[test]
fn external_excludes_edit_applies_on_revalidate() {
    let (_temp, root) = repository();
    let external = unique_temp_dir("gitcomet-activation-excludes");
    let excludes = external.path().join("ignore");
    fs::write(&excludes, "generated/\n").unwrap();
    run_git(
        &root,
        &["config", "core.excludesFile", excludes.to_str().unwrap()],
    );
    fs::create_dir_all(root.join("generated/nested")).unwrap();
    let (monitor, _, builds) = counted_monitor(&root);
    builds.store(0, Ordering::Relaxed);
    fs::write(&excludes, "").unwrap();
    monitor.quiet(); // No native registration on the external parent.
    monitor.revalidate();
    monitor.refresh();
    assert_eq!(builds.load(Ordering::Relaxed), 1);
    let source = root.join("generated/nested/source.txt");
    assert!(
        monitor
            .expect_change(&source, || fs::write(&source, "now observed").unwrap())
            .worktree
    );
}

#[test]
fn activation_checks_missed_changes_without_reloading_unchanged_git_metadata() {
    let (_temp, root) = repository();
    struct CountingBackend(Arc<AtomicU64>);
    impl GitBackend for CountingBackend {
        fn open(
            &self,
            root: &Path,
        ) -> gitcomet_core::services::Result<Arc<dyn gitcomet_core::services::GitRepository>>
        {
            gitcomet_git_gix::GixBackend.open(root)
        }
        fn repository_watch_info(
            &self,
            root: &Path,
        ) -> gitcomet_core::services::Result<Option<gitcomet_core::services::RepositoryWatchInfo>>
        {
            self.0.fetch_add(1, Ordering::Relaxed);
            gitcomet_git_gix::GixBackend.repository_watch_info(root)
        }
        fn worktree_ignore_matcher(
            &self,
            root: &Path,
        ) -> gitcomet_core::services::Result<Option<Box<dyn WorktreeIgnoreMatcher>>> {
            gitcomet_git_gix::GixBackend.worktree_ignore_matcher(root)
        }
    }
    let discoveries = Arc::new(AtomicU64::new(0));
    // Hold native callbacks away from the monitor to exercise the same
    // fallback needed when an external editor's events do not cross a mount.
    let (native_tx, _native_rx) = mpsc::channel();
    let monitor = RunningMonitor::start_with_callback(
        &root,
        Arc::new(CountingBackend(discoveries.clone())),
        MonitorConfig::default(),
        Some(native_tx),
    );
    let activate = || {
        monitor
            .tx
            .send(MonitorMsg::RefreshOnActivation(
                ActivationContext::ready_for_test(),
            ))
            .unwrap();
        let mut worktree_scan = false;
        loop {
            match monitor.rx.recv_timeout(Duration::from_secs(10)).unwrap() {
                Msg::LoadWorktreeDirty { repo_id: RepoId(1) } => worktree_scan = true,
                Msg::RepoExternallyChanged {
                    repo_id: RepoId(1),
                    change,
                } => {
                    return (change, worktree_scan);
                }
                other => panic!("unexpected activation result: {other:?}"),
            }
        }
    };
    assert!(activate().0.git_state, "first focus establishes a baseline");
    assert_eq!(
        discoveries.load(Ordering::Relaxed),
        2,
        "the first readable activation baseline needs one exact-input discovery"
    );
    let (unchanged, worktree_scan) = activate();
    assert!(!unchanged.git_state && !unchanged.tags);
    assert!(unchanged.worktree && unchanged.index);
    assert!(
        !worktree_scan,
        "the store decides about linked scans after validating this reply"
    );
    fs::write(root.join("source.txt"), "unseen working edit").unwrap();
    assert!(!activate().0.git_state);
    run_git(&root, &["add", "source.txt"]);
    let (index_change, _) = activate();
    assert!(index_change.index && !index_change.git_state && !index_change.tags);
    assert_eq!(
        discoveries.load(Ordering::Relaxed),
        3,
        "index validation needs one discovery, without an activation duplicate"
    );
    run_git(&root, &["branch", "unseen-branch"]);
    assert!(
        activate().0.git_state,
        "missed ref writes must refresh history"
    );
    assert!(!activate().0.git_state);
    assert_eq!(
        discoveries.load(Ordering::Relaxed),
        3,
        "ref changes do not change discovery inputs"
    );
    run_git(&root, &["tag", "unseen-tag"]);
    assert!(
        activate().0.tags,
        "missed tag writes must refresh decorations"
    );
    fs::write(
        root.join(".git/info/attributes"),
        vec![b'#'; 4 * 1024 * 1024 + 1],
    )
    .unwrap();
    for _ in 0..2 {
        assert!(
            activate().0.git_state,
            "oversized metadata needs a full data refresh"
        );
    }
    assert_eq!(
        discoveries.load(Ordering::Relaxed),
        3,
        "an unavailable metadata probe must not rebuild healthy watcher coverage"
    );
}

#[test]
fn external_excludes_edit_applies_on_existing_idle_tick() {
    let (_temp, root) = repository();
    let external = unique_temp_dir("gitcomet-idle-excludes");
    let excludes = external.path().join("ignore");
    fs::write(&excludes, "").unwrap();
    run_git(
        &root,
        &["config", "core.excludesFile", excludes.to_str().unwrap()],
    );
    let monitor = RunningMonitor::start_custom(
        &root,
        Arc::new(gitcomet_git_gix::GixBackend),
        MonitorConfig {
            idle_tick: Duration::from_millis(100),
            ..Default::default()
        },
    );
    monitor.settle();
    fs::write(&excludes, "generated/\n").unwrap();
    monitor.refresh();
}

#[test]
fn native_error_does_not_report_degraded_coverage_when_registration_succeeds() {
    let (_temp, root) = repository();
    let monitor = RunningMonitor::start(&root);
    monitor
        .tx
        .send(MonitorMsg::Event(Err(notify::Error::generic(
            "injected overflow",
        ))))
        .unwrap();
    monitor.refresh(); // A degraded warning would fail this assertion.
}

#[test]
fn unchanged_failed_policy_waits_for_throttled_recovery() {
    let (_temp, root) = repository();
    let failing = Arc::new(AtomicBool::new(false));
    let reloads = Arc::new(AtomicU64::new(0));
    let monitor = RunningMonitor::start_custom(
        &root,
        Arc::new(FaultyBackend {
            load_failure: failing.clone(),
            reloads: reloads.clone(),
            ..Default::default()
        }),
        MonitorConfig {
            idle_tick: Duration::from_millis(50),
            recovery_interval: Duration::from_secs(60),
            ..Default::default()
        },
    );
    monitor.settle();
    failing.store(true, Ordering::Relaxed);
    fs::write(root.join(".gitignore"), "generated/\n").unwrap();
    assert!(matches!(
        monitor.rx.recv_timeout(Duration::from_secs(30)),
        Ok(Msg::RepoWatchReport {
            report: crate::msg::WatchReport::Degraded(_),
            ..
        })
    ));
    assert!(matches!(
        monitor.rx.recv_timeout(Duration::from_secs(30)),
        Ok(Msg::RepoExternallyChanged { .. })
    ));
    // Native directory metadata can finish the triggering burst after the
    // first flush. Continuous idle retries cannot pass this bounded settle.
    monitor.settle();
    let attempts = reloads.load(Ordering::Relaxed);
    assert!(matches!(
        monitor.rx.recv_timeout(Duration::from_millis(500)),
        Err(mpsc::RecvTimeoutError::Timeout)
    ));
    assert_eq!(
        reloads.load(Ordering::Relaxed),
        attempts,
        "unchanged failure retried on every idle tick"
    );
    failing.store(false, Ordering::Relaxed);
    fs::write(root.join(".gitignore"), "other/\n").unwrap();
    monitor.revalidate();
    // The quiet checks above leave nothing queued, so this refresh is the recovery.
    assert!(matches!(
        monitor.rx.recv_timeout(Duration::from_secs(10)),
        Ok(Msg::RepoExternallyChanged { .. })
    ));
}

#[cfg(windows)]
#[test]
fn watched_folders_can_be_renamed_and_recreated() {
    let (_temp, root) = repository();
    let tree = root.join("source/nested/deep");
    fs::create_dir_all(&tree).unwrap();
    fs::write(tree.join("file.txt"), "tracked").unwrap();
    run_git(&root, &["add", "."]);
    run_git(&root, &["commit", "-m", "With tree"]);
    run_git(&root, &["tag", "with-tree"]);
    run_git(&root, &["rm", "-r", "source"]);
    run_git(&root, &["commit", "-m", "Without tree"]);
    run_git(&root, &["tag", "without-tree"]);
    run_git(&root, &["checkout", "with-tree"]);
    let mut rules = load_gitignore_rules(&root);
    let (_watcher, outcome, _rx) = rules.start_watcher(&root);
    assert_eq!(outcome, WatchSetupOutcome::Watching { failed_dirs: 0 });
    assert!(rules.state.plan.worktree_dirs.contains(&tree));
    let (raw_tx, raw_rx) = mpsc::channel();
    let mut raw = notify::RecommendedWatcher::new(raw_tx, notify::Config::default()).unwrap();
    raw.watch(&root, notify::RecursiveMode::NonRecursive)
        .unwrap();
    fs::rename(root.join("source"), root.join("renamed")).unwrap();
    fs::rename(root.join("renamed"), root.join("source")).unwrap();
    fs::remove_dir_all(root.join("source")).unwrap();
    fs::create_dir_all(&tree).unwrap();
    fs::write(tree.join("file.txt"), "tracked").unwrap();
    run_git(&root, &["mv", "source", "moved"]);
    run_git(&root, &["commit", "-m", "Move watched tree"]);
    run_git(&root, &["checkout", "without-tree"]);
    run_git(&root, &["checkout", "with-tree"]);
    let mut dot_git_modifies = 0;
    while let Ok(Ok(event)) = raw_rx.recv_timeout(Duration::from_millis(500)) {
        if matches!(event.kind, EventKind::Modify(_))
            && event
                .paths
                .iter()
                .any(|path| normalized(path) == root.join(".git"))
        {
            dot_git_modifies += 1;
        }
    }
    eprintln!(
        "Windows recursive folder operations passed; root .git Modify notifications: {dot_git_modifies}"
    );
}

#[cfg(target_os = "linux")]
#[test]
fn incremental_directory_limit_warns_and_recovers() {
    let (_temp, root) = repository();
    let reloads = Arc::new(AtomicU64::new(0));
    let monitor = RunningMonitor::start_custom(
        &root,
        Arc::new(FaultyBackend {
            reloads: reloads.clone(),
            ..Default::default()
        }),
        MonitorConfig {
            dir_limit: 16,
            idle_tick: Duration::from_millis(100),
            recovery_interval: Duration::from_millis(800),
            ..Default::default()
        },
    );
    monitor.settle();
    let loaded = reloads.load(Ordering::Relaxed);
    let added = root.join("new-tree");
    let mut nested = added.clone();
    for _ in 0..20 {
        nested.push("nested");
    }
    fs::create_dir_all(&nested).unwrap();
    let deadline = Instant::now() + Duration::from_secs(30);
    loop {
        match monitor
            .rx
            .recv_timeout(deadline.saturating_duration_since(Instant::now()))
        {
            Ok(Msg::RepoWatchReport {
                report: crate::msg::WatchReport::Degraded(_),
                ..
            }) => break,
            Ok(Msg::RepoExternallyChanged { .. }) => {}
            other => panic!("incremental coverage loss was not reported: {other:?}"),
        }
    }
    assert_eq!(
        reloads.load(Ordering::Relaxed),
        loaded,
        "incremental add rebuilt the whole repository"
    );
    fs::remove_dir_all(&added).unwrap();
    // The throttled retry recovers from the limit and reconciles missed state.
    let deadline = Instant::now() + Duration::from_secs(30);
    loop {
        match monitor
            .rx
            .recv_timeout(deadline.saturating_duration_since(Instant::now()))
        {
            Ok(Msg::RepoExternallyChanged { change, .. })
                if change == RepoExternalChange::all() =>
            {
                break;
            }
            Ok(Msg::RepoExternallyChanged { .. }) => {}
            other => panic!("partial coverage never recovered: {other:?}"),
        }
    }
    monitor.settle();
    let loaded = reloads.load(Ordering::Relaxed);
    monitor.quiet();
    assert_eq!(
        reloads.load(Ordering::Relaxed),
        loaded,
        "healthy coverage kept retrying"
    );
    fs::create_dir_all(root.join("after/nested")).unwrap();
    monitor.refresh();
    fs::write(
        root.join("after/nested/source.txt"),
        "observed after recovery",
    )
    .unwrap();
    monitor.refresh();
}

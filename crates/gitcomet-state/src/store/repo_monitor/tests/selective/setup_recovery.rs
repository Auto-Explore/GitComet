use super::super::super::native_watcher::WatchMode;
use super::*;

#[test]
fn traversal_budget_only_degrades_per_directory_coverage() {
    let (_temp, root) = repository();
    fs::create_dir_all(root.join("source/child")).unwrap();
    for worktree in [true, false] {
        let mut rules = load_gitignore_rules(&root);
        let snapshot = rules.state.snapshot();
        let mut plan = WatchPlan::default();
        plan.walk(
            [if worktree {
                root.clone()
            } else {
                root.join(".git")
            }],
            worktree,
            &snapshot,
            &mut rules.state.rules,
            &mut rules.state.inputs,
            1,
            |_| Ok(()),
        );
        assert_eq!(plan.dirs.len(), 1, "discovery must stay bounded");
        assert_eq!(plan.skipped.is_some(), worktree);
        assert_eq!(plan.git_dirs_skipped, !worktree);
        assert_eq!(plan.failures, 0, "a traversal limit is not a watch error");
        assert_eq!(
            plan.outcome(&rules, &rules.state.inputs, WatchMode::Shallow),
            if worktree {
                WatchSetupOutcome::WorktreeSubdirsSkipped { dir_count: 2 }
            } else {
                WatchSetupOutcome::DiscoveryIncomplete
            },
        );
        let outcome = plan.outcome(&rules, &rules.state.inputs, WatchMode::Recursive);
        assert_eq!(outcome, WatchSetupOutcome::Watching { failed_dirs: 0 });
        assert_eq!(outcome.coverage(), RepoWatchCoverage::Full);

        // A successful recursive root watch is required: real registration
        // failures and incomplete root discovery must still trigger recovery.
        plan.failures = 1;
        assert_eq!(
            plan.outcome(&rules, &rules.state.inputs, WatchMode::Recursive),
            WatchSetupOutcome::Watching { failed_dirs: 1 },
        );
        plan.failures = 0;
        rules.state.inputs.info.discovery_incomplete = true;
        assert_eq!(
            plan.outcome(&rules, &rules.state.inputs, WatchMode::Recursive),
            WatchSetupOutcome::DiscoveryIncomplete,
        );
        rules.failed = true;
        assert_eq!(
            plan.outcome(&rules, &rules.state.inputs, WatchMode::Recursive),
            WatchSetupOutcome::PolicyFailed,
        );
    }
}

#[test]
#[cfg(any(target_os = "macos", target_os = "windows"))]
fn recursive_monitor_over_budget_keeps_coverage_without_recovery_rebuilds() {
    let (_temp, root) = repository();
    let file = root.join("source/child/file.txt");
    fs::create_dir_all(file.parent().unwrap()).unwrap();
    fs::write(&file, "before").unwrap();
    let builds = Arc::new(AtomicU64::new(0));
    let count = builds.clone();
    let monitor = RunningMonitor::start_custom(
        &root,
        Arc::new(gitcomet_git_gix::GixBackend),
        MonitorConfig {
            dir_limit: 1,
            idle_tick: Duration::from_millis(100),
            recovery_interval: Duration::from_millis(100),
            before_registration: Some(Box::new(move || {
                count.fetch_add(1, Ordering::Relaxed);
            })),
            ..Default::default()
        },
    );
    monitor.settle();
    monitor.quiet();
    assert_eq!(builds.load(Ordering::Relaxed), 1);
    fs::write(file, "after").unwrap();
    monitor.refresh();
    assert_eq!(builds.load(Ordering::Relaxed), 1);
}

#[test]
fn unborn_repository_watches_subfolders_without_creating_index() {
    let temp = unique_temp_dir("gitcomet-unborn-watch");
    let root = normalized(&temp.path().canonicalize().unwrap());
    run_git(&root, &["init"]);
    fs::create_dir_all(root.join("source")).unwrap();
    fs::create_dir_all(root.join("node_modules/pkg")).unwrap();
    fs::write(root.join("source/file.txt"), "before").unwrap();
    fs::write(root.join(".gitignore"), "node_modules/\n").unwrap();
    assert!(!root.join(".git/index").exists());
    let mut rules = load_gitignore_rules(&root);
    assert!(
        !rules.failed,
        "a missing first index is a valid empty snapshot"
    );
    let (_watcher, outcome, rx) = rules.start_watcher(&root);
    assert_eq!(outcome, WatchSetupOutcome::Watching { failed_dirs: 0 });
    ready(&root, &rx);
    fs::write(root.join("source/file.txt"), "after").unwrap();
    fs::write(root.join("node_modules/pkg/ignored"), "churn").unwrap();
    let events = drain_monitor(&rx, Duration::from_secs(3));
    assert!(
        events
            .iter()
            .any(|event| event.paths.contains(&root.join("source/file.txt")))
    );
    assert!(
        events
            .iter()
            .flat_map(|event| &event.paths)
            .all(|path| !path.starts_with(root.join("node_modules")))
    );
    assert!(
        !root.join(".git/index").exists(),
        "monitoring wrote the index"
    );
}

#[test]
fn corrupt_index_is_not_treated_as_an_empty_repository() {
    let (_temp, root) = repository();
    let path = root.join(".git/index");
    let mut index = fs::read(&path).unwrap();
    index[..4].copy_from_slice(b"BAD!");
    fs::write(path, index).unwrap();
    assert!(load_gitignore_rules(&root).failed);
}

#[test]
fn root_restored_after_failed_registration_recovers_on_revalidation() {
    restored_root_recovers(false);
}

#[test]
fn index_change_after_failed_registration_restores_full_coverage() {
    restored_root_recovers(true);
}

fn restored_root_recovers(change_index: bool) {
    let temp = unique_temp_dir("gitcomet-registration-gap");
    let base = normalized(&temp.path().canonicalize().unwrap());
    let root = base.join("repository");
    let parked = base.join("parked");
    init_repo_for_ignore_tests(&root);
    let coverage = Arc::new(MonitorCoverage::default());
    let mut move_once = Some((root.clone(), parked.clone()));
    let monitor = RunningMonitor::start_custom(
        &root,
        Arc::new(gitcomet_git_gix::GixBackend),
        MonitorConfig {
            before_registration: Some(Box::new(move || {
                if let Some((from, to)) = move_once.take() {
                    fs::rename(from, to).unwrap();
                }
            })),
            coverage: coverage.clone(),
            ..Default::default()
        },
    );
    assert_eq!(
        coverage.get(),
        RepoWatchCoverage::Disabled(WatchDisabledReason::NativeUnavailable)
    );
    // Restore the same directory so the policy inputs still match discovery.
    // When the root returns between the policy and index checks, only the
    // index can look different. Reproduce that observation without a race.
    if change_index {
        fs::remove_file(parked.join(".git/index")).unwrap();
    }
    fs::rename(&parked, &root).unwrap();
    monitor.revalidate();
    monitor.drain_delivered();
    assert_eq!(coverage.get(), RepoWatchCoverage::Full);
    assert!(monitor.rx.try_iter().any(|message| matches!(
        message,
        Msg::RepoExternallyChanged { change, .. } if change.worktree && change.index && change.git_state
    )));
}

#[test]
fn root_replacement_during_failed_discovery_retries_with_the_new_repository() {
    struct ReplacingBackend {
        replacement: std::sync::Mutex<Option<PathBuf>>,
    }
    impl GitBackend for ReplacingBackend {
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
            let result = gitcomet_git_gix::GixBackend.repository_watch_info(root);
            if let Some(replacement) = self.replacement.lock().unwrap().take() {
                assert!(result.is_err(), "discovery must observe the missing root");
                // Finish the rename between the failed read and its caller's
                // error handling, without relying on thread scheduling.
                fs::rename(replacement, root).unwrap();
            }
            result
        }

        fn worktree_ignore_matcher(
            &self,
            root: &Path,
        ) -> gitcomet_core::services::Result<Option<Box<dyn WorktreeIgnoreMatcher>>> {
            gitcomet_git_gix::GixBackend.worktree_ignore_matcher(root)
        }
    }

    let temp = unique_temp_dir("gitcomet-replaced-root-discovery");
    let base = normalized(&temp.path().canonicalize().unwrap());
    let root = base.join("repository");
    let replacement = base.join("replacement");
    for checkout in [&root, &replacement] {
        init_repo_for_ignore_tests(checkout);
        fs::create_dir_all(checkout.join("generated/nested")).unwrap();
    }
    fs::write(root.join(".gitignore"), "generated/\n").unwrap();
    let backend = Arc::new(ReplacingBackend {
        replacement: std::sync::Mutex::new(None),
    });
    let mut rules = TestRules::load(&root, backend.clone());
    assert!(rules.is_ignored_rel(Path::new("generated"), Some(true)));

    fs::rename(&root, base.join("retired")).unwrap();
    *backend.replacement.lock().unwrap() = Some(replacement);
    rules.reload(&root);
    assert!(
        rules.failed,
        "the first discovery must fail in the rename gap"
    );

    let (_watcher, outcome, _rx) = rules.start_watcher(&root);
    assert_eq!(outcome, WatchSetupOutcome::Watching { failed_dirs: 0 });
    assert!(!rules.failed);
    assert!(!rules.is_ignored_rel(Path::new("generated"), Some(true)));
    assert!(
        rules
            .state
            .plan
            .worktree_dirs
            .contains(&root.join("generated/nested"))
    );
}

fn changed_snapshot_during_replacement(index: bool) {
    let (_temp, root) = repository();
    fs::create_dir_all(root.join("vendor/pkg")).unwrap();
    fs::write(root.join("vendor/pkg/real.txt"), "before").unwrap();
    fs::write(root.join(".gitignore"), "vendor/\n").unwrap();
    let mut rules = load_gitignore_rules(&root);
    let (old, _, rx) = rules.start_watcher(&root);
    ready(&root, &rx);
    drop(old);
    rules.reload(&root);
    let hook_root = root.clone();
    let mut changed = false;
    rules.config = MonitorConfig {
        before_registration: Some(Box::new(move || {
            if !changed {
                changed = true;
                if index {
                    run_git(&hook_root, &["add", "-f", "vendor/pkg/real.txt"]);
                } else {
                    fs::write(hook_root.join(".gitignore"), "").unwrap();
                }
            }
        })),
        ..Default::default()
    };
    let (_watcher, outcome, rx) = rules.start_watcher(&root);
    assert_eq!(outcome, WatchSetupOutcome::Watching { failed_dirs: 0 });
    ready(&root, &rx);
    fs::write(root.join("vendor/pkg/real.txt"), "after").unwrap();
    let events = drain_monitor(&rx, Duration::from_secs(3));
    assert!(
        events
            .iter()
            .any(|event| event.paths.contains(&root.join("vendor/pkg/real.txt"))),
        "replacement validated a stale ignore/index snapshot: {events:?}"
    );
}

#[test]
fn replacement_reloads_ignore_rules_changed_in_registration_gap() {
    changed_snapshot_during_replacement(false);
}

#[test]
fn replacement_reloads_tracked_exceptions_changed_in_registration_gap() {
    changed_snapshot_during_replacement(true);
}

fn replacement_reconciles_all_state(ignore_trigger: bool, recovery: bool) {
    let (_temp, root) = repository();
    fs::create_dir_all(root.join("source")).unwrap();
    fs::write(root.join("source/file.txt"), "before").unwrap();
    fs::write(root.join(".gitignore"), "ignored/\n").unwrap();
    let unavailable = Arc::new(AtomicBool::new(recovery));
    let armed = Arc::new(AtomicBool::new(false));
    let hook_armed = armed.clone();
    let hook_root = root.clone();
    let monitor = RunningMonitor::start_custom(
        &root,
        Arc::new(FaultyBackend {
            load_failure: unavailable.clone(),
            ..Default::default()
        }),
        MonitorConfig {
            before_registration: Some(Box::new(move || {
                if hook_armed.swap(false, Ordering::Relaxed) {
                    fs::write(hook_root.join("source/file.txt"), "during gap").unwrap();
                    run_git(&hook_root, &["add", "source/file.txt"]);
                    run_git(&hook_root, &["update-ref", "refs/heads/gap", "HEAD"]);
                    run_git(&hook_root, &["update-ref", "refs/tags/gap", "HEAD"]);
                    run_git(&hook_root, &["symbolic-ref", "HEAD", "refs/heads/gap"]);
                }
            })),
            idle_tick: Duration::from_millis(100),
            recovery_interval: Duration::from_millis(100),
            ..Default::default()
        },
    );
    // Startup may report the deliberately injected degraded state.
    for msg in monitor.rx.try_iter() {
        assert!(matches!(
            msg,
            Msg::RepoWatchReport {
                report: crate::msg::WatchReport::Degraded(_),
                ..
            }
        ));
    }
    armed.store(true, Ordering::Relaxed);
    if recovery {
        unavailable.store(false, Ordering::Relaxed);
    } else if ignore_trigger {
        monitor
            .tx
            .send(MonitorMsg::Event(Ok(notify::Event::new(
                EventKind::Modify(ModifyKind::Any),
            )
            .add_path(root.join(".gitignore")))))
            .unwrap();
    } else {
        monitor
            .tx
            .send(MonitorMsg::Event(Ok(
                notify::Event::new(EventKind::Any).set_flag(notify::event::Flag::Rescan)
            )))
            .unwrap();
    }
    let result = monitor.rx.recv_timeout(Duration::from_secs(10));
    assert!(!armed.load(Ordering::Relaxed), "gap injection never ran");
    match result {
        Ok(Msg::RepoExternallyChanged { change, .. }) => {
            assert_eq!(
                change,
                RepoExternalChange {
                    verification_context: ignore_trigger,
                    ..RepoExternalChange::all()
                }
            )
        }
        other => panic!("replacement did not reconcile all state: {other:?}"),
    }
    // Native directory metadata notifications can arrive after registration.
    // The first refresh must already reconcile everything; later events must
    // settle within the same bounded window used by other native tests.
    monitor.settle();
}

#[test]
#[cfg(target_os = "linux")]
fn coverage_only_replacement_refreshes_all_state() {
    replacement_reconciles_all_state(false, false);
}

#[test]
fn ignore_replacement_refreshes_all_state() {
    replacement_reconciles_all_state(true, false);
}

#[test]
fn degraded_recovery_refreshes_all_state() {
    replacement_reconciles_all_state(false, true);
}

#[test]
fn cancellation_during_registration_releases_setup_without_readiness_or_warning() {
    let (_temp, root) = repository();
    let enabled = Arc::new(AtomicBool::new(true));
    let cancel = Arc::clone(&enabled);
    let mut config = MonitorConfig {
        before_registration: Some(Box::new(move || cancel.store(false, Ordering::Relaxed))),
        ..Default::default()
    };
    let (tx, _rx) = mpsc::channel();
    let mut state = MonitorState::default();
    assert!(matches!(
        state.setup(
            &root,
            &gitcomet_git_gix::GixBackend,
            RepoId(1),
            &tx,
            &enabled,
            &mut config,
            true
        ),
        WatchSetup::Cancelled
    ));
    assert!(state.plan.dirs.is_empty());
}

#[test]
fn readiness_failure_joins_a_panicked_worker_without_a_second_panic() {
    let (_temp, root) = repository();
    let config = MonitorConfig {
        before_registration: Some(Box::new(|| panic!("controlled registration failure"))),
        ..Default::default()
    };
    let failure = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
        RunningMonitor::start_custom(&root, Arc::new(gitcomet_git_gix::GixBackend), config);
    }))
    .expect_err("registration failure must be reported");
    let message = failure
        .downcast_ref::<String>()
        .expect("readiness diagnostics");
    assert!(message.contains("watcher readiness failed"));
    assert!(message.contains("phase="));
    assert!(message.contains("worker_finished="));
}

#[test]
fn traversal_cancellation_stops_before_enumerating_children() {
    let (_temp, root) = repository();
    fs::create_dir_all(root.join("child/grandchild")).unwrap();
    let enabled = std::cell::Cell::new(true);
    let mut state = load_gitignore_rules(&root);
    let snapshot = state.state.snapshot();
    let complete = state.state.plan.walk_while(
        [root.clone()],
        true,
        &snapshot,
        &mut state.state.rules,
        &mut state.state.inputs,
        usize::MAX,
        |_| {
            enabled.set(false);
            Ok(())
        },
        || enabled.get(),
    );
    assert!(!complete);
    assert_eq!(state.state.plan.dirs.len(), 1);
}

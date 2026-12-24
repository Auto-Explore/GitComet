use super::worktree_redirect::{open_repo_and_wait, repo_with_linked_worktree, wait_until};
use super::*;
use crate::history_filter::HistoryFilterMsg;
use crate::model::{
    RepositoryFileSort, RepositoryKey, RepositoryListKind, RepositoryPreferenceUpdate,
    RepositoryPreferencesSnapshot, SharedRepositoryPreferences,
};
use crate::msg::PersistenceEffect;
use crate::store::repository_runtime::RepositoryRuntimes;
use crate::store::repository_settings::{RepositorySettings, RepositorySettingsTarget};
use gitcomet_core::domain::HistoryMode;
use gitcomet_core::services::HistoryWalk;
use std::collections::{BTreeMap, BTreeSet};

#[test]
fn repository_settings_retry_an_unsaved_name_without_losing_legacy_preferences() {
    let (dir, main, linked) = repo_with_linked_worktree();
    let folder = dir.path().join("settings");
    let session = folder.join("session.json");
    fs::create_dir(&folder).unwrap();
    fs::write(
        &session,
        serde_json::json!({
            "version": 5,
            "open_repos": [],
            "repo_sidebar_pinned_branches": {
                (crate::session::path_storage_key(&main)): ["local:main"]
            }
        })
        .to_string(),
    )
    .unwrap();
    let hub = crate::store::repository_preferences::PreferenceHub::new(Some(session.clone()));
    let settings = RepositorySettings::new(Arc::new(gitcomet_git_gix::GixBackend), hub.clone());
    let target = settings.lookup().resolve(&linked).unwrap();
    let save = |name: &str| {
        settings
            .save_name(target.clone(), name.to_owned())
            .recv_blocking()
            .unwrap()
    };
    save("First").unwrap();
    assert!(
        hub.latest(&target.key)
            .unwrap()
            .preferences
            .pinned_items
            .contains("local:main")
    );
    let backup = dir.path().join("backup");
    fs::rename(&folder, &backup).unwrap();
    fs::write(&folder, "blocked").unwrap();
    assert!(save("Second").is_err());
    assert_eq!(
        hub.latest(&target.key)
            .unwrap()
            .preferences
            .custom_name
            .as_deref(),
        Some("First")
    );
    fs::remove_file(&folder).unwrap();
    fs::rename(backup, &folder).unwrap();
    hub.update(
        target.key.clone(),
        &RepositoryPreferenceUpdate::Pin {
            key: "local:topic".into(),
            pinned: true,
        },
    )
    .unwrap();
    assert_eq!(
        crate::session::repository_names(&session)[&target.key.storage_key()],
        "First"
    );
    save("Second").unwrap();
    let file: serde_json::Value = serde_json::from_slice(&fs::read(session).unwrap()).unwrap();
    let prefs = &file["repository_preferences"][target.key.storage_key()];
    assert_eq!(prefs["custom_name"], "Second");
    assert_eq!(
        prefs["pinned_items"],
        serde_json::json!(["local:main", "local:topic"])
    );
}

#[test]
fn git_flow_settings_share_config_but_only_write_the_selected_checkouts_file() {
    use crate::store::repository_settings::GitFlowSettingsChange;
    use gitcomet_core::git_flow::settings::FlowPreset;

    let (_dir, main, linked) = repo_with_linked_worktree();
    let settings = RepositorySettings::shared(Arc::new(gitcomet_git_gix::GixBackend));
    let checkout = settings.lookup().resolve(&linked).unwrap();
    let primary = settings.lookup().resolve(&main).unwrap();
    let before = settings.load_git_flow(&checkout).unwrap();
    assert!(before.snapshot.config.is_none());
    settings
        .save_git_flow(
            &checkout,
            &before,
            GitFlowSettingsChange::Save(FlowPreset::Classic.config("main")),
        )
        .unwrap();
    let after = settings.load_git_flow(&primary).unwrap();
    assert!(after.snapshot.config.is_some());
    assert!(after.local.iter().any(|branch| branch == "develop"));
    assert!(
        settings
            .save_git_flow(
                &primary,
                &before,
                GitFlowSettingsChange::Save(FlowPreset::GitHubFlow.config("main"))
            )
            .is_err()
    );
    let for_export = settings.load_git_flow(&checkout).unwrap();
    settings
        .save_git_flow(&checkout, &for_export, GitFlowSettingsChange::Export)
        .unwrap();
    assert!(linked.join(".gitflow").is_file());
    assert!(!main.join(".gitflow").exists());
    let (other_dir, other, _) = repo_with_linked_worktree();
    let wrong = RepositorySettingsTarget {
        workdir: other.clone(),
        ..checkout
    };
    assert!(settings.load_git_flow(&wrong).is_err());
    assert!(
        settings
            .save_git_flow(
                &wrong,
                &before,
                GitFlowSettingsChange::Save(FlowPreset::Classic.config("main"))
            )
            .is_err()
    );
    let untouched = settings.lookup().resolve(&other).unwrap();
    assert!(
        settings
            .load_git_flow(&untouched)
            .unwrap()
            .snapshot
            .config
            .is_none()
    );
    drop(other_dir);
}

#[test]
fn git_flow_rejects_a_changed_team_file_before_import_or_export() {
    use crate::store::repository_settings::GitFlowSettingsChange;
    let (_dir, main, _) = repo_with_linked_worktree();
    let settings = RepositorySettings::shared(Arc::new(gitcomet_git_gix::GixBackend));
    let checkout = settings.lookup().resolve(&main).unwrap();
    let path = main.join(".gitflow");
    fs::write(&path, "[gitflow \"path\"]\n hooks = reviewed\n").unwrap();
    let reviewed = settings.load_git_flow(&checkout).unwrap();
    let replacement = "[gitflow \"path\"]\n hooks = changed\n";
    fs::write(&path, replacement).unwrap();
    for change in [
        GitFlowSettingsChange::UseShared { trust: true },
        GitFlowSettingsChange::Export,
    ] {
        assert!(
            settings
                .save_git_flow(&checkout, &reviewed, change)
                .is_err()
        );
    }
    assert_eq!(fs::read_to_string(&path).unwrap(), replacement);
    let local = fs::read_to_string(main.join(".git/config")).unwrap();
    assert!(!local.contains("changed"));
    assert!(!local.contains("trusthooks"));
    let refreshed = settings.load_git_flow(&checkout).unwrap();
    settings
        .save_git_flow(
            &checkout,
            &refreshed,
            GitFlowSettingsChange::UseShared { trust: true },
        )
        .unwrap();
    assert!(
        fs::read_to_string(main.join(".git/config"))
            .unwrap()
            .contains("changed")
    );
}

#[test]
fn git_flow_export_preserves_an_unreadable_team_file() {
    use crate::store::repository_settings::GitFlowSettingsChange;
    let (_dir, main, _) = repo_with_linked_worktree();
    let settings = RepositorySettings::shared(Arc::new(gitcomet_git_gix::GixBackend));
    let checkout = settings.lookup().resolve(&main).unwrap();
    let path = main.join(".gitflow");
    let broken = "[gitflow \"branch.main\"\n type = base\n";
    fs::write(&path, broken).unwrap();
    let loaded = settings.load_git_flow(&checkout).unwrap();
    assert!(
        settings
            .save_git_flow(&checkout, &loaded, GitFlowSettingsChange::Export)
            .is_err()
    );
    assert_eq!(fs::read_to_string(path).unwrap(), broken);
}

#[test]
fn issue_links_follow_the_clone_and_change_one_prefix_at_a_time() {
    let (dir, main, linked) = repo_with_linked_worktree();
    let session = dir.path().join("session.json");
    let backend: Arc<dyn GitBackend> = Arc::new(gitcomet_git_gix::GixBackend);
    let hub = crate::store::repository_preferences::PreferenceHub::new(Some(session.clone()));
    let settings = RepositorySettings::new(backend.clone(), hub.clone());
    let target = settings.lookup().resolve(&linked).unwrap();
    let save = |prefix: &str, address: Option<&str>| {
        settings
            .save_issue_link(target.clone(), prefix.into(), address.map(Into::into))
            .recv_blocking()
            .unwrap()
    };
    save("ABC-", Some("https://a.test/{id}")).unwrap();
    save("#", Some("https://b.test/{id}")).unwrap();
    save("ABC-", Some("https://c.test/{id}")).unwrap();
    save("#", None).unwrap();
    let expected = BTreeMap::from([("ABC-".to_owned(), "https://c.test/{id}".to_owned())]);

    let read = |hub| {
        let settings = RepositorySettings::new(backend.clone(), hub);
        let lookup = settings.lookup();
        let target = lookup.resolve(&main).unwrap();
        lookup.issue_links(&target.key)
    };
    assert_eq!(read(hub.clone()), expected);
    let restarted =
        || crate::store::repository_preferences::PreferenceHub::new(Some(session.clone()));
    assert_eq!(read(restarted()), expected);

    // A failed save changes nothing, here or on disk.
    let saved = dir.path().join("saved.json");
    fs::rename(&session, &saved).unwrap();
    fs::create_dir(&session).unwrap();
    assert!(save("X-", Some("https://x.test/{id}")).is_err());
    assert!(save("ABC-", None).is_err());
    fs::remove_dir(&session).unwrap();
    fs::rename(&saved, &session).unwrap();
    assert_eq!(read(hub), expected);
    assert_eq!(read(restarted()), expected);
}

#[test]
fn a_damaged_issue_link_is_dropped_alone() {
    let read = |links: serde_json::Value| {
        serde_json::from_value::<SharedRepositoryPreferences>(serde_json::json!({
            "show_ignored_files": true,
            "issue_links": links,
        }))
        .unwrap()
    };
    let preferences = read(serde_json::json!({
        "ABC-": "https://a.test/{id}",
        "NUMBER-": 7,
        "SCRIPT-": "javascript:alert({id})",
        "": "https://a.test/{id}",
    }));
    assert_eq!(
        preferences.issue_links,
        BTreeMap::from([("ABC-".into(), "https://a.test/{id}".into())])
    );
    assert!(preferences.show_ignored_files);
    let preferences = read(serde_json::json!(["ABC-"]));
    assert!(preferences.issue_links.is_empty() && preferences.show_ignored_files);
}

#[test]
fn repository_settings_follow_the_clone_without_opening_tabs() {
    let (dir, main, linked) = repo_with_linked_worktree();
    let session = dir.path().join("session.json");
    let _guard = crate::session::push_test_session_file_path_override(Some(session.clone()));
    let backend: Arc<dyn GitBackend> = Arc::new(gitcomet_git_gix::GixBackend);
    let (first, _events) = AppStore::new_test(backend.clone());
    let settings = RepositorySettings::new(backend.clone(), first.msg_tx.preferences.clone());
    let read = |path: &std::path::Path| settings.lookup().resolve(path).unwrap();
    let target = read(&linked);
    assert!(target.linked);
    assert!(!read(&main).linked);
    assert_eq!(read(&main).key, target.key);
    assert!(!session.exists());
    assert!(!crate::session::load_from_path(&session).has_custom_repository_names);
    let save = |target: &RepositorySettingsTarget, name: &str| {
        settings
            .save_name(target.clone(), name.to_owned())
            .recv_blocking()
            .unwrap()
    };
    save(&target, "  Comet  ").unwrap();
    assert!(first.snapshot().repos.is_empty());
    assert!(crate::session::load_from_path(&session).has_custom_repository_names);
    assert_eq!(read(&main).custom_name.as_deref(), Some("Comet"));
    let (second, _events) = AppStore::new_test_sharing_preferences(backend.clone(), &first);
    let main_id = open_repo_and_wait(&first, &main);
    let linked_id = open_repo_and_wait(&second, &linked);
    assert!(second.snapshot().repos[0].is_linked_worktree);
    assert_eq!(
        preferences(&first, main_id)
            .preferences
            .custom_name
            .as_deref(),
        Some("Comet")
    );
    let fresh = RepositorySettings::new(
        backend,
        crate::store::repository_preferences::PreferenceHub::new(Some(session.clone())),
    );
    assert_eq!(
        fresh
            .lookup()
            .resolve(&linked)
            .unwrap()
            .custom_name
            .as_deref(),
        Some("Comet")
    );
    update(
        &first,
        main_id,
        RepositoryPreferenceUpdate::Pin {
            key: "local:main".into(),
            pinned: true,
        },
    );
    save(&target, "  ").unwrap();
    assert!(!crate::session::load_from_path(&session).has_custom_repository_names);
    wait_until("both windows see reset and pin", || {
        [
            preferences(&first, main_id),
            preferences(&second, linked_id),
        ]
        .iter()
        .all(|snapshot| {
            snapshot.preferences.custom_name.is_none()
                && snapshot.preferences.pinned_items.contains("local:main")
        })
    });
    let other = dir.path().join("other");
    run_git(dir.path(), &["init", "-q", other.to_str().unwrap()]);
    let mut stale = target;
    stale.workdir = other.clone();
    assert!(save(&stale, "Wrong clone").is_err());
    assert!(read(&other).custom_name.is_none());
    assert!(
        settings
            .lookup()
            .resolve(&dir.path().join("missing"))
            .is_err()
    );
}

fn preferences(store: &AppStore, id: RepoId) -> RepositoryPreferencesSnapshot {
    store
        .snapshot()
        .repos
        .iter()
        .find(|repo| repo.id == id)
        .unwrap()
        .shared_preferences
        .clone()
        .expect("shared preferences initialized")
}

fn update(store: &AppStore, id: RepoId, update: RepositoryPreferenceUpdate) {
    store.dispatch(Msg::UpdateRepositoryPreference {
        repo_id: id,
        update,
    });
}

fn assert_no_preference_persistence_errors(store: &AppStore) {
    let snapshot = store.snapshot();
    let errors: Vec<_> = snapshot
        .repos
        .iter()
        .flat_map(|repo| &repo.feedback.diagnostics)
        .filter(|entry| {
            entry.kind == DiagnosticKind::Error && entry.message.contains("repository preferences")
        })
        .collect();
    assert!(
        errors.is_empty(),
        "preference persistence failed: {errors:?}"
    );
}

#[cfg(target_os = "linux")]
#[test]
fn failed_legacy_migration_keeps_preferences_for_later_updates_and_windows() {
    use std::os::fd::AsRawFd;

    let (dir, main, linked) = repo_with_linked_worktree();
    let path = dir.path().join("session.json");
    let main_key = crate::session::path_storage_key(&main);
    let original = serde_json::to_vec(&serde_json::json!({
        "version": 5,
        "open_repos": [],
        "repo_history_modes": {main_key.clone(): "first_parent"},
        "repo_sidebar_pinned_branches": {main_key.clone(): ["local:main"]},
        "repo_sidebar_collapsed_items": {main_key: ["group:local:existing"]}
    }))
    .unwrap();
    fs::write(&path, &original).unwrap();
    let session = fs::File::open(&path).unwrap();
    // procfs allows reading the legacy session but cannot create its backup
    // or atomically replace it, even when the test process runs as root.
    let read_only_path = PathBuf::from(format!("/proc/self/fd/{}", session.as_raw_fd()));
    let _path_guard = crate::session::push_test_session_file_path_override(Some(read_only_path));
    let backend: Arc<dyn GitBackend> = Arc::new(gitcomet_git_gix::GixBackend);
    let (first, _first_events) = AppStore::new_test(backend.clone());
    let first_id = open_repo_and_wait(&first, &main);
    let mut expected = SharedRepositoryPreferences {
        history_mode: HistoryMode::FirstParent,
        pinned_items: BTreeSet::from(["local:main".into()]),
        collapsed_items: BTreeSet::from(["group:local:existing".into()]),
        ..Default::default()
    };
    assert_eq!(*preferences(&first, first_id).preferences, expected);
    assert!(
        first.snapshot().repos[0]
            .feedback
            .diagnostics
            .iter()
            .any(|entry| {
                entry.kind == DiagnosticKind::Error
                    && entry
                        .message
                        .contains("initializing repository preferences")
            })
    );

    update(
        &first,
        first_id,
        RepositoryPreferenceUpdate::Pin {
            key: "local:dev".into(),
            pinned: true,
        },
    );
    expected.pinned_items.insert("local:dev".into());
    wait_until("pin preserves migrated preferences", || {
        *preferences(&first, first_id).preferences == expected
    });
    let (second, _second_events) = AppStore::new_test_sharing_preferences(backend, &first);
    let second_id = open_repo_and_wait(&second, &linked);
    assert_eq!(*preferences(&second, second_id).preferences, expected);
    update(
        &second,
        second_id,
        RepositoryPreferenceUpdate::CollapseItems {
            added: BTreeSet::from(["group:local:added".into()]),
            removed: BTreeSet::new(),
        },
    );
    expected.collapsed_items.insert("group:local:added".into());
    wait_until(
        "collapse preserves migrated preferences in both windows",
        || {
            *preferences(&first, first_id).preferences == expected
                && *preferences(&second, second_id).preferences == expected
        },
    );
    assert_eq!(
        first.snapshot().repos[0].history_state.history_scope,
        HistoryMode::FirstParent
    );
    assert_eq!(fs::read(&path).unwrap(), original);
}

#[test]
fn linked_worktree_first_migrates_closed_siblings_once_and_preserves_v5_backup() {
    let (dir, main, linked) = repo_with_linked_worktree();
    let path = dir.path().join("session.json");
    let main_key = crate::session::path_storage_key(&main);
    let linked_key = crate::session::path_storage_key(&linked);
    let legacy = serde_json::json!({
        "version": 5,
        "open_repos": [],
        "repo_history_modes": {main_key.clone(): "all_branches", linked_key.clone(): "first_parent"},
        "repo_sidebar_pinned_branches": {main_key.clone(): ["local:main"], linked_key.clone(): ["local:feature"]},
        "repo_sidebar_collapsed_items": {main_key: ["group:local:main"], linked_key: ["group:local:linked"]}
    });
    let original = serde_json::to_vec(&legacy).unwrap();
    fs::write(&path, &original).unwrap();
    let _path_guard = crate::session::push_test_session_file_path_override(Some(path.clone()));
    let (store, _events) = AppStore::new_test(Arc::new(gitcomet_git_gix::GixBackend));
    let id = open_repo_and_wait(&store, &linked);
    let initial = preferences(&store, id);
    assert_eq!(initial.preferences.history_mode, HistoryMode::AllBranches);
    assert_eq!(
        initial.preferences.pinned_items,
        BTreeSet::from(["local:main".into(), "local:feature".into()])
    );
    assert_eq!(
        initial.preferences.collapsed_items,
        BTreeSet::from(["group:local:main".into()])
    );
    assert_eq!(
        store.snapshot().repos[0].history_state.history_scope,
        HistoryMode::AllBranches
    );
    assert_eq!(
        fs::read(path.with_file_name("session.json.v5.bak")).unwrap(),
        original
    );

    update(
        &store,
        id,
        RepositoryPreferenceUpdate::Pin {
            key: "local:main".into(),
            pinned: false,
        },
    );
    wait_until("unpin on disk", || {
        let file: serde_json::Value = serde_json::from_slice(&fs::read(&path).unwrap()).unwrap();
        file["repository_preferences"][initial.key.storage_key()]["pinned_items"]
            == serde_json::json!(["local:feature"])
    });
    // A new authority simulates restarting the process. Old legacy pins remain
    // available for recovery but cannot resurrect a pin that was removed.
    let (reopened, _reopened_events) = AppStore::new_test(Arc::new(gitcomet_git_gix::GixBackend));
    let main_id = open_repo_and_wait(&reopened, &main);
    assert_eq!(
        preferences(&reopened, main_id).preferences.pinned_items,
        BTreeSet::from(["local:feature".into()])
    );
    assert_eq!(
        fs::read(path.with_file_name("session.json.v5.bak")).unwrap(),
        original
    );
    drop(store);
    drop(reopened);
}

#[test]
fn stale_explorer_menus_preserve_independent_toggles_across_windows() {
    let (dir, main, linked) = repo_with_linked_worktree();
    let path = dir.path().join("session.json");
    let _path_guard = crate::session::push_test_session_file_path_override(Some(path.clone()));
    let backend: Arc<dyn GitBackend> = Arc::new(gitcomet_git_gix::GixBackend);
    let (first, _first_events) = AppStore::new_test(backend.clone());
    let first_id = open_repo_and_wait(&first, &main);
    let (second, _second_events) = AppStore::new_test_sharing_preferences(backend, &first);
    let second_id = open_repo_and_wait(&second, &linked);
    for (hidden, ignored) in [(true, false), (false, true), (false, false), (true, true)] {
        for hidden_first in [true, false] {
            first.dispatch(Msg::SetExplorerVisibility {
                repo_id: first_id,
                hidden: Some(hidden),
                ignored: Some(ignored),
            });
            wait_until("explorer menus share their initial flags", || {
                let first = preferences(&first, first_id);
                let second = preferences(&second, second_id);
                first.revision == second.revision
                    && first.preferences.show_hidden_files == hidden
                    && first.preferences.show_ignored_files == ignored
            });
            let initial_revision = preferences(&first, first_id).revision;
            // Both actions come from menus built before either toggle.
            let toggle_hidden = Msg::SetExplorerVisibility {
                repo_id: first_id,
                hidden: Some(!hidden),
                ignored: None,
            };
            let toggle_ignored = Msg::SetExplorerVisibility {
                repo_id: second_id,
                hidden: None,
                ignored: Some(!ignored),
            };
            let (earlier_store, earlier, later_store, later) = if hidden_first {
                (&first, toggle_hidden, &second, toggle_ignored)
            } else {
                (&second, toggle_ignored, &first, toggle_hidden)
            };
            earlier_store.dispatch(earlier);
            wait_until("first explorer toggle broadcast", || {
                preferences(&first, first_id).revision == initial_revision + 1
            });
            later_store.dispatch(later);
            wait_until("both explorer toggles broadcast", || {
                preferences(&first, first_id).revision == initial_revision + 2
                    && preferences(&second, second_id).revision == initial_revision + 2
            });
            for (store, id) in [(&first, first_id), (&second, second_id)] {
                let prefs = preferences(store, id);
                assert_eq!(prefs.preferences.show_hidden_files, !hidden);
                assert_eq!(prefs.preferences.show_ignored_files, !ignored);
                let state = store.snapshot();
                let browser = &state
                    .repos
                    .iter()
                    .find(|repo| repo.id == id)
                    .unwrap()
                    .file_browser;
                assert_eq!(browser.show_hidden, !hidden);
                assert_eq!(browser.show_ignored, !ignored);
            }
            wait_until("independent explorer toggles persisted", || {
                assert_no_preference_persistence_errors(&first);
                assert_no_preference_persistence_errors(&second);
                let file: serde_json::Value =
                    serde_json::from_slice(&fs::read(&path).unwrap()).unwrap();
                let prefs = &file["repository_preferences"]
                    [preferences(&first, first_id).key.storage_key()];
                prefs["show_hidden_files"] == !hidden && prefs["show_ignored_files"] == !ignored
            });
        }
    }
}

#[test]
fn preferences_sync_across_tabs_and_windows_without_lost_fields_or_clone_leakage() {
    let (dir, main, linked) = repo_with_linked_worktree();
    // Hidden remotes outlive only the remotes that still exist.
    for remote in ["origin", "upstream"] {
        run_git(
            &main,
            &[
                "remote",
                "add",
                remote,
                &format!("https://example.com/{remote}.git"),
            ],
        );
    }
    let path = dir.path().join("session.json");
    let _path_guard = crate::session::push_test_session_file_path_override(Some(path.clone()));
    let backend: Arc<dyn GitBackend> = Arc::new(gitcomet_git_gix::GixBackend);
    let (first, _first_events) = AppStore::new_test(backend.clone());
    let main_id = open_repo_and_wait(&first, &main);
    // Switching tabs cancels unfinished loads, so wait for this reply while
    // the main worktree is still active.
    wait_until("main worktree HEAD before switching tabs", || {
        matches!(
            &first.snapshot().repos.iter().find(|repo| repo.id == main_id).unwrap().head_branch,
            Loadable::Ready(name) if name == "main"
        )
    });
    let linked_id = open_repo_and_wait(&first, &linked);
    let (second, _second_events) = AppStore::new_test_sharing_preferences(backend, &first);
    let second_id = open_repo_and_wait(&second, &linked);
    let clone = dir.path().join("clone");
    run_git(
        dir.path(),
        &[
            "clone",
            "-q",
            "--local",
            main.to_str().unwrap(),
            clone.to_str().unwrap(),
        ],
    );
    let clone_id = open_repo_and_wait(&second, &clone);
    assert_ne!(
        preferences(&first, main_id).key,
        preferences(&second, clone_id).key
    );

    // Independent windows issue changes without waiting for each other's
    // snapshots. Field updates must preserve both pins and all list sorts.
    update(
        &first,
        main_id,
        RepositoryPreferenceUpdate::Pin {
            key: "local:dev".into(),
            pinned: true,
        },
    );
    update(
        &second,
        second_id,
        RepositoryPreferenceUpdate::Pin {
            key: "group:local:topic".into(),
            pinned: true,
        },
    );
    first.dispatch(HistoryFilterMsg::SetScope {
        repo_id: linked_id,
        scope: HistoryMode::FirstParent,
    });
    update(
        &second,
        second_id,
        RepositoryPreferenceUpdate::CollapseItems {
            added: BTreeSet::from(["group:local:topic".into()]),
            removed: BTreeSet::new(),
        },
    );
    update(
        &first,
        linked_id,
        RepositoryPreferenceUpdate::ExplorerVisibility {
            hidden: Some(false),
            ignored: Some(true),
        },
    );
    // One window's own changes stay in order: origin ends up shown.
    for (store, repo_id, remote, hidden) in [
        (&first, main_id, "origin", true),
        (&second, second_id, "upstream", true),
        (&first, linked_id, "origin", false),
    ] {
        update(
            store,
            repo_id,
            RepositoryPreferenceUpdate::RemoteHistoryVisibility {
                remote: remote.into(),
                hidden,
            },
        );
    }
    // The last of one window's choices for a type wins.
    for (store, repo_id, type_id, delete) in [
        (&first, linked_id, "release", true),
        (&first, main_id, "feature", true),
        (&second, second_id, "hotfix", true),
        (&first, linked_id, "feature", false),
    ] {
        update(
            store,
            repo_id,
            RepositoryPreferenceUpdate::FlowDeleteRemote {
                type_id: type_id.into(),
                delete,
            },
        );
    }
    let sorts = BTreeMap::from([
        (RepositoryListKind::CommitFiles, RepositoryFileSort::Edits),
        (
            RepositoryListKind::RangeFiles,
            RepositoryFileSort::PathDescending,
        ),
        (
            RepositoryListKind::WorktreeFiles,
            RepositoryFileSort::FileTypeAscending,
        ),
        (
            RepositoryListKind::CombinedUnstaged,
            RepositoryFileSort::EditSizeAscending,
        ),
        (
            RepositoryListKind::Untracked,
            RepositoryFileSort::PathDescending,
        ),
        (
            RepositoryListKind::Unstaged,
            RepositoryFileSort::FileTypeDescending,
        ),
        (
            RepositoryListKind::Staged,
            RepositoryFileSort::EditSizeDescending,
        ),
    ]);
    for (&list, &sort) in &sorts {
        update(
            &second,
            second_id,
            RepositoryPreferenceUpdate::FileSort { list, sort },
        );
    }
    update(
        &first,
        main_id,
        RepositoryPreferenceUpdate::CustomName(Some("Project".into())),
    );
    let expected = SharedRepositoryPreferences {
        custom_name: Some("Project".into()),
        history_mode: HistoryMode::FirstParent,
        pinned_items: BTreeSet::from(["local:dev".into(), "group:local:topic".into()]),
        collapsed_items: BTreeSet::from(["group:local:topic".into()]),
        file_sorts: sorts,
        show_hidden_files: false,
        show_ignored_files: true,
        history_hidden_remotes: BTreeSet::from(["upstream".into()]),
        flow_delete_remote: BTreeMap::from([
            ("release".into(), true),
            ("feature".into(), false),
            ("hotfix".into(), true),
        ]),
        issue_links: BTreeMap::new(),
    };
    wait_until("all tabs and windows share all preferences", || {
        [
            &preferences(&first, main_id),
            &preferences(&first, linked_id),
            &preferences(&second, second_id),
        ]
        .iter()
        .all(|snapshot| *snapshot.preferences == expected)
    });
    assert_eq!(
        *preferences(&second, clone_id).preferences,
        SharedRepositoryPreferences::default()
    );
    let snapshot = first.snapshot();
    let main_state = snapshot
        .repos
        .iter()
        .find(|repo| repo.id == main_id)
        .unwrap();
    let linked_state = snapshot
        .repos
        .iter()
        .find(|repo| repo.id == linked_id)
        .unwrap();
    assert_eq!(
        main_state.history_state.history_scope,
        HistoryMode::FirstParent
    );
    assert_eq!(
        linked_state.history_state.history_scope,
        HistoryMode::FirstParent
    );
    assert!(!main_state.file_browser.show_hidden && main_state.file_browser.show_ignored);
    wait_until("each worktree keeps its own HEAD", || {
        let state = first.snapshot();
        matches!(&state.repos.iter().find(|repo| repo.id == main_id).unwrap().head_branch, Loadable::Ready(name) if name == "main")
            && matches!(&state.repos.iter().find(|repo| repo.id == linked_id).unwrap().head_branch, Loadable::Ready(name) if name == "feature")
    });
    first.dispatch(HistoryFilterMsg::SetAuthorFilter {
        repo_id: linked_id,
        author: Some("local filter".into()),
    });
    wait_until("worktree filter applied", || {
        first
            .snapshot()
            .repos
            .iter()
            .find(|repo| repo.id == linked_id)
            .unwrap()
            .history_state
            .history_author_filter
            .as_deref()
            == Some("local filter")
    });
    assert_eq!(
        second
            .snapshot()
            .repos
            .iter()
            .find(|repo| repo.id == second_id)
            .unwrap()
            .history_state
            .history_author_filter,
        None
    );
    assert_eq!(
        first
            .snapshot()
            .repos
            .iter()
            .find(|repo| repo.id == main_id)
            .unwrap()
            .history_state
            .history_author_filter,
        None
    );

    wait_until("shared preferences on disk", || {
        assert_no_preference_persistence_errors(&first);
        assert_no_preference_persistence_errors(&second);
        let file: serde_json::Value = serde_json::from_slice(&fs::read(&path).unwrap()).unwrap();
        serde_json::from_value::<SharedRepositoryPreferences>(
            file["repository_preferences"][preferences(&first, main_id).key.storage_key()].clone(),
        )
        .ok()
        .as_ref()
            == Some(&expected)
    });
    let (reopened, _reopened_events) = AppStore::new_test(Arc::new(gitcomet_git_gix::GixBackend));
    let id = open_repo_and_wait(&reopened, &linked);
    assert_eq!(*preferences(&reopened, id).preferences, expected);
    drop(first);
    drop(second);
    drop(reopened);
}

#[test]
fn same_history_selection_overrides_a_queued_worktree_choice_without_reloading() {
    let hub = crate::store::repository_preferences::PreferenceHub::new(None);
    let key = RepositoryKey::CommonDir(PathBuf::from("/repo/.git"));
    let backend_repo = gitcomet_core::test_support::UnconfiguredRepository::new("/repo");
    let (initial, persistence) = hub.initialize(key.clone(), Path::new("/repo"), &backend_repo);
    persistence.unwrap();
    let mut state = AppState::test_default();
    for (id, path) in [(RepoId(1), "/repo"), (RepoId(2), "/linked")] {
        let mut repo = RepoState::new_opening(
            id,
            RepoSpec {
                workdir: path.into(),
            },
        );
        repo.open = Loadable::Ready(());
        repo.shared_preferences = Some(initial.clone());
        repo.set_log(Loadable::Ready(Arc::new(LogPage {
            commits: Vec::new(),
            next_cursor: None,
        })));
        state.repos.push(repo);
    }
    state.active_repo = Some(RepoId(1));
    let mut repos = RepositoryRuntimes::default();
    let id_alloc = std::sync::atomic::AtomicU64::new(3);
    let first = reduce(
        &mut repos,
        &id_alloc,
        &mut state,
        Msg::HistoryFilter(HistoryFilterMsg::SetScope {
            repo_id: RepoId(1),
            scope: HistoryMode::FirstParent,
        }),
    );
    let linked_log_rev = state.repos[1].history_state.log_rev;
    // Neither queued change has been published yet. The linked tab still
    // displays FullReachable, and explicitly choosing it must win last.
    let second = reduce(
        &mut repos,
        &id_alloc,
        &mut state,
        Msg::HistoryFilter(HistoryFilterMsg::SetScope {
            repo_id: RepoId(2),
            scope: HistoryMode::FullReachable,
        }),
    );
    assert!(matches!(
        second.as_slice(),
        [Effect::Persistence(
            PersistenceEffect::UpdateRepositoryPreferences {
                repo_id: RepoId(2),
                update: RepositoryPreferenceUpdate::HistoryMode(HistoryMode::FullReachable),
                ..
            }
        )]
    ));
    assert_eq!(state.repos[1].history_state.log_rev, linked_log_rev);
    assert!(matches!(
        state.repos[1].history_state.log,
        Loadable::Ready(_)
    ));
    for effect in first.iter().chain(&second) {
        if let Effect::Persistence(PersistenceEffect::UpdateRepositoryPreferences {
            key,
            update,
            ..
        }) = effect
        {
            hub.update(key.clone(), update).unwrap();
        }
    }
    let latest = hub.latest(&key).unwrap();
    assert_eq!(latest.preferences.history_mode, HistoryMode::FullReachable);
    reduce(
        &mut repos,
        &id_alloc,
        &mut state,
        Msg::ApplyRepositoryPreferences(latest),
    );
    assert!(state.repos.iter().all(|repo| {
        repo.history_state.history_scope == HistoryMode::FullReachable
            && repo
                .shared_preferences
                .as_ref()
                .unwrap()
                .preferences
                .history_mode
                == HistoryMode::FullReachable
    }));
}

#[test]
fn stale_preference_broadcasts_cannot_reset_navigation_or_newer_values() {
    let id = RepoId(1);
    let mut repo = RepoState::new_opening(
        id,
        RepoSpec {
            workdir: PathBuf::from("/repo"),
        },
    );
    let key = RepositoryKey::CommonDir(PathBuf::from("/repo/.git"));
    repo.common_dir = Some(PathBuf::from("/repo/.git").into());
    repo.history_state.history_author_filter = Some("mine".into());
    repo.history_state.selected_commit = Some(CommitId("selected".into()));
    let current = RepositoryPreferencesSnapshot {
        key,
        revision: 9,
        preferences: Arc::new(SharedRepositoryPreferences {
            history_mode: HistoryMode::FirstParent,
            ..Default::default()
        }),
    };
    repo.set_log_scope(HistoryMode::FirstParent);
    repo.shared_preferences = Some(current.clone());
    let mut state = AppState::test_default();
    state.repos.push(repo);
    state.active_repo = Some(id);
    let mut stale = current;
    stale.revision = 8;
    stale.preferences = Arc::new(SharedRepositoryPreferences::default());
    let effects = crate::store::reducer::reduce(
        &mut Default::default(),
        &std::sync::atomic::AtomicU64::new(2),
        &mut state,
        Msg::ApplyRepositoryPreferences(stale),
    );
    assert!(effects.is_empty());
    assert_eq!(
        state.repos[0].history_state.history_scope,
        HistoryMode::FirstParent
    );
    assert_eq!(
        state.repos[0]
            .history_state
            .history_author_filter
            .as_deref(),
        Some("mine")
    );
    assert_eq!(
        state.repos[0].history_state.selected_commit,
        Some(CommitId("selected".into()))
    );
}

#[test]
fn history_update_retires_inactive_walks_until_activation() {
    let id = RepoId(1);
    let key = RepositoryKey::CommonDir(PathBuf::from("/repo/.git"));
    let mut repo = RepoState::new_opening(
        id,
        RepoSpec {
            workdir: PathBuf::from("/repo"),
        },
    );
    repo.open = Loadable::Ready(());
    repo.shared_preferences = Some(RepositoryPreferencesSnapshot {
        key: key.clone(),
        revision: 1,
        preferences: Arc::new(SharedRepositoryPreferences::default()),
    });
    let seq = repo
        .loads_in_flight
        .request_log(crate::model::PendingLogLoad {
            focus: Default::default(),
            walk: HistoryMode::default().into(),
            author: None,
            limit: 100,
            cursor: None,
        })
        .unwrap();
    repo.set_log(Loadable::Loading);
    let mut state = AppState::test_default();
    state.repos.push(repo);
    let mut repos = RepositoryRuntimes::default();
    let id_alloc = std::sync::atomic::AtomicU64::new(2);
    let effects = reduce(
        &mut repos,
        &id_alloc,
        &mut state,
        Msg::ApplyRepositoryPreferences(RepositoryPreferencesSnapshot {
            key,
            revision: 2,
            preferences: Arc::new(SharedRepositoryPreferences {
                history_mode: HistoryMode::FirstParent,
                ..Default::default()
            }),
        }),
    );
    assert!(effects.is_empty(), "inactive history reload is deferred");
    assert!(!state.repos[0].loads_in_flight.is_active_log_reply(seq));
    assert!(matches!(
        state.repos[0].history_state.log,
        Loadable::NotLoaded
    ));
    let effects = reduce(
        &mut repos,
        &id_alloc,
        &mut state,
        Msg::Internal(crate::msg::InternalMsg::LogLoaded {
            repo_id: id,
            seq,
            scope: HistoryMode::default(),
            cursor: None,
            result: Ok(gitcomet_core::services::HistoryReadResult::Unchanged),
        }),
    );
    assert!(effects.is_empty());
    assert!(matches!(
        state.repos[0].history_state.log,
        Loadable::NotLoaded
    ));
    let effects = reduce(
        &mut repos,
        &id_alloc,
        &mut state,
        Msg::SetActiveRepo { repo_id: id },
    );
    assert!(effects.iter().any(|effect| matches!(
        effect,
        Effect::LoadLog { walk, .. } if walk.mode() == HistoryMode::FirstParent
    )));
}

fn hidden_remotes_state(scope: HistoryMode) -> (AppState, RepositoryKey) {
    let key = RepositoryKey::CommonDir(PathBuf::from("/repo/.git"));
    let mut repo = RepoState::new_opening(
        RepoId(1),
        RepoSpec {
            workdir: PathBuf::from("/repo"),
        },
    );
    repo.open = Loadable::Ready(());
    repo.shared_preferences = Some(RepositoryPreferencesSnapshot {
        key: key.clone(),
        revision: 1,
        preferences: Arc::new(SharedRepositoryPreferences {
            history_mode: scope,
            ..Default::default()
        }),
    });
    repo.set_log_scope(scope);
    repo.set_log(Loadable::Ready(Arc::new(LogPage {
        commits: Vec::new(),
        next_cursor: None,
    })));
    let mut state = AppState::test_default();
    state.repos.push(repo);
    state.active_repo = Some(RepoId(1));
    (state, key)
}

fn hiding(key: &RepositoryKey, scope: HistoryMode, remotes: &[&str]) -> Msg {
    Msg::ApplyRepositoryPreferences(RepositoryPreferencesSnapshot {
        key: key.clone(),
        revision: 2,
        preferences: Arc::new(SharedRepositoryPreferences {
            history_mode: scope,
            history_hidden_remotes: remotes.iter().map(|remote| remote.to_string()).collect(),
            ..Default::default()
        }),
    })
}

fn load_log_walk(effects: &[Effect]) -> Option<(crate::model::LogLoadSeq, HistoryWalk)> {
    effects.iter().find_map(|effect| match effect {
        Effect::LoadLog { seq, walk, .. } => Some((*seq, walk.clone())),
        _ => None,
    })
}

#[test]
fn hiding_a_remote_restarts_every_all_branches_reader_without_its_refs() {
    let (mut state, key) = hidden_remotes_state(HistoryMode::AllBranches);
    let mut repos = RepositoryRuntimes::default();
    let id_alloc = std::sync::atomic::AtomicU64::new(2);
    let running = state.repos[0]
        .loads_in_flight
        .request_log(crate::model::PendingLogLoad {
            focus: Default::default(),
            walk: HistoryMode::AllBranches.into(),
            author: None,
            limit: 100,
            cursor: None,
        })
        .unwrap();
    let all_authors = reduce(
        &mut repos,
        &id_alloc,
        &mut state,
        Msg::HistoryAuthors(crate::history_authors::HistoryAuthorsMsg::Ensure {
            repo_id: RepoId(1),
            retry: false,
        }),
    );
    let [Effect::HistoryAuthors(all_authors)] = all_authors.as_slice() else {
        panic!("{all_authors:?}");
    };
    reduce(
        &mut repos,
        &id_alloc,
        &mut state,
        Msg::HistoryAuthors(crate::history_authors::HistoryAuthorsMsg::Loaded {
            repo_id: RepoId(1),
            seq: all_authors.seq,
            result: Ok(Arc::from([Arc::from("origin-only author")])),
        }),
    );
    let unfiltered = HistoryWalk::from(HistoryMode::AllBranches);
    assert!(
        state.repos[0]
            .history_state
            .authors
            .matches_walk(&unfiltered)
    );

    let effects = reduce(
        &mut repos,
        &id_alloc,
        &mut state,
        hiding(&key, HistoryMode::AllBranches, &["origin"]),
    );
    assert!(
        !state.repos[0]
            .history_state
            .authors
            .matches_walk(&state.repos[0].history_walk()),
        "the old walk's authors are not offered for the new one"
    );

    let expected = HistoryWalk::new(HistoryMode::AllBranches, ["origin"]);
    let (seq, walk) = load_log_walk(&effects).expect("the walk restarts");
    assert_eq!(walk, expected);
    assert_ne!(seq, running, "a new walk replaces the running one");
    assert!(!state.repos[0].loads_in_flight.is_active_log_reply(running));
    assert!(matches!(
        state.repos[0].history_state.log,
        Loadable::Loading
    ));
    assert_eq!(
        state.repos[0].history_hidden_remotes(),
        &BTreeSet::from(["origin".to_string()])
    );

    let snapshot = gitcomet_core::services::HistorySnapshot("hidden-origin".into());
    reduce(
        &mut repos,
        &id_alloc,
        &mut state,
        Msg::Internal(crate::msg::InternalMsg::LogLoaded {
            repo_id: RepoId(1),
            seq,
            scope: HistoryMode::AllBranches,
            cursor: None,
            result: Ok(gitcomet_core::services::HistoryReadResult::Page {
                page: Arc::new(LogPage {
                    commits: Vec::new(),
                    next_cursor: None,
                }),
                snapshot: Some(snapshot),
            }),
        }),
    );
    let index = reduce(
        &mut repos,
        &id_alloc,
        &mut state,
        Msg::IndexedHistory(crate::indexed_history::IndexedHistoryMsg::Ensure {
            repo_id: RepoId(1),
        }),
    );
    assert!(
        matches!(
            index.as_slice(),
            [Effect::IndexedHistory(crate::indexed_history::IndexedHistoryEffect::Build { walk, .. })]
                if *walk == expected
        ),
        "{index:?}"
    );
    let authors = reduce(
        &mut repos,
        &id_alloc,
        &mut state,
        Msg::HistoryAuthors(crate::history_authors::HistoryAuthorsMsg::Ensure {
            repo_id: RepoId(1),
            retry: false,
        }),
    );
    assert!(
        matches!(
            authors.as_slice(),
            [Effect::HistoryAuthors(work)] if work.walk == expected
        ),
        "{authors:?}"
    );
}

#[test]
fn hiding_a_remote_from_a_head_walk_changes_only_the_labels() {
    let (mut state, key) = hidden_remotes_state(HistoryMode::FirstParent);
    let log_rev = state.repos[0].history_state.log_rev;

    let effects = reduce(
        &mut RepositoryRuntimes::default(),
        &std::sync::atomic::AtomicU64::new(2),
        &mut state,
        hiding(&key, HistoryMode::FirstParent, &["origin"]),
    );

    assert!(load_log_walk(&effects).is_none(), "{effects:?}");
    assert!(matches!(
        state.repos[0].history_state.log,
        Loadable::Ready(_)
    ));
    assert_eq!(state.repos[0].history_state.log_rev, log_rev);
    assert_eq!(
        state.repos[0].history_hidden_remotes(),
        &BTreeSet::from(["origin".to_string()])
    );
    assert_eq!(
        state.repos[0].history_walk(),
        HistoryMode::FirstParent.into()
    );
}

#[test]
fn an_opened_repository_walks_without_its_hidden_remotes_from_the_first_load() {
    let mut repos = RepositoryRuntimes::default();
    let id_alloc = std::sync::atomic::AtomicU64::new(1);
    let mut state = AppState::test_default();
    let path = PathBuf::from("/tmp/hidden-remote-repo");
    reduce(
        &mut repos,
        &id_alloc,
        &mut state,
        Msg::OpenRepoFromExternalDrop(path.clone()),
    );
    let spec = state.repos[0].spec.clone();
    let effects = reduce(
        &mut repos,
        &id_alloc,
        &mut state,
        Msg::Internal(crate::msg::InternalMsg::RepoOpenedOk {
            repository_mode: gitcomet_core::domain::RepositoryMode::WorkingTree,
            head_commit: None,
            preferences: Some(RepositoryPreferencesSnapshot {
                key: RepositoryKey::Worktree(path.clone()),
                revision: 1,
                preferences: Arc::new(SharedRepositoryPreferences {
                    history_mode: HistoryMode::AllBranches,
                    history_hidden_remotes: BTreeSet::from(["upstream".into()]),
                    ..Default::default()
                }),
            }),
            repo_id: RepoId(1),
            spec,
            repo: Arc::new(DummyRepo::new(path.to_string_lossy().as_ref())),
        }),
    );

    let (_, walk) = load_log_walk(&effects).expect("the first walk starts");
    assert_eq!(
        walk,
        HistoryWalk::new(HistoryMode::AllBranches, ["upstream"])
    );
}

#[test]
fn hidden_remotes_leave_the_hidden_set_only_when_removed() {
    let loaded = |names: &[&str]| {
        Msg::Internal(crate::msg::InternalMsg::RemotesLoaded {
            repo_id: RepoId(1),
            result: Ok(crate::msg::LoadedRemotes {
                push_destinations: Default::default(),
                remotes: names
                    .iter()
                    .map(|name| gitcomet_core::domain::Remote {
                        name: name.to_string(),
                        url: None,
                        default_branch: None,
                    })
                    .collect(),
                ssh_config: Default::default(),
            }),
        })
    };
    let shown_again = |effects: &[Effect]| {
        effects
            .iter()
            .filter_map(|effect| match effect {
                Effect::Persistence(PersistenceEffect::UpdateRepositoryPreferences {
                    update: RepositoryPreferenceUpdate::RemoteHistoryVisibility { remote, hidden },
                    ..
                }) => Some((remote.clone(), *hidden)),
                _ => None,
            })
            .collect::<Vec<_>>()
    };
    let (mut state, key) = hidden_remotes_state(HistoryMode::FirstParent);
    let mut repos = RepositoryRuntimes::default();
    let id_alloc = std::sync::atomic::AtomicU64::new(2);
    let mut run = |msg| reduce(&mut repos, &id_alloc, &mut state, msg);
    // `fork` is hidden from another window that has already listed it.
    run(hiding(
        &key,
        HistoryMode::FirstParent,
        &["origin", "upstream", "fork"],
    ));

    let first = run(loaded(&["origin", "upstream"]));
    assert!(
        shown_again(&first).is_empty(),
        "a first listing removes nothing: {first:?}"
    );
    let failed = run(Msg::Internal(crate::msg::InternalMsg::RemotesLoaded {
        repo_id: RepoId(1),
        result: Err(gitcomet_core::error::Error::new(
            gitcomet_core::error::ErrorKind::Backend("config unreadable".into()),
        )),
    }));
    assert!(shown_again(&failed).is_empty(), "{failed:?}");
    let still_listed = run(loaded(&["origin", "upstream"]));
    assert!(shown_again(&still_listed).is_empty(), "{still_listed:?}");
    let without_upstream = run(loaded(&["origin"]));
    assert_eq!(
        shown_again(&without_upstream),
        [("upstream".to_string(), false)],
        "this tab listed `upstream` and not `fork`"
    );
}

use super::{AppState, Msg, StoreWorkerSender, TaskExecutor, schedule, session};
use crate::model::{RepoId, RepoState};
use crate::msg::Effect;
use crate::store::reducer::reduce;
use gitcomet_core::domain::RepoSpec;
use std::sync::{Arc, RwLock, atomic::AtomicU64, mpsc};

#[test]
fn closing_tabs_replaces_the_session_once_and_promotes_in_tab_order() {
    let mut writes = Vec::new();
    for count in [1, 10, 50] {
        let directory = tempfile::tempdir().unwrap();
        let root = gitcomet_core::path_utils::canonicalize_or_original(directory.path().to_owned());
        let path = root.join("session.json");
        let _guard = session::push_test_session_file_path_override(path.clone());
        let mut state = AppState::test_default();
        let paths: Vec<_> = (0..=count)
            .map(|i| root.join(format!("repo-{i}")))
            .collect();
        for (i, workdir) in paths.iter().enumerate() {
            state.repos.push(RepoState::new_opening(
                RepoId(i as u64),
                RepoSpec {
                    workdir: workdir.clone(),
                },
            ));
        }
        state.active_repo = Some(RepoId(0));
        session::persist_from_state(&state).unwrap();
        let effects = reduce(
            &mut Default::default(),
            &AtomicU64::new(100),
            &mut state,
            Msg::CloseRepos {
                repo_ids: (1..=count).rev().map(RepoId).collect(),
                activate_after: None,
            },
        );
        let state = Arc::new(RwLock::new(Arc::new(state)));
        let executor = TaskExecutor::new(1);
        let (send, receive) = mpsc::channel();
        let sender = StoreWorkerSender::for_test_msg_sender(send);
        for effect in effects {
            if let Effect::Persistence(work) = effect {
                schedule(&executor, &state, sender.clone(), work);
            }
        }
        let (tx, rx) = mpsc::channel();
        executor.spawn(move || tx.send(session::session_writes_on_this_thread()).unwrap());
        executor.join();
        assert!(receive.try_recv().is_err());
        let saved = session::load_from_path(&path);
        assert_eq!(saved.open_repos, paths[..1]);
        assert_eq!(saved.active_repo.as_ref(), Some(&paths[0]));
        assert_eq!(
            saved.recent_repos,
            paths[1..].iter().rev().cloned().collect::<Vec<_>>()
        );
        writes.push(rx.recv().unwrap());
    }
    assert_eq!(writes, [1, 1, 1]);
}

// Keep a successful enqueue paused while the same tab fails to open.
// Both snapshots must be ordered, independent of later AppState mutations.
#[test]
fn failed_open_follows_its_pending_promotion_without_holding_the_state() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("session.json");
    let _guard = session::push_test_session_file_path_override(path.clone());
    let executor = TaskExecutor::new(1);
    let (release, paused) = mpsc::channel();
    executor.spawn(move || {
        let _ = paused.recv();
    });
    let candidate = dir.path().join("invalid");
    let mut repos = Default::default();
    let ids = AtomicU64::new(1);
    let mut app = AppState::test_default();
    let (send, receive) = mpsc::channel();
    let sender = StoreWorkerSender::for_test_msg_sender(send);
    for msg in [
        Msg::OpenRepo(candidate.clone()),
        Msg::Internal(crate::msg::InternalMsg::RepoOpenedErr {
            repo_id: RepoId(1),
            spec: RepoSpec { workdir: candidate },
            error: gitcomet_core::error::Error::new(
                gitcomet_core::error::ErrorKind::NotARepository,
            ),
        }),
    ] {
        let effects = reduce(&mut repos, &ids, &mut app, msg);
        let state = Arc::new(RwLock::new(Arc::new(app.clone())));
        for effect in effects {
            if let Effect::Persistence(
                work @ crate::msg::PersistenceEffect::PersistSession { .. },
            ) = effect
            {
                schedule(&executor, &state, sender.clone(), work);
            }
        }
        assert_eq!(Arc::strong_count(&state.read().unwrap()), 1);
    }
    assert!(app.repos.is_empty());
    assert!(!path.exists(), "the reducer must not write synchronously");
    release.send(()).unwrap();
    crate::store::flush_session_updates(std::iter::empty(), &executor);
    let saved = session::load_from_path(&path);
    assert!(path.exists());
    assert!(saved.open_repos.is_empty());
    assert!(saved.active_repo.is_none());
    assert!(saved.recent_repos.is_empty());
    assert!(receive.try_recv().is_err());
    executor.join();
}

#[test]
fn disabled_and_failing_writers_do_not_prevent_closure() {
    let dir = tempfile::tempdir().unwrap();
    for target in [None, Some(dir.path().to_owned())] {
        let disabled = target.is_none();
        let _guard = session::push_test_session_file_path_override(target);
        let mut state = AppState::test_default();
        state.repos.push(RepoState::new_opening(
            RepoId(4),
            RepoSpec {
                workdir: dir.path().join("repo"),
            },
        ));
        let effects = reduce(
            &mut Default::default(),
            &AtomicU64::new(5),
            &mut state,
            Msg::CloseRepo { repo_id: RepoId(4) },
        );
        assert!(state.repos.is_empty());
        let executor = TaskExecutor::new(1);
        let state = Arc::new(RwLock::new(Arc::new(state)));
        let (send, receive) = mpsc::channel();
        let sender = StoreWorkerSender::for_test_msg_sender(send);
        for effect in effects {
            if let Effect::Persistence(work) = effect {
                schedule(&executor, &state, sender.clone(), work);
            }
        }
        executor.join();
        if !disabled {
            assert!(matches!(
                receive.try_recv(),
                Ok(Msg::Internal(
                    crate::msg::InternalMsg::SessionPersistFailed {
                        action: "closing a repository",
                        ..
                    }
                ))
            ));
        }
        assert!(receive.try_recv().is_err());
        assert_eq!(std::fs::read_dir(dir.path()).unwrap().count(), 0);
    }
}

#[test]
fn shutdown_waits_for_the_worker_before_draining_its_last_session_write() {
    use crate::store::worker_channel::StoreWorkerCommand;
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("session.json");
    let writer = TaskExecutor::new(1);
    let (worker, rx) = mpsc::channel();
    std::thread::scope(|scope| {
        let writer = &writer;
        let target = path.clone();
        scope.spawn(move || {
            let StoreWorkerCommand::Barrier(reply) = rx.recv().unwrap() else {
                panic!("expected a barrier")
            };
            writer.spawn(move || {
                session::persist_recent_repo_to_path(&target.with_extension("repo"), &target)
                    .unwrap();
            });
            reply.send(1).unwrap();
        });
        crate::store::flush_session_updates(std::iter::once(worker), writer);
        assert!(path.exists(), "the last write must finish before exit");
    });
    writer.join();
}

#[test]
fn exit_drains_published_and_queued_tab_changes_from_a_retiring_store() {
    use crate::store::{AppStore, StoreExecutorPool, repository_registry, tests::FailingBackend};

    let dir = tempfile::tempdir().unwrap();
    let root = gitcomet_core::path_utils::canonicalize_or_original(dir.path().to_owned());
    let path = root.join("session.json");
    let _guard = session::push_test_session_file_path_override(path.clone());
    let (store, _events) = AppStore::new_test(Arc::new(FailingBackend));
    let mut state = AppState::test_default();
    let paths = [root.join("left"), root.join("middle"), root.join("right")];
    for (i, workdir) in paths.iter().enumerate() {
        state.repos.push(RepoState::new_opening(
            RepoId(i as u64 + 1),
            RepoSpec {
                workdir: workdir.clone(),
            },
        ));
    }
    state.active_repo = Some(RepoId(1));
    session::persist_from_state(&state).unwrap();
    store.replace_snapshot_for_test(Arc::new(state));
    let id = store.msg_tx.store_id().get();
    let (published, wait) = mpsc::channel();
    let (release, paused) = mpsc::channel();
    *store.msg_tx.test_tasks.after_publication.lock().unwrap() = Some(Box::new(move || {
        published.send(()).unwrap();
        let _ = paused.recv();
    }));
    store.dispatch(Msg::CloseRepo { repo_id: RepoId(2) });
    wait.recv().unwrap();
    assert_eq!(store.snapshot().repos.len(), 2);
    store.dispatch(Msg::CloseRepo { repo_id: RepoId(3) });
    drop(store);

    // Normal subscribers must already ignore the dead window. Exit, however,
    // must find it even after a broadcast has inspected the registry.
    assert!(
        !repository_registry::subscribers()
            .iter()
            .any(|(key, _)| *key == id)
    );
    let (_, worker) = repository_registry::workers()
        .into_iter()
        .find(|(key, _)| *key == id)
        .expect("lost the retiring store before its final effects were queued");
    let writer = TaskExecutor::shared_for_store(StoreExecutorPool::SessionPersist, 1);
    // Hand the worker over to flush, then release the paused reduction
    // only after flush posted its barrier, without a wall-clock race.
    let workers = std::iter::once(worker).chain(std::iter::from_fn(|| {
        release.send(()).unwrap();
        None
    }));
    crate::store::flush_session_updates(workers, &writer);
    let saved = session::load_from_path(&path);
    assert_eq!(saved.open_repos, paths[..1]);
    assert_eq!(saved.recent_repos, [paths[2].clone(), paths[1].clone()]);
    assert!(
        !repository_registry::workers()
            .iter()
            .any(|(key, _)| *key == id)
    );
}

#[test]
fn forget_follows_a_pending_close_and_preserves_another_windows_tabs() {
    use crate::store::{AppStore, StoreExecutorPool, tests::FailingBackend};
    let dir = tempfile::tempdir().unwrap();
    let root = gitcomet_core::path_utils::canonicalize_or_original(dir.path().to_owned());
    let path = root.join("session.json");
    let _guard = session::push_test_session_file_path_override(path.clone());
    let (store, _events) = AppStore::new_test(Arc::new(FailingBackend));
    let mut state = AppState::test_default();
    let closing = root.join("closed");
    let other = root.join("another-window");
    session::persist_recent_repo_to_path(&closing, &path).unwrap();
    state.repos.push(RepoState::new_opening(
        RepoId(7),
        RepoSpec {
            workdir: closing.clone(),
        },
    ));
    state.active_repo = Some(RepoId(7));
    store.replace_snapshot_for_test(Arc::new(state));
    let writer = TaskExecutor::shared_for_store(StoreExecutorPool::SessionPersist, 1);
    let (release, paused) = mpsc::channel();
    writer.spawn(move || {
        let _ = paused.recv();
    });
    store.dispatch(Msg::CloseRepo { repo_id: RepoId(7) });
    store.barrier_for_test().recv().unwrap();
    let other_path = other.clone();
    let target = path.clone();
    writer.spawn(move || {
        let mut state = AppState::test_default();
        state.repos.push(RepoState::new_opening(
            RepoId(2),
            RepoSpec {
                workdir: other_path,
            },
        ));
        state.active_repo = Some(RepoId(2));
        session::RepoUpdate {
            tabs: session::snapshot_repos_from_state(&state),
            recent: Vec::new(),
        }
        .persist(&target)
        .unwrap();
    });
    store.forget_recent_repo(&closing);
    store.barrier_for_test().recv().unwrap();
    let original_recents = std::slice::from_ref(&closing);
    assert_eq!(
        session::load_from_path(&path).recent_repos,
        original_recents
    );
    assert!(session::load().recent_repos.is_empty());
    assert!(
        crate::store::UiSettingsWrites::default()
            .load()
            .recent_repos
            .is_empty()
    );
    {
        let other_session = root.join("other-session.json");
        session::persist_recent_repo_to_path(&closing, &other_session).unwrap();
        let _other = session::push_test_session_file_path_override(other_session);
        assert_eq!(session::load().recent_repos, original_recents);
    }
    release.send(()).unwrap();
    crate::store::flush_session_updates(std::iter::empty(), &writer);
    let saved = session::load_from_path(&path);
    assert_eq!(saved.active_repo.as_ref(), Some(&other));
    assert_eq!(saved.open_repos, [other]);
    assert!(saved.recent_repos.is_empty(), "{:?}", saved.recent_repos);
    session::persist_recent_repo_to_path(&closing, &path).unwrap();
    assert_eq!(session::load().recent_repos, [closing]);
}

#[test]
fn preference_changes_keep_their_order_and_destination_until_exit() {
    use crate::store::{StoreExecutorPool, UiSettingsWrites};
    use session::UiSettings;
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("session.json");
    let mut writes = UiSettingsWrites::default();
    {
        let _guard = session::push_test_session_file_path_override(path.clone());
        for patch in [
            UiSettings {
                diff_engine: Some("difftastic".into()),
                diff_word_wrap: Some(true),
                ..Default::default()
            },
            UiSettings {
                sidebar_width: Some(480),
                ..Default::default()
            },
            UiSettings {
                diff_engine: Some("line_by_line".into()),
                ..Default::default()
            },
        ] {
            writes.enqueue(patch);
        }
    }
    let writer = TaskExecutor::shared_for_store(StoreExecutorPool::SessionPersist, 1);
    crate::store::flush_session_updates(std::iter::empty(), &writer);
    let read = session::load_from_path(&path);
    assert_eq!(read.diff_engine.as_deref(), Some("line_by_line"));
    assert_eq!(read.diff_word_wrap, Some(true));
    assert_eq!(read.sidebar_width, Some(480));
}

#[test]
fn a_new_window_reads_pending_preferences_for_its_session_before_the_writer_catches_up() {
    use crate::model::AutoFetchInterval;
    use crate::store::{StoreExecutorPool, UiSettingsWrites};
    use session::UiSettings;
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("session.json");
    let mut writes = UiSettingsWrites::default();
    let _guard = session::push_test_session_file_path_override(path.clone());
    let writer = TaskExecutor::shared_for_store(StoreExecutorPool::SessionPersist, 1);
    let (release, paused) = mpsc::channel();
    writer.spawn(move || {
        let _ = paused.recv();
    });
    let interval = AutoFetchInterval::new(7);
    for minutes in [AutoFetchInterval::new(15), interval] {
        writes.enqueue(UiSettings {
            auto_fetch_interval_minutes: minutes,
            ..Default::default()
        });
    }
    assert!(!path.exists());
    {
        let other = dir.path().join("other.json");
        let _guard = session::push_test_session_file_path_override(other);
        assert!(writes.load().auto_fetch_interval_minutes.is_none());
    }
    writes.enqueue(UiSettings {
        window_width: Some(1280),
        window_height: Some(920),
        ui_font_family: Some("window-font".into()),
        ..Default::default()
    });
    let reopened = writes.load();
    assert_eq!(reopened.ui_font_family.as_deref(), Some("window-font"));
    assert_eq!(
        reopened.window_width.zip(reopened.window_height),
        Some((1280, 920))
    );
    writes.enqueue(UiSettings {
        auto_fetch_enabled: Some(true),
        auto_fetch_interval_minutes: reopened
            .auto_fetch_interval_minutes
            .or(AutoFetchInterval::new(30)),
        ..Default::default()
    });
    release.send(()).unwrap();
    crate::store::flush_session_updates(std::iter::empty(), &writer);
    assert_eq!(reopened.auto_fetch_interval_minutes, interval);
    let saved = session::load_from_path(&path);
    assert_eq!(saved.auto_fetch_enabled, Some(true));
    assert_eq!(saved.auto_fetch_interval_minutes, interval);
}

#[test]
fn exit_drains_the_latest_command_and_editor_drafts_including_clears() {
    use crate::store::{StoreExecutorPool, UiSettingsDraft};
    use session::{ExternalCodeEditorSetting, UiSettings};
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("session.json");
    let _guard = session::push_test_session_file_path_override(path.clone());
    let editor = ExternalCodeEditorSetting::Custom {
        executable: "editor".into(),
        arguments: None,
    };
    session::persist_ui_settings_to_path(
        UiSettings {
            external_merge_command: Some(Some("old".into())),
            external_code_editor: Some(Some(editor.clone())),
            ..Default::default()
        },
        &path,
    )
    .unwrap();
    let writer = TaskExecutor::shared_for_store(StoreExecutorPool::SessionPersist, 1);
    let (release, paused) = mpsc::channel();
    writer.spawn(move || {
        let _ = paused.recv();
    });
    let mut edit = UiSettingsDraft::default();
    let stale = edit
        .enqueue(UiSettings {
            external_code_editor: Some(Some(editor)),
            ..Default::default()
        })
        .unwrap();
    let clear = edit
        .enqueue(UiSettings {
            external_code_editor: Some(None),
            ..Default::default()
        })
        .unwrap();
    assert!(matches!(
        stale.try_recv(),
        Err(smol::channel::TryRecvError::Closed)
    ));
    let diff = UiSettingsDraft::default()
        .enqueue(UiSettings {
            external_diff_command: Some(Some("new".into())),
            ..Default::default()
        })
        .unwrap();
    let merge = UiSettingsDraft::default()
        .enqueue(UiSettings {
            external_merge_command: Some(None),
            ..Default::default()
        })
        .unwrap();
    drop(edit);
    release.send(()).unwrap();
    crate::store::flush_session_updates(std::iter::empty(), &writer);
    for receipt in [clear, diff, merge] {
        receipt.try_recv().unwrap().unwrap();
    }
    let saved = session::load_from_path(&path);
    assert_eq!(saved.external_code_editor, None);
    assert_eq!(saved.external_merge_command, None);
    assert_eq!(saved.external_diff_command.as_deref(), Some("new"));
}

#[test]
fn an_external_command_draft_delivers_the_failure_to_its_editor() {
    use crate::store::UiSettingsDraft;
    let dir = tempfile::tempdir().unwrap();
    let _guard = session::push_test_session_file_path_override(dir.path().to_owned());
    let receipt = UiSettingsDraft::default()
        .enqueue(session::UiSettings {
            external_diff_command: Some(Some("diff".into())),
            ..Default::default()
        })
        .unwrap();
    assert!(receipt.recv_blocking().unwrap().is_err());
}

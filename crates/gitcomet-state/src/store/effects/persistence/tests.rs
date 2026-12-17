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

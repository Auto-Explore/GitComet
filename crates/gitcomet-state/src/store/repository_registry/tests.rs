use super::STORES;
use crate::model::{AppState, Loadable, RepoId, RepoState, SelectedWorkingTree};
use crate::msg::Msg;
use crate::store::AppStore;
use crate::store::tests::{DummyRepo, FailingBackend};
use gitcomet_core::domain::RepoSpec;
use std::sync::Arc;

fn registry_counts(store: &AppStore) -> (usize, usize) {
    let stores = STORES.lock().unwrap();
    let entry = &stores[&store.msg_tx.store_id().get()];
    (entry.publications, entry.repositories.len())
}

#[test]
fn history_selections_publish_acknowledgements_without_rebuilding_the_registry() {
    const COUNT: u64 = 1000;
    for tabs in [1, 10, 50] {
        let (store, _events) = AppStore::new_test(Arc::new(FailingBackend));
        store.disable_repo_monitors_for_test();
        store.set_auto_fetch_allowed(false);
        let mut state = AppState::test_default();
        let repo_id = RepoId(1);
        state.active_repo = Some(repo_id);
        for id in 1..=tabs {
            let mut repo = RepoState::new_opening(
                RepoId(id),
                RepoSpec {
                    workdir: format!("/projects/registry-{id}").into(),
                },
            );
            repo.set_open(Loadable::Ready(()));
            // Keep each backend warm even when the fixture exceeds the
            // normal budget. Parking is a real topology change.
            Arc::make_mut(&mut state.watch_leases).insert(repo.id, 1);
            state.repos.push(repo);
        }
        let state = Arc::new(state);
        store.replace_snapshot_for_test(state.clone());
        for repo in &state.repos {
            store.insert_repo_for_test(repo.id, Arc::new(DummyRepo::new(&repo.spec.workdir)));
        }
        drop(state);
        let select = |request_id| {
            store.dispatch(Msg::ToggleHistoryWorkingTree {
                repo_id,
                request_id: Some(request_id),
                tree: SelectedWorkingTree::Own,
            })
        };
        select(0);
        let before = store.barrier_for_test().recv().unwrap();
        assert_eq!(
            store.snapshot().repos[0].history_state.selection_ack,
            Some(0)
        );
        let initial = registry_counts(&store);
        assert_eq!(initial.1, tabs as usize);
        for id in 1..=COUNT {
            select(id);
        }
        let after = store.barrier_for_test().recv().unwrap();
        assert_eq!(
            store.snapshot().repos[0].history_state.selection_ack,
            Some(COUNT)
        );
        assert!(after - before >= COUNT);
        assert_eq!(registry_counts(&store), initial, "{tabs} tabs");
    }
}

#[test]
fn targets_follow_rebind_park_reopen_close_and_window_retirement() {
    use crate::msg::InternalMsg;
    use crate::store::reducer::{park_repository, reduce};
    use crate::store::repository_runtime::RepositoryRuntimes;
    use crate::store::worker_channel::StoreInstanceId;
    use gitcomet_core::domain::RepositoryMode;
    use gitcomet_core::services::GitRepository;
    use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};

    let dir = tempfile::tempdir().unwrap();
    let root = gitcomet_core::path_utils::canonicalize_or_original(dir.path().to_owned());
    let a = root.join("first");
    let b = root.join("second");
    let rebound = root.join("rebound");
    let id = StoreInstanceId::next().get();
    let alive = Arc::new(AtomicBool::new(true));
    let (sender, _commands) = std::sync::mpsc::channel();
    let registration = super::subscribe(id, Arc::downgrade(&alive), sender);
    let list = || {
        super::repository_targets()
            .into_iter()
            .filter(|target| target.root.starts_with(&root))
            .collect::<Vec<_>>()
    };
    let mut repos = RepositoryRuntimes::default();
    let mut state = AppState::test_default();
    let next = AtomicU64::new(1);
    let apply = |state: &mut AppState, repos: &mut RepositoryRuntimes, msg| {
        reduce(repos, &next, state, msg);
        super::update_repositories(id, state, repos);
        repos.release_retired();
    };
    apply(&mut state, &mut repos, Msg::OpenRepo(a.clone()));
    let first = state.repos[0].id;
    assert_eq!(list()[0].root, a);
    let open = |repo: Arc<dyn GitRepository>| {
        Msg::Internal(InternalMsg::RepoOpenedOk {
            repo_id: first,
            spec: repo.spec().clone(),
            repo,
            preferences: None,
            repository_mode: RepositoryMode::WorkingTree,
            head_commit: None,
        })
    };
    let original: Arc<dyn GitRepository> = Arc::new(DummyRepo::new(&a));
    apply(&mut state, &mut repos, open(original.clone()));
    assert!(Arc::ptr_eq(
        list()[0].repository.as_ref().unwrap(),
        &original
    ));
    let new: Arc<dyn GitRepository> = Arc::new(DummyRepo::new(&a));
    apply(&mut state, &mut repos, open(new.clone()));
    assert!(Arc::ptr_eq(list()[0].repository.as_ref().unwrap(), &new));
    park_repository(&mut state.repos[0], &mut repos);
    super::update_repositories(id, &state, &mut repos);
    assert!(list()[0].parked);
    assert!(list()[0].repository.is_none());
    apply(
        &mut state,
        &mut repos,
        open(Arc::new(DummyRepo::new(&rebound))),
    );
    assert!(!list()[0].parked);
    assert_eq!(list()[0].root, rebound);
    apply(&mut state, &mut repos, Msg::OpenRepo(b.clone()));
    assert_eq!(list()[1].root, b);
    apply(
        &mut state,
        &mut repos,
        Msg::ReorderRepoTabs {
            repo_id: first,
            insert_before: None,
        },
    );
    assert_eq!(list()[0].root, b);
    apply(&mut state, &mut repos, Msg::CloseRepo { repo_id: first });
    assert_eq!(list().len(), 1);
    assert_eq!(list()[0].root, b);
    // Opening can correct the requested root even if no backend is installed.
    let second = state.repos[0].id;
    let corrected = root.join("corrected");
    apply(
        &mut state,
        &mut repos,
        Msg::Internal(InternalMsg::RepoOpenedErr {
            repo_id: second,
            spec: RepoSpec {
                workdir: corrected.clone(),
            },
            error: gitcomet_core::error::Error::new(gitcomet_core::error::ErrorKind::Backend(
                "open failed".into(),
            )),
        }),
    );
    assert_eq!(list()[0].root, corrected);
    assert!(list()[0].repository.is_none());
    alive.store(false, Ordering::Release);
    assert!(list().is_empty());
    drop(registration);
    assert!(!STORES.lock().unwrap().contains_key(&id));
}

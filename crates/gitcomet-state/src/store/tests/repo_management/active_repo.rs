use super::*;
use crate::model::{LoadKind, NavRequestId, NavigationOutcome, NavigationResult};
use crate::msg::NavigationMsg;
use crate::msg::{PersistenceEffect, ReferenceEffect, StatusEffect};
use crate::store::reducer::test_support::seek_entry;
use crate::store::repository_runtime::RepositoryRuntimes;
use gitcomet_core::domain::HistorySubject;

#[test]
fn set_active_repo_waits_for_repo_open_before_refreshing() {
    let mut repos: RepositoryRuntimes = Default::default();
    let id_alloc = AtomicU64::new(1);
    let mut state = AppState::test_default();

    reduce(
        &mut repos,
        &id_alloc,
        &mut state,
        Msg::OpenRepo(PathBuf::from("/tmp/repo1")),
    );
    reduce(
        &mut repos,
        &id_alloc,
        &mut state,
        Msg::OpenRepo(PathBuf::from("/tmp/repo2")),
    );

    let repo1 = RepoId(1);
    let effects = reduce(
        &mut repos,
        &id_alloc,
        &mut state,
        Msg::SetActiveRepo { repo_id: repo1 },
    );

    assert_eq!(state.active_repo, Some(repo1));
    assert!(effects.iter().any(|effect| matches!(
        effect,
        Effect::OpenRepo { repo_id, .. } if *repo_id == repo1
    )));
    assert!(effects.iter().any(|effect| matches!(
        effect,
        Effect::Persistence(PersistenceEffect::PersistSession { .. })
    )));
    assert!(
        !effects.iter().any(|effect| matches!(
            effect,
            Effect::Status(StatusEffect::LoadWorktreeStatus { .. })
                | Effect::Status(StatusEffect::LoadStagedStatus { .. })
                | Effect::References(ReferenceEffect::LoadBranches { .. })
                | Effect::LoadWorktrees { .. }
                | Effect::LoadSelectedDiff { .. }
        )),
        "expected no handle-dependent refreshes before RepoOpenedOk"
    );
    assert!(matches!(
        state
            .repos
            .iter()
            .find(|repo| repo.id == repo1)
            .expect("repo1 exists")
            .worktrees,
        Loadable::NotLoaded
    ));
}

#[test]
fn switching_away_from_opening_repo_cancels_loading_and_restarts_on_return() {
    let mut repos: RepositoryRuntimes = Default::default();
    let id_alloc = AtomicU64::new(1);
    let mut state = AppState::test_default();

    let repo1 = open_repo_ready(&mut repos, &id_alloc, &mut state, "/tmp/repo1");
    reduce(
        &mut repos,
        &id_alloc,
        &mut state,
        Msg::OpenRepo(PathBuf::from("/tmp/repo2")),
    );
    let repo2 = RepoId(2);
    assert_eq!(state.active_repo, Some(repo2));
    assert!(state.repos[1].open.is_loading());

    let old_epoch = state.repos[1].load_epoch;
    let effects = reduce(
        &mut repos,
        &id_alloc,
        &mut state,
        Msg::SetActiveRepo { repo_id: repo1 },
    );

    let repo2_state = state
        .repos
        .iter()
        .find(|repo| repo.id == repo2)
        .expect("repo2 exists");
    assert_eq!(repo2_state.load_epoch, old_epoch.next());
    assert!(matches!(repo2_state.open, Loadable::NotLoaded));
    assert!(has_cancel_repo_loads_effect(&effects, repo2, old_epoch));

    let effects = reduce(
        &mut repos,
        &id_alloc,
        &mut state,
        Msg::SetActiveRepo { repo_id: repo2 },
    );

    let repo2_state = state
        .repos
        .iter()
        .find(|repo| repo.id == repo2)
        .expect("repo2 exists");
    assert!(repo2_state.open.is_loading());
    assert!(effects.iter().any(|effect| matches!(
        effect,
        Effect::OpenRepo { repo_id, .. } if *repo_id == repo2
    )));
}

#[test]
fn opening_another_repo_cancels_previous_active_repo_loads() {
    let mut repos: RepositoryRuntimes = Default::default();
    let id_alloc = AtomicU64::new(1);
    let mut state = AppState::test_default();

    reduce(
        &mut repos,
        &id_alloc,
        &mut state,
        Msg::OpenRepo(PathBuf::from("/tmp/repo1")),
    );
    let repo1 = RepoId(1);
    let old_epoch = state.repos[0].load_epoch;

    let effects = reduce(
        &mut repos,
        &id_alloc,
        &mut state,
        Msg::OpenRepo(PathBuf::from("/tmp/repo2")),
    );

    let repo1_state = state
        .repos
        .iter()
        .find(|repo| repo.id == repo1)
        .expect("repo1 exists");
    assert!(matches!(repo1_state.open, Loadable::NotLoaded));
    assert_eq!(repo1_state.load_epoch, old_epoch.next());
    assert!(has_cancel_repo_loads_effect(&effects, repo1, old_epoch));
    assert_eq!(state.active_repo, Some(RepoId(2)));
}

#[test]
fn closing_active_repo_refreshes_open_neighbor_with_cancelled_loads() {
    let mut repos: RepositoryRuntimes = Default::default();
    let id_alloc = AtomicU64::new(1);
    let mut state = AppState::test_default();

    let repo1 = open_repo_ready(&mut repos, &id_alloc, &mut state, "/tmp/repo1");
    {
        let repo1_state = state
            .repos
            .iter_mut()
            .find(|repo| repo.id == repo1)
            .expect("repo1 exists");
        repo1_state.set_branches(Loadable::Loading);
        repo1_state.set_status(Loadable::Loading);
        repo1_state.set_log(Loadable::Loading);
        assert!(repo1_state.loads_in_flight.request(LoadKind::Branches));
        assert!(
            repo1_state
                .loads_in_flight
                .request(LoadKind::WorktreeStatus)
        );
        assert!(repo1_state.loads_in_flight.request(LoadKind::StagedStatus));
        let log_request = crate::model::PendingLogLoad {
            walk: repo1_state.history_state.history_scope.into(),
            author: None,
            focus: Default::default(),
            limit: 50,
            cursor: None,
        };
        assert!(
            repo1_state
                .loads_in_flight
                .request_log(log_request)
                .is_some()
        );
    }

    let repo2 = open_repo_ready(&mut repos, &id_alloc, &mut state, "/tmp/repo2");
    let repo1_state = state
        .repos
        .iter()
        .find(|repo| repo.id == repo1)
        .expect("repo1 exists");
    assert!(matches!(repo1_state.open, Loadable::Ready(())));
    assert!(matches!(repo1_state.branches, Loadable::NotLoaded));
    assert!(matches!(repo1_state.status, Loadable::NotLoaded));
    assert!(matches!(repo1_state.history_state.log, Loadable::NotLoaded));
    assert!(!repo1_state.loads_in_flight.any_in_flight());

    let effects = reduce(
        &mut repos,
        &id_alloc,
        &mut state,
        Msg::CloseRepo { repo_id: repo2 },
    );

    assert_eq!(state.active_repo, Some(repo1));
    assert!(
        has_status_refresh_effects(&effects, repo1),
        "expected status refresh when close selects already-open repo"
    );
    assert!(
        effects
            .iter()
            .any(|effect| matches!(effect, Effect::LoadLog { repo_id, .. } if *repo_id == repo1)),
        "expected log refresh when close selects already-open repo"
    );
    assert!(
        effects
            .iter()
            .any(|effect| matches!(effect, Effect::References(ReferenceEffect::LoadBranches { repo_id }) if *repo_id == repo1)),
        "expected branch refresh when close selects already-open repo"
    );
}

#[test]
fn stale_open_result_after_cancel_is_ignored() {
    let mut repos: RepositoryRuntimes = Default::default();
    let id_alloc = AtomicU64::new(1);
    let mut state = AppState::test_default();

    reduce(
        &mut repos,
        &id_alloc,
        &mut state,
        Msg::OpenRepo(PathBuf::from("/tmp/repo1")),
    );
    let repo1 = RepoId(1);
    let old_epoch = state.repos[0].load_epoch;
    reduce(
        &mut repos,
        &id_alloc,
        &mut state,
        Msg::OpenRepo(PathBuf::from("/tmp/repo2")),
    );

    let effects = reduce(
        &mut repos,
        &id_alloc,
        &mut state,
        Msg::Internal(crate::msg::InternalMsg::RepoLoadFinished {
            repo_id: repo1,
            load_epoch: old_epoch,
            message: Box::new(crate::msg::InternalMsg::RepoOpenedOk {
                repository_mode: gitcomet_core::domain::RepositoryMode::WorkingTree,
                head_commit: None,
                preferences: None,
                repo_id: repo1,
                spec: RepoSpec {
                    workdir: PathBuf::from("/tmp/repo1"),
                },
                repo: Arc::new(DummyRepo::new("/tmp/repo1")),
            }),
        }),
    );

    assert!(effects.is_empty());
    assert!(!repos.has_repository(&repo1));
    assert!(matches!(state.repos[0].open, Loadable::NotLoaded));
}

#[test]
fn stale_load_result_after_cancel_is_ignored() {
    let mut repos: RepositoryRuntimes = Default::default();
    let id_alloc = AtomicU64::new(1);
    let mut state = AppState::test_default();

    let repo1 = open_repo_ready(&mut repos, &id_alloc, &mut state, "/tmp/repo1");
    let repo1_state = state
        .repos
        .iter_mut()
        .find(|repo| repo.id == repo1)
        .expect("repo1 exists");
    repo1_state.set_status(Loadable::Loading);
    assert!(
        repo1_state
            .loads_in_flight
            .request(LoadKind::WorktreeStatus)
    );
    let old_epoch = repo1_state.load_epoch;

    reduce(
        &mut repos,
        &id_alloc,
        &mut state,
        Msg::OpenRepo(PathBuf::from("/tmp/repo2")),
    );

    let effects = reduce(
        &mut repos,
        &id_alloc,
        &mut state,
        Msg::Internal(crate::msg::InternalMsg::RepoLoadFinished {
            repo_id: repo1,
            load_epoch: old_epoch,
            message: Box::new(crate::msg::InternalMsg::StatusLoaded {
                repo_id: repo1,
                result: Ok(RepoStatus::default()),
            }),
        }),
    );

    let repo1_state = state
        .repos
        .iter()
        .find(|repo| repo.id == repo1)
        .expect("repo1 exists");
    assert!(effects.is_empty());
    assert!(matches!(repo1_state.status, Loadable::NotLoaded));
    assert!(!repo1_state.loads_in_flight.any_in_flight());
}

#[test]
fn inactive_open_result_does_not_schedule_refresh_or_tags() {
    let mut repos: RepositoryRuntimes = Default::default();
    let id_alloc = AtomicU64::new(1);
    let mut state = AppState::test_default();

    reduce(
        &mut repos,
        &id_alloc,
        &mut state,
        Msg::OpenRepo(PathBuf::from("/tmp/repo1")),
    );
    reduce(
        &mut repos,
        &id_alloc,
        &mut state,
        Msg::OpenRepo(PathBuf::from("/tmp/repo2")),
    );
    let inactive_repo = RepoId(1);

    let effects = reduce(
        &mut repos,
        &id_alloc,
        &mut state,
        Msg::Internal(crate::msg::InternalMsg::RepoOpenedOk {
            repository_mode: gitcomet_core::domain::RepositoryMode::WorkingTree,
            head_commit: None,
            preferences: None,
            repo_id: inactive_repo,
            spec: RepoSpec {
                workdir: PathBuf::from("/tmp/repo1"),
            },
            repo: Arc::new(DummyRepo::new("/tmp/repo1")),
        }),
    );

    // Opening the second repository left this one and sent it to the tab
    // sweep; that read is still out, so the open adds nothing.
    assert!(effects.is_empty(), "{effects:?}");
    assert_eq!(state.tab_sweep, crate::model::TabSweep::Running);
    assert!(repos.has_repository(&inactive_repo));
    let repo_state = state
        .repos
        .iter()
        .find(|repo| repo.id == inactive_repo)
        .expect("inactive repo exists");
    assert!(matches!(repo_state.open, Loadable::Ready(())));
    assert!(matches!(repo_state.tags, Loadable::NotLoaded));
    assert!(matches!(repo_state.remote_tags, Loadable::NotLoaded));
    assert!(!repo_state.loads_in_flight.any_in_flight());
}

#[test]
fn closing_loading_active_repo_cancels_and_opens_neighbor() {
    let mut repos: RepositoryRuntimes = Default::default();
    let id_alloc = AtomicU64::new(1);
    let mut state = AppState::test_default();

    let dir = tempfile::tempdir().expect("tempdir");
    let repo_a = dir.path().join("repo-a");
    let repo_b = dir.path().join("repo-b");
    std::fs::create_dir_all(&repo_a).expect("create repo-a");
    std::fs::create_dir_all(&repo_b).expect("create repo-b");

    reduce(
        &mut repos,
        &id_alloc,
        &mut state,
        Msg::RestoreSession {
            open_repos: vec![repo_a, repo_b],
            active_repo: None,
        },
    );

    let active_repo = state.active_repo.expect("active repo exists");
    let neighbor_repo = state
        .repos
        .iter()
        .find(|repo| repo.id != active_repo)
        .expect("neighbor repo exists")
        .id;
    let old_epoch = state
        .repos
        .iter()
        .find(|repo| repo.id == active_repo)
        .expect("active repo exists")
        .load_epoch;

    let effects = reduce(
        &mut repos,
        &id_alloc,
        &mut state,
        Msg::CloseRepo {
            repo_id: active_repo,
        },
    );

    assert!(state.repos.iter().all(|repo| repo.id != active_repo));
    assert_eq!(state.active_repo, Some(neighbor_repo));
    assert!(has_cancel_repo_loads_effect(
        &effects,
        active_repo,
        old_epoch
    ));
    assert!(effects.iter().any(|effect| matches!(
        effect,
        Effect::OpenRepo { repo_id, .. } if *repo_id == neighbor_repo
    )));
    assert!(matches!(
        state
            .repos
            .iter()
            .find(|repo| repo.id == neighbor_repo)
            .expect("neighbor exists")
            .open,
        Loadable::Loading
    ));
}

#[test]
fn closing_loading_inactive_repo_cancels_without_changing_active_repo() {
    let mut repos: RepositoryRuntimes = Default::default();
    let id_alloc = AtomicU64::new(1);
    let mut state = AppState::test_default();

    let dir = tempfile::tempdir().expect("tempdir");
    let repo_a = dir.path().join("repo-a");
    let repo_b = dir.path().join("repo-b");
    std::fs::create_dir_all(&repo_a).expect("create repo-a");
    std::fs::create_dir_all(&repo_b).expect("create repo-b");

    reduce(
        &mut repos,
        &id_alloc,
        &mut state,
        Msg::RestoreSession {
            open_repos: vec![repo_a, repo_b],
            active_repo: None,
        },
    );

    let active_repo = state.active_repo.expect("active repo exists");
    let inactive_repo = state
        .repos
        .iter()
        .find(|repo| repo.id != active_repo)
        .expect("inactive repo exists")
        .id;
    let inactive_state = state
        .repos
        .iter_mut()
        .find(|repo| repo.id == inactive_repo)
        .expect("inactive repo exists");
    inactive_state.set_open(Loadable::Loading);
    let old_epoch = inactive_state.load_epoch;

    let effects = reduce(
        &mut repos,
        &id_alloc,
        &mut state,
        Msg::CloseRepo {
            repo_id: inactive_repo,
        },
    );

    assert_eq!(state.active_repo, Some(active_repo));
    assert!(state.repos.iter().all(|repo| repo.id != inactive_repo));
    assert!(has_cancel_repo_loads_effect(
        &effects,
        inactive_repo,
        old_epoch
    ));
    assert!(!effects.iter().any(|effect| matches!(
        effect,
        Effect::OpenRepo { repo_id, .. } if *repo_id == active_repo
    )));
}

#[test]
fn pre_open_worktree_lazy_load_retries_after_repo_opened() {
    let mut repos: RepositoryRuntimes = Default::default();
    let id_alloc = AtomicU64::new(1);
    let mut state = AppState::test_default();

    reduce(
        &mut repos,
        &id_alloc,
        &mut state,
        Msg::OpenRepo(PathBuf::from("/tmp/repo")),
    );

    let repo_id = RepoId(1);
    let effects = reduce(
        &mut repos,
        &id_alloc,
        &mut state,
        Msg::LoadWorktrees { repo_id },
    );
    assert!(effects.is_empty());
    assert!(matches!(state.repos[0].worktrees, Loadable::NotLoaded));
    assert!(
        !state.repos[0]
            .loads_in_flight
            .is_in_flight(LoadKind::Worktrees)
    );

    let effects = reduce(
        &mut repos,
        &id_alloc,
        &mut state,
        Msg::Internal(crate::msg::InternalMsg::RepoOpenedOk {
            repository_mode: gitcomet_core::domain::RepositoryMode::WorkingTree,
            head_commit: None,
            preferences: None,
            repo_id,
            spec: RepoSpec {
                workdir: PathBuf::from("/tmp/repo"),
            },
            repo: Arc::new(DummyRepo::new("/tmp/repo")),
        }),
    );

    assert!(state.repos[0].worktrees.is_loading());
    assert!(has_worktree_refresh_effect(&effects, repo_id));
    assert_independent_worktree_list_load(&effects, repo_id);
}

#[test]
fn load_ref_metadata_emits_effect_and_result_builds_the_lookup_map() {
    let mut repos: RepositoryRuntimes = Default::default();
    let id_alloc = AtomicU64::new(1);
    let mut state = AppState::test_default();

    reduce(
        &mut repos,
        &id_alloc,
        &mut state,
        Msg::OpenRepo(PathBuf::from("/tmp/repo")),
    );
    let repo_id = RepoId(1);
    reduce(
        &mut repos,
        &id_alloc,
        &mut state,
        Msg::Internal(crate::msg::InternalMsg::RepoOpenedOk {
            repository_mode: gitcomet_core::domain::RepositoryMode::WorkingTree,
            head_commit: None,
            preferences: None,
            repo_id,
            spec: RepoSpec {
                workdir: PathBuf::from("/tmp/repo"),
            },
            repo: Arc::new(DummyRepo::new("/tmp/repo")),
        }),
    );

    let effects = reduce(
        &mut repos,
        &id_alloc,
        &mut state,
        Msg::LoadRefMetadata { repo_id },
    );
    assert!(effects.iter().any(
        |effect| matches!(effect, Effect::References(ReferenceEffect::LoadRefMetadata { repo_id: rid }) if *rid == repo_id)
    ));
    assert!(state.repos[0].ref_metadata.is_loading());

    reduce(
        &mut repos,
        &id_alloc,
        &mut state,
        Msg::Internal(crate::msg::InternalMsg::RefMetadataLoaded {
            repo_id,
            result: Ok(std::sync::Arc::new(rustc_hash::FxHashMap::from_iter([(
                "main".to_string(),
                gitcomet_core::domain::RefMetadata {
                    author: "Ada".to_string(),
                    committed_at: 1_754_870_400,
                    summary: "first".to_string(),
                },
            )]))),
        }),
    );

    let Loadable::Ready(map) = &state.repos[0].ref_metadata else {
        panic!("expected ref metadata to be ready");
    };
    assert_eq!(map.get("main").map(|m| m.summary.as_str()), Some("first"));
}

#[test]
fn ref_metadata_load_failure_records_no_diagnostic() {
    // Decorative data: a backend that cannot supply it must not raise an error
    // banner every time a picker opens.
    let mut repos: RepositoryRuntimes = Default::default();
    let id_alloc = AtomicU64::new(1);
    let mut state = AppState::test_default();

    reduce(
        &mut repos,
        &id_alloc,
        &mut state,
        Msg::OpenRepo(PathBuf::from("/tmp/repo")),
    );
    let repo_id = RepoId(1);
    let diagnostics_before = state.repos[0].feedback.diagnostics.len();

    reduce(
        &mut repos,
        &id_alloc,
        &mut state,
        Msg::Internal(crate::msg::InternalMsg::RefMetadataLoaded {
            repo_id,
            result: Err(gitcomet_core::error::Error::new(
                gitcomet_core::error::ErrorKind::Backend("git blew up".to_string()),
            )),
        }),
    );

    assert!(matches!(state.repos[0].ref_metadata, Loadable::Error(_)));
    assert_eq!(
        state.repos[0].feedback.diagnostics.len(),
        diagnostics_before
    );
}

#[test]
fn unsupported_ref_metadata_latches_instead_of_retrying_forever() {
    // Callers refetch on `Error`, so storing `Error` for a backend that can
    // never supply this would re-schedule a doomed load on every picker open.
    let mut repos: RepositoryRuntimes = Default::default();
    let id_alloc = AtomicU64::new(1);
    let mut state = AppState::test_default();

    reduce(
        &mut repos,
        &id_alloc,
        &mut state,
        Msg::OpenRepo(PathBuf::from("/tmp/repo")),
    );
    let repo_id = RepoId(1);

    reduce(
        &mut repos,
        &id_alloc,
        &mut state,
        Msg::Internal(crate::msg::InternalMsg::RefMetadataLoaded {
            repo_id,
            result: Err(gitcomet_core::error::Error::new(
                gitcomet_core::error::ErrorKind::Unsupported("nope"),
            )),
        }),
    );

    let Loadable::Ready(map) = &state.repos[0].ref_metadata else {
        panic!("expected Unsupported to latch as an empty Ready map");
    };
    assert!(map.is_empty());
}

#[test]
fn transient_ref_metadata_failure_stays_retryable() {
    let mut repos: RepositoryRuntimes = Default::default();
    let id_alloc = AtomicU64::new(1);
    let mut state = AppState::test_default();

    reduce(
        &mut repos,
        &id_alloc,
        &mut state,
        Msg::OpenRepo(PathBuf::from("/tmp/repo")),
    );
    let repo_id = RepoId(1);

    reduce(
        &mut repos,
        &id_alloc,
        &mut state,
        Msg::Internal(crate::msg::InternalMsg::RefMetadataLoaded {
            repo_id,
            result: Err(gitcomet_core::error::Error::new(
                gitcomet_core::error::ErrorKind::Backend("git blew up".to_string()),
            )),
        }),
    );

    assert!(
        matches!(state.repos[0].ref_metadata, Loadable::Error(_)),
        "a transient failure must stay retryable"
    );
}

#[test]
fn branch_change_during_an_in_flight_metadata_load_schedules_a_refetch() {
    // Otherwise the in-flight result (read from the *old* refs) lands as
    // `Ready` and, since callers only refetch on NotLoaded/Error, is never
    // corrected.
    let mut repos: RepositoryRuntimes = Default::default();
    let id_alloc = AtomicU64::new(1);
    let mut state = AppState::test_default();

    reduce(
        &mut repos,
        &id_alloc,
        &mut state,
        Msg::OpenRepo(PathBuf::from("/tmp/repo")),
    );
    let repo_id = RepoId(1);
    reduce(
        &mut repos,
        &id_alloc,
        &mut state,
        Msg::Internal(crate::msg::InternalMsg::RepoOpenedOk {
            repository_mode: gitcomet_core::domain::RepositoryMode::WorkingTree,
            head_commit: None,
            preferences: None,
            repo_id,
            spec: RepoSpec {
                workdir: PathBuf::from("/tmp/repo"),
            },
            repo: Arc::new(DummyRepo::new("/tmp/repo")),
        }),
    );

    // Start a metadata load, then let the branch list change underneath it.
    reduce(
        &mut repos,
        &id_alloc,
        &mut state,
        Msg::LoadRefMetadata { repo_id },
    );
    reduce(
        &mut repos,
        &id_alloc,
        &mut state,
        Msg::Internal(crate::msg::InternalMsg::BranchesLoaded {
            repo_id,
            result: Ok(vec![]),
        }),
    );

    // The stale result arrives; it must trigger another load rather than stick.
    let effects = reduce(
        &mut repos,
        &id_alloc,
        &mut state,
        Msg::Internal(crate::msg::InternalMsg::RefMetadataLoaded {
            repo_id,
            result: Ok(std::sync::Arc::new(rustc_hash::FxHashMap::default())),
        }),
    );

    assert!(
        effects.iter().any(
            |effect| matches!(effect, Effect::References(ReferenceEffect::LoadRefMetadata { repo_id: rid }) if *rid == repo_id)
        ),
        "expected a refetch to be scheduled, got {effects:?}"
    );
}

#[test]
fn pre_open_submodule_load_auto_starts_after_repo_opened() {
    let mut repos: RepositoryRuntimes = Default::default();
    let id_alloc = AtomicU64::new(1);
    let mut state = AppState::test_default();

    reduce(
        &mut repos,
        &id_alloc,
        &mut state,
        Msg::OpenRepo(PathBuf::from("/tmp/repo")),
    );

    let repo_id = RepoId(1);
    let effects = reduce(
        &mut repos,
        &id_alloc,
        &mut state,
        Msg::LoadSubmodules { repo_id },
    );
    assert!(effects.is_empty());
    assert!(matches!(state.repos[0].submodules, Loadable::NotLoaded));

    let effects = reduce(
        &mut repos,
        &id_alloc,
        &mut state,
        Msg::Internal(crate::msg::InternalMsg::RepoOpenedOk {
            repository_mode: gitcomet_core::domain::RepositoryMode::WorkingTree,
            head_commit: None,
            preferences: None,
            repo_id,
            spec: RepoSpec {
                workdir: PathBuf::from("/tmp/repo"),
            },
            repo: Arc::new(DummyRepo::new("/tmp/repo")),
        }),
    );

    assert!(effects.iter().any(
        |effect| matches!(effect, Effect::LoadSubmodules { repo_id: rid } if *rid == repo_id)
    ));
    assert!(state.repos[0].submodules.is_loading());

    let effects = reduce(
        &mut repos,
        &id_alloc,
        &mut state,
        Msg::LoadSubmodules { repo_id },
    );
    assert!(effects.is_empty());
    assert!(state.repos[0].submodules.is_loading());
}

#[test]
fn pre_open_stash_lazy_load_can_retry_after_repo_opened() {
    let mut repos: RepositoryRuntimes = Default::default();
    let id_alloc = AtomicU64::new(1);
    let mut state = AppState::test_default();

    reduce(
        &mut repos,
        &id_alloc,
        &mut state,
        Msg::OpenRepo(PathBuf::from("/tmp/repo")),
    );

    let repo_id = RepoId(1);
    let effects = reduce(
        &mut repos,
        &id_alloc,
        &mut state,
        Msg::LoadStashes { repo_id },
    );
    assert!(effects.is_empty());
    assert!(matches!(state.repos[0].stashes, Loadable::NotLoaded));
    assert!(
        !state.repos[0]
            .loads_in_flight
            .is_in_flight(LoadKind::Stashes)
    );

    let effects = reduce(
        &mut repos,
        &id_alloc,
        &mut state,
        Msg::Internal(crate::msg::InternalMsg::RepoOpenedOk {
            repository_mode: gitcomet_core::domain::RepositoryMode::WorkingTree,
            head_commit: None,
            preferences: None,
            repo_id,
            spec: RepoSpec {
                workdir: PathBuf::from("/tmp/repo"),
            },
            repo: Arc::new(DummyRepo::new("/tmp/repo")),
        }),
    );

    assert!(!effects.iter().any(|effect| matches!(
        effect,
        Effect::LoadStashes {
            repo_id: rid,
            limit: 50
        } if *rid == repo_id
    )));
    assert!(matches!(state.repos[0].stashes, Loadable::NotLoaded));

    let effects = reduce(
        &mut repos,
        &id_alloc,
        &mut state,
        Msg::LoadStashes { repo_id },
    );
    assert!(effects.iter().any(|effect| matches!(
        effect,
        Effect::LoadStashes {
            repo_id: rid,
            limit: 50
        } if *rid == repo_id
    )));
    assert!(state.repos[0].stashes.is_loading());
}

#[test]
fn ensure_sidebar_data_retries_requested_sections_after_repo_opened() {
    let mut repos: RepositoryRuntimes = Default::default();
    let id_alloc = AtomicU64::new(1);
    let mut state = AppState::test_default();

    reduce(
        &mut repos,
        &id_alloc,
        &mut state,
        Msg::OpenRepo(PathBuf::from("/tmp/repo")),
    );

    let repo_id = RepoId(1);
    let request = SidebarDataRequest {
        worktrees: true,
        submodules: true,
        stashes: true,
        tags: false,
    };
    let effects = reduce(
        &mut repos,
        &id_alloc,
        &mut state,
        Msg::EnsureSidebarData { repo_id, request },
    );
    assert!(effects.is_empty());
    assert_eq!(state.repos[0].sidebar_data_request, request);
    assert!(matches!(state.repos[0].worktrees, Loadable::NotLoaded));
    assert!(matches!(state.repos[0].submodules, Loadable::NotLoaded));
    assert!(matches!(state.repos[0].stashes, Loadable::NotLoaded));

    let effects = reduce(
        &mut repos,
        &id_alloc,
        &mut state,
        Msg::Internal(crate::msg::InternalMsg::RepoOpenedOk {
            repository_mode: gitcomet_core::domain::RepositoryMode::WorkingTree,
            head_commit: None,
            preferences: None,
            repo_id,
            spec: RepoSpec {
                workdir: PathBuf::from("/tmp/repo"),
            },
            repo: Arc::new(DummyRepo::new("/tmp/repo")),
        }),
    );

    assert!(has_worktree_refresh_effect(&effects, repo_id));
    assert!(has_submodule_load_effect(&effects, repo_id));
    assert!(has_stash_load_effect(&effects, repo_id));
    assert!(state.repos[0].worktrees.is_loading());
    assert!(state.repos[0].submodules.is_loading());
    assert!(state.repos[0].stashes.is_loading());
}

#[test]
fn returning_to_a_tab_waits_for_current_sidebar_visibility_before_loading_lazy_rows() {
    let mut repos = RepositoryRuntimes::default();
    let ids = AtomicU64::new(1);
    let mut state = AppState::test_default();
    open_repo_ready(&mut repos, &ids, &mut state, "/tmp/repo1");
    open_repo_ready(&mut repos, &ids, &mut state, "/tmp/repo2");
    let repo_id = RepoId(2);
    let request = SidebarDataRequest {
        worktrees: true,
        stashes: true,
        ..Default::default()
    };
    let loads = reduce(
        &mut repos,
        &ids,
        &mut state,
        Msg::EnsureSidebarData { repo_id, request },
    );
    assert!(has_stash_load_effect(&loads, repo_id));
    reduce(
        &mut repos,
        &ids,
        &mut state,
        Msg::SetActiveRepo { repo_id: RepoId(1) },
    );
    let tab = state.repos.iter().find(|r| r.id == repo_id).unwrap();
    assert!(matches!(tab.stashes, Loadable::NotLoaded));

    // The global visibility or a shared fold can change in the other tab.
    let effects = reduce(&mut repos, &ids, &mut state, Msg::SetActiveRepo { repo_id });
    assert!(!has_stash_load_effect(&effects, repo_id));
    let loads = reduce(
        &mut repos,
        &ids,
        &mut state,
        Msg::EnsureSidebarData { repo_id, request },
    );
    assert!(has_stash_load_effect(&loads, repo_id));
}

#[test]
fn set_active_repo_replays_stored_sidebar_data_request() {
    let mut repos: RepositoryRuntimes = Default::default();
    let id_alloc = AtomicU64::new(1);
    let mut state = AppState::test_default();

    open_repo_ready(&mut repos, &id_alloc, &mut state, "/tmp/repo1");
    open_repo_ready(&mut repos, &id_alloc, &mut state, "/tmp/repo2");

    let repo1 = RepoId(1);
    let repo2 = RepoId(2);
    assert_eq!(state.active_repo, Some(repo2));

    let request = SidebarDataRequest {
        worktrees: true,
        submodules: true,
        stashes: true,
        tags: false,
    };
    let repo1_state = state
        .repos
        .iter_mut()
        .find(|repo| repo.id == repo1)
        .expect("repo1 exists");
    repo1_state.set_sidebar_data_request(request);
    repo1_state.set_worktrees(Loadable::NotLoaded);
    repo1_state.set_submodules(Loadable::NotLoaded);
    repo1_state.set_stashes(Loadable::NotLoaded);

    let effects = reduce(
        &mut repos,
        &id_alloc,
        &mut state,
        Msg::SetActiveRepo { repo_id: repo1 },
    );

    assert_eq!(state.active_repo, Some(repo1));
    assert!(has_worktree_refresh_effect(&effects, repo1));
    assert!(has_submodule_load_effect(&effects, repo1));
    assert!(has_stash_load_effect(&effects, repo1));
    let repo1_state = state
        .repos
        .iter()
        .find(|repo| repo.id == repo1)
        .expect("repo1 exists");
    assert!(repo1_state.worktrees.is_loading());
    assert!(repo1_state.submodules.is_loading());
    assert!(repo1_state.stashes.is_loading());
}

#[test]
fn set_active_repo_full_refresh_with_sidebar_request_and_selected_diff_does_not_panic() {
    let mut repos: RepositoryRuntimes = Default::default();
    let id_alloc = AtomicU64::new(1);
    let mut state = AppState::test_default();

    open_repo_ready(&mut repos, &id_alloc, &mut state, "/tmp/repo1");
    open_repo_ready(&mut repos, &id_alloc, &mut state, "/tmp/repo2");

    let repo1 = RepoId(1);
    let repo2 = RepoId(2);
    assert_eq!(state.active_repo, Some(repo2));

    let request = SidebarDataRequest {
        worktrees: true,
        submodules: true,
        stashes: true,
        tags: false,
    };
    let repo1_state = state
        .repos
        .iter_mut()
        .find(|repo| repo.id == repo1)
        .expect("repo1 exists");
    repo1_state.set_sidebar_data_request(request);
    repo1_state.set_worktrees(Loadable::NotLoaded);
    repo1_state.set_submodules(Loadable::NotLoaded);
    repo1_state.set_stashes(Loadable::NotLoaded);
    repo1_state.diff_state.diff_target = Some(DiffTarget::working_tree(
        PathBuf::from("src/lib.rs"),
        DiffArea::Unstaged,
    ));

    let effects = reduce(
        &mut repos,
        &id_alloc,
        &mut state,
        Msg::SetActiveRepo { repo_id: repo1 },
    );

    assert_eq!(state.active_repo, Some(repo1));
    assert!(
        has_full_refresh_only_effects(&effects, repo1),
        "expected cold repo switch to use full refresh"
    );
    assert!(has_worktree_refresh_effect(&effects, repo1));
    assert!(has_submodule_load_effect(&effects, repo1));
    assert!(has_stash_load_effect(&effects, repo1));
    assert!(effects.iter().any(|effect| matches!(
        effect,
        Effect::LoadSelectedDiff {
            repo_id,
            load_patch_diff: true,
            load_file_text: true,
            load_file_image: false,
            load_submodule_summary: false,
            preview_text_side: None,
        } if *repo_id == repo1
    )));
    assert!(effects.iter().any(|effect| matches!(
        effect,
        Effect::Persistence(PersistenceEffect::PersistSession { repo_id, .. }) if *repo_id == Some(repo1)
    )));

    let repo1_state = state
        .repos
        .iter()
        .find(|repo| repo.id == repo1)
        .expect("repo1 exists");
    assert!(repo1_state.worktrees.is_loading());
    assert!(repo1_state.submodules.is_loading());
    assert!(repo1_state.stashes.is_loading());
}

#[test]
fn set_active_repo_refreshes_repo_state_and_selected_diff() {
    let mut repos: RepositoryRuntimes = Default::default();
    let id_alloc = AtomicU64::new(1);
    let mut state = AppState::test_default();

    open_repo_ready(&mut repos, &id_alloc, &mut state, "/tmp/repo1");
    open_repo_ready(&mut repos, &id_alloc, &mut state, "/tmp/repo2");

    let repo1 = RepoId(1);
    let repo2 = RepoId(2);
    assert_eq!(state.active_repo, Some(repo2));

    let repo1_state = state
        .repos
        .iter_mut()
        .find(|r| r.id == repo1)
        .expect("repo1 exists");
    repo1_state.diff_state.diff_target = Some(DiffTarget::working_tree(
        PathBuf::from("src/lib.rs"),
        gitcomet_core::domain::DiffArea::Unstaged,
    ));

    let effects = reduce(
        &mut repos,
        &id_alloc,
        &mut state,
        Msg::SetActiveRepo { repo_id: repo1 },
    );

    assert_eq!(state.active_repo, Some(repo1));

    let has_status = has_status_refresh_effects(&effects, repo1);
    let has_log = effects
        .iter()
        .any(|e| matches!(e, Effect::LoadLog { repo_id, .. } if *repo_id == repo1));
    let has_selected_diff_reload = effects.iter().any(|e| {
        matches!(
            e,
            Effect::LoadSelectedDiff {
                repo_id,
                load_patch_diff: true,
                load_file_text: true,
                load_file_image: false,
                load_submodule_summary: false,
                preview_text_side: None,
            } if *repo_id == repo1
        )
    });
    let has_persist = effects.iter().any(|e| {
        matches!(
            e,
            Effect::Persistence(PersistenceEffect::PersistSession { .. })
        )
    });

    assert!(has_status, "expected status refresh on activation");
    assert!(has_log, "expected log refresh on activation");
    assert!(
        has_selected_diff_reload,
        "expected combined selected-diff reload on activation"
    );
    assert!(
        matches!(
            state
                .repos
                .iter()
                .find(|repo| repo.id == repo1)
                .and_then(|repo| repo.diff_state.diff_target.as_ref()),
            Some(DiffTarget::WorkingTree { path, .. }) if path == &PathBuf::from("src/lib.rs")
        ),
        "expected the selected diff target to remain available on repo state for scheduling"
    );
    assert!(
        has_persist,
        "expected session persist when active repo changes"
    );
}

#[test]
fn set_active_repo_plans_retained_commit_submodule_diff_before_clearing_details() {
    let mut repos: RepositoryRuntimes = Default::default();
    let id_alloc = AtomicU64::new(1);
    let mut state = AppState::test_default();

    open_repo_ready(&mut repos, &id_alloc, &mut state, "/tmp/repo1");
    open_repo_ready(&mut repos, &id_alloc, &mut state, "/tmp/repo2");

    let repo1 = RepoId(1);
    let repo2 = RepoId(2);
    for repo in &mut state.repos {
        mark_repo_switch_secondary_metadata_ready(repo);
    }
    reduce(
        &mut repos,
        &id_alloc,
        &mut state,
        Msg::SetActiveRepo { repo_id: repo1 },
    );

    let commit_id = CommitId("submodule-commit".into());
    let path = PathBuf::from("vendor/dependency");
    let target = DiffTarget::commit(commit_id.clone(), path.clone());
    let repo1_state = state
        .repos
        .iter_mut()
        .find(|repo| repo.id == repo1)
        .expect("repo1 exists");
    repo1_state.set_selected_commit(Some(commit_id.clone()));
    repo1_state.set_commit_details(Loadable::Ready(Arc::new(CommitDetails {
        id: commit_id,
        message: "update dependency".to_string(),
        author_name: String::new(),
        author_email: String::new(),
        authored_at_unix: 0,
        committed_at: String::new(),
        committed_at_unix: 0,
        parent_ids: Vec::new(),
        files: vec![CommitFileChange::new(path, FileStatusKind::Modified).with_submodule(true)],
    })));
    repo1_state.set_diff_target(Some(target));
    repo1_state.diff_state.submodule_summary = Loadable::Loading;

    reduce(
        &mut repos,
        &id_alloc,
        &mut state,
        Msg::SetActiveRepo { repo_id: repo2 },
    );
    let repo1_state = state
        .repos
        .iter()
        .find(|repo| repo.id == repo1)
        .expect("repo1 exists");
    assert!(matches!(
        repo1_state.diff_state.submodule_summary,
        Loadable::NotLoaded
    ));
    assert!(matches!(
        repo1_state.history_state.commit_details,
        Loadable::Ready(_)
    ));

    let effects = reduce(
        &mut repos,
        &id_alloc,
        &mut state,
        Msg::SetActiveRepo { repo_id: repo1 },
    );

    assert!(effects.iter().any(|effect| matches!(
        effect,
        Effect::LoadSelectedDiff {
            repo_id,
            load_patch_diff: false,
            load_file_text: false,
            preview_text_side: None,
            load_submodule_summary: true,
            load_file_image: false,
        } if *repo_id == repo1
    )));
    let repo1_state = state
        .repos
        .iter()
        .find(|repo| repo.id == repo1)
        .expect("repo1 exists");
    assert!(repo1_state.history_state.selected_commit.is_none());
    assert!(matches!(
        repo1_state.history_state.commit_details,
        Loadable::NotLoaded
    ));
}

#[test]
fn set_active_repo_resets_the_activated_tabs_history_selection_only_on_change() {
    let mut repos: RepositoryRuntimes = Default::default();
    let id_alloc = AtomicU64::new(1);
    let mut state = AppState::test_default();

    open_repo_ready(&mut repos, &id_alloc, &mut state, "/tmp/repo1");
    open_repo_ready(&mut repos, &id_alloc, &mut state, "/tmp/repo2");

    let repo1 = RepoId(1);
    let stale_commit = CommitId("stale".into());
    let target = state
        .repos
        .iter_mut()
        .find(|repo| repo.id == repo1)
        .expect("repo1 exists");
    target.history_state.selected_commit = Some(stale_commit.clone());
    target.history_state.multi_selection = CommitMultiSelection {
        commits: vec![stale_commit.clone(), CommitId("older".into())].into(),
        working_tree: None,
        anchor: Some(stale_commit.clone()),
        anchor_index: Some(0),
        anchor_log_rev: Some(target.history_state.log_rev),
    };
    target.history_state.range_selection = Some(RangeSelection {
        from: CommitId("older".into()),
        to: Some(stale_commit),
        from_label: "older".to_string(),
        to_label: "stale".to_string(),
        options: Default::default(),
        base: None,
        source: crate::model::ComparisonSource::SelectedPair,
    });
    target.history_state.worktree_selection = Some(PathBuf::from("/tmp/repo1-linked"));
    target.history_state.commit_details = Loadable::Error("stale details".to_string());

    reduce(
        &mut repos,
        &id_alloc,
        &mut state,
        Msg::SetActiveRepo { repo_id: repo1 },
    );

    let target = state
        .repos
        .iter()
        .find(|repo| repo.id == repo1)
        .expect("repo1 exists");
    assert!(target.history_state.selected_commit.is_none());
    assert!(target.history_state.multi_selection.commits.is_empty());
    assert!(target.history_state.range_selection.is_none());
    assert!(target.history_state.worktree_selection.is_none());
    assert!(matches!(
        target.history_state.commit_details,
        Loadable::NotLoaded
    ));

    let fresh_commit = CommitId("fresh".into());
    let target = state
        .repos
        .iter_mut()
        .find(|repo| repo.id == repo1)
        .expect("repo1 exists");
    target.set_selected_commit(Some(fresh_commit.clone()));
    target.set_commit_details(Loadable::Error("keep details".to_string()));

    reduce(
        &mut repos,
        &id_alloc,
        &mut state,
        Msg::SetActiveRepo { repo_id: repo1 },
    );

    let target = state
        .repos
        .iter()
        .find(|repo| repo.id == repo1)
        .expect("repo1 exists");
    assert_eq!(
        target.history_state.selected_commit.as_ref(),
        Some(&fresh_commit),
        "re-focusing the active tab must preserve an explicit selection"
    );
    assert!(matches!(
        &target.history_state.commit_details,
        Loadable::Error(error) if error == "keep details"
    ));
}

#[test]
fn set_active_repo_inline_retires_the_activated_worktrees_orphaned_diff() {
    let mut repos: RepositoryRuntimes = Default::default();
    let id_alloc = AtomicU64::new(1);
    let mut state = AppState::test_default();

    let target_repo = open_repo_ready(&mut repos, &id_alloc, &mut state, "/tmp/repo1");
    open_repo_ready(&mut repos, &id_alloc, &mut state, "/tmp/repo2");

    let worktree = PathBuf::from("/tmp/repo1-linked");
    let inline_target = DiffTarget::working_tree(PathBuf::from("src/lib.rs"), DiffArea::Unstaged);
    let target = state
        .repos
        .iter_mut()
        .find(|repo| repo.id == target_repo)
        .expect("target repo exists");
    target.history_state.worktree_selection = Some(worktree.clone());
    target.diff_state.inline_submodule_diff = Some(InlineSubmoduleDiffState {
        origin: ForeignDiffOrigin::Worktree {
            branch: Some("feature".to_string()),
            detached: false,
        },
        submodule_repo_path: worktree.clone(),
        parent_submodule_path: worktree,
        entries: Vec::new().into(),
        selected_ix: 0,
        target: inline_target,
        rev: 1,
        diff_rev: 1,
        diff: Loadable::NotLoaded,
        diff_file_rev: 1,
        diff_file: Loadable::NotLoaded,
        diff_file_image: Loadable::NotLoaded,
    });

    let mut effects = crate::store::reducer::SetActiveRepoEffects::new();
    crate::store::tests::fill_set_active_repo_inline(
        &repos,
        &mut state,
        target_repo,
        false,
        &mut effects,
    );

    let target = state
        .repos
        .iter()
        .find(|repo| repo.id == target_repo)
        .expect("target repo exists");
    assert!(target.history_state.worktree_selection.is_none());
    assert!(
        target.diff_state.inline_submodule_diff.is_none(),
        "the production inline activation path must not leave a linked-worktree diff visible after its row selection is reset"
    );
}

/// Two ready repositories, the second active, and the first left on
/// `left` with `older` behind it in its global history.
fn left_tab(
    repos: &mut RepositoryRuntimes,
    id_alloc: &AtomicU64,
    state: &mut AppState,
    older: &CommitId,
    left: &CommitId,
) -> RepoId {
    let target_repo = open_repo_ready(repos, id_alloc, state, "/tmp/repo1");
    open_repo_ready(repos, id_alloc, state, "/tmp/repo2");
    let snapshot = crate::store::tests::snapshot_with_commit;
    let target = repo_mut(state, target_repo);
    target.history_state.selected_commit = Some(left.clone());
    target.navigation.main_history.clear();
    target
        .navigation
        .main_history
        .record(snapshot(Some(older.clone())));
    target
        .navigation
        .main_history
        .record(snapshot(Some(left.clone())));
    target_repo
}

fn repo_mut(state: &mut AppState, repo_id: RepoId) -> &mut RepoState {
    state
        .repos
        .iter_mut()
        .find(|repo| repo.id == repo_id)
        .expect("repo exists")
}

fn repo_ref(state: &AppState, repo_id: RepoId) -> &RepoState {
    state
        .repos
        .iter()
        .find(|repo| repo.id == repo_id)
        .expect("repo exists")
}

#[test]
fn entering_a_tab_records_its_tip_and_keeps_the_entry_it_was_left_on() {
    let mut repos: RepositoryRuntimes = Default::default();
    let id_alloc = AtomicU64::new(1);
    let mut state = AppState::test_default();
    let (older, left) = (CommitId("older".into()), CommitId("left".into()));
    let target_repo = left_tab(&mut repos, &id_alloc, &mut state, &older, &left);
    let snapshot = crate::store::tests::snapshot_with_commit;
    let left_entry = repo_ref(&state, target_repo)
        .navigation
        .main_history
        .current_id();
    let visits = state.nav_visit_seq;

    let mut effects = crate::store::reducer::SetActiveRepoEffects::new();
    crate::store::tests::fill_set_active_repo_inline(
        &repos,
        &mut state,
        target_repo,
        false,
        &mut effects,
    );

    let target = repo_ref(&state, target_repo);
    assert!(target.history_state.selected_commit.is_none());
    assert_eq!(
        target.navigation.main_history.entries().collect::<Vec<_>>(),
        [
            &snapshot(Some(older.clone())),
            &snapshot(Some(left.clone())),
            &snapshot(None)
        ],
        "the tip is a new entry after the one the tab was left on"
    );
    assert_eq!(target.navigation.main_history.cursor, 2);
    assert_ne!(target.navigation.main_history.current_id(), left_entry);
    assert_eq!(state.nav_visit_seq, visits + 1, "entering is a step");

    reducer::test_support::reduce_global_nav_step(
        &mut repos,
        &id_alloc,
        &mut state,
        target_repo,
        crate::model::ViewNavDir::Back,
    );
    let target = repo_ref(&state, target_repo);
    assert_eq!(
        target.history_state.selected_commit.as_ref(),
        Some(&left),
        "Back reaches the entry the tab was left on"
    );
    assert_eq!(target.navigation.main_history.current_id(), left_entry);
    assert_eq!(state.nav_visit_seq, visits + 1, "a seek is no step");

    reducer::test_support::reduce_global_nav_step(
        &mut repos,
        &id_alloc,
        &mut state,
        target_repo,
        crate::model::ViewNavDir::Forward,
    );
    assert!(
        repo_ref(&state, target_repo)
            .history_state
            .selected_commit
            .is_none(),
        "Forward returns to the tip the tab was entered at"
    );
}

#[test]
fn entering_a_tab_already_at_its_tip_adds_no_entry() {
    let mut repos: RepositoryRuntimes = Default::default();
    let id_alloc = AtomicU64::new(1);
    let mut state = AppState::test_default();
    let target_repo = open_repo_ready(&mut repos, &id_alloc, &mut state, "/tmp/repo1");
    open_repo_ready(&mut repos, &id_alloc, &mut state, "/tmp/repo2");
    let tip = repo_ref(&state, target_repo)
        .navigation
        .main_history
        .current_id();
    let visits = state.nav_visit_seq;
    assert!(tip.is_some(), "the tab was shown once");

    reduce(
        &mut repos,
        &id_alloc,
        &mut state,
        Msg::SetActiveRepo {
            repo_id: target_repo,
        },
    );

    let target = repo_ref(&state, target_repo);
    assert_eq!(target.navigation.main_history.current_id(), tip);
    assert_eq!(state.nav_visit_seq, visits + 1);
}

#[test]
fn entering_a_tab_at_an_entry_restores_it_in_place_of_the_tip() {
    let mut repos: RepositoryRuntimes = Default::default();
    let id_alloc = AtomicU64::new(1);
    let mut state = AppState::test_default();
    let (older, left) = (CommitId("older".into()), CommitId("left".into()));
    let target_repo = left_tab(&mut repos, &id_alloc, &mut state, &older, &left);
    let left_entry = repo_ref(&state, target_repo)
        .navigation
        .main_history
        .current_id();
    let older_entry = reducer::test_support::global_nav_neighbour(
        &state,
        target_repo,
        crate::model::ViewNavDir::Back,
    );
    let visits = state.nav_visit_seq;
    let lifetime = repo_ref(&state, target_repo).lifetime();

    let effects = reduce(
        &mut repos,
        &id_alloc,
        &mut state,
        seek_entry(target_repo, lifetime, older_entry.unwrap()),
    );

    assert_eq!(state.active_repo, Some(target_repo));
    let target = repo_ref(&state, target_repo);
    assert_eq!(target.history_state.selected_commit.as_ref(), Some(&older));
    assert_eq!(target.navigation.main_history.current_id(), older_entry);
    assert_eq!(
        target.navigation.main_history.len(),
        2,
        "no entry is added, and the one ahead stays"
    );
    assert_eq!(state.nav_visit_seq, visits, "a restore is no step");
    assert_eq!(
        state.nav_result,
        Some(NavigationResult {
            request: NavRequestId(1),
            outcome: NavigationOutcome::Applied,
            through_visit: visits,
        })
    );
    assert!(
        effects.iter().any(|effect| matches!(
            effect,
            Effect::LoadCommitDetails { repo_id, commit_id }
                if *repo_id == target_repo && *commit_id == older
        )),
        "the restored commit's details load: {effects:?}"
    );

    // The entry the tab was left on restores too, with its details loaded
    // again: leaving cancelled whatever was loading.
    reduce(
        &mut repos,
        &id_alloc,
        &mut state,
        Msg::SetActiveRepo { repo_id: RepoId(2) },
    );
    let effects = reduce(
        &mut repos,
        &id_alloc,
        &mut state,
        seek_entry(target_repo, lifetime, left_entry.unwrap()),
    );
    let target = repo_ref(&state, target_repo);
    assert_eq!(target.history_state.selected_commit.as_ref(), Some(&left));
    assert_eq!(target.navigation.main_history.current_id(), left_entry);
    assert!(effects.iter().any(|effect| matches!(
        effect,
        Effect::LoadCommitDetails { commit_id, .. } if *commit_id == left
    )));
}

#[test]
fn targeting_a_tab_at_a_dropped_entry_leaves_both_tabs_alone() {
    let mut repos: RepositoryRuntimes = Default::default();
    let id_alloc = AtomicU64::new(1);
    let mut state = AppState::test_default();
    let (older, left) = (CommitId("older".into()), CommitId("left".into()));
    let target_repo = left_tab(&mut repos, &id_alloc, &mut state, &older, &left);
    let dropped = repo_ref(&state, target_repo)
        .navigation
        .main_history
        .current_id();
    let history = &mut repo_mut(&mut state, target_repo).navigation.main_history;
    history.step(ViewNavDir::Back);
    history.record(crate::store::tests::snapshot_with_commit(Some(
        left.clone(),
    )));
    assert_ne!(history.current_id(), dropped);

    let active = state.active_repo;
    let lifetime = repo_ref(&state, target_repo).lifetime();
    let effects = reduce(
        &mut repos,
        &id_alloc,
        &mut state,
        seek_entry(target_repo, lifetime, dropped.unwrap()),
    );

    assert!(effects.is_empty());
    assert_eq!(
        state.nav_result,
        Some(NavigationResult {
            request: NavRequestId(1),
            outcome: NavigationOutcome::Declined,
            through_visit: state.nav_visit_seq,
        })
    );
    assert_eq!(state.active_repo, active);
    let target = repo_ref(&state, target_repo);
    assert_eq!(target.history_state.selected_commit.as_ref(), Some(&left));
    assert_eq!(target.navigation.main_history.len(), 2);
}

#[test]
fn entering_a_parked_tab_at_an_entry_selects_it_and_leaves_the_loads_to_the_reopen() {
    let mut repos: RepositoryRuntimes = Default::default();
    let id_alloc = AtomicU64::new(1);
    let mut state = AppState::test_default();
    let (older, left) = (CommitId("older".into()), CommitId("left".into()));
    let target_repo = left_tab(&mut repos, &id_alloc, &mut state, &older, &left);
    let older_entry = reducer::test_support::global_nav_neighbour(
        &state,
        target_repo,
        crate::model::ViewNavDir::Back,
    );
    let target = repo_mut(&mut state, target_repo);
    let lifetime = target.lifetime();
    target.repository_mode = Some(gitcomet_core::domain::RepositoryMode::WorkingTree);
    reducer::park_repository(target, &mut repos);
    repos.release_retired();

    let effects = reduce(
        &mut repos,
        &id_alloc,
        &mut state,
        seek_entry(target_repo, lifetime, older_entry.unwrap()),
    );

    let target = repo_ref(&state, target_repo);
    assert_eq!(target.history_state.selected_commit.as_ref(), Some(&older));
    assert_eq!(target.navigation.main_history.current_id(), older_entry);
    assert!(
        matches!(target.history_state.commit_details, Loadable::NotLoaded),
        "the reopen loads the details of the commit it finds selected"
    );
    assert!(
        effects
            .iter()
            .any(|effect| matches!(effect, Effect::OpenRepo { .. })),
        "{effects:?}"
    );
    assert!(
        !effects
            .iter()
            .any(|effect| matches!(effect, Effect::LoadCommitDetails { .. })),
        "nothing loads before the backend reopens: {effects:?}"
    );
    let spec = target.spec.clone();
    let effects = reduce(
        &mut repos,
        &id_alloc,
        &mut state,
        Msg::Internal(crate::msg::InternalMsg::RepoOpenedOk {
            repo_id: target_repo,
            repo: Arc::new(DummyRepo::new(&spec.workdir)),
            spec,
            preferences: None,
            repository_mode: gitcomet_core::domain::RepositoryMode::WorkingTree,
            head_commit: None,
        }),
    );
    let target = repo_ref(&state, target_repo);
    assert_eq!(target.lifetime(), lifetime);
    assert_eq!(target.navigation.history_entry(), older_entry);
    assert_eq!(target.history_state.selected_commit.as_ref(), Some(&older));
    assert!(effects.iter().any(|effect| matches!(effect, Effect::LoadCommitDetails { repo_id, commit_id } if *repo_id == target_repo && *commit_id == older)));
    let (seq, scope) = effects
        .iter()
        .find_map(|effect| match effect {
            Effect::LoadLog { seq, walk, .. } => Some((*seq, walk.mode())),
            _ => None,
        })
        .unwrap();
    let page = LogPage {
        commits: Vec::new(),
        next_cursor: Some(LogCursor {
            last_seen: left,
            resume_from: None,
            resume_token: None,
        }),
    };
    reduce(
        &mut repos,
        &id_alloc,
        &mut state,
        crate::msg::InternalMsg::LogLoaded {
            repo_id: target_repo,
            seq,
            scope,
            cursor: None,
            result: Ok(page.into()),
        }
        .into(),
    );
    let target = repo_ref(&state, target_repo);
    assert_eq!(target.history_state.selected_commit.as_ref(), Some(&older));
    assert_eq!(target.navigation.history_entry(), older_entry);
}

#[test]
fn seeking_the_active_tabs_history_restores_the_entry_and_ignores_a_dropped_one() {
    let mut repos: RepositoryRuntimes = Default::default();
    let id_alloc = AtomicU64::new(1);
    let mut state = AppState::test_default();
    let repo_id = open_repo_ready(&mut repos, &id_alloc, &mut state, "/tmp/repo1");
    let before = state.nav_visit_seq;
    let lifetime = repo_ref(&state, repo_id).lifetime();
    let select = |commit: &str| Msg::SelectCommit {
        request_id: None,
        repo_id,
        commit_id: CommitId(commit.into()),
    };
    reduce(&mut repos, &id_alloc, &mut state, select("first"));
    let first = repo_ref(&state, repo_id)
        .navigation
        .main_history
        .current_id();
    reduce(&mut repos, &id_alloc, &mut state, select("second"));
    let second = repo_ref(&state, repo_id)
        .navigation
        .main_history
        .current_id();
    reduce(&mut repos, &id_alloc, &mut state, select("third"));
    assert_eq!(state.nav_visit_seq, before + 3);
    let seek =
        |entry: Option<crate::model::NavEntryId>| seek_entry(repo_id, lifetime, entry.unwrap());
    reduce(&mut repos, &id_alloc, &mut state, seek(first));
    let repo = repo_ref(&state, repo_id);
    assert_eq!(
        repo.history_state.selected_commit,
        Some(CommitId("first".into())),
        "a seek crosses the entries between"
    );
    assert_eq!(repo.navigation.main_history.current_id(), first);
    assert_eq!(state.nav_visit_seq, before + 3);

    // A new step from here drops `second`.
    reduce(&mut repos, &id_alloc, &mut state, select("fourth"));
    let effects = reduce(&mut repos, &id_alloc, &mut state, seek(second));
    assert!(effects.is_empty(), "{effects:?}");
    assert_eq!(
        repo_ref(&state, repo_id).history_state.selected_commit,
        Some(CommitId("fourth".into()))
    );
}

#[test]
fn acknowledging_navigation_publishes_the_request() {
    let mut repos: RepositoryRuntimes = Default::default();
    let id_alloc = AtomicU64::new(1);
    let mut state = AppState::test_default();
    assert_eq!(state.nav_ack, None);
    for request in [crate::model::NavRequestId(1), crate::model::NavRequestId(4)] {
        reduce(
            &mut repos,
            &id_alloc,
            &mut state,
            Msg::Navigation(NavigationMsg::Acknowledge { request }),
        );
        assert_eq!(state.nav_ack, Some(request));
    }
}

#[test]
fn set_active_repo_reloads_cancelled_history_panes_but_resets_commit_selection() {
    check_cancelled_history_activation(false);
}

#[test]
fn set_active_repo_restarts_an_interrupted_file_history_continuation() {
    check_cancelled_history_activation(true);
}

fn check_cancelled_history_activation(continuation: bool) {
    let mut repos: RepositoryRuntimes = Default::default();
    let id_alloc = AtomicU64::new(1);
    let mut state = AppState::test_default();

    open_repo_ready(&mut repos, &id_alloc, &mut state, "/tmp/repo1");
    open_repo_ready(&mut repos, &id_alloc, &mut state, "/tmp/repo2");

    let repo1 = RepoId(1);
    let repo2 = RepoId(2);
    let history_path = HistorySubject::File(PathBuf::from("src/lib.rs"));
    let opening = gitcomet_core::services::CancellationToken::new();
    let blame_path = PathBuf::from("src/main.rs");
    let selected_commit = CommitId("deadbeef".into());

    mark_repo_switch_secondary_metadata_ready(
        state
            .repos
            .iter_mut()
            .find(|repo| repo.id == repo1)
            .expect("repo1 exists"),
    );
    mark_repo_switch_secondary_metadata_ready(
        state
            .repos
            .iter_mut()
            .find(|repo| repo.id == repo2)
            .expect("repo2 exists"),
    );
    reduce(
        &mut repos,
        &id_alloc,
        &mut state,
        Msg::SetActiveRepo { repo_id: repo1 },
    );

    {
        let repo1_state = state
            .repos
            .iter_mut()
            .find(|repo| repo.id == repo1)
            .expect("repo1 exists");
        repo1_state
            .history_state
            .begin_file_history(history_path.clone(), opening.clone());
        if continuation {
            repo1_state.history_state.file_history =
                Loadable::Ready(Arc::new(gitcomet_core::domain::LogPage {
                    commits: vec![],
                    next_cursor: Some(gitcomet_core::domain::LogCursor {
                        last_seen: CommitId("first".into()),
                        resume_from: None,
                        resume_token: None,
                    }),
                }));
        }
        repo1_state.diff_state.blame_path = Some(blame_path.clone());
        repo1_state.diff_state.blame_source = Some(gitcomet_core::domain::BlameSource::Revision(
            Some("HEAD~1".to_string()),
        ));
        repo1_state.diff_state.blame = Loadable::Loading;
        repo1_state.set_selected_commit(Some(selected_commit.clone()));
        repo1_state.set_commit_details(Loadable::Loading);
    }
    let repo1_epoch = state
        .repos
        .iter()
        .find(|repo| repo.id == repo1)
        .expect("repo1 exists")
        .load_epoch;

    let deactivate_effects = reduce(
        &mut repos,
        &id_alloc,
        &mut state,
        Msg::SetActiveRepo { repo_id: repo2 },
    );
    assert!(
        has_cancel_repo_loads_effect(&deactivate_effects, repo1, repo1_epoch),
        "expected repo switch to cancel in-flight repo1 loads"
    );
    {
        let repo1_state = state
            .repos
            .iter()
            .find(|repo| repo.id == repo1)
            .expect("repo1 exists");
        assert!(matches!(
            repo1_state.history_state.file_history,
            Loadable::NotLoaded
        ));
        assert!(matches!(repo1_state.diff_state.blame, Loadable::NotLoaded));
        assert!(matches!(
            repo1_state.history_state.commit_details,
            Loadable::NotLoaded
        ));
        assert_eq!(
            repo1_state.history_state.file_history_subject.as_ref(),
            Some(&history_path)
        );
        assert_eq!(
            repo1_state.diff_state.blame_path.as_ref(),
            Some(&blame_path)
        );
        assert_eq!(
            repo1_state.history_state.selected_commit.as_ref(),
            Some(&selected_commit)
        );
    }

    let reactivate_effects = reduce(
        &mut repos,
        &id_alloc,
        &mut state,
        Msg::SetActiveRepo { repo_id: repo1 },
    );

    assert!(reactivate_effects.iter().any(|effect| matches!(
        effect,
        Effect::LoadFileHistory(crate::msg::FileHistoryPageRequest {
            cancellation,
            request: _,
            repo_id,
            subject,
            limit: 200,
            cursor: None,
        }) if *repo_id == repo1 && subject == &history_path && opening.same_request(cancellation)
            && !cancellation.is_cancelled()
    )));
    assert!(reactivate_effects.iter().any(|effect| matches!(
        effect,
        Effect::LoadBlame { repo_id, path, source: gitcomet_core::domain::BlameSource::Revision(Some(rev)) }
            if *repo_id == repo1
                && path == &blame_path
                && rev == "HEAD~1"
    )));
    assert!(
        !reactivate_effects
            .iter()
            .any(|effect| matches!(effect, Effect::LoadCommitDetails { .. })),
        "a tab switch must not reload the commit selection it just reset"
    );

    let repo1_state = state
        .repos
        .iter()
        .find(|repo| repo.id == repo1)
        .expect("repo1 exists");
    assert!(repo1_state.history_state.file_history.is_loading());
    assert!(repo1_state.diff_state.blame.is_loading());
    assert!(repo1_state.history_state.selected_commit.is_none());
    assert!(matches!(
        repo1_state.history_state.commit_details,
        Loadable::NotLoaded
    ));
}

#[test]
fn set_active_repo_reloads_selected_image_diff_via_image_effect() {
    let mut repos: RepositoryRuntimes = Default::default();
    let id_alloc = AtomicU64::new(1);
    let mut state = AppState::test_default();

    open_repo_ready(&mut repos, &id_alloc, &mut state, "/tmp/repo1");
    open_repo_ready(&mut repos, &id_alloc, &mut state, "/tmp/repo2");

    let repo1 = RepoId(1);
    let repo1_state = state
        .repos
        .iter_mut()
        .find(|r| r.id == repo1)
        .expect("repo1 exists");
    repo1_state.diff_state.diff_target = Some(DiffTarget::working_tree(
        PathBuf::from("icon.png"),
        gitcomet_core::domain::DiffArea::Unstaged,
    ));

    let effects = reduce(
        &mut repos,
        &id_alloc,
        &mut state,
        Msg::SetActiveRepo { repo_id: repo1 },
    );

    assert!(effects.iter().any(|e| matches!(
        e,
        Effect::LoadSelectedDiff {
            repo_id,
            load_patch_diff: true,
            load_file_text: false,
            load_file_image: true,
            load_submodule_summary: false,
            preview_text_side: None,
        } if *repo_id == repo1
    )));
}

#[test]
fn set_active_repo_png_diff_enqueues_image_preview_only() {
    let mut repos: RepositoryRuntimes = Default::default();
    let id_alloc = AtomicU64::new(1);
    let mut state = AppState::test_default();

    open_repo_ready(&mut repos, &id_alloc, &mut state, "/tmp/repo1");
    open_repo_ready(&mut repos, &id_alloc, &mut state, "/tmp/repo2");

    let repo1 = RepoId(1);
    let repo1_state = state
        .repos
        .iter_mut()
        .find(|r| r.id == repo1)
        .expect("repo1 exists");
    repo1_state.diff_state.diff_target = Some(DiffTarget::working_tree(
        PathBuf::from("image.png"),
        gitcomet_core::domain::DiffArea::Unstaged,
    ));

    let effects = reduce(
        &mut repos,
        &id_alloc,
        &mut state,
        Msg::SetActiveRepo { repo_id: repo1 },
    );

    assert!(
        effects.iter().any(|e| matches!(
            e,
            Effect::LoadSelectedDiff {
                repo_id,
                load_patch_diff: true,
                load_file_text: false,
                load_file_image: true,
                ..
            } if *repo_id == repo1
        )),
        "expected combined selected-diff reload with image preview only for png target"
    );
}

#[test]
fn set_active_repo_svg_diff_enqueues_image_and_text_previews() {
    let mut repos: RepositoryRuntimes = Default::default();
    let id_alloc = AtomicU64::new(1);
    let mut state = AppState::test_default();

    open_repo_ready(&mut repos, &id_alloc, &mut state, "/tmp/repo1");
    open_repo_ready(&mut repos, &id_alloc, &mut state, "/tmp/repo2");

    let repo1 = RepoId(1);
    let repo1_state = state
        .repos
        .iter_mut()
        .find(|r| r.id == repo1)
        .expect("repo1 exists");
    repo1_state.diff_state.diff_target = Some(DiffTarget::working_tree(
        PathBuf::from("vector.svg"),
        gitcomet_core::domain::DiffArea::Unstaged,
    ));

    let effects = reduce(
        &mut repos,
        &id_alloc,
        &mut state,
        Msg::SetActiveRepo { repo_id: repo1 },
    );

    assert!(
        effects.iter().any(|e| matches!(
            e,
            Effect::LoadSelectedDiff {
                repo_id,
                load_patch_diff: true,
                load_file_text: true,
                load_file_image: true,
                ..
            } if *repo_id == repo1
        )),
        "expected combined selected-diff reload with both image and text previews for svg target"
    );
}

#[test]
fn set_active_repo_selected_conflict_target_reuses_existing_conflict_state() {
    let mut repos: RepositoryRuntimes = Default::default();
    let id_alloc = AtomicU64::new(1);
    let mut state = AppState::test_default();

    open_repo_ready(&mut repos, &id_alloc, &mut state, "/tmp/repo1");
    open_repo_ready(&mut repos, &id_alloc, &mut state, "/tmp/repo2");

    let repo1 = RepoId(1);
    let conflict_path = PathBuf::from("src/conflict.rs");
    let before_rev = {
        let repo1_state = state
            .repos
            .iter_mut()
            .find(|r| r.id == repo1)
            .expect("repo1 exists");
        repo1_state.diff_state.diff_target = Some(DiffTarget::working_tree(
            conflict_path.clone(),
            gitcomet_core::domain::DiffArea::Unstaged,
        ));
        repo1_state.conflict_state.conflict_file_path = Some(conflict_path.clone());
        let content: Arc<str> = Arc::from("conflict contents");
        repo1_state.conflict_state.conflict_file =
            Loadable::Ready(Some(crate::model::ConflictFile {
                base: Some(Arc::clone(&content)),
                ours: Some(Arc::clone(&content)),
                theirs: Some(Arc::clone(&content)),
                current: Some(content),
                ..crate::model::ConflictFile::empty(conflict_path.clone())
            }));
        repo1_state.conflict_state.conflict_rev = 41;
        repo1_state.conflict_state.conflict_rev
    };

    let effects = reduce(
        &mut repos,
        &id_alloc,
        &mut state,
        Msg::SetActiveRepo { repo_id: repo1 },
    );

    let repo1_state = state
        .repos
        .iter()
        .find(|r| r.id == repo1)
        .expect("repo1 exists");
    assert_eq!(
        repo1_state.conflict_state.conflict_file_path.as_ref(),
        Some(&conflict_path)
    );
    assert!(repo1_state.conflict_state.conflict_file.is_loading());
    assert!(repo1_state.conflict_state.conflict_session.is_none());
    assert_eq!(repo1_state.conflict_state.conflict_rev, before_rev + 1);
    assert!(effects.iter().any(|effect| matches!(
        effect,
        Effect::LoadSelectedConflictFile {
            request: _,
            repo_id,
            mode: crate::model::ConflictFileLoadMode::CurrentOnly,
        } if *repo_id == repo1
    )));
}

#[test]
fn set_active_repo_hot_switch_skips_secondary_refresh_when_metadata_is_ready() {
    let mut repos: RepositoryRuntimes = Default::default();
    let id_alloc = AtomicU64::new(1);
    let mut state = AppState::test_default();

    open_repo_ready(&mut repos, &id_alloc, &mut state, "/tmp/repo1");
    open_repo_ready(&mut repos, &id_alloc, &mut state, "/tmp/repo2");

    let repo1 = RepoId(1);
    let repo1_state = state
        .repos
        .iter_mut()
        .find(|repo| repo.id == repo1)
        .expect("repo1 exists");
    mark_repo_switch_secondary_metadata_ready(repo1_state);
    repo1_state.last_active_at = Some(SystemTime::now());

    let effects = reduce(
        &mut repos,
        &id_alloc,
        &mut state,
        Msg::SetActiveRepo { repo_id: repo1 },
    );

    assert!(
        !has_full_refresh_only_effects(&effects, repo1),
        "hot repo switches with ready metadata should stay on the primary refresh path"
    );
    assert!(
        effects
            .iter()
            .any(|effect| matches!(effect, Effect::References(ReferenceEffect::LoadBranches { repo_id }) if *repo_id == repo1)),
        "expected local branches refresh on activation"
    );
    assert!(
        has_worktree_refresh_effect(&effects, repo1),
        "expected worktrees refresh on activation"
    );
    assert_independent_worktree_list_load(&effects, repo1);
    assert!(has_status_refresh_effects(&effects, repo1));
    assert!(
        effects
            .iter()
            .any(|effect| matches!(effect, Effect::LoadLog { repo_id, .. } if *repo_id == repo1))
    );
    assert!(effects.iter().any(|effect| matches!(
        effect,
        Effect::LoadRebaseAndMergeState { repo_id } if *repo_id == repo1
    )));
}

#[test]
fn set_active_repo_uses_full_refresh_when_hot_switch_metadata_is_incomplete() {
    let mut repos: RepositoryRuntimes = Default::default();
    let id_alloc = AtomicU64::new(1);
    let mut state = AppState::test_default();

    open_repo_ready(&mut repos, &id_alloc, &mut state, "/tmp/repo1");
    open_repo_ready(&mut repos, &id_alloc, &mut state, "/tmp/repo2");

    let repo1 = RepoId(1);
    let repo1_state = state
        .repos
        .iter_mut()
        .find(|repo| repo.id == repo1)
        .expect("repo1 exists");
    mark_repo_switch_secondary_metadata_ready(repo1_state);
    repo1_state.remotes = Loadable::NotLoaded;
    repo1_state.last_active_at = Some(SystemTime::now());

    let effects = reduce(
        &mut repos,
        &id_alloc,
        &mut state,
        Msg::SetActiveRepo { repo_id: repo1 },
    );

    assert!(
        has_full_refresh_only_effects(&effects, repo1),
        "missing secondary metadata should force the full refresh path"
    );
    assert!(
        has_worktree_refresh_effect(&effects, repo1),
        "expected worktrees refresh even on the full refresh path"
    );
    assert_independent_worktree_list_load(&effects, repo1);
}

#[test]
fn set_active_repo_hot_switch_waits_for_history_tags_when_tag_fetching_is_off() {
    let mut repos: RepositoryRuntimes = Default::default();
    let id_alloc = AtomicU64::new(1);
    let mut state = AppState {
        git_log_settings: GitLogSettings {
            show_history_tags: true,
            tag_fetch_mode: GitLogTagFetchMode::Disabled,
            ..GitLogSettings::default()
        },
        ..AppState::test_default()
    };

    open_repo_ready(&mut repos, &id_alloc, &mut state, "/tmp/repo1");
    open_repo_ready(&mut repos, &id_alloc, &mut state, "/tmp/repo2");

    let repo1 = RepoId(1);
    let repo1_state = state
        .repos
        .iter_mut()
        .find(|repo| repo.id == repo1)
        .expect("repo1 exists");
    mark_repo_switch_secondary_metadata_ready(repo1_state);
    repo1_state.tags = Loadable::NotLoaded;
    repo1_state.last_active_at = Some(SystemTime::now());

    let effects = reduce(
        &mut repos,
        &id_alloc,
        &mut state,
        Msg::SetActiveRepo { repo_id: repo1 },
    );

    assert!(
        has_full_refresh_only_effects(&effects, repo1),
        "history shows tags, so missing tags force the full refresh path"
    );
}

#[test]
fn tag_settings_load_only_their_own_tags_for_the_active_repo() {
    for (show_history_tags, tag_fetch_mode) in [
        (true, GitLogTagFetchMode::Disabled),
        (false, GitLogTagFetchMode::OnRepositoryActivation),
    ] {
        let mut repos: RepositoryRuntimes = Default::default();
        let id_alloc = AtomicU64::new(1);
        let mut state = AppState {
            git_log_settings: GitLogSettings {
                show_history_tags: false,
                tag_fetch_mode: GitLogTagFetchMode::Disabled,
                ..GitLogSettings::default()
            },
            ..AppState::test_default()
        };
        open_repo_ready(&mut repos, &id_alloc, &mut state, "/tmp/repo1");

        let effects = reduce(
            &mut repos,
            &id_alloc,
            &mut state,
            Msg::SetGitLogSettings {
                show_history_tags,
                tag_fetch_mode,
                verify_commit_signatures: false,
            },
        );

        let loads = (
            effects.iter().any(|effect| {
                matches!(effect, Effect::References(ReferenceEffect::LoadTags { .. }))
            }),
            effects.iter().any(|effect| {
                matches!(
                    effect,
                    Effect::References(ReferenceEffect::LoadRemoteTags { .. })
                )
            }),
        );
        assert_eq!(
            loads,
            (
                show_history_tags,
                tag_fetch_mode == GitLogTagFetchMode::OnRepositoryActivation
            ),
            "show_history_tags={show_history_tags} tag_fetch_mode={tag_fetch_mode:?}"
        );
    }
}

#[test]
fn set_active_repo_uses_full_refresh_when_hot_switch_window_expires() {
    let mut repos: RepositoryRuntimes = Default::default();
    let id_alloc = AtomicU64::new(1);
    let mut state = AppState::test_default();

    open_repo_ready(&mut repos, &id_alloc, &mut state, "/tmp/repo1");
    open_repo_ready(&mut repos, &id_alloc, &mut state, "/tmp/repo2");

    let repo1 = RepoId(1);
    let repo1_state = state
        .repos
        .iter_mut()
        .find(|repo| repo.id == repo1)
        .expect("repo1 exists");
    mark_repo_switch_secondary_metadata_ready(repo1_state);
    repo1_state.last_active_at = Some(SystemTime::now() - Duration::from_secs(6));

    let effects = reduce(
        &mut repos,
        &id_alloc,
        &mut state,
        Msg::SetActiveRepo { repo_id: repo1 },
    );

    assert!(
        has_full_refresh_only_effects(&effects, repo1),
        "stale repo switches should fall back to the full refresh path"
    );
    assert!(
        has_worktree_refresh_effect(&effects, repo1),
        "expected worktrees refresh even when the hot-switch window expires"
    );
}

#[test]
fn stale_status_result_after_repo_action_finished_is_dropped() {
    let mut repos: RepositoryRuntimes = Default::default();
    let id_alloc = AtomicU64::new(1);
    let mut state = AppState::test_default();

    let repo_id = open_repo_ready(&mut repos, &id_alloc, &mut state, "/tmp/repo");
    let repo_state = state
        .repos
        .iter_mut()
        .find(|repo| repo.id == repo_id)
        .expect("repo exists");
    repo_state.set_status(Loadable::Loading);
    assert!(repo_state.loads_in_flight.request(LoadKind::WorktreeStatus));
    let old_epoch = repo_state.load_epoch;

    // The action completes and bumps the epoch, invalidating the in-flight status load.
    reduce(
        &mut repos,
        &id_alloc,
        &mut state,
        Msg::Internal(crate::msg::InternalMsg::RepoActionFinished {
            repo_id,
            action: RepoActionKind::StagePaths,
            result: Ok(()),
        }),
    );

    // The stale (pre-action) status result then arrives stamped with the old epoch.
    let effects = reduce(
        &mut repos,
        &id_alloc,
        &mut state,
        Msg::Internal(crate::msg::InternalMsg::RepoLoadFinished {
            repo_id,
            load_epoch: old_epoch,
            message: Box::new(crate::msg::InternalMsg::StatusLoaded {
                repo_id,
                result: Ok(RepoStatus::default()),
            }),
        }),
    );

    let repo_state = state
        .repos
        .iter()
        .find(|repo| repo.id == repo_id)
        .expect("repo exists");
    // It is dropped by the epoch gate: no effects, and it does not clobber the reset status ...
    assert!(effects.is_empty());
    assert!(matches!(repo_state.status, Loadable::NotLoaded));
    assert_ne!(repo_state.load_epoch, old_epoch);
    // ... while the fresh post-action status load is live (its flag belongs to the new epoch).
    assert!(
        repo_state
            .loads_in_flight
            .is_in_flight(LoadKind::WorktreeStatus)
    );
}

#[test]
fn set_active_repo_ignores_unknown_repo() {
    let mut repos: RepositoryRuntimes = Default::default();
    let id_alloc = AtomicU64::new(1);
    let mut state = AppState::test_default();

    reduce(
        &mut repos,
        &id_alloc,
        &mut state,
        Msg::OpenRepo(PathBuf::from("/tmp/repo1")),
    );
    reduce(
        &mut repos,
        &id_alloc,
        &mut state,
        Msg::OpenRepo(PathBuf::from("/tmp/repo2")),
    );
    assert_eq!(state.active_repo, Some(RepoId(2)));

    reduce(
        &mut repos,
        &id_alloc,
        &mut state,
        Msg::SetActiveRepo {
            repo_id: RepoId(999),
        },
    );
    assert_eq!(state.active_repo, Some(RepoId(2)));
}

#[test]
fn set_active_repo_loads_file_browser_when_files_mode_is_active() {
    let mut repos: RepositoryRuntimes = Default::default();
    let id_alloc = AtomicU64::new(1);
    let mut state = AppState::test_default();

    reduce(
        &mut repos,
        &id_alloc,
        &mut state,
        Msg::OpenRepo(PathBuf::from("/tmp/repo1")),
    );
    reduce(
        &mut repos,
        &id_alloc,
        &mut state,
        Msg::OpenRepo(PathBuf::from("/tmp/repo2")),
    );
    let repo1 = RepoId(1);
    let repo2 = RepoId(2);
    mark_repo_open_ready(&mut repos, &mut state, repo1);
    mark_repo_open_ready(&mut repos, &mut state, repo2);
    reduce(
        &mut repos,
        &id_alloc,
        &mut state,
        Msg::SetActiveRepo { repo_id: repo1 },
    );
    reduce(
        &mut repos,
        &id_alloc,
        &mut state,
        Msg::SetSidebarMode {
            mode: SidebarMode::Files,
        },
    );

    // Activating a repo whose listing never loaded must kick the file
    // browser while the Files sidebar is showing, or the tree is stuck on
    // "Loading files..." until the user toggles the sidebar tabs.
    let effects = reduce(
        &mut repos,
        &id_alloc,
        &mut state,
        Msg::SetActiveRepo { repo_id: repo2 },
    );
    assert!(
        effects.iter().any(|effect| matches!(
            effect,
            Effect::LoadFileBrowser { repo_id, .. } if *repo_id == repo2
        )),
        "expected activation to load the file browser, got {effects:?}"
    );

    // An already-loaded listing must not reload on every activation.
    state
        .repos
        .iter_mut()
        .find(|r| r.id == repo1)
        .expect("repo1 exists")
        .file_browser
        .entries = Loadable::Ready(Arc::new(Vec::new()));
    let effects = reduce(
        &mut repos,
        &id_alloc,
        &mut state,
        Msg::SetActiveRepo { repo_id: repo1 },
    );
    assert!(
        !effects
            .iter()
            .any(|effect| matches!(effect, Effect::LoadFileBrowser { .. })),
        "expected no file browser reload for a loaded listing, got {effects:?}"
    );
}

#[test]
fn set_active_repo_skips_file_browser_load_in_branches_mode() {
    let mut repos: RepositoryRuntimes = Default::default();
    let id_alloc = AtomicU64::new(1);
    let mut state = AppState::test_default();

    reduce(
        &mut repos,
        &id_alloc,
        &mut state,
        Msg::OpenRepo(PathBuf::from("/tmp/repo1")),
    );
    reduce(
        &mut repos,
        &id_alloc,
        &mut state,
        Msg::OpenRepo(PathBuf::from("/tmp/repo2")),
    );
    let repo1 = RepoId(1);
    let repo2 = RepoId(2);
    mark_repo_open_ready(&mut repos, &mut state, repo1);
    mark_repo_open_ready(&mut repos, &mut state, repo2);
    reduce(
        &mut repos,
        &id_alloc,
        &mut state,
        Msg::SetActiveRepo { repo_id: repo1 },
    );

    let effects = reduce(
        &mut repos,
        &id_alloc,
        &mut state,
        Msg::SetActiveRepo { repo_id: repo2 },
    );
    assert!(
        !effects
            .iter()
            .any(|effect| matches!(effect, Effect::LoadFileBrowser { .. })),
        "expected no file browser load while the Branches sidebar is showing"
    );
}

/// Everything a tab switch would reload, already loaded.
fn mark_switch_state_complete(state: &mut AppState, repo_id: RepoId) {
    let repo = state
        .repos
        .iter_mut()
        .find(|repo| repo.id == repo_id)
        .expect("repo exists");
    repo.head_branch = Loadable::Ready("main".to_string());
    repo.upstream_divergence = Loadable::Ready(None);
    repo.branches = Loadable::Ready(Arc::new(Vec::new()));
    repo.tags = Loadable::Ready(Arc::new(Vec::new()));
    repo.remotes = Loadable::Ready(Arc::new(Vec::new()));
    repo.remote_branches = Loadable::Ready(Arc::new(Vec::new()));
    repo.stashes = Loadable::Ready(Arc::new(Vec::new()));
    repo.rebase_in_progress = Loadable::Ready(false);
    repo.merge_commit_message = Loadable::Ready(None);
    repo.worktrees = Loadable::Ready(Arc::new(Vec::new()));
    repo.set_status(Loadable::Ready(Arc::new(RepoStatus::default())));
    repo.set_log(Loadable::Ready(Arc::new(LogPage {
        commits: Vec::new(),
        next_cursor: None,
    })));
    repo.loads_in_flight = Default::default();
}

/// The repository reloads a tab switch can start.
fn switch_reloads(effects: &[Effect]) -> Vec<&'static str> {
    effects
        .iter()
        .filter_map(|effect| match effect {
            Effect::Status(StatusEffect::LoadStatus { .. }) => Some("status"),
            Effect::LoadLog { .. } => Some("log"),
            Effect::References(ReferenceEffect::LoadHeadBranch { .. }) => Some("head"),
            Effect::References(ReferenceEffect::LoadUpstreamDivergence { .. }) => Some("upstream"),
            Effect::References(ReferenceEffect::LoadBranches { .. }) => Some("branches"),
            Effect::LoadWorktrees { .. } => Some("worktrees"),
            _ => None,
        })
        .collect()
}

fn switch_to(
    repos: &RepositoryRuntimes,
    state: &mut AppState,
    repo_id: RepoId,
    unchanged: bool,
) -> Vec<Effect> {
    let mut effects = crate::store::reducer::SetActiveRepoEffects::new();
    crate::store::tests::fill_set_active_repo_inline(
        repos,
        state,
        repo_id,
        unchanged,
        &mut effects,
    );
    effects.into_vec()
}

#[test]
fn switching_to_a_tab_whose_monitor_saw_no_change_reuses_its_state() {
    let mut repos: RepositoryRuntimes = Default::default();
    let id_alloc = AtomicU64::new(1);
    let mut state = AppState::test_default();
    let target = open_repo_ready(&mut repos, &id_alloc, &mut state, "/tmp/repo1");
    open_repo_ready(&mut repos, &id_alloc, &mut state, "/tmp/repo2");
    mark_switch_state_complete(&mut state, target);

    let effects = switch_to(&repos, &mut state, target, true);

    assert_eq!(state.active_repo, Some(target));
    assert!(
        switch_reloads(&effects).is_empty(),
        "an unchanged, fully loaded tab needs no reloads: {effects:?}"
    );
}

#[test]
fn exact_cross_tab_replay_consults_the_monitor_only_on_an_admitted_switch() {
    let mut repos = RepositoryRuntimes::default();
    let ids = AtomicU64::new(1);
    let mut state = AppState::test_default();
    let target = open_repo_ready(&mut repos, &ids, &mut state, "/tmp/repo1");
    let other = open_repo_ready(&mut repos, &ids, &mut state, "/tmp/repo2");
    mark_switch_state_complete(&mut state, target);
    let request = NavigationMsg::Restore {
        request: NavRequestId(5),
        repo_id: target,
        lifetime: repo_ref(&state, target).lifetime(),
        target: crate::model::NavigationTarget::KeepHistory,
        stream_file: None,
        cancellation: CancellationToken::new(),
    };
    let inputs = reducer::test_inputs::for_message(&state, &repos, request.clone().into());
    let before = state.nav_visit_seq;
    let effects =
        reducer::navigation::reduce(&inputs, &mut state, request.clone(), |prev, next| {
            assert_eq!((prev, next), (Some(other), target));
            true
        });
    assert_eq!(state.active_repo, Some(target));
    assert!(switch_reloads(&effects).is_empty());
    let NavigationMsg::Restore { cancellation, .. } = &request else {
        unreachable!()
    };
    cancellation.cancel();
    reducer::navigation::reduce(&inputs, &mut state, request, |_, _| {
        panic!("cancelled replay touched the monitor")
    });
    assert_eq!(state.nav_visit_seq, before);
    assert_eq!(
        state.nav_result.unwrap().outcome,
        NavigationOutcome::Declined
    );
}

#[test]
fn switching_to_a_changed_or_incomplete_tab_still_refreshes() {
    let mut repos: RepositoryRuntimes = Default::default();
    let id_alloc = AtomicU64::new(1);
    let mut state = AppState::test_default();
    let target = open_repo_ready(&mut repos, &id_alloc, &mut state, "/tmp/repo1");
    let other = open_repo_ready(&mut repos, &id_alloc, &mut state, "/tmp/repo2");

    // The monitor saw a change.
    mark_switch_state_complete(&mut state, target);
    let effects = switch_to(&repos, &mut state, target, false);
    let reloads = switch_reloads(&effects);
    assert!(
        reloads.contains(&"status") && reloads.contains(&"log"),
        "a changed tab refreshes: {reloads:?}"
    );

    // Unchanged, but its status never finished loading.
    switch_to(&repos, &mut state, other, false);
    mark_switch_state_complete(&mut state, target);
    state
        .repos
        .iter_mut()
        .find(|repo| repo.id == target)
        .expect("repo exists")
        .set_status(Loadable::NotLoaded);
    let effects = switch_to(&repos, &mut state, target, true);
    assert!(
        switch_reloads(&effects).contains(&"status"),
        "an incomplete tab refreshes: {effects:?}"
    );
}

#[test]
fn a_tab_left_mid_refresh_refreshes_when_it_comes_back() {
    for diff_reload in [false, true] {
        let mut repos: RepositoryRuntimes = Default::default();
        let id_alloc = AtomicU64::new(1);
        let mut state = AppState::test_default();
        let target = open_repo_ready(&mut repos, &id_alloc, &mut state, "/tmp/repo1");
        let other = open_repo_ready(&mut repos, &id_alloc, &mut state, "/tmp/repo2");
        switch_to(&repos, &mut state, target, false);
        mark_switch_state_complete(&mut state, target);
        let repo = state
            .repos
            .iter_mut()
            .find(|repo| repo.id == target)
            .expect("repo exists");
        if diff_reload {
            repo.diff_state.diff_reload_in_flight = true;
        } else {
            assert!(repo.loads_in_flight.request(LoadKind::WorktreeStatus));
        }

        // Leaving cancels the refresh but keeps the values it was replacing, so
        // they are stale although the monitor reports no change afterwards.
        switch_to(&repos, &mut state, other, false);
        let effects = switch_to(&repos, &mut state, target, true);
        let reloads = switch_reloads(&effects);
        assert!(
            reloads.contains(&"status") && reloads.contains(&"log"),
            "a tab left mid-refresh (diff reload: {diff_reload}) refreshes: {reloads:?}"
        );
    }
}

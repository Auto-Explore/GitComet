use super::*;
use crate::model::{RepositoryKey, RepositoryPreferencesSnapshot, SharedRepositoryPreferences};
use gitcomet_core::nested_repos::{NestedRepo, NestedScan};

fn opened_ok(path: &str, dismissed: bool) -> Msg {
    let preferences = dismissed.then(|| RepositoryPreferencesSnapshot {
        key: RepositoryKey::Worktree(PathBuf::from(path)),
        revision: 1,
        preferences: Arc::new(SharedRepositoryPreferences {
            nested_scan_dismissed: true,
            ..SharedRepositoryPreferences::default()
        }),
    });
    Msg::Internal(crate::msg::InternalMsg::RepoOpenedOk {
        repository_mode: gitcomet_core::domain::RepositoryMode::WorkingTree,
        head_commit: None,
        preferences,
        repo_id: RepoId(1),
        spec: RepoSpec {
            workdir: PathBuf::from(path),
        },
        repo: Arc::new(DummyRepo::new(path)),
    })
}

fn scan_effects(effects: &[Effect]) -> usize {
    effects
        .iter()
        .filter(|effect| matches!(effect, Effect::ScanNestedRepositories { .. }))
        .count()
}

fn one_repo() -> NestedScan {
    NestedScan {
        repos: vec![NestedRepo {
            root: PathBuf::from("/tmp/parent/service"),
            relative_path: "service".into(),
        }],
        truncated: false,
    }
}

#[test]
fn opening_scans_once_and_the_command_scans_again() {
    let mut repos = RepositoryRuntimes::default();
    let id_alloc = AtomicU64::new(1);
    let mut state = AppState::test_default();
    reduce(
        &mut repos,
        &id_alloc,
        &mut state,
        Msg::OpenRepo(PathBuf::from("/tmp/parent")),
    );
    let effects = reduce(
        &mut repos,
        &id_alloc,
        &mut state,
        opened_ok("/tmp/parent", false),
    );
    assert_eq!(scan_effects(&effects), 1);
    assert!(state.repos[0].nested_repos.is_loading());
    assert!(!state.repos[0].nested_repos_manual);

    let reopened = reduce(
        &mut repos,
        &id_alloc,
        &mut state,
        opened_ok("/tmp/parent", false),
    );
    assert_eq!(scan_effects(&reopened), 0, "the automatic scan runs once");

    let manual = reduce(
        &mut repos,
        &id_alloc,
        &mut state,
        Msg::ScanNestedRepositories { repo_id: RepoId(1) },
    );
    assert_eq!(scan_effects(&manual), 1);
    assert!(state.repos[0].nested_repos_manual);
}

#[test]
fn the_dismissed_preference_suppresses_only_the_automatic_scan() {
    let mut repos = RepositoryRuntimes::default();
    let id_alloc = AtomicU64::new(1);
    let mut state = AppState::test_default();
    reduce(
        &mut repos,
        &id_alloc,
        &mut state,
        Msg::OpenRepo(PathBuf::from("/tmp/parent")),
    );
    let effects = reduce(
        &mut repos,
        &id_alloc,
        &mut state,
        opened_ok("/tmp/parent", true),
    );
    assert_eq!(scan_effects(&effects), 0);
    assert!(matches!(state.repos[0].nested_repos, Loadable::NotLoaded));

    let manual = reduce(
        &mut repos,
        &id_alloc,
        &mut state,
        Msg::ScanNestedRepositories { repo_id: RepoId(1) },
    );
    assert_eq!(scan_effects(&manual), 1);
}

#[test]
fn completions_after_a_reload_or_close_are_dropped() {
    let mut repos = RepositoryRuntimes::default();
    let id_alloc = AtomicU64::new(1);
    let mut state = AppState::test_default();
    reduce(
        &mut repos,
        &id_alloc,
        &mut state,
        Msg::OpenRepo(PathBuf::from("/tmp/parent")),
    );
    reduce(
        &mut repos,
        &id_alloc,
        &mut state,
        opened_ok("/tmp/parent", false),
    );
    let stale_epoch = state.repos[0].load_epoch;
    state.repos[0].bump_load_epoch();
    reduce(
        &mut repos,
        &id_alloc,
        &mut state,
        Msg::Internal(crate::msg::InternalMsg::RepoLoadFinished {
            repo_id: RepoId(1),
            load_epoch: stale_epoch,
            message: Box::new(crate::msg::InternalMsg::NestedRepositoriesScanned {
                repo_id: RepoId(1),
                result: Ok(one_repo()),
            }),
        }),
    );
    assert!(
        !matches!(state.repos[0].nested_repos, Loadable::Ready(_)),
        "a scan from an earlier load must not land"
    );

    let current_epoch = state.repos[0].load_epoch;
    reduce(
        &mut repos,
        &id_alloc,
        &mut state,
        Msg::Internal(crate::msg::InternalMsg::RepoLoadFinished {
            repo_id: RepoId(1),
            load_epoch: current_epoch,
            message: Box::new(crate::msg::InternalMsg::NestedRepositoriesScanned {
                repo_id: RepoId(1),
                result: Ok(one_repo()),
            }),
        }),
    );
    assert!(matches!(
        &state.repos[0].nested_repos,
        Loadable::Ready(scan) if scan.repos.len() == 1
    ));

    reduce(
        &mut repos,
        &id_alloc,
        &mut state,
        Msg::CloseRepo { repo_id: RepoId(1) },
    );
    let effects = reduce(
        &mut repos,
        &id_alloc,
        &mut state,
        Msg::Internal(crate::msg::InternalMsg::NestedRepositoriesScanned {
            repo_id: RepoId(1),
            result: Ok(one_repo()),
        }),
    );
    assert!(effects.is_empty());
    assert!(state.repos.iter().all(|repo| repo.id != RepoId(1)));
}

#[test]
fn bare_repositories_are_not_scanned() {
    let mut repos = RepositoryRuntimes::default();
    let id_alloc = AtomicU64::new(1);
    let mut state = AppState::test_default();
    reduce(
        &mut repos,
        &id_alloc,
        &mut state,
        Msg::OpenRepo(PathBuf::from("/tmp/bare")),
    );
    let effects = reduce(
        &mut repos,
        &id_alloc,
        &mut state,
        Msg::Internal(crate::msg::InternalMsg::RepoOpenedOk {
            repository_mode: gitcomet_core::domain::RepositoryMode::Bare,
            head_commit: None,
            preferences: None,
            repo_id: RepoId(1),
            spec: RepoSpec {
                workdir: PathBuf::from("/tmp/bare"),
            },
            repo: Arc::new(DummyRepo::new("/tmp/bare")),
        }),
    );
    assert_eq!(scan_effects(&effects), 0);
}

#[test]
fn a_tab_opened_in_the_background_scans_when_first_activated() {
    let mut repos = RepositoryRuntimes::default();
    let id_alloc = AtomicU64::new(1);
    let mut state = AppState::test_default();
    reduce(
        &mut repos,
        &id_alloc,
        &mut state,
        Msg::OpenRepo(PathBuf::from("/tmp/parent")),
    );
    reduce(
        &mut repos,
        &id_alloc,
        &mut state,
        Msg::OpenRepo(PathBuf::from("/tmp/other")),
    );
    let effects = reduce(
        &mut repos,
        &id_alloc,
        &mut state,
        opened_ok("/tmp/parent", false),
    );
    assert_eq!(scan_effects(&effects), 0, "inactive tabs schedule nothing");
    let activated = reduce(
        &mut repos,
        &id_alloc,
        &mut state,
        Msg::SetActiveRepo { repo_id: RepoId(1) },
    );
    assert_eq!(scan_effects(&activated), 1);
    let again = reduce(
        &mut repos,
        &id_alloc,
        &mut state,
        Msg::SetActiveRepo { repo_id: RepoId(1) },
    );
    assert_eq!(scan_effects(&again), 0);
}

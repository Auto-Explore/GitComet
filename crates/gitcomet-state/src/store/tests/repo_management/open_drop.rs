use super::*;
use crate::msg::{ControlEffect, PersistenceEffect, ReferenceEffect};
use crate::store::repository_runtime::RepositoryRuntimes;

#[test]
fn open_repo_sets_opening_and_emits_effect() {
    let mut repos: RepositoryRuntimes = Default::default();
    let id_alloc = AtomicU64::new(1);
    let mut state = AppState::test_default();

    let effects = reduce(
        &mut repos,
        &id_alloc,
        &mut state,
        Msg::OpenRepo(PathBuf::from("/tmp/repo")),
    );

    assert_eq!(state.active_repo, Some(RepoId(1)));
    let repo_state = state.repos.first().expect("repo state to be set");
    assert_eq!(repo_state.id.0, 1);
    assert!(repo_state.open.is_loading());
    assert!(
        effects
            .iter()
            .any(|e| matches!(e, Effect::OpenRepo { repo_id, .. } if *repo_id == RepoId(1)))
    );
    assert!(effects.iter().any(|e| matches!(
        e,
        Effect::Persistence(PersistenceEffect::PersistSession { .. })
    )));
}

#[test]
fn dropped_repo_stays_provisional_until_the_backend_opens_it() {
    let mut repos: RepositoryRuntimes = Default::default();
    let id_alloc = AtomicU64::new(1);
    let mut state = AppState::test_default();
    let path = PathBuf::from("/tmp/dropped-repo");

    let effects = reduce(
        &mut repos,
        &id_alloc,
        &mut state,
        Msg::OpenRepoFromExternalDrop(path),
    );

    assert_eq!(state.active_repo, Some(RepoId(1)));
    assert_eq!(state.repos.len(), 1);
    assert!(state.repos[0].open.is_loading());
    assert!(state.repos[0].is_provisional_external_drop_open());
    assert!(matches!(
        effects.as_slice(),
        [Effect::OpenRepo {
            repo_id: RepoId(1),
            ..
        }]
    ));
    assert!(!effects.iter().any(|effect| matches!(
        effect,
        Effect::Persistence(PersistenceEffect::PersistRecentRepo { .. })
            | Effect::Persistence(PersistenceEffect::PersistSession { .. })
            | Effect::Persistence(PersistenceEffect::PersistRepoHistoryMode { .. })
    )));
}

#[test]
fn repeating_or_closing_a_provisional_drop_never_records_it_as_recent() {
    let mut repos: RepositoryRuntimes = Default::default();
    let id_alloc = AtomicU64::new(1);
    let mut state = AppState::test_default();
    let path = PathBuf::from("/tmp/dropped-repo");

    reduce(
        &mut repos,
        &id_alloc,
        &mut state,
        Msg::OpenRepoFromExternalDrop(path.clone()),
    );
    let repeated_effects = reduce(
        &mut repos,
        &id_alloc,
        &mut state,
        Msg::OpenRepoFromExternalDrop(path),
    );
    assert_eq!(state.repos.len(), 1);
    assert!(state.repos[0].is_provisional_external_drop_open());
    assert!(!repeated_effects.iter().any(|effect| matches!(
        effect,
        Effect::Persistence(PersistenceEffect::PersistRecentRepo { .. })
    )));

    let close_effects = reduce(
        &mut repos,
        &id_alloc,
        &mut state,
        Msg::CloseRepo { repo_id: RepoId(1) },
    );
    assert!(state.repos.is_empty());
    assert!(!close_effects.iter().any(|effect| matches!(
        effect,
        Effect::Persistence(PersistenceEffect::PersistRecentRepo { .. })
    )));
    assert!(close_effects.iter().any(|effect| matches!(
        effect,
        Effect::Persistence(PersistenceEffect::PersistSession { recent, .. }) if recent.is_empty()
    )));
}

#[test]
fn bulk_close_skips_provisional_drop_when_recording_recents() {
    let mut repos: RepositoryRuntimes = Default::default();
    let id_alloc = AtomicU64::new(1);
    let mut state = AppState::test_default();

    reduce(
        &mut repos,
        &id_alloc,
        &mut state,
        Msg::OpenRepo(PathBuf::from("/tmp/committed-repo")),
    );
    reduce(
        &mut repos,
        &id_alloc,
        &mut state,
        Msg::OpenRepoFromExternalDrop(PathBuf::from("/tmp/dropped-repo")),
    );

    let effects = reduce(
        &mut repos,
        &id_alloc,
        &mut state,
        Msg::CloseRepos {
            repo_ids: vec![RepoId(1), RepoId(2)],
            activate_after: None,
        },
    );

    let expected = super::reducer::normalize_repo_path("/tmp/committed-repo".into());
    assert!(effects.iter().any(|effect| matches!(effect,
        Effect::Persistence(PersistenceEffect::PersistSession { recent, .. })
            if matches!(recent.as_slice(), [crate::session::RecentRepoChange::Promote(path)] if path == &expected)
    )));
}

#[test]
fn successful_dropped_repo_commits_and_emits_deferred_persistence() {
    let mut repos: RepositoryRuntimes = Default::default();
    let id_alloc = AtomicU64::new(1);
    let mut state = AppState::test_default();
    let path = PathBuf::from("/tmp/dropped-repo");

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
            preferences: None,
            repo_id: RepoId(1),
            spec,
            repo: Arc::new(DummyRepo::new(path.to_string_lossy().as_ref())),
        }),
    );

    assert!(matches!(state.repos[0].open, Loadable::Ready(())));
    assert!(!state.repos[0].is_provisional_external_drop_open());
    assert!(effects.iter().any(|effect| matches!(
        effect,
        Effect::Persistence(PersistenceEffect::PersistSession {
            repo_id: Some(RepoId(1)),
            recent, ..
        }) if matches!(recent.as_slice(), [crate::session::RecentRepoChange::Promote(path)] if path == &state.repos[0].spec.workdir)
    )));
    assert!(effects.iter().any(|effect| matches!(
        effect,
        Effect::Persistence(PersistenceEffect::PersistSession {
            repo_id: Some(RepoId(1)),
            ..
        })
    )));
    assert!(effects.iter().any(|effect| matches!(
        effect,
        Effect::Persistence(PersistenceEffect::PersistRepoHistoryMode {
            repo_id: Some(RepoId(1)),
            ..
        })
    )));
}

#[test]
fn operational_error_discards_dropped_tab_and_preserves_existing_recents() {
    let mut repos: RepositoryRuntimes = Default::default();
    let id_alloc = AtomicU64::new(1);
    let mut state = AppState::test_default();
    let dir = tempfile::tempdir().expect("tempdir");
    let existing = dir.path().join("existing");
    let dropped = dir.path().join("dropped");
    let unrelated = dir.path().join("unrelated");
    let session_file = dir.path().join("session.json");
    for path in [&existing, &dropped, &unrelated] {
        std::fs::create_dir(path).expect("create repository candidate directory");
    }
    let _session_file_override =
        crate::session::push_test_session_file_path_override(Some(session_file.clone()));
    crate::session::persist_recent_repo_to_path(&dropped, &session_file)
        .expect("seed dropped recent");
    crate::session::persist_recent_repo_to_path(&unrelated, &session_file)
        .expect("seed unrelated recent");

    let existing_id = open_repo_ready(&mut repos, &id_alloc, &mut state, existing);
    reduce(
        &mut repos,
        &id_alloc,
        &mut state,
        Msg::OpenRepoFromExternalDrop(dropped.clone()),
    );
    let dropped_id = state.active_repo.expect("dropped tab becomes active");
    let cancellation = gitcomet_core::services::CancellationToken::new();
    state.auth_validation_cancellation = Some(cancellation.clone());
    state.auth_prompt = Some(crate::model::AuthPromptState {
        generation: 1,
        challenge: None,
        kind: crate::model::AuthPromptKind::UsernamePassword,
        status: crate::model::AuthPromptStatus::Validating,
        output: None,
        operation: crate::model::AuthRetryOperation::RepoCommand {
            repo_id: dropped_id,
            command: crate::msg::RepoCommandKind::FetchAll { prune: false },
        },
    });
    reduce(
        &mut repos,
        &id_alloc,
        &mut state,
        Msg::Internal(crate::msg::InternalMsg::RepoOpenedErr {
            repo_id: dropped_id,
            spec: RepoSpec {
                workdir: dropped.clone(),
            },
            error: Error::new(ErrorKind::Backend("permission denied".to_string())),
        }),
    );

    assert_eq!(state.repos.len(), 1);
    assert!(state.auth_prompt.is_none());
    assert!(cancellation.is_cancelled());
    assert_eq!(state.active_repo, Some(existing_id));
    assert_eq!(state.repos[0].id, existing_id);
    assert!(state.notifications.iter().any(|notification| {
        notification.kind == AppNotificationKind::Warning
            && notification.message
                == format!(
                    "Could not open repository at {}: permission denied",
                    super::reducer::normalize_repo_path(dropped.clone()).display()
                )
    }));

    let session = crate::session::load_from_path(&session_file);
    assert_eq!(
        session.recent_repos,
        vec![
            super::reducer::normalize_repo_path(unrelated),
            super::reducer::normalize_repo_path(dropped),
        ]
    );
}

#[test]
fn failed_dropped_repo_restores_the_repo_active_before_the_drop() {
    let mut repos: RepositoryRuntimes = Default::default();
    let id_alloc = AtomicU64::new(1);
    let mut state = AppState::test_default();
    let session_dir = tempfile::tempdir().expect("session tempdir");
    let _session_file_override = crate::session::push_test_session_file_path_override(Some(
        session_dir.path().join("session.json"),
    ));

    let original_active = open_repo_ready(&mut repos, &id_alloc, &mut state, "/tmp/repo1");
    open_repo_ready(&mut repos, &id_alloc, &mut state, "/tmp/repo2");
    let adjacent_repo = open_repo_ready(&mut repos, &id_alloc, &mut state, "/tmp/repo3");
    reduce(
        &mut repos,
        &id_alloc,
        &mut state,
        Msg::SetActiveRepo {
            repo_id: original_active,
        },
    );

    let dropped_path = PathBuf::from("/tmp/not-a-repository");
    reduce(
        &mut repos,
        &id_alloc,
        &mut state,
        Msg::OpenRepoFromExternalDrop(dropped_path.clone()),
    );
    let dropped_id = state.active_repo.expect("dropped tab becomes active");
    assert_ne!(dropped_id, original_active);
    assert_eq!(
        state
            .repos
            .iter()
            .find(|repo| repo.id == dropped_id)
            .and_then(RepoState::external_drop_previous_active_repo),
        Some(original_active)
    );

    let failure_effects = reduce(
        &mut repos,
        &id_alloc,
        &mut state,
        Msg::Internal(crate::msg::InternalMsg::RepoOpenedErr {
            repo_id: dropped_id,
            spec: RepoSpec {
                workdir: dropped_path,
            },
            error: Error::new(ErrorKind::Backend("open failed".to_string())),
        }),
    );

    assert_eq!(state.repos.len(), 3);
    assert_eq!(state.active_repo, Some(original_active));
    assert_ne!(state.active_repo, Some(adjacent_repo));
    assert!(
        has_status_refresh_effects(&failure_effects, original_active),
        "restoring the active repository must restart loads canceled by the dropped tab"
    );
    assert!(failure_effects.iter().any(
        |effect| matches!(effect, Effect::LoadLog { repo_id, .. } if *repo_id == original_active)
    ));
    assert!(failure_effects.iter().any(
        |effect| matches!(effect, Effect::References(ReferenceEffect::LoadBranches { repo_id }) if *repo_id == original_active)
    ));
}

#[test]
fn open_repo_focuses_existing_repo_instead_of_opening_duplicate() {
    let mut repos: RepositoryRuntimes = Default::default();
    let id_alloc = AtomicU64::new(1);
    let mut state = AppState::test_default();

    open_repo_ready(&mut repos, &id_alloc, &mut state, "/tmp/repo1");
    open_repo_ready(&mut repos, &id_alloc, &mut state, "/tmp/repo2");

    assert_eq!(state.repos.len(), 2);
    assert_eq!(state.active_repo, Some(RepoId(2)));

    let effects = reduce(
        &mut repos,
        &id_alloc,
        &mut state,
        Msg::OpenRepo(PathBuf::from("/tmp/repo1")),
    );

    assert!(
        has_status_refresh_effects(&effects, RepoId(1)),
        "expected status refresh when focusing an already open repo"
    );
    assert_eq!(state.repos.len(), 2);
    assert_eq!(state.active_repo, Some(RepoId(1)));
    let repo1 = super::reducer::normalize_repo_path(PathBuf::from("/tmp/repo1"));
    assert_eq!(
        state
            .repos
            .iter()
            .filter(|r| r.spec.workdir == repo1)
            .count(),
        1
    );
}

#[test]
fn open_repo_allows_same_basename_in_different_folders() {
    let mut repos: RepositoryRuntimes = Default::default();
    let id_alloc = AtomicU64::new(1);
    let mut state = AppState::test_default();

    let dir_guard = tempfile::tempdir().expect("create tempdir");
    let dir = dir_guard.path().to_path_buf();
    let repo_a = dir.join("a").join("repo");
    let repo_b = dir.join("b").join("repo");
    let _ = std::fs::create_dir_all(&repo_a);
    let _ = std::fs::create_dir_all(&repo_b);

    open_repo_ready(&mut repos, &id_alloc, &mut state, repo_a.clone());

    let effects = reduce(
        &mut repos,
        &id_alloc,
        &mut state,
        Msg::OpenRepo(repo_b.clone()),
    );
    mark_repo_open_ready(&mut repos, &mut state, RepoId(2));
    assert!(
        effects
            .iter()
            .any(|e| matches!(e, Effect::OpenRepo { repo_id, .. } if *repo_id == RepoId(2)))
    );
    assert!(effects.iter().any(|e| matches!(
        e,
        Effect::Persistence(PersistenceEffect::PersistSession { .. })
    )));
    assert_eq!(state.repos.len(), 2);
    assert_eq!(state.active_repo, Some(RepoId(2)));

    let effects = reduce(
        &mut repos,
        &id_alloc,
        &mut state,
        Msg::OpenRepo(repo_a.clone()),
    );
    assert!(
        has_status_refresh_effects(&effects, RepoId(1)),
        "expected status refresh when re-focusing repo by path"
    );
    assert_eq!(state.repos.len(), 2);
    assert_eq!(state.active_repo, Some(RepoId(1)));
    assert_eq!(
        state
            .repos
            .iter()
            .filter(|r| r.spec.workdir == super::reducer::normalize_repo_path(repo_a.clone()))
            .count(),
        1
    );
    assert_eq!(
        state
            .repos
            .iter()
            .filter(|r| r.spec.workdir == super::reducer::normalize_repo_path(repo_b.clone()))
            .count(),
        1
    );
}

#[test]
fn open_repo_refreshes_when_repo_is_already_active() {
    let mut repos: RepositoryRuntimes = Default::default();
    let id_alloc = AtomicU64::new(1);
    let mut state = AppState::test_default();

    open_repo_ready(&mut repos, &id_alloc, &mut state, "/tmp/repo");
    state.repos[0].feedback_mut().missing_on_disk = true;

    let effects = reduce(
        &mut repos,
        &id_alloc,
        &mut state,
        Msg::OpenRepo(PathBuf::from("/tmp/repo")),
    );

    assert_eq!(state.repos.len(), 1);
    assert_eq!(state.active_repo, Some(RepoId(1)));
    assert!(
        has_status_refresh_effects(&effects, RepoId(1)),
        "expected status refresh when re-opening active repo"
    );
}

#[test]
fn open_repo_prefers_saved_history_mode_over_legacy_scope_and_default() {
    assert_open_repo_history_mode_resolution(
        |repo_path, session_file| {
            crate::session::persist_ui_settings_to_path(
                crate::session::UiSettings {
                    default_history_mode: Some(LogScope::MergesOnly),
                    ..Default::default()
                },
                session_file,
            )
            .expect("persist default history mode");
            crate::session::persist_repo_history_scope_to_path(
                repo_path,
                LogScope::AllBranches,
                session_file,
            )
            .expect("persist legacy history scope");
            crate::session::persist_repo_history_mode_to_path(
                repo_path,
                LogScope::NoMerges,
                session_file,
            )
            .expect("persist repo history mode");
        },
        LogScope::NoMerges,
    );
}

#[test]
fn open_repo_falls_back_to_legacy_history_scope_when_saved_mode_is_missing() {
    assert_open_repo_history_mode_resolution(
        |repo_path, session_file| {
            crate::session::persist_ui_settings_to_path(
                crate::session::UiSettings {
                    default_history_mode: Some(LogScope::MergesOnly),
                    ..Default::default()
                },
                session_file,
            )
            .expect("persist default history mode");
            crate::session::persist_repo_history_scope_to_path(
                repo_path,
                LogScope::CurrentBranch,
                session_file,
            )
            .expect("persist legacy history scope");
        },
        LogScope::FirstParent,
    );
}

#[test]
fn open_repo_falls_back_to_default_history_mode_when_repo_settings_are_missing() {
    assert_open_repo_history_mode_resolution(
        |_repo_path, session_file| {
            crate::session::persist_ui_settings_to_path(
                crate::session::UiSettings {
                    default_history_mode: Some(LogScope::AllBranches),
                    ..Default::default()
                },
                session_file,
            )
            .expect("persist default history mode");
        },
        LogScope::AllBranches,
    );
}

#[test]
fn open_repo_uses_builtin_default_history_mode_without_saved_preferences() {
    assert_open_repo_history_mode_resolution(|_, _| {}, LogScope::default());
}

#[test]
fn open_repo_persists_resolved_history_mode_and_keeps_it_sticky() {
    let mut repos: RepositoryRuntimes = Default::default();
    let id_alloc = AtomicU64::new(1);
    let mut state = AppState::test_default();

    let dir = tempfile::tempdir().expect("tempdir");
    let repo_path = dir.path().join("repo");
    let session_file = dir.path().join("session.json");
    std::fs::create_dir_all(&repo_path).expect("create repo path");
    let normalized_repo_path = super::reducer::normalize_repo_path(repo_path.clone());

    crate::session::persist_ui_settings_to_path(
        crate::session::UiSettings {
            default_history_mode: Some(LogScope::AllBranches),
            ..Default::default()
        },
        &session_file,
    )
    .expect("persist initial default history mode");

    let _session_file_override =
        crate::session::push_test_session_file_path_override(Some(session_file.clone()));

    let effects = reduce(
        &mut repos,
        &id_alloc,
        &mut state,
        Msg::OpenRepo(repo_path.clone()),
    );

    assert_eq!(
        state.repos[0].history_state.history_scope,
        LogScope::AllBranches
    );
    let persist_history = effects
        .iter()
        .find_map(|effect| match effect {
            Effect::Persistence(PersistenceEffect::PersistRepoHistoryMode {
                workdir,
                mode,
                ..
            }) => Some((workdir, mode)),
            _ => None,
        })
        .expect("expected async history mode persist effect");
    assert_eq!(persist_history.0, &normalized_repo_path);
    assert_eq!(*persist_history.1, LogScope::AllBranches);
    crate::session::persist_repo_history_mode_to_path(
        persist_history.0,
        *persist_history.1,
        &session_file,
    )
    .expect("apply async history mode persist effect");
    assert_eq!(
        crate::session::load_repo_history_mode_from_path(&normalized_repo_path, &session_file),
        Some(LogScope::AllBranches)
    );

    crate::session::persist_ui_settings_to_path(
        crate::session::UiSettings {
            default_history_mode: Some(LogScope::NoMerges),
            ..Default::default()
        },
        &session_file,
    )
    .expect("persist updated default history mode");

    let mut repos: RepositoryRuntimes = Default::default();
    let id_alloc = AtomicU64::new(1);
    let mut state = AppState::test_default();
    reduce(&mut repos, &id_alloc, &mut state, Msg::OpenRepo(repo_path));

    assert_eq!(
        state.repos[0].history_state.history_scope,
        LogScope::AllBranches
    );
}

fn drop_folder(
    repos: &mut RepositoryRuntimes,
    id_alloc: &AtomicU64,
    state: &mut AppState,
    path: &str,
) -> (RepoId, Vec<Effect>) {
    let effects = reduce(
        repos,
        id_alloc,
        state,
        Msg::OpenRepoFromExternalDrop(PathBuf::from(path)),
    );
    let repo_id = state.active_repo.expect("dropped tab becomes active");
    (repo_id, effects)
}

fn fail_drop_as_not_a_repository(
    repos: &mut RepositoryRuntimes,
    id_alloc: &AtomicU64,
    state: &mut AppState,
    repo_id: RepoId,
) {
    let spec = state
        .repos
        .iter()
        .find(|repo| repo.id == repo_id)
        .expect("dropped tab")
        .spec
        .clone();
    reduce(
        repos,
        id_alloc,
        state,
        Msg::Internal(crate::msg::InternalMsg::RepoOpenedErr {
            repo_id,
            spec,
            error: Error::new(ErrorKind::NotARepository),
        }),
    );
}

fn cancels_loads_of(effects: &[Effect], repo_id: RepoId) -> bool {
    effects.iter().any(
        |effect| matches!(effect, Effect::Control(ControlEffect::CancelRepoLoads { repo_id: id, .. }) if *id == repo_id),
    )
}

fn open_is_loading(state: &AppState, repo_id: RepoId) -> bool {
    state
        .repos
        .iter()
        .find(|repo| repo.id == repo_id)
        .is_some_and(|repo| repo.open.is_loading())
}

// Dropping several folders opens them one after another. Each later tab must
// leave the earlier ones validating, or they stay unchecked until clicked.
#[test]
fn second_drop_keeps_the_first_drops_validation_running() {
    let mut repos: RepositoryRuntimes = Default::default();
    let id_alloc = AtomicU64::new(1);
    let mut state = AppState::test_default();

    let (first, _) = drop_folder(&mut repos, &id_alloc, &mut state, "/tmp/drop-a");
    let (second, effects) = drop_folder(&mut repos, &id_alloc, &mut state, "/tmp/drop-b");

    assert_ne!(first, second);
    assert!(!cancels_loads_of(&effects, first));
    assert!(open_is_loading(&state, first));
    assert!(
        effects
            .iter()
            .any(|effect| matches!(effect, Effect::OpenRepo { repo_id, .. } if *repo_id == second))
    );
}

#[test]
fn switching_tabs_keeps_a_pending_drop_validation_running() {
    let mut repos: RepositoryRuntimes = Default::default();
    let id_alloc = AtomicU64::new(1);
    let mut state = AppState::test_default();

    let existing = open_repo_ready(&mut repos, &id_alloc, &mut state, "/tmp/repo1");
    let (dropped, _) = drop_folder(&mut repos, &id_alloc, &mut state, "/tmp/drop-a");
    let effects = reduce(
        &mut repos,
        &id_alloc,
        &mut state,
        Msg::SetActiveRepo { repo_id: existing },
    );
    assert_eq!(state.active_repo, Some(existing));
    assert!(!cancels_loads_of(&effects, dropped));
    assert!(open_is_loading(&state, dropped));

    // An ordinary tab is still cancelled when switched away from.
    let effects = reduce(
        &mut repos,
        &id_alloc,
        &mut state,
        Msg::SetActiveRepo { repo_id: dropped },
    );
    assert!(cancels_loads_of(&effects, existing));
}

#[test]
fn failed_drops_fall_back_past_each_other_to_the_pre_drop_tab() {
    let mut repos: RepositoryRuntimes = Default::default();
    let id_alloc = AtomicU64::new(1);
    let mut state = AppState::test_default();
    let session_dir = tempfile::tempdir().expect("session tempdir");
    let _session_file_override = crate::session::push_test_session_file_path_override(Some(
        session_dir.path().join("session.json"),
    ));

    let original_active = open_repo_ready(&mut repos, &id_alloc, &mut state, "/tmp/repo1");
    let adjacent_repo = open_repo_ready(&mut repos, &id_alloc, &mut state, "/tmp/repo2");
    reduce(
        &mut repos,
        &id_alloc,
        &mut state,
        Msg::SetActiveRepo {
            repo_id: original_active,
        },
    );
    let dropped = ["/tmp/drop-a", "/tmp/drop-b", "/tmp/drop-c"]
        .map(|path| drop_folder(&mut repos, &id_alloc, &mut state, path).0);

    for repo_id in dropped {
        fail_drop_as_not_a_repository(&mut repos, &id_alloc, &mut state, repo_id);
    }

    assert_eq!(state.repos.len(), 2);
    assert_eq!(state.active_repo, Some(original_active));
    assert_ne!(state.active_repo, Some(adjacent_repo));
    assert_eq!(
        state
            .notifications
            .iter()
            .filter(|notification| notification.kind == AppNotificationKind::Warning)
            .count(),
        3,
        "each failed folder reports on its own"
    );
}

#[test]
fn last_drop_failing_selects_the_previous_valid_drop() {
    let mut repos: RepositoryRuntimes = Default::default();
    let id_alloc = AtomicU64::new(1);
    let mut state = AppState::test_default();
    let session_dir = tempfile::tempdir().expect("session tempdir");
    let _session_file_override = crate::session::push_test_session_file_path_override(Some(
        session_dir.path().join("session.json"),
    ));

    open_repo_ready(&mut repos, &id_alloc, &mut state, "/tmp/repo1");
    let (valid, _) = drop_folder(&mut repos, &id_alloc, &mut state, "/tmp/drop-valid");
    let (invalid, _) = drop_folder(&mut repos, &id_alloc, &mut state, "/tmp/drop-invalid");
    let spec = state
        .repos
        .iter()
        .find(|repo| repo.id == valid)
        .expect("valid drop tab")
        .spec
        .clone();
    reduce(
        &mut repos,
        &id_alloc,
        &mut state,
        Msg::Internal(crate::msg::InternalMsg::RepoOpenedOk {
            repository_mode: gitcomet_core::domain::RepositoryMode::WorkingTree,
            head_commit: None,
            preferences: None,
            repo_id: valid,
            spec,
            repo: Arc::new(DummyRepo::new("/tmp/drop-valid")),
        }),
    );
    fail_drop_as_not_a_repository(&mut repos, &id_alloc, &mut state, invalid);

    assert_eq!(state.active_repo, Some(valid));
    assert!(
        state
            .repos
            .iter()
            .find(|repo| repo.id == valid)
            .is_some_and(|repo| !repo.is_provisional_external_drop_open())
    );
}

use super::*;
use crate::model::ConflictFile;
use crate::store::repository_runtime::RepositoryRuntimes;
use gitcomet_core::conflict_session::{ConflictPayload, ConflictResolverStrategy, ConflictSession};
use gitcomet_core::domain::{FileConflictKind, FileStatus, FileStatusKind, RepoStatus};
use gitcomet_core::services::ConflictSide;

/// Helper: set up a repo state with a conflicted status entry.
fn setup_repo_with_conflict(
    state: &mut AppState,
    repos: &mut RepositoryRuntimes,
    id_alloc: &AtomicU64,
    path: &str,
    conflict_kind: FileConflictKind,
) -> RepoId {
    reduce(
        repos,
        id_alloc,
        state,
        Msg::OpenRepo(PathBuf::from("/tmp/repo")),
    );
    let repo_id = RepoId(1);
    reduce(
        repos,
        id_alloc,
        state,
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

    // Inject a status with the conflict entry.
    let repo_state = state.repos.iter_mut().find(|r| r.id == repo_id).unwrap();
    repo_state.set_status(Loadable::Ready(Arc::new(RepoStatus {
        unstaged: std::sync::Arc::new(vec![FileStatus {
            path: PathBuf::from(path),
            kind: FileStatusKind::Conflicted,
            conflict: Some(conflict_kind),
            submodule: None,
        }]),
        staged: std::sync::Arc::new(vec![]),
    })));
    // Set the conflict file path (simulates LoadConflictFile dispatch).
    repo_state.set_conflict_file_path(Some(PathBuf::from(path)));

    repo_id
}

fn sample_marker_conflict_file(path: &str) -> ConflictFile {
    ConflictFile {
        base_bytes: Some(b"base\n".to_vec().into()),
        ours_bytes: Some(b"ours\n".to_vec().into()),
        theirs_bytes: Some(b"theirs\n".to_vec().into()),
        current_bytes: Some(
            b"a\n<<<<<<< ours\nours\n=======\ntheirs\n>>>>>>> theirs\nb\n"
                .to_vec()
                .into(),
        ),
        base: Some("base\n".to_string().into()),
        ours: Some("ours\n".to_string().into()),
        theirs: Some("theirs\n".to_string().into()),
        current: Some(
            "a\n<<<<<<< ours\nours\n=======\ntheirs\n>>>>>>> theirs\nb\n"
                .to_string()
                .into(),
        ),
        ..ConflictFile::empty(PathBuf::from(path))
    }
}

fn current_conflict_request(
    state: &AppState,
    repo_id: RepoId,
) -> crate::model::ConflictLoadRequestId {
    state
        .repos
        .iter()
        .find(|repo| repo.id == repo_id)
        .unwrap()
        .conflict_state
        .load_request()
}

fn begin_conflict_load(
    repos: &mut RepositoryRuntimes,
    id_alloc: &AtomicU64,
    state: &mut AppState,
    repo_id: RepoId,
    path: &str,
    mode: crate::model::ConflictFileLoadMode,
) -> Effect {
    let mut effects = reduce(
        repos,
        id_alloc,
        state,
        Msg::LoadConflictFile {
            repo_id,
            path: path.into(),
            mode,
        },
    );
    assert_eq!(effects.len(), 1);
    effects.remove(0)
}

fn complete_conflict_load(
    repos: &mut RepositoryRuntimes,
    id_alloc: &AtomicU64,
    state: &mut AppState,
    effect: &Effect,
    result: Result<Option<ConflictFile>>,
) {
    let Effect::LoadConflictFile {
        request,
        repo_id,
        path,
        ..
    } = effect
    else {
        panic!("expected conflict load");
    };
    reduce(
        repos,
        id_alloc,
        state,
        Msg::Internal(crate::msg::InternalMsg::ConflictFileLoaded {
            request: *request,
            repo_id: *repo_id,
            path: path.clone(),
            result: Box::new(result),
            conflict_session: None,
        }),
    );
}

/// A repository whose text conflict in `file.txt` is loaded.
fn setup_loaded_conflict(
    state: &mut AppState,
    repos: &mut RepositoryRuntimes,
    id_alloc: &AtomicU64,
) -> RepoId {
    let kind = FileConflictKind::BothModified;
    let repo_id = setup_repo_with_conflict(state, repos, id_alloc, "file.txt", kind);
    let mode = crate::model::ConflictFileLoadMode::Full;
    let load = begin_conflict_load(repos, id_alloc, state, repo_id, "file.txt", mode);
    let file = sample_marker_conflict_file("file.txt");
    complete_conflict_load(repos, id_alloc, state, &load, Ok(Some(file)));
    repo_id
}

#[test]
fn conflict_load_same_path_rejects_stale_error_after_success() {
    let mut repos = RepositoryRuntimes::default();
    let id_alloc = AtomicU64::new(1);
    let mut state = AppState::test_default();
    let repo_id = setup_repo_with_conflict(
        &mut state,
        &mut repos,
        &id_alloc,
        "file.txt",
        FileConflictKind::BothModified,
    );
    let old = begin_conflict_load(
        &mut repos,
        &id_alloc,
        &mut state,
        repo_id,
        "file.txt",
        crate::model::ConflictFileLoadMode::Full,
    );
    let fresh = begin_conflict_load(
        &mut repos,
        &id_alloc,
        &mut state,
        repo_id,
        "file.txt",
        crate::model::ConflictFileLoadMode::Full,
    );
    complete_conflict_load(
        &mut repos,
        &id_alloc,
        &mut state,
        &fresh,
        Ok(Some(sample_marker_conflict_file("file.txt"))),
    );
    let revision = state.repos[0].conflict_state.conflict_rev;
    complete_conflict_load(
        &mut repos,
        &id_alloc,
        &mut state,
        &old,
        Err(Error::new(ErrorKind::Backend("obsolete".into()))),
    );
    assert!(matches!(
        state.repos[0].conflict_state.conflict_file,
        Loadable::Ready(Some(_))
    ));
    assert_eq!(state.repos[0].conflict_state.conflict_rev, revision);
    assert!(state.repos[0].feedback.diagnostics.is_empty());
}

#[test]
fn conflict_load_return_to_path_rejects_stale_success() {
    let mut repos = RepositoryRuntimes::default();
    let id_alloc = AtomicU64::new(1);
    let mut state = AppState::test_default();
    let repo_id = setup_repo_with_conflict(
        &mut state,
        &mut repos,
        &id_alloc,
        "file.txt",
        FileConflictKind::BothModified,
    );
    let old = begin_conflict_load(
        &mut repos,
        &id_alloc,
        &mut state,
        repo_id,
        "file.txt",
        crate::model::ConflictFileLoadMode::Full,
    );
    begin_conflict_load(
        &mut repos,
        &id_alloc,
        &mut state,
        repo_id,
        "other.txt",
        crate::model::ConflictFileLoadMode::Full,
    );
    let fresh = begin_conflict_load(
        &mut repos,
        &id_alloc,
        &mut state,
        repo_id,
        "file.txt",
        crate::model::ConflictFileLoadMode::Full,
    );
    complete_conflict_load(
        &mut repos,
        &id_alloc,
        &mut state,
        &fresh,
        Ok(Some(sample_marker_conflict_file("file.txt"))),
    );
    let revision = state.repos[0].conflict_state.conflict_rev;
    complete_conflict_load(&mut repos, &id_alloc, &mut state, &old, Ok(None));
    assert!(matches!(
        state.repos[0].conflict_state.conflict_file,
        Loadable::Ready(Some(_))
    ));
    assert_eq!(state.repos[0].conflict_state.conflict_rev, revision);
}

#[test]
fn conflict_load_stale_current_only_cannot_replace_full_session() {
    let mut repos = RepositoryRuntimes::default();
    let id_alloc = AtomicU64::new(1);
    let mut state = AppState::test_default();
    let repo_id = setup_repo_with_conflict(
        &mut state,
        &mut repos,
        &id_alloc,
        "file.txt",
        FileConflictKind::BothModified,
    );
    let old = begin_conflict_load(
        &mut repos,
        &id_alloc,
        &mut state,
        repo_id,
        "file.txt",
        crate::model::ConflictFileLoadMode::CurrentOnly,
    );
    let fresh = begin_conflict_load(
        &mut repos,
        &id_alloc,
        &mut state,
        repo_id,
        "file.txt",
        crate::model::ConflictFileLoadMode::Full,
    );
    complete_conflict_load(
        &mut repos,
        &id_alloc,
        &mut state,
        &fresh,
        Ok(Some(sample_marker_conflict_file("file.txt"))),
    );
    let revision = state.repos[0].conflict_state.conflict_rev;
    let provisional = ConflictFile::from_loaded_stage_parts(
        PathBuf::from("file.txt"),
        (None, None),
        (None, None),
        (None, None),
        (
            None,
            Some("<<<<<<< ours\nours\n=======\ntheirs\n>>>>>>> theirs\n".into()),
        ),
    );
    complete_conflict_load(
        &mut repos,
        &id_alloc,
        &mut state,
        &old,
        Ok(Some(provisional)),
    );
    assert!(
        !state.repos[0]
            .conflict_state
            .conflict_session
            .as_ref()
            .unwrap()
            .base
            .is_absent()
    );
    assert_eq!(state.repos[0].conflict_state.conflict_rev, revision);
}

#[test]
fn conflict_file_loaded_plans_the_merge_of_a_text() {
    let mut repos: RepositoryRuntimes = Default::default();
    let id_alloc = AtomicU64::new(1);
    let mut state = AppState::test_default();

    let repo_id = setup_repo_with_conflict(
        &mut state,
        &mut repos,
        &id_alloc,
        "file.txt",
        FileConflictKind::BothModified,
    );

    let file = sample_marker_conflict_file("file.txt");
    let request = current_conflict_request(&state, repo_id);
    reduce(
        &mut repos,
        &id_alloc,
        &mut state,
        Msg::Internal(crate::msg::InternalMsg::ConflictFileLoaded {
            request,
            repo_id,
            path: PathBuf::from("file.txt"),
            result: Box::new(Ok(Some(file))),
            conflict_session: None,
        }),
    );

    let repo_state = state.repos.iter().find(|r| r.id == repo_id).unwrap();

    // ConflictSession should be populated.
    let session = repo_state
        .conflict_state
        .conflict_session
        .as_ref()
        .expect("conflict_session should be built");
    assert_eq!(session.path, PathBuf::from("file.txt"));
    assert_eq!(session.conflict_kind, FileConflictKind::BothModified);
    assert_eq!(session.strategy, ConflictResolverStrategy::FullTextResolver);
    let plan = session.merge_plan.as_ref().expect("merge plan");
    assert_eq!(plan.unresolved_count(), 1);
}

#[test]
fn conflict_file_loaded_builds_session_for_delete_conflict() {
    let mut repos: RepositoryRuntimes = Default::default();
    let id_alloc = AtomicU64::new(1);
    let mut state = AppState::test_default();

    let repo_id = setup_repo_with_conflict(
        &mut state,
        &mut repos,
        &id_alloc,
        "deleted.txt",
        FileConflictKind::DeletedByThem,
    );

    let file = ConflictFile {
        base_bytes: Some(b"original\n".to_vec().into()),
        ours_bytes: Some(b"modified\n".to_vec().into()),
        current_bytes: Some(b"modified\n".to_vec().into()),
        base: Some("original\n".to_string().into()),
        ours: Some("modified\n".to_string().into()),
        current: Some("modified\n".to_string().into()),
        ..ConflictFile::empty(PathBuf::from("deleted.txt"))
    };

    let request = current_conflict_request(&state, repo_id);
    reduce(
        &mut repos,
        &id_alloc,
        &mut state,
        Msg::Internal(crate::msg::InternalMsg::ConflictFileLoaded {
            request,
            repo_id,
            path: PathBuf::from("deleted.txt"),
            result: Box::new(Ok(Some(file))),
            conflict_session: None,
        }),
    );

    let repo_state = state.repos.iter().find(|r| r.id == repo_id).unwrap();
    let session = repo_state
        .conflict_state
        .conflict_session
        .as_ref()
        .expect("session should exist");
    assert_eq!(session.conflict_kind, FileConflictKind::DeletedByThem);
    assert_eq!(session.strategy, ConflictResolverStrategy::TwoWayKeepDelete);
    assert_eq!(session.base.as_text(), Some("original\n"));
    assert_eq!(session.ours.as_text(), Some("modified\n"));
    assert!(session.theirs.is_absent());
    assert!(session.merge_plan.is_none());
}

#[test]
fn conflict_file_loaded_builds_binary_session() {
    let mut repos: RepositoryRuntimes = Default::default();
    let id_alloc = AtomicU64::new(1);
    let mut state = AppState::test_default();

    let repo_id = setup_repo_with_conflict(
        &mut state,
        &mut repos,
        &id_alloc,
        "image.png",
        FileConflictKind::BothModified,
    );

    // Binary file: bytes present but text is None (non-UTF8).
    let file = ConflictFile {
        base_bytes: Some(vec![0x89, 0x50, 0x4E, 0x47].into()),
        ours_bytes: Some(vec![0x89, 0x50, 0x4E, 0x48].into()),
        theirs_bytes: Some(vec![0x89, 0x50, 0x4E, 0x49].into()),
        current_bytes: Some(vec![0x89, 0x50, 0x4E, 0x48].into()),
        ..ConflictFile::empty(PathBuf::from("image.png"))
    };

    let request = current_conflict_request(&state, repo_id);
    reduce(
        &mut repos,
        &id_alloc,
        &mut state,
        Msg::Internal(crate::msg::InternalMsg::ConflictFileLoaded {
            request,
            repo_id,
            path: PathBuf::from("image.png"),
            result: Box::new(Ok(Some(file))),
            conflict_session: None,
        }),
    );

    let repo_state = state.repos.iter().find(|r| r.id == repo_id).unwrap();
    let session = repo_state
        .conflict_state
        .conflict_session
        .as_ref()
        .expect("session should exist");
    assert_eq!(session.strategy, ConflictResolverStrategy::BinarySidePick);
    assert!(session.base.is_binary());
    assert!(session.ours.is_binary());
    assert!(session.theirs.is_binary());
    let current = session.current.as_ref().expect("the file's own bytes");
    assert_eq!(current.as_bytes(), Some(&[0x89, 0x50, 0x4E, 0x48][..]));
}

/// Without the stages, the markers in the file are all there is to show.
#[test]
fn a_text_conflict_without_stages_needs_the_text_of_the_file() {
    let mut repos: RepositoryRuntimes = Default::default();
    let id_alloc = AtomicU64::new(1);
    let mut state = AppState::test_default();
    let kind = FileConflictKind::BothModified;
    let repo_id = setup_repo_with_conflict(&mut state, &mut repos, &id_alloc, "file.txt", kind);
    let mode = crate::model::ConflictFileLoadMode::CurrentOnly;
    let markers = "<<<<<<< ours\nours\n=======\ntheirs\n>>>>>>> theirs\n";

    for current in [Some(markers), None] {
        let load =
            begin_conflict_load(&mut repos, &id_alloc, &mut state, repo_id, "file.txt", mode);
        let file = ConflictFile {
            current: current.map(Into::into),
            ..ConflictFile::empty(PathBuf::from("file.txt"))
        };
        complete_conflict_load(&mut repos, &id_alloc, &mut state, &load, Ok(Some(file)));

        let session = state.repos[0].conflict_state.conflict_session.as_deref();
        assert_eq!(session.and_then(ConflictSession::current_text), current);
        assert_eq!(session.is_some(), current.is_some());
        assert!(session.is_none_or(|session| session.merge_plan.is_none()));
    }
}

#[test]
fn conflict_file_loaded_clears_session_on_error() {
    let mut repos: RepositoryRuntimes = Default::default();
    let id_alloc = AtomicU64::new(1);
    let mut state = AppState::test_default();

    let repo_id = setup_repo_with_conflict(
        &mut state,
        &mut repos,
        &id_alloc,
        "file.txt",
        FileConflictKind::BothModified,
    );

    let request = current_conflict_request(&state, repo_id);
    reduce(
        &mut repos,
        &id_alloc,
        &mut state,
        Msg::Internal(crate::msg::InternalMsg::ConflictFileLoaded {
            request,
            repo_id,
            path: PathBuf::from("file.txt"),
            result: Box::new(Err(Error::new(ErrorKind::Backend("test error".into())))),
            conflict_session: None,
        }),
    );

    let repo_state = state.repos.iter().find(|r| r.id == repo_id).unwrap();
    assert!(repo_state.conflict_state.conflict_session.is_none());
}

#[test]
fn load_conflict_file_clears_previous_session() {
    let mut repos: RepositoryRuntimes = Default::default();
    let id_alloc = AtomicU64::new(1);
    let mut state = AppState::test_default();

    let repo_id = setup_repo_with_conflict(
        &mut state,
        &mut repos,
        &id_alloc,
        "file.txt",
        FileConflictKind::BothModified,
    );

    // First load — builds a session.
    let file = ConflictFile {
        ours_bytes: Some(b"ours\n".to_vec().into()),
        theirs_bytes: Some(b"theirs\n".to_vec().into()),
        current_bytes: Some(
            b"<<<<<<< ours\nours\n=======\ntheirs\n>>>>>>>\n"
                .to_vec()
                .into(),
        ),
        ours: Some("ours\n".to_string().into()),
        theirs: Some("theirs\n".to_string().into()),
        current: Some(
            "<<<<<<< ours\nours\n=======\ntheirs\n>>>>>>>\n"
                .to_string()
                .into(),
        ),
        ..ConflictFile::empty(PathBuf::from("file.txt"))
    };

    let request = current_conflict_request(&state, repo_id);
    reduce(
        &mut repos,
        &id_alloc,
        &mut state,
        Msg::Internal(crate::msg::InternalMsg::ConflictFileLoaded {
            request,
            repo_id,
            path: PathBuf::from("file.txt"),
            result: Box::new(Ok(Some(file))),
            conflict_session: None,
        }),
    );
    assert!(
        state
            .repos
            .iter()
            .find(|r| r.id == repo_id)
            .unwrap()
            .conflict_state
            .conflict_session
            .is_some()
    );

    // Now dispatch LoadConflictFile for a different file — session should be cleared.
    let effects = reduce(
        &mut repos,
        &id_alloc,
        &mut state,
        Msg::LoadConflictFile {
            repo_id,
            path: PathBuf::from("other.txt"),
            mode: crate::model::ConflictFileLoadMode::CurrentOnly,
        },
    );
    assert!(
        effects
            .iter()
            .any(|e| matches!(e, Effect::LoadConflictFile { .. }))
    );
    assert!(
        state
            .repos
            .iter()
            .find(|r| r.id == repo_id)
            .unwrap()
            .conflict_state
            .conflict_session
            .is_none()
    );
}

#[test]
fn status_loaded_clears_conflict_context_when_path_is_resolved() {
    let mut repos: RepositoryRuntimes = Default::default();
    let id_alloc = AtomicU64::new(1);
    let mut state = AppState::test_default();

    let repo_id = setup_repo_with_conflict(
        &mut state,
        &mut repos,
        &id_alloc,
        "file.txt",
        FileConflictKind::BothModified,
    );

    let request = current_conflict_request(&state, repo_id);
    reduce(
        &mut repos,
        &id_alloc,
        &mut state,
        Msg::Internal(crate::msg::InternalMsg::ConflictFileLoaded {
            request,
            repo_id,
            path: PathBuf::from("file.txt"),
            result: Box::new(Ok(Some(sample_marker_conflict_file("file.txt")))),
            conflict_session: None,
        }),
    );

    let before_rev = state
        .repos
        .iter()
        .find(|r| r.id == repo_id)
        .unwrap()
        .conflict_state
        .conflict_rev;

    reduce(
        &mut repos,
        &id_alloc,
        &mut state,
        Msg::Internal(crate::msg::InternalMsg::StatusLoaded {
            repo_id,
            result: Ok(RepoStatus {
                unstaged: std::sync::Arc::new(vec![]),
                staged: std::sync::Arc::new(vec![]),
            }),
        }),
    );

    let repo_state = state.repos.iter().find(|r| r.id == repo_id).unwrap();
    assert_eq!(repo_state.conflict_state.conflict_file_path, None);
    assert!(matches!(
        repo_state.conflict_state.conflict_file,
        Loadable::NotLoaded
    ));
    assert!(repo_state.conflict_state.conflict_session.is_none());
    assert!(repo_state.conflict_state.conflict_rev > before_rev);
}

#[test]
fn status_loaded_keeps_conflict_context_for_same_conflicted_path() {
    let mut repos: RepositoryRuntimes = Default::default();
    let id_alloc = AtomicU64::new(1);
    let mut state = AppState::test_default();

    let repo_id = setup_repo_with_conflict(
        &mut state,
        &mut repos,
        &id_alloc,
        "file.txt",
        FileConflictKind::BothModified,
    );

    let request = current_conflict_request(&state, repo_id);
    reduce(
        &mut repos,
        &id_alloc,
        &mut state,
        Msg::Internal(crate::msg::InternalMsg::ConflictFileLoaded {
            request,
            repo_id,
            path: PathBuf::from("file.txt"),
            result: Box::new(Ok(Some(sample_marker_conflict_file("file.txt")))),
            conflict_session: None,
        }),
    );

    let before_rev = state
        .repos
        .iter()
        .find(|r| r.id == repo_id)
        .unwrap()
        .conflict_state
        .conflict_rev;

    reduce(
        &mut repos,
        &id_alloc,
        &mut state,
        Msg::Internal(crate::msg::InternalMsg::StatusLoaded {
            repo_id,
            result: Ok(RepoStatus {
                unstaged: std::sync::Arc::new(vec![FileStatus {
                    path: PathBuf::from("file.txt"),
                    kind: FileStatusKind::Conflicted,
                    conflict: Some(FileConflictKind::BothModified),
                    submodule: None,
                }]),
                staged: std::sync::Arc::new(vec![]),
            }),
        }),
    );

    let repo_state = state.repos.iter().find(|r| r.id == repo_id).unwrap();
    assert_eq!(
        repo_state.conflict_state.conflict_file_path,
        Some(PathBuf::from("file.txt"))
    );
    assert!(matches!(
        repo_state.conflict_state.conflict_file,
        Loadable::Ready(Some(_))
    ));
    assert!(repo_state.conflict_state.conflict_session.is_some());
    assert_eq!(repo_state.conflict_state.conflict_rev, before_rev);
}

#[test]
fn conflict_file_loaded_prefers_backend_session_when_provided() {
    let mut repos: RepositoryRuntimes = Default::default();
    let id_alloc = AtomicU64::new(1);
    let mut state = AppState::test_default();

    let repo_id = setup_repo_with_conflict(
        &mut state,
        &mut repos,
        &id_alloc,
        "file.txt",
        FileConflictKind::BothModified,
    );

    let file = ConflictFile {
        base_bytes: Some(b"base\n".to_vec().into()),
        ours_bytes: Some(b"ours\n".to_vec().into()),
        theirs_bytes: Some(b"theirs\n".to_vec().into()),
        current_bytes: Some(
            b"<<<<<<< ours\nours\n=======\ntheirs\n>>>>>>> theirs\n"
                .to_vec()
                .into(),
        ),
        base: Some("base\n".to_string().into()),
        ours: Some("ours\n".to_string().into()),
        theirs: Some("theirs\n".to_string().into()),
        current: Some(
            "<<<<<<< ours\nours\n=======\ntheirs\n>>>>>>> theirs\n"
                .to_string()
                .into(),
        ),
        ..ConflictFile::empty(PathBuf::from("file.txt"))
    };
    let provided_session = ConflictSession::from_stage_inputs(
        PathBuf::from("file.txt"),
        FileConflictKind::BothDeleted,
        ConflictPayload::Absent,
        ConflictPayload::Absent,
        ConflictPayload::Absent,
    );

    let request = current_conflict_request(&state, repo_id);
    reduce(
        &mut repos,
        &id_alloc,
        &mut state,
        Msg::Internal(crate::msg::InternalMsg::ConflictFileLoaded {
            request,
            repo_id,
            path: PathBuf::from("file.txt"),
            result: Box::new(Ok(Some(file))),
            conflict_session: Some(Arc::new(provided_session.clone())),
        }),
    );

    let repo_state = state.repos.iter().find(|r| r.id == repo_id).unwrap();
    let session = repo_state
        .conflict_state
        .conflict_session
        .as_ref()
        .expect("session exists");
    assert_eq!(session.path, provided_session.path);
    assert_eq!(session.conflict_kind, provided_session.conflict_kind);
    assert_eq!(session.strategy, ConflictResolverStrategy::DecisionOnly);
}

#[test]
fn conflict_file_loaded_finds_no_conflict_in_identical_sides() {
    let mut repos: RepositoryRuntimes = Default::default();
    let id_alloc = AtomicU64::new(1);
    let mut state = AppState::test_default();

    let repo_id = setup_repo_with_conflict(
        &mut state,
        &mut repos,
        &id_alloc,
        "file.txt",
        FileConflictKind::BothModified,
    );

    let current = "\
<<<<<<< ours\n\
same content\n\
=======\n\
same content\n\
>>>>>>> theirs\n\
";
    let file = ConflictFile {
        base_bytes: Some(b"base\n".to_vec().into()),
        ours_bytes: Some(b"same content\n".to_vec().into()),
        theirs_bytes: Some(b"same content\n".to_vec().into()),
        current_bytes: Some(current.as_bytes().to_vec().into()),
        base: Some("base\n".to_string().into()),
        ours: Some("same content\n".to_string().into()),
        theirs: Some("same content\n".to_string().into()),
        current: Some(current.to_string().into()),
        ..ConflictFile::empty(PathBuf::from("file.txt"))
    };
    let request = current_conflict_request(&state, repo_id);
    reduce(
        &mut repos,
        &id_alloc,
        &mut state,
        Msg::Internal(crate::msg::InternalMsg::ConflictFileLoaded {
            request,
            repo_id,
            path: PathBuf::from("file.txt"),
            result: Box::new(Ok(Some(file))),
            conflict_session: None,
        }),
    );

    let repo_state = state.repos.iter().find(|r| r.id == repo_id).unwrap();
    let session = repo_state
        .conflict_state
        .conflict_session
        .as_ref()
        .expect("session exists");
    let plan = session.merge_plan.as_ref().expect("merge plan");
    assert_eq!(plan.unresolved_count(), 0);
}

#[test]
fn repo_command_finished_launch_mergetool_clears_conflict_context() {
    let mut repos: RepositoryRuntimes = Default::default();
    let id_alloc = AtomicU64::new(1);
    let mut state = AppState::test_default();

    let repo_id = setup_repo_with_conflict(
        &mut state,
        &mut repos,
        &id_alloc,
        "file.txt",
        FileConflictKind::BothModified,
    );

    let request = current_conflict_request(&state, repo_id);
    reduce(
        &mut repos,
        &id_alloc,
        &mut state,
        Msg::Internal(crate::msg::InternalMsg::ConflictFileLoaded {
            request,
            repo_id,
            path: PathBuf::from("file.txt"),
            result: Box::new(Ok(Some(sample_marker_conflict_file("file.txt")))),
            conflict_session: None,
        }),
    );

    let before_rev = state
        .repos
        .iter()
        .find(|r| r.id == repo_id)
        .unwrap()
        .conflict_state
        .conflict_rev;

    reduce(
        &mut repos,
        &id_alloc,
        &mut state,
        Msg::Internal(crate::msg::InternalMsg::RepoCommandFinished {
            repo_id,
            command: RepoCommandKind::LaunchMergetool {
                merge: crate::msg::MergetoolRequest {
                    path: PathBuf::from("file.txt"),
                    command: None,
                },
            },
            result: Ok(CommandOutput::empty_success("mergetool (dummy)")),
        }),
    );

    let repo_state = state.repos.iter().find(|r| r.id == repo_id).unwrap();
    assert_eq!(repo_state.conflict_state.conflict_file_path, None);
    assert!(matches!(
        repo_state.conflict_state.conflict_file,
        Loadable::NotLoaded
    ));
    assert!(repo_state.conflict_state.conflict_session.is_none());
    assert!(repo_state.conflict_state.conflict_rev > before_rev);
}

#[test]
fn repo_command_finished_checkout_conflict_side_clears_binary_conflict_context() {
    let mut repos: RepositoryRuntimes = Default::default();
    let id_alloc = AtomicU64::new(1);
    let mut state = AppState::test_default();

    let repo_id = setup_repo_with_conflict(
        &mut state,
        &mut repos,
        &id_alloc,
        "image.png",
        FileConflictKind::BothModified,
    );

    let file = ConflictFile {
        base_bytes: Some(vec![0x89, 0x50, 0x4E, 0x47].into()),
        ours_bytes: Some(vec![0x89, 0x50, 0x4E, 0x48].into()),
        theirs_bytes: Some(vec![0x89, 0x50, 0x4E, 0x49].into()),
        current_bytes: Some(vec![0x89, 0x50, 0x4E, 0x48].into()),
        ..ConflictFile::empty(PathBuf::from("image.png"))
    };
    let request = current_conflict_request(&state, repo_id);
    reduce(
        &mut repos,
        &id_alloc,
        &mut state,
        Msg::Internal(crate::msg::InternalMsg::ConflictFileLoaded {
            request,
            repo_id,
            path: PathBuf::from("image.png"),
            result: Box::new(Ok(Some(file))),
            conflict_session: None,
        }),
    );

    let before_rev = state
        .repos
        .iter()
        .find(|r| r.id == repo_id)
        .unwrap()
        .conflict_state
        .conflict_rev;

    reduce(
        &mut repos,
        &id_alloc,
        &mut state,
        Msg::Internal(crate::msg::InternalMsg::RepoCommandFinished {
            repo_id,
            command: RepoCommandKind::CheckoutConflict {
                path: PathBuf::from("image.png"),
                side: ConflictSide::Theirs,
            },
            result: Ok(CommandOutput::empty_success(
                "git checkout --theirs -- image.png",
            )),
        }),
    );

    let repo_state = state.repos.iter().find(|r| r.id == repo_id).unwrap();
    assert_eq!(repo_state.conflict_state.conflict_file_path, None);
    assert!(matches!(
        repo_state.conflict_state.conflict_file,
        Loadable::NotLoaded
    ));
    assert!(repo_state.conflict_state.conflict_session.is_none());
    assert!(repo_state.conflict_state.conflict_rev > before_rev);
}

#[test]
fn repo_command_finished_checkout_conflict_base_clears_binary_conflict_context() {
    let mut repos: RepositoryRuntimes = Default::default();
    let id_alloc = AtomicU64::new(1);
    let mut state = AppState::test_default();

    let repo_id = setup_repo_with_conflict(
        &mut state,
        &mut repos,
        &id_alloc,
        "image.png",
        FileConflictKind::BothModified,
    );

    let file = ConflictFile {
        base_bytes: Some(vec![0x89, 0x50, 0x4E, 0x47].into()),
        ours_bytes: Some(vec![0x89, 0x50, 0x4E, 0x48].into()),
        theirs_bytes: Some(vec![0x89, 0x50, 0x4E, 0x49].into()),
        current_bytes: Some(vec![0x89, 0x50, 0x4E, 0x48].into()),
        ..ConflictFile::empty(PathBuf::from("image.png"))
    };
    let request = current_conflict_request(&state, repo_id);
    reduce(
        &mut repos,
        &id_alloc,
        &mut state,
        Msg::Internal(crate::msg::InternalMsg::ConflictFileLoaded {
            request,
            repo_id,
            path: PathBuf::from("image.png"),
            result: Box::new(Ok(Some(file))),
            conflict_session: None,
        }),
    );

    let before_rev = state
        .repos
        .iter()
        .find(|r| r.id == repo_id)
        .unwrap()
        .conflict_state
        .conflict_rev;

    reduce(
        &mut repos,
        &id_alloc,
        &mut state,
        Msg::Internal(crate::msg::InternalMsg::RepoCommandFinished {
            repo_id,
            command: RepoCommandKind::CheckoutConflictBase {
                path: PathBuf::from("image.png"),
            },
            result: Ok(CommandOutput::empty_success(
                "git checkout :1:image.png -- image.png",
            )),
        }),
    );

    let repo_state = state.repos.iter().find(|r| r.id == repo_id).unwrap();
    assert_eq!(repo_state.conflict_state.conflict_file_path, None);
    assert!(matches!(
        repo_state.conflict_state.conflict_file,
        Loadable::NotLoaded
    ));
    assert!(repo_state.conflict_state.conflict_session.is_none());
    assert!(repo_state.conflict_state.conflict_rev > before_rev);
}

#[test]
fn a_command_that_is_not_about_the_whole_file_leaves_the_conflict_loaded() {
    let mut repos: RepositoryRuntimes = Default::default();
    let id_alloc = AtomicU64::new(1);
    let mut state = AppState::test_default();
    let repo_id = setup_loaded_conflict(&mut state, &mut repos, &id_alloc);
    let mut take_base = |state: &mut AppState, path: &str| {
        let command = RepoCommandKind::CheckoutConflictBase { path: path.into() };
        let result = Ok(CommandOutput::empty_success("git checkout :1:file"));
        reduce(
            &mut repos,
            &id_alloc,
            state,
            Msg::Internal(crate::msg::InternalMsg::RepoCommandFinished {
                repo_id,
                command,
                result,
            }),
        );
    };
    let is_loaded = |state: &AppState| {
        let conflict = &state.repos[0].conflict_state;
        conflict.conflict_file.ready().is_some() && conflict.conflict_session.is_some()
    };

    // The status says when the file of a merge has no conflict any more.
    let revision = state.repos[0].conflict_state.conflict_rev;
    take_base(&mut state, "file.txt");
    assert!(is_loaded(&state), "a text conflict");
    let session = state.repos[0].conflict_state.conflict_session.as_mut();
    Arc::make_mut(session.unwrap()).strategy = ConflictResolverStrategy::BinarySidePick;
    take_base(&mut state, "other.txt");
    assert!(is_loaded(&state), "another file");
    assert_eq!(state.repos[0].conflict_state.conflict_rev, revision);

    take_base(&mut state, "file.txt");
    assert!(
        !is_loaded(&state),
        "a file that can only be taken as a whole"
    );
}

#[test]
fn confirmed_discard_reloads_only_the_named_opening() {
    use crate::model::ConflictFileLoadMode;
    use gitcomet_core::filesystem::OperationId;
    let mut repos = RepositoryRuntimes::default();
    let ids = AtomicU64::new(1);
    let mut state = AppState::test_default();
    let repo_id = setup_loaded_conflict(&mut state, &mut repos, &ids);
    let repo = &state.repos[0];
    let lifetime = repo.lifetime();
    let file = repo.conflict_state.conflict_file.ready().unwrap().clone();
    let id = OperationId::allocate();
    for (path, stale) in [
        ("other.txt", lifetime),
        ("file.txt", lifetime.wrapping_add(1)),
    ] {
        assert!(
            reduce(
                &mut repos,
                &ids,
                &mut state,
                Msg::LoadConflictFile {
                    repo_id,
                    path: path.into(),
                    mode: ConflictFileLoadMode::ReloadFromDisk {
                        lifetime: stale,
                        id
                    }
                }
            )
            .is_empty()
        );
        assert!(state.repos[0].conflict_state.confirmed_reload().is_none());
    }
    let effect = begin_conflict_load(
        &mut repos,
        &ids,
        &mut state,
        repo_id,
        "file.txt",
        ConflictFileLoadMode::ReloadFromDisk { lifetime, id },
    );
    assert!(matches!(
        effect,
        Effect::LoadConflictFile {
            mode: ConflictFileLoadMode::Full,
            ..
        }
    ));
    complete_conflict_load(&mut repos, &ids, &mut state, &effect, Ok(file));
    let conflict = &state.repos[0].conflict_state;
    assert_eq!(conflict.confirmed_reload(), Some(id));
    assert!(conflict.conflict_session.is_some());
    begin_conflict_load(
        &mut repos,
        &ids,
        &mut state,
        repo_id,
        "file.txt",
        ConflictFileLoadMode::Full,
    );
    assert!(state.repos[0].conflict_state.confirmed_reload().is_none());
}

#[test]
fn confirmed_reload_after_staging_requires_the_same_opening_and_unstaged_target() {
    use crate::model::ConflictFileLoadMode;
    use gitcomet_core::domain::{DiffArea, DiffTarget};
    use gitcomet_core::filesystem::OperationId;

    let mut repos = RepositoryRuntimes::default();
    let ids = AtomicU64::new(1);
    let mut state = AppState::test_default();
    let repo_id = setup_loaded_conflict(&mut state, &mut repos, &ids);
    let refresh = || {
        Msg::Internal(crate::msg::InternalMsg::WorktreeStatusLoaded {
            repo_id,
            result: Ok(Vec::new()),
        })
    };
    reduce(&mut repos, &ids, &mut state, refresh());
    assert!(state.repos[0].conflict_state.conflict_file_path.is_none());
    let lifetime = state.repos[0].lifetime();
    let id = OperationId::allocate();
    for (name, area, opening) in [
        ("file.txt", DiffArea::Staged, lifetime),
        ("other.txt", DiffArea::Unstaged, lifetime),
        ("file.txt", DiffArea::Unstaged, lifetime.wrapping_add(1)),
    ] {
        state.repos[0].diff_state.diff_target = Some(DiffTarget::working_tree(name.into(), area));
        let effects = reduce(
            &mut repos,
            &ids,
            &mut state,
            Msg::LoadConflictFile {
                repo_id,
                path: "file.txt".into(),
                mode: ConflictFileLoadMode::ReloadFromDisk {
                    lifetime: opening,
                    id,
                },
            },
        );
        assert!(effects.is_empty());
        assert!(state.repos[0].conflict_state.conflict_file_path.is_none());
    }
    state.repos[0].diff_state.diff_target = Some(DiffTarget::working_tree(
        "file.txt".into(),
        DiffArea::Unstaged,
    ));
    let effect = begin_conflict_load(
        &mut repos,
        &ids,
        &mut state,
        repo_id,
        "file.txt",
        ConflictFileLoadMode::ReloadFromDisk { lifetime, id },
    );
    reduce(&mut repos, &ids, &mut state, refresh());
    complete_conflict_load(
        &mut repos,
        &ids,
        &mut state,
        &effect,
        Ok(Some(ConflictFile::empty(PathBuf::from("file.txt")))),
    );
    let conflict = &state.repos[0].conflict_state;
    assert_eq!(conflict.confirmed_reload(), Some(id));
    assert!(conflict.conflict_file_path.is_none());
    assert!(conflict.conflict_session.is_none());
}

#[test]
fn confirmed_reload_does_not_replace_a_draft_with_an_unverifiable_file() {
    let mut repos = RepositoryRuntimes::default();
    let ids = AtomicU64::new(1);
    let mut state = AppState::test_default();
    let repo_id = setup_loaded_conflict(&mut state, &mut repos, &ids);
    let repo = &state.repos[0];
    let lifetime = repo.lifetime();
    let mut file = repo
        .conflict_state
        .conflict_file
        .ready()
        .unwrap()
        .clone()
        .unwrap();
    file.disk_version = Err("File was replaced while reading".into());
    let effect = begin_conflict_load(
        &mut repos,
        &ids,
        &mut state,
        repo_id,
        "file.txt",
        crate::model::ConflictFileLoadMode::ReloadFromDisk {
            lifetime,
            id: gitcomet_core::filesystem::OperationId::allocate(),
        },
    );
    complete_conflict_load(&mut repos, &ids, &mut state, &effect, Ok(Some(file)));
    let conflict = &state.repos[0].conflict_state;
    assert!(
        matches!(&conflict.conflict_file, Loadable::Error(error) if error.contains("replaced"))
    );
    assert!(conflict.conflict_session.is_none());
}

#[test]
fn watcher_refreshes_keep_a_pending_or_matching_confirmed_reload_only() {
    use crate::model::ConflictFileLoadMode;
    use crate::msg::RepoExternalChange;
    use gitcomet_core::domain::{DiffArea, DiffTarget};
    use gitcomet_core::filesystem::{DiskVersion, OperationId};

    for order in [
        "during",
        "after",
        "other version",
        "after failure",
        "still unreadable",
    ] {
        let mut repos = RepositoryRuntimes::default();
        let ids = AtomicU64::new(1);
        let mut state = AppState::test_default();
        let repo_id = setup_loaded_conflict(&mut state, &mut repos, &ids);
        let repo = &mut state.repos[0];
        let lifetime = repo.lifetime();
        repo.diff_state.diff_target = Some(DiffTarget::working_tree(
            "file.txt".into(),
            DiffArea::Unstaged,
        ));
        let mut file = repo
            .conflict_state
            .conflict_file
            .ready()
            .unwrap()
            .clone()
            .unwrap();
        let id = OperationId::allocate();
        let explicit = begin_conflict_load(
            &mut repos,
            &ids,
            &mut state,
            repo_id,
            "file.txt",
            ConflictFileLoadMode::ReloadFromDisk { lifetime, id },
        );
        if order != "during" {
            let mut first = file.clone();
            if matches!(order, "after failure" | "still unreadable") {
                first.disk_version = Err("failed read".into());
            }
            complete_conflict_load(&mut repos, &ids, &mut state, &explicit, Ok(Some(first)));
        }
        let effects = reduce(
            &mut repos,
            &ids,
            &mut state,
            Msg::RepoExternallyChanged {
                repo_id,
                change: RepoExternalChange::worktree(),
            },
        );
        let request = effects
            .iter()
            .find_map(|effect| match effect {
                Effect::LoadSelectedConflictFile { request, .. } => Some(*request),
                _ => None,
            })
            .expect("reload selected conflict");
        if order == "during" {
            complete_conflict_load(&mut repos, &ids, &mut state, &explicit, Ok(None));
        }
        if order == "other version" {
            let path = tempfile::NamedTempFile::new().unwrap();
            file.disk_version = Ok(Some(DiskVersion::read_file(path.path(), 128).unwrap()));
        }
        if order == "still unreadable" {
            file.disk_version = Err("failed read".into());
        }
        reduce(
            &mut repos,
            &ids,
            &mut state,
            Msg::Internal(crate::msg::InternalMsg::ConflictFileLoaded {
                request,
                repo_id,
                path: "file.txt".into(),
                result: Box::new(Ok(Some(file))),
                conflict_session: None,
            }),
        );
        let conflict = &state.repos[0].conflict_state;
        let expected = matches!(order, "during" | "after" | "still unreadable").then_some(id);
        assert_eq!(conflict.confirmed_reload(), expected, "{order}");
        if order == "still unreadable" {
            assert!(matches!(conflict.conflict_file, Loadable::Error(_)));
        }
    }
}

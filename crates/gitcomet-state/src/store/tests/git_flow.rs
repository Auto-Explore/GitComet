use crate::model::{AppState, Loadable, RepoId, RepoState};
use crate::msg::{
    ChangedPaths, Effect, GitFlowEffect, GitFlowInternalMsg, InternalMsg, Msg, RepoExternalChange,
};
use crate::store::reduce;
use crate::store::repository_runtime::RepositoryRuntimes;
use gitcomet_core::domain::RepoSpec;
use gitcomet_core::error::{Error, ErrorKind};
use gitcomet_core::git_flow::inputs::{ConfigEntry, GitFlowInputs};
use gitcomet_core::git_flow::snapshot::GitFlowSnapshot;
use std::path::PathBuf;
use std::sync::atomic::AtomicU64;

const REPO: RepoId = RepoId(1);

fn open_state() -> AppState {
    let mut state = AppState::test_default();
    state.repos.push(RepoState::new_opening(
        REPO,
        RepoSpec {
            workdir: "/tmp/repo".into(),
        },
    ));
    state.repos[0].set_open(Loadable::Ready(()));
    state.repos[0].set_head_branch(Loadable::Ready("main".into()));
    state.active_repo = Some(REPO);
    state
}

fn loads(effects: &[Effect]) -> usize {
    effects
        .iter()
        .filter(|effect| {
            matches!(
                effect,
                Effect::GitFlow(GitFlowEffect::Load { repo_id: REPO })
            )
        })
        .count()
}

fn loaded(result: Result<GitFlowSnapshot, Error>) -> Msg {
    Msg::Internal(InternalMsg::GitFlow(GitFlowInternalMsg::Loaded {
        repo_id: REPO,
        result,
    }))
}

fn avh_snapshot() -> GitFlowSnapshot {
    GitFlowSnapshot::from_inputs(&GitFlowInputs {
        config: vec![ConfigEntry::new("gitflow.branch.master", Some("main"))],
        ..GitFlowInputs::default()
    })
}

fn worktree_paths(paths: &[&str]) -> RepoExternalChange {
    RepoExternalChange {
        paths: ChangedPaths::known(paths.iter().map(PathBuf::from).collect()),
        ..RepoExternalChange::worktree()
    }
}

#[test]
fn external_changes_to_config_state_or_the_shared_file_reload_git_flow() {
    let cases = [
        (
            "config",
            RepoExternalChange {
                verification_context: true,
                ..Default::default()
            },
            1,
        ),
        ("git directory", RepoExternalChange::GitState, 1),
        (
            "shared file",
            worktree_paths(&[".gitflow", "src/lib.rs"]),
            1,
        ),
        ("unattributed worktree", RepoExternalChange::Worktree, 1),
        (
            "other worktree files",
            worktree_paths(&["src/lib.rs", "sub/.gitflow"]),
            0,
        ),
        ("index", RepoExternalChange::Index, 0),
    ];
    for (name, change, expected) in cases {
        let mut state = open_state();
        let mut repos = RepositoryRuntimes::default();
        let ids = AtomicU64::new(2);
        let changed = || Msg::RepoExternallyChanged {
            repo_id: REPO,
            change: change.clone(),
        };
        assert_eq!(
            loads(&reduce(&mut repos, &ids, &mut state, changed())),
            expected,
            "{name}"
        );
        if expected == 0 {
            continue;
        }
        assert_eq!(
            loads(&reduce(&mut repos, &ids, &mut state, changed())),
            0,
            "{name}: coalesced while loading"
        );
        let finished = reduce(&mut repos, &ids, &mut state, loaded(Ok(avh_snapshot())));
        assert_eq!(loads(&finished), 1, "{name}: the queued change replays");
        let finished = reduce(&mut repos, &ids, &mut state, loaded(Ok(avh_snapshot())));
        assert_eq!(loads(&finished), 0, "{name}: nothing left queued");
    }
}

#[test]
fn reload_and_open_request_git_flow() {
    let mut state = open_state();
    let mut repos = RepositoryRuntimes::default();
    let ids = AtomicU64::new(2);
    let effects = reduce(
        &mut repos,
        &ids,
        &mut state,
        Msg::ReloadRepo { repo_id: REPO },
    );
    assert_eq!(loads(&effects), 1);

    let mut state = open_state();
    let spec = state.repos[0].spec.clone();
    let effects = reduce(
        &mut repos,
        &ids,
        &mut state,
        Msg::Internal(InternalMsg::RepoOpenedOk {
            repository_mode: gitcomet_core::domain::RepositoryMode::WorkingTree,
            head_commit: None,
            preferences: None,
            repo_id: REPO,
            spec,
            repo: std::sync::Arc::new(gitcomet_core::test_support::UnconfiguredRepository::new(
                "/tmp/repo",
            )),
        }),
    );
    assert_eq!(loads(&effects), 1);
}

#[test]
fn a_loaded_snapshot_is_kept_through_later_failures() {
    let mut state = open_state();
    let mut repos = RepositoryRuntimes::default();
    let ids = AtomicU64::new(2);
    reduce(
        &mut repos,
        &ids,
        &mut state,
        Msg::ReloadRepo { repo_id: REPO },
    );
    let rev = state.repos[0].git_flow_rev;

    reduce(&mut repos, &ids, &mut state, loaded(Ok(avh_snapshot())));
    let repo = &state.repos[0];
    assert_eq!(repo.git_flow_rev, rev + 1);
    let Loadable::Ready(snapshot) = &repo.git_flow else {
        panic!("expected a snapshot, got {:?}", repo.git_flow);
    };
    assert!(snapshot.config.is_some());

    for error in [
        ErrorKind::Cancelled,
        ErrorKind::Backend("config locked".into()),
    ] {
        reduce(&mut repos, &ids, &mut state, loaded(Err(Error::new(error))));
        assert_eq!(state.repos[0].git_flow_rev, rev + 1);
        assert!(matches!(state.repos[0].git_flow, Loadable::Ready(_)));
    }
}

#[test]
fn a_first_load_failure_is_recorded_without_a_banner() {
    let mut state = open_state();
    let mut repos = RepositoryRuntimes::default();
    let ids = AtomicU64::new(2);
    reduce(
        &mut repos,
        &ids,
        &mut state,
        loaded(Err(Error::new(ErrorKind::Backend("config locked".into())))),
    );
    let repo = &state.repos[0];
    assert!(
        matches!(&repo.git_flow, Loadable::Error(message) if message.contains("config locked"))
    );
    assert_eq!(repo.feedback.last_error, None);
}

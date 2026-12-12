use crate::model::{AppState, Loadable, RepoId, RepoState};
use crate::msg::{
    ChangedPaths, Effect, GitFlowCommandKind, GitFlowEffect, GitFlowInternalMsg, GitFlowMsg,
    GitFlowRun, InternalMsg, Msg, RepoCommandEffect, RepoCommandKind, RepoExternalChange,
};
use crate::store::executor::TaskExecutor;
use crate::store::reduce;
use crate::store::repository_runtime::RepositoryRuntimes;
use crate::store::tests::effects::schedule_effect_with_state_for_test;
use gitcomet_core::domain::{RepoSpec, RepositoryRequirement};
use gitcomet_core::error::{Error, ErrorKind};
use gitcomet_core::git_flow::config::FlowConfig;
use gitcomet_core::git_flow::inputs::{ConfigEntry, GitFlowInputs};
use gitcomet_core::git_flow::settings::FlowPreset;
use gitcomet_core::git_flow::snapshot::GitFlowSnapshot;
use gitcomet_core::services::{CommandOutput, GitBackend};
use gitcomet_core::test_support::git_fixture::git_command;
use std::path::{Path, PathBuf};
use std::sync::Arc;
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

fn save_settings(config: FlowConfig) -> Msg {
    Msg::GitFlow(GitFlowMsg::SaveSettings {
        repo_id: REPO,
        config,
    })
}

fn save_settings_kind(config: FlowConfig) -> RepoCommandKind {
    RepoCommandKind::GitFlow(GitFlowCommandKind::SaveSettings { config })
}

#[test]
fn save_settings_runs_one_command_without_clearing_head_caches() {
    let mut state = open_state();
    state.repos[0]
        .head_gitlink_paths
        .insert(PathBuf::from("vendor/lib"));
    let mut repos = RepositoryRuntimes::default();
    let ids = AtomicU64::new(2);
    let config = FlowPreset::Classic.config("main");

    let message = save_settings(config.clone());
    assert!(message.class().requires_git);
    assert_eq!(
        message.repository_requirement(),
        Some((REPO, RepositoryRequirement::WorkingTree))
    );
    let effects = reduce(&mut repos, &ids, &mut state, message);

    assert!(
        matches!(
            effects.as_slice(),
            [Effect::RepoCommand(RepoCommandEffect::GitFlow(GitFlowRun {
                repo_id: REPO,
                command: GitFlowCommandKind::SaveSettings { config: sent },
                auth: None,
            }))] if *sent == config
        ),
        "{effects:?}"
    );
    let repo = &state.repos[0];
    assert_eq!(repo.local_actions_in_flight, 1);
    assert_eq!(repo.head_gitlink_paths.len(), 1);
}

#[test]
fn a_finished_git_flow_command_releases_its_count_and_reloads_the_snapshot() {
    for result in [
        Ok(CommandOutput::empty_success("git flow init")),
        Err(Error::new(ErrorKind::Backend("config locked".into()))),
    ] {
        let succeeded = result.is_ok();
        let mut state = open_state();
        let mut repos = RepositoryRuntimes::default();
        let ids = AtomicU64::new(2);
        let config = FlowPreset::GitHubFlow.config("main");
        reduce(&mut repos, &ids, &mut state, save_settings(config.clone()));

        let effects = reduce(
            &mut repos,
            &ids,
            &mut state,
            Msg::Internal(save_settings_kind(config).finished(REPO, result)),
        );

        let repo = &state.repos[0];
        assert_eq!(repo.local_actions_in_flight, 0);
        assert_eq!(loads(&effects), 1, "succeeded: {succeeded}");
        let entry = repo.feedback.command_log.last().expect("logged");
        if succeeded {
            assert_eq!(entry.summary, "Git Flow settings: Saved");
        } else {
            assert!(
                entry.summary.contains("Git Flow settings"),
                "{}",
                entry.summary
            );
        }
    }
}

fn git(repo: &Path, args: &[&str]) -> String {
    let output = git_command().current_dir(repo).args(args).output().unwrap();
    assert!(output.status.success(), "git {args:?}: {output:?}");
    String::from_utf8(output.stdout)
        .unwrap()
        .trim_end()
        .to_owned()
}

#[test]
fn the_save_settings_command_writes_the_settings_through_the_backend() {
    let dir = tempfile::tempdir().unwrap();
    let workdir = dir.path();
    git(workdir, &["init", "-q", "-b", "main"]);
    git(
        workdir,
        &[
            "-c",
            "user.name=Test",
            "-c",
            "user.email=test@example.com",
            "commit",
            "-q",
            "--allow-empty",
            "-m",
            "init",
        ],
    );
    let backend: Arc<dyn GitBackend> = Arc::new(gitcomet_git_gix::GixBackend);
    let handle = backend.open(workdir).unwrap();
    let mut state = open_state();
    state.repos[0].set_spec(handle.spec().clone());
    let mut repos = RepositoryRuntimes::default();
    repos.attach_repository_for_test(REPO, handle);
    let executor = TaskExecutor::new(1);
    let (sender, receiver) = std::sync::mpsc::channel();

    schedule_effect_with_state_for_test(
        &executor,
        &executor,
        &backend,
        &mut repos,
        state,
        sender,
        Effect::RepoCommand(RepoCommandEffect::GitFlow(GitFlowRun {
            repo_id: REPO,
            command: GitFlowCommandKind::SaveSettings {
                config: FlowPreset::Classic.config("main"),
            },
            auth: None,
        })),
    );
    executor.join();

    let result = receiver
        .try_iter()
        .find_map(|message| match message {
            Msg::Internal(InternalMsg::GitOperationFinished { message, .. }) => match *message {
                InternalMsg::RepoCommandFinished { result, .. } => Some(result),
                _ => None,
            },
            _ => None,
        })
        .expect("the command finished");
    result.unwrap();
    assert_eq!(
        git(workdir, &["config", "gitflow.branch.develop.parent"]),
        "main"
    );
    assert_eq!(
        git(workdir, &["rev-parse", "develop"]),
        git(workdir, &["rev-parse", "main"])
    );
}

/// `git config --get`, `None` when the key is unset.
fn config_value(repo: &Path, key: &str) -> Option<String> {
    let output = git_command()
        .current_dir(repo)
        .args(["config", "--get", key])
        .output()
        .unwrap();
    output
        .status
        .success()
        .then(|| String::from_utf8_lossy(&output.stdout).trim().to_owned())
}

#[test]
fn rename_and_delete_branch_move_and_clear_git_flow_keys() {
    let dir = tempfile::tempdir().unwrap();
    let workdir = dir.path();
    git(workdir, &["init", "-q", "-b", "main"]);
    git(
        workdir,
        &[
            "-c",
            "user.name=Test",
            "-c",
            "user.email=test@example.com",
            "commit",
            "-q",
            "--allow-empty",
            "-m",
            "init",
        ],
    );
    for branch in [
        "feature/x",
        "feature/y",
        "feature/w",
        "feature/v",
        "feature/t",
    ] {
        git(workdir, &["branch", branch]);
        git(
            workdir,
            &["config", &format!("gitflow.branch.{branch}.base"), "main"],
        );
        git(
            workdir,
            &[
                "config",
                &format!("gitflow.worktree.{branch}.managed"),
                "true",
            ],
        );
    }
    let backend: Arc<dyn GitBackend> = Arc::new(gitcomet_git_gix::GixBackend);
    let handle = backend.open(workdir).unwrap();
    let mut state = open_state();
    state.repos[0].set_spec(handle.spec().clone());
    let mut repos = RepositoryRuntimes::default();
    repos.attach_repository_for_test(REPO, handle);
    let (sender, _receiver) = std::sync::mpsc::channel();

    for effect in [
        Effect::RenameBranch {
            repo_id: REPO,
            old_name: "feature/x".to_owned(),
            new_name: "feature/z".to_owned(),
            force: false,
        },
        Effect::DeleteBranch {
            repo_id: REPO,
            name: "feature/y".to_owned(),
            force: false,
        },
        Effect::DeleteBranches {
            repo_id: REPO,
            names: vec!["feature/w".to_owned()],
            force: true,
        },
        Effect::RenameBranch {
            repo_id: REPO,
            old_name: "feature/v".to_owned(),
            new_name: "feature/u".to_owned(),
            force: true,
        },
        Effect::DeleteBranch {
            repo_id: REPO,
            name: "feature/t".to_owned(),
            force: true,
        },
    ] {
        let executor = TaskExecutor::new(1);
        schedule_effect_with_state_for_test(
            &executor,
            &executor,
            &backend,
            &mut repos,
            state.clone(),
            sender.clone(),
            effect,
        );
        executor.join();
    }

    let key = |name: &str| config_value(workdir, &format!("gitflow.{name}"));
    for renamed in ["feature/z", "feature/u"] {
        assert_eq!(
            key(&format!("branch.{renamed}.base")).as_deref(),
            Some("main")
        );
        assert_eq!(
            key(&format!("worktree.{renamed}.managed")).as_deref(),
            Some("true")
        );
    }
    for gone in [
        "feature/x",
        "feature/y",
        "feature/w",
        "feature/v",
        "feature/t",
    ] {
        assert_eq!(key(&format!("branch.{gone}.base")), None, "{gone}");
        assert_eq!(key(&format!("worktree.{gone}.managed")), None, "{gone}");
    }
}

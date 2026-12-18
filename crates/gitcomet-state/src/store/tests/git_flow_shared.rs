//! The `.gitflow` messages: using the team's settings, saving to the file,
//! and the automatic copy as the repository opens.

use crate::model::{AppState, Loadable, RepoId, RepoState};
use crate::msg::{
    Effect, GitFlowCommandKind, GitFlowInternalMsg, GitFlowMsg, GitFlowRun, InternalMsg, Msg,
    RepoCommandEffect, RepoCommandKind,
};
use crate::store::executor::TaskExecutor;
use crate::store::reduce;
use crate::store::repository_runtime::RepositoryRuntimes;
use crate::store::tests::effects::schedule_effect_with_state_for_test;
use gitcomet_core::domain::{RepoSpec, RepositoryRequirement};
use gitcomet_core::git_flow::inputs::{ConfigEntry, ConfigScope, GitFlowInputs, SharedFlowFile};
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

fn shared_commands(effects: &[Effect]) -> Vec<&GitFlowCommandKind> {
    effects
        .iter()
        .filter_map(|effect| match effect {
            Effect::RepoCommand(RepoCommandEffect::GitFlow(GitFlowRun {
                repo_id: REPO,
                command:
                    command @ (GitFlowCommandKind::UseSharedSettings { .. }
                    | GitFlowCommandKind::SaveSharedFile),
                auth: None,
            })) => Some(command),
            _ => None,
        })
        .collect()
}

#[test]
fn each_shared_settings_message_runs_its_command_without_clearing_head_caches() {
    let messages = [
        (
            GitFlowMsg::UseSharedSettings {
                repo_id: REPO,
                trust: true,
            },
            GitFlowCommandKind::UseSharedSettings { trust: true },
        ),
        (
            GitFlowMsg::SaveSharedFile { repo_id: REPO },
            GitFlowCommandKind::SaveSharedFile,
        ),
    ];
    for (message, expected) in messages {
        let mut state = open_state();
        state.repos[0]
            .head_gitlink_paths
            .insert(PathBuf::from("vendor/lib"));
        let mut repos = RepositoryRuntimes::default();
        let ids = AtomicU64::new(2);
        let message = Msg::GitFlow(message);
        assert!(message.class().requires_git);
        assert_eq!(
            message.repository_requirement(),
            Some((REPO, RepositoryRequirement::WorkingTree))
        );

        let effects = reduce(&mut repos, &ids, &mut state, message);

        assert_eq!(effects.len(), 1, "{effects:?}");
        assert_eq!(shared_commands(&effects), [&expected]);
        let repo = &state.repos[0];
        assert_eq!(repo.local_actions_in_flight, 1);
        assert_eq!(repo.head_gitlink_paths.len(), 1);

        reduce(
            &mut repos,
            &ids,
            &mut state,
            Msg::Internal(
                RepoCommandKind::GitFlow(expected)
                    .finished(REPO, Ok(CommandOutput::empty_success("git flow"))),
            ),
        );
        assert_eq!(state.repos[0].local_actions_in_flight, 0);
    }
}

fn auto_init_snapshot(trust: bool) -> GitFlowSnapshot {
    let user = |key: &str| ConfigEntry::scoped(key, Some("true"), ConfigScope::Global);
    let mut config = vec![user("gitflow.shared.autoinit")];
    if trust {
        config.push(user("gitflow.shared.trusthooks"));
    }
    GitFlowSnapshot::from_inputs(&GitFlowInputs {
        config,
        shared_file: SharedFlowFile::Present(vec![ConfigEntry::new(
            "gitflow.prefix.feature",
            Some("feature/"),
        )]),
        ..GitFlowInputs::default()
    })
}

fn loaded(snapshot: GitFlowSnapshot) -> Msg {
    Msg::Internal(InternalMsg::GitFlow(GitFlowInternalMsg::Loaded {
        repo_id: REPO,
        result: Ok(Box::new(snapshot)),
    }))
}

#[test]
fn auto_init_copies_the_team_settings_on_the_first_load_only() {
    for trust in [false, true] {
        let mut state = open_state();
        let mut repos = RepositoryRuntimes::default();
        let ids = AtomicU64::new(2);

        let effects = reduce(
            &mut repos,
            &ids,
            &mut state,
            loaded(auto_init_snapshot(trust)),
        );

        assert_eq!(
            shared_commands(&effects),
            [&GitFlowCommandKind::UseSharedSettings { trust }]
        );
        assert_eq!(state.repos[0].local_actions_in_flight, 1);

        let again = reduce(
            &mut repos,
            &ids,
            &mut state,
            loaded(auto_init_snapshot(trust)),
        );
        assert!(shared_commands(&again).is_empty(), "{again:?}");
    }

    let mut state = open_state();
    let mut repos = RepositoryRuntimes::default();
    let ids = AtomicU64::new(2);
    let without = GitFlowSnapshot::from_inputs(&GitFlowInputs::default());
    let effects = reduce(&mut repos, &ids, &mut state, loaded(without));
    assert!(shared_commands(&effects).is_empty());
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
fn the_shared_settings_commands_run_through_the_backend() {
    let dir = tempfile::tempdir().unwrap();
    let workdir = dir.path();
    git(workdir, &["init", "-q", "-b", "main"]);
    std::fs::write(
        workdir.join(".gitflow"),
        "[gitflow \"prefix\"]\n\tfeature = feat/\n[gitflow \"path\"]\n\thooks = .githooks\n",
    )
    .unwrap();
    let backend: Arc<dyn GitBackend> = Arc::new(gitcomet_git_gix::GixBackend);
    let handle = backend.open(workdir).unwrap();
    let mut repos = RepositoryRuntimes::default();
    repos.attach_repository_for_test(REPO, handle.clone());
    let run = |repos: &mut RepositoryRuntimes, command| {
        let mut state = open_state();
        state.repos[0].set_spec(handle.spec().clone());
        let executor = TaskExecutor::new(1);
        let (sender, receiver) = std::sync::mpsc::channel();
        schedule_effect_with_state_for_test(
            &executor,
            &executor,
            &backend,
            repos,
            state,
            sender,
            Effect::RepoCommand(RepoCommandEffect::GitFlow(GitFlowRun {
                repo_id: REPO,
                command,
                auth: None,
            })),
        );
        executor.join();
        receiver
            .try_iter()
            .find_map(|message| match message {
                Msg::Internal(InternalMsg::GitOperationFinished { message, .. }) => {
                    match *message {
                        InternalMsg::RepoCommandFinished { result, .. } => Some(result),
                        _ => None,
                    }
                }
                _ => None,
            })
            .expect("the command finished")
            .unwrap();
    };

    run(
        &mut repos,
        GitFlowCommandKind::UseSharedSettings { trust: false },
    );
    assert_eq!(git(workdir, &["config", "gitflow.prefix.feature"]), "feat/");
    assert!(
        !git_command()
            .current_dir(workdir)
            .args(["config", "gitflow.path.hooks"])
            .output()
            .unwrap()
            .status
            .success()
    );

    git(workdir, &["config", "gitflow.prefix.bugfix", "fix/"]);
    run(&mut repos, GitFlowCommandKind::SaveSharedFile);
    let saved = std::fs::read_to_string(workdir.join(".gitflow")).unwrap();
    assert!(saved.contains("bugfix = fix/"), "{saved}");
}

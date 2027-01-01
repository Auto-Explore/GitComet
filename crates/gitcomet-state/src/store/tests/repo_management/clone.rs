use super::*;
use crate::model::CloneOptions;
use crate::msg::ControlEffect;
use crate::store::repository_runtime::RepositoryRuntimes;

#[test]
fn clone_repo_sets_running_state_and_emits_effect() {
    let mut repos: RepositoryRuntimes = Default::default();
    let id_alloc = AtomicU64::new(1);
    let mut state = AppState::test_default();

    let effects = reduce(
        &mut repos,
        &id_alloc,
        &mut state,
        Msg::CloneRepo {
            request: crate::model::CloneRequest {
                url: "file:///tmp/example.git".to_string(),
                dest: PathBuf::from("/tmp/example"),
                options: Default::default(),
            },
        },
    );

    let op = state.clone.as_ref().expect("clone op set");
    assert!(matches!(op.status, CloneOpStatus::Running));
    assert_eq!(op.progress.stage, CloneProgressStage::Loading);
    assert_eq!(op.progress.percent, 0);
    assert_eq!(op.seq, 0);
    assert!(matches!(effects.as_slice(), [Effect::CloneRepo { .. }]));
}

#[test]
fn a_clones_options_go_to_its_effect() {
    let mut repos: RepositoryRuntimes = Default::default();
    let id_alloc = AtomicU64::new(1);
    let mut state = AppState::test_default();
    let options = CloneOptions {
        branch: Some("release".to_owned()),
        depth: std::num::NonZeroU32::new(1),
        ..CloneOptions::default()
    };

    let effects = reduce(
        &mut repos,
        &id_alloc,
        &mut state,
        Msg::CloneRepo {
            request: crate::model::CloneRequest {
                url: "file:///tmp/example.git".to_string(),
                dest: PathBuf::from("/tmp/example"),
                options: options.clone(),
            },
        },
    );

    assert!(matches!(
        effects.as_slice(),
        [Effect::CloneRepo { request: crate::model::CloneRequest { options: carried, .. }, .. }] if *carried == options
    ));
}

fn opened(repo_id: RepoId, path: &str) -> Msg {
    Msg::Internal(crate::msg::InternalMsg::RepoOpenedOk {
        repository_mode: gitcomet_core::domain::RepositoryMode::WorkingTree,
        head_commit: None,
        preferences: None,
        repo_id,
        spec: RepoSpec {
            workdir: path.into(),
        },
        repo: Arc::new(DummyRepo::new(path)),
    })
}

fn the_repository_opened_by(effects: &[Effect]) -> RepoId {
    effects
        .iter()
        .find_map(|effect| match effect {
            Effect::OpenRepo { repo_id, .. } => Some(*repo_id),
            _ => None,
        })
        .expect("a repository is opened")
}

fn submodule_trust_checks(effects: &[Effect]) -> Vec<RepoId> {
    effects
        .iter()
        .filter_map(|effect| match effect {
            Effect::RepoCommand(crate::msg::RepoCommandEffect::CheckSubmoduleUpdateTrust {
                repo_id,
                ..
            }) => Some(*repo_id),
            _ => None,
        })
        .collect()
}

#[test]
fn a_repository_cloned_with_its_submodules_asked_for_updates_them_once_it_opens() {
    let mut repos: RepositoryRuntimes = Default::default();
    let id_alloc = AtomicU64::new(1);
    let mut state = AppState::test_default();

    let effects = reduce(
        &mut repos,
        &id_alloc,
        &mut state,
        Msg::OpenRepoThenUpdateSubmodules(PathBuf::from("/tmp/cloned")),
    );
    let repo_id = the_repository_opened_by(&effects);
    assert_eq!(
        submodule_trust_checks(&effects),
        [],
        "nothing is asked of a repository that is not open yet"
    );

    let effects = reduce(
        &mut repos,
        &id_alloc,
        &mut state,
        opened(repo_id, "/tmp/cloned"),
    );
    assert_eq!(
        submodule_trust_checks(&effects),
        [repo_id],
        "the update starts with the trust check every submodule update starts with"
    );

    let effects = reduce(
        &mut repos,
        &id_alloc,
        &mut state,
        opened(repo_id, "/tmp/cloned"),
    );
    assert_eq!(
        submodule_trust_checks(&effects),
        [],
        "opening it again later updates nothing"
    );
}

#[test]
fn a_repository_opened_any_other_way_has_its_submodules_left_alone() {
    let mut repos: RepositoryRuntimes = Default::default();
    let id_alloc = AtomicU64::new(1);
    let mut state = AppState::test_default();

    let effects = reduce(
        &mut repos,
        &id_alloc,
        &mut state,
        Msg::OpenRepo(PathBuf::from("/tmp/plain")),
    );
    let repo_id = the_repository_opened_by(&effects);
    let effects = reduce(
        &mut repos,
        &id_alloc,
        &mut state,
        opened(repo_id, "/tmp/plain"),
    );
    assert_eq!(submodule_trust_checks(&effects), []);
}

#[test]
fn a_clone_into_a_path_a_tab_already_shows_updates_its_submodules_at_once() {
    let mut repos: RepositoryRuntimes = Default::default();
    let id_alloc = AtomicU64::new(1);
    let mut state = AppState::test_default();
    let effects = reduce(
        &mut repos,
        &id_alloc,
        &mut state,
        Msg::OpenRepo(PathBuf::from("/tmp/cloned-again")),
    );
    let repo_id = the_repository_opened_by(&effects);
    reduce(
        &mut repos,
        &id_alloc,
        &mut state,
        opened(repo_id, "/tmp/cloned-again"),
    );

    let effects = reduce(
        &mut repos,
        &id_alloc,
        &mut state,
        Msg::OpenRepoThenUpdateSubmodules(PathBuf::from("/tmp/cloned-again")),
    );

    assert_eq!(state.active_repo, Some(repo_id), "the tab is shown");
    assert_eq!(
        submodule_trust_checks(&effects),
        [repo_id],
        "the repository is open, so the update that was asked for starts now"
    );
    let effects = reduce(
        &mut repos,
        &id_alloc,
        &mut state,
        opened(repo_id, "/tmp/cloned-again"),
    );
    assert_eq!(
        submodule_trust_checks(&effects),
        [],
        "and is not started a second time when the repository opens again"
    );
}

#[test]
fn a_clone_into_a_path_whose_tab_is_parked_updates_its_submodules_once_it_is_back() {
    let mut repos: RepositoryRuntimes = Default::default();
    let id_alloc = AtomicU64::new(1);
    let mut state = AppState::test_default();
    let effects = reduce(
        &mut repos,
        &id_alloc,
        &mut state,
        Msg::OpenRepo(PathBuf::from("/tmp/parked")),
    );
    let repo_id = the_repository_opened_by(&effects);
    reduce(
        &mut repos,
        &id_alloc,
        &mut state,
        opened(repo_id, "/tmp/parked"),
    );
    state
        .repos
        .iter_mut()
        .find(|repo| repo.id == repo_id)
        .expect("the tab")
        .set_backend_parked_for_test(true);

    let effects = reduce(
        &mut repos,
        &id_alloc,
        &mut state,
        Msg::OpenRepoThenUpdateSubmodules(PathBuf::from("/tmp/parked")),
    );
    assert!(
        effects
            .iter()
            .any(|effect| matches!(effect, Effect::OpenRepo { repo_id: reopened, .. } if *reopened == repo_id)),
        "showing a parked tab reopens it"
    );
    assert_eq!(
        submodule_trust_checks(&effects),
        [],
        "a parked repository has no backend to ask yet"
    );

    let effects = reduce(
        &mut repos,
        &id_alloc,
        &mut state,
        opened(repo_id, "/tmp/parked"),
    );
    assert_eq!(submodule_trust_checks(&effects), [repo_id]);
}

#[test]
fn a_clone_into_a_path_whose_tab_failed_to_open_updates_its_submodules_once_it_opens() {
    let mut repos: RepositoryRuntimes = Default::default();
    let id_alloc = AtomicU64::new(1);
    let mut state = AppState::test_default();
    let effects = reduce(
        &mut repos,
        &id_alloc,
        &mut state,
        Msg::OpenRepo(PathBuf::from("/tmp/missing")),
    );
    let repo_id = the_repository_opened_by(&effects);
    reduce(
        &mut repos,
        &id_alloc,
        &mut state,
        Msg::Internal(crate::msg::InternalMsg::RepoOpenedErr {
            repo_id,
            spec: RepoSpec {
                workdir: "/tmp/missing".into(),
            },
            error: Error::new(ErrorKind::Backend("nothing to open there".to_owned())),
        }),
    );
    assert!(
        state.repos.iter().any(|repo| repo.id == repo_id),
        "the tab stays, saying it could not open"
    );

    let effects = reduce(
        &mut repos,
        &id_alloc,
        &mut state,
        Msg::OpenRepoThenUpdateSubmodules(PathBuf::from("/tmp/missing")),
    );
    assert_eq!(
        submodule_trust_checks(&effects),
        [],
        "nothing is asked of a repository that is not open"
    );

    let effects = reduce(
        &mut repos,
        &id_alloc,
        &mut state,
        opened(repo_id, "/tmp/missing"),
    );
    assert_eq!(submodule_trust_checks(&effects), [repo_id]);
}

#[test]
fn configured_remote_url_policy_is_carried_to_clone_effects() {
    use gitcomet_core::remote_url::{RemoteProtocol, RemoteUrlPolicy};

    let mut repos: RepositoryRuntimes = Default::default();
    let id_alloc = AtomicU64::new(1);
    let mut state = AppState::test_default();
    let policy = RemoteUrlPolicy::default().with_allowed(RemoteProtocol::Http, true);

    assert!(
        reduce(
            &mut repos,
            &id_alloc,
            &mut state,
            Msg::SetRemoteUrlPolicy(policy),
        )
        .is_empty()
    );
    let effects = reduce(
        &mut repos,
        &id_alloc,
        &mut state,
        Msg::CloneRepo {
            request: crate::model::CloneRequest {
                url: "http://git.internal/example.git".to_string(),
                dest: PathBuf::from("/tmp/example"),
                options: Default::default(),
            },
        },
    );

    assert_eq!(state.remote_url_policy, policy);
    assert!(matches!(
        effects.as_slice(),
        [Effect::CloneRepo {
            remote_url_policy,
            ..
        }] if *remote_url_policy == policy
    ));
}

#[test]
fn clone_repo_progress_trims_tail_and_skips_blank_lines() {
    let mut repos: RepositoryRuntimes = Default::default();
    let id_alloc = AtomicU64::new(1);
    let mut state = AppState::test_default();
    let dest = PathBuf::from("/tmp/example");

    reduce(
        &mut repos,
        &id_alloc,
        &mut state,
        Msg::CloneRepo {
            request: crate::model::CloneRequest {
                url: "file:///tmp/example.git".to_string(),
                dest: dest.clone(),
                options: Default::default(),
            },
        },
    );

    reduce(
        &mut repos,
        &id_alloc,
        &mut state,
        Msg::Internal(crate::msg::InternalMsg::CloneRepoProgress {
            dest: Arc::new(dest.clone()),
            line: "   ".to_string(),
        }),
    );
    for i in 0..84 {
        reduce(
            &mut repos,
            &id_alloc,
            &mut state,
            Msg::Internal(crate::msg::InternalMsg::CloneRepoProgress {
                dest: Arc::new(dest.clone()),
                line: format!("line-{i}"),
            }),
        );
    }

    let op = state.clone.as_ref().expect("clone op set");
    assert_eq!(op.seq, 85);
    assert_eq!(op.output_tail.len(), 80);
    assert_eq!(op.output_tail.front().map(String::as_str), Some("line-4"));
    assert_eq!(op.output_tail.back().map(String::as_str), Some("line-83"));
    assert_eq!(op.progress.stage, CloneProgressStage::Loading);
    assert_eq!(op.progress.percent, 0);
}

#[test]
fn clone_repo_progress_tracks_loading_and_remote_object_phases() {
    let mut repos: RepositoryRuntimes = Default::default();
    let id_alloc = AtomicU64::new(1);
    let mut state = AppState::test_default();
    let dest = PathBuf::from("/tmp/example");

    reduce(
        &mut repos,
        &id_alloc,
        &mut state,
        Msg::CloneRepo {
            request: crate::model::CloneRequest {
                url: "file:///tmp/example.git".to_string(),
                dest: dest.clone(),
                options: Default::default(),
            },
        },
    );

    reduce(
        &mut repos,
        &id_alloc,
        &mut state,
        Msg::Internal(crate::msg::InternalMsg::CloneRepoProgress {
            dest: Arc::new(dest.clone()),
            line: "Receiving objects:  42% (52/123), 1.23 MiB | 2.00 MiB/s".to_string(),
        }),
    );
    {
        let op = state.clone.as_ref().expect("clone op set");
        assert_eq!(op.progress.stage, CloneProgressStage::Loading);
        assert_eq!(op.progress.percent, 42);
    }

    reduce(
        &mut repos,
        &id_alloc,
        &mut state,
        Msg::Internal(crate::msg::InternalMsg::CloneRepoProgress {
            dest: Arc::new(dest),
            line: "Resolving deltas:  17% (5/29)".to_string(),
        }),
    );

    let op = state.clone.as_ref().expect("clone op set");
    assert_eq!(op.progress.stage, CloneProgressStage::RemoteObjects);
    assert_eq!(op.progress.percent, 17);
}

#[test]
fn clone_repo_progress_ignores_mismatched_or_non_running_operation() {
    let mut repos: RepositoryRuntimes = Default::default();
    let id_alloc = AtomicU64::new(1);
    let mut state = AppState::test_default();
    let dest = PathBuf::from("/tmp/example");

    reduce(
        &mut repos,
        &id_alloc,
        &mut state,
        Msg::CloneRepo {
            request: crate::model::CloneRequest {
                url: "file:///tmp/example.git".to_string(),
                dest: dest.clone(),
                options: Default::default(),
            },
        },
    );

    reduce(
        &mut repos,
        &id_alloc,
        &mut state,
        Msg::Internal(crate::msg::InternalMsg::CloneRepoProgress {
            dest: Arc::new(PathBuf::from("/tmp/other")),
            line: "ignored".to_string(),
        }),
    );
    {
        let op = state.clone.as_ref().expect("clone op set");
        assert_eq!(op.seq, 0);
        assert!(op.output_tail.is_empty());
    }

    if let Some(op) = state.clone.as_mut() {
        op.status = CloneOpStatus::FinishedOk;
    }
    reduce(
        &mut repos,
        &id_alloc,
        &mut state,
        Msg::Internal(crate::msg::InternalMsg::CloneRepoProgress {
            dest: Arc::new(dest.clone()),
            line: "ignored-too".to_string(),
        }),
    );
    {
        let op = state.clone.as_ref().expect("clone op set");
        assert_eq!(op.seq, 0);
        assert!(op.output_tail.is_empty());
    }

    state.clone = None;
    reduce(
        &mut repos,
        &id_alloc,
        &mut state,
        Msg::Internal(crate::msg::InternalMsg::CloneRepoProgress {
            dest: Arc::new(dest),
            line: "no-op".to_string(),
        }),
    );
    assert!(state.clone.is_none());
}

#[test]
fn abort_clone_repo_marks_operation_cancelling_and_emits_effect() {
    let mut repos: RepositoryRuntimes = Default::default();
    let id_alloc = AtomicU64::new(1);
    let mut state = AppState::test_default();
    let dest = PathBuf::from("/tmp/example");

    reduce(
        &mut repos,
        &id_alloc,
        &mut state,
        Msg::CloneRepo {
            request: crate::model::CloneRequest {
                url: "file:///tmp/example.git".to_string(),
                dest: dest.clone(),
                options: Default::default(),
            },
        },
    );

    let effects = reduce(
        &mut repos,
        &id_alloc,
        &mut state,
        Msg::AbortCloneRepo { dest: dest.clone() },
    );

    let op = state.clone.as_ref().expect("clone op set");
    assert!(matches!(op.status, CloneOpStatus::Cancelling));
    assert_eq!(op.seq, 1);
    assert!(
        matches!(effects.as_slice(), [Effect::Control(ControlEffect::AbortCloneRepo { dest: effect_dest })] if effect_dest == &dest)
    );
}

#[test]
fn clone_repo_finished_updates_existing_operation_for_success_and_error() {
    let mut repos: RepositoryRuntimes = Default::default();
    let id_alloc = AtomicU64::new(1);
    let mut state = AppState::test_default();
    let dest = PathBuf::from("/tmp/example");

    reduce(
        &mut repos,
        &id_alloc,
        &mut state,
        Msg::CloneRepo {
            request: crate::model::CloneRequest {
                url: "file:///tmp/example.git".to_string(),
                dest: dest.clone(),
                options: Default::default(),
            },
        },
    );

    reduce(
        &mut repos,
        &id_alloc,
        &mut state,
        Msg::Internal(crate::msg::InternalMsg::CloneRepoFinished {
            request: crate::model::CloneRequest {
                url: "file:///tmp/success.git".to_string(),
                dest: dest.clone(),
                options: Default::default(),
            },
            result: Ok(CommandOutput::empty_success("git clone")),
        }),
    );
    {
        let op = state.clone.as_ref().expect("clone op set");
        assert_eq!(&*op.url, "file:///tmp/success.git");
        assert_eq!(op.dest.as_ref(), &dest);
        assert!(matches!(op.status, CloneOpStatus::FinishedOk));
        assert_eq!(op.seq, 1);
    }

    reduce(
        &mut repos,
        &id_alloc,
        &mut state,
        Msg::Internal(crate::msg::InternalMsg::CloneRepoFinished {
            request: crate::model::CloneRequest {
                url: "file:///tmp/failure.git".to_string(),
                dest: PathBuf::from("/tmp/example"),
                options: Default::default(),
            },
            result: Err(Error::new(ErrorKind::Backend("boom".to_string()))),
        }),
    );
    let op = state.clone.as_ref().expect("clone op set");
    assert_eq!(&*op.url, "file:///tmp/failure.git");
    assert_eq!(op.seq, 2);
    match &op.status {
        CloneOpStatus::FinishedErr(message) => {
            assert!(message.contains("Clone failed"));
            assert!(message.contains("boom"));
        }
        other => panic!("expected clone error status, got {other:?}"),
    }
}

#[test]
fn a_clone_that_fetched_and_could_not_check_out_says_so_and_what_to_do() {
    use gitcomet_core::error::{GitFailure, GitFailureId};
    let mut repos: RepositoryRuntimes = Default::default();
    let id_alloc = AtomicU64::new(1);
    let mut state = AppState::test_default();
    let output = "Cloning into 'example'...\n\
                  fatal: a.bin: smudge filter lfs failed\n\
                  warning: Clone succeeded, but checkout failed.\n";
    let finished = |id| {
        Msg::Internal(crate::msg::InternalMsg::CloneRepoFinished {
            request: crate::model::CloneRequest {
                url: "https://example.com/team/example.git".to_string(),
                dest: PathBuf::from("/tmp/example"),
                options: Default::default(),
            },
            result: Err(Error::new(ErrorKind::Git(GitFailure::new(
                "git clone https://example.com/team/example.git /tmp/example",
                id,
                Some(128),
                Vec::new(),
                output.as_bytes().to_vec(),
                Some(output.to_owned()),
            )))),
        })
    };
    let said = |state: &AppState| match &state.clone.as_ref().expect("clone op set").status {
        CloneOpStatus::FinishedErr(message) => message.clone(),
        other => panic!("expected clone error status, got {other:?}"),
    };

    reduce(
        &mut repos,
        &id_alloc,
        &mut state,
        finished(GitFailureId::CloneCheckoutFailed),
    );
    assert_eq!(
        said(&state),
        "Repository cloned, but its files could not be checked out\n\n\
         It is open without its files. Fix what Git reports, then use Reset hard on its latest commit.\n\n\
         \x20   git clone https://example.com/team/example.git /tmp/example\n\n\
         \x20   Cloning into 'example'...\n\
         \x20   fatal: a.bin: smudge filter lfs failed\n\
         \x20   warning: Clone succeeded, but checkout failed."
    );

    reduce(
        &mut repos,
        &id_alloc,
        &mut state,
        finished(GitFailureId::CloneFailedAfterCheckout),
    );
    assert!(
        said(&state).starts_with(
            "Repository cloned, but Git reported an error afterwards\n\n\
             It is open with its files. Git's report says what failed after the checkout.\n\n\
             \x20   git clone "
        ),
        "a clone that is whole: {}",
        said(&state)
    );

    reduce(
        &mut repos,
        &id_alloc,
        &mut state,
        finished(GitFailureId::CommandFailed),
    );
    assert!(
        said(&state).starts_with("Clone failed:\n\n    git clone "),
        "a clone that left nothing: {}",
        said(&state)
    );
}

#[test]
fn clone_repo_finished_maps_cancelling_error_to_cancelled() {
    let mut repos: RepositoryRuntimes = Default::default();
    let id_alloc = AtomicU64::new(1);
    let mut state = AppState::test_default();
    let dest = PathBuf::from("/tmp/example");

    reduce(
        &mut repos,
        &id_alloc,
        &mut state,
        Msg::CloneRepo {
            request: crate::model::CloneRequest {
                url: "file:///tmp/example.git".to_string(),
                dest: dest.clone(),
                options: Default::default(),
            },
        },
    );
    reduce(
        &mut repos,
        &id_alloc,
        &mut state,
        Msg::AbortCloneRepo { dest: dest.clone() },
    );

    reduce(
        &mut repos,
        &id_alloc,
        &mut state,
        Msg::Internal(crate::msg::InternalMsg::CloneRepoFinished {
            request: crate::model::CloneRequest {
                url: "file:///tmp/example.git".to_string(),
                dest,
                options: Default::default(),
            },
            result: Err(Error::new(ErrorKind::Cancelled)),
        }),
    );

    let op = state.clone.as_ref().expect("clone op set");
    assert!(matches!(op.status, CloneOpStatus::Cancelled));
    assert_eq!(op.seq, 2);
}

#[test]
fn clone_repo_finished_preserves_cleanup_failure_when_cancelling() {
    let mut repos: RepositoryRuntimes = Default::default();
    let id_alloc = AtomicU64::new(1);
    let mut state = AppState::test_default();
    let dest = PathBuf::from("/tmp/example");

    reduce(
        &mut repos,
        &id_alloc,
        &mut state,
        Msg::CloneRepo {
            request: crate::model::CloneRequest {
                url: "file:///tmp/example.git".to_string(),
                dest: dest.clone(),
                options: Default::default(),
            },
        },
    );
    reduce(
        &mut repos,
        &id_alloc,
        &mut state,
        Msg::AbortCloneRepo { dest: dest.clone() },
    );

    reduce(
        &mut repos,
        &id_alloc,
        &mut state,
        Msg::Internal(crate::msg::InternalMsg::CloneRepoFinished { request: crate::model::CloneRequest { url: "file:///tmp/example.git".to_string(), dest, options: Default::default() }, result: Err(Error::new(ErrorKind::Backend(
                "clone aborted, but failed to remove partially created destination `/tmp/example`: permission denied"
                    .to_string(),
            ))) }),
    );

    let op = state.clone.as_ref().expect("clone op set");
    match &op.status {
        CloneOpStatus::FinishedErr(message) => {
            assert!(message.contains("Clone failed"));
            assert!(message.contains("failed to remove partially created destination"));
        }
        other => panic!("expected cleanup failure to remain visible, got {other:?}"),
    }
    assert_eq!(op.seq, 2);
}

#[test]
fn clone_repo_finished_replaces_state_when_destination_differs() {
    let mut repos: RepositoryRuntimes = Default::default();
    let id_alloc = AtomicU64::new(1);
    let mut state = AppState::test_default();

    reduce(
        &mut repos,
        &id_alloc,
        &mut state,
        Msg::CloneRepo {
            request: crate::model::CloneRequest {
                url: "file:///tmp/original.git".to_string(),
                dest: PathBuf::from("/tmp/original"),
                options: Default::default(),
            },
        },
    );

    reduce(
        &mut repos,
        &id_alloc,
        &mut state,
        Msg::Internal(crate::msg::InternalMsg::CloneRepoFinished {
            request: crate::model::CloneRequest {
                url: "file:///tmp/replacement.git".to_string(),
                dest: PathBuf::from("/tmp/replacement"),
                options: Default::default(),
            },
            result: Ok(CommandOutput::empty_success("git clone")),
        }),
    );

    let op = state.clone.as_ref().expect("clone op set");
    assert_eq!(&*op.url, "file:///tmp/replacement.git");
    assert_eq!(op.dest.as_ref(), &PathBuf::from("/tmp/replacement"));
    assert!(matches!(op.status, CloneOpStatus::FinishedOk));
    assert_eq!(op.seq, 1);
    assert!(op.output_tail.is_empty());
}

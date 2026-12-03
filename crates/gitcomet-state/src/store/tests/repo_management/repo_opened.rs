use super::*;
use crate::model::LoadKind;
use crate::msg::{PersistenceEffect, ReferenceEffect};
use crate::store::repository_runtime::RepositoryRuntimes;

#[test]
fn pr530_observed_open_failures_are_released_without_losing_newer_failures() {
    let mut repos = RepositoryRuntimes::default();
    let id_alloc = AtomicU64::new(1);
    let mut state = AppState::test_default();
    let paths: Vec<_> = ["first", "second", "first", "third"]
        .into_iter()
        .map(|name| std::env::temp_dir().join(format!("pr530-failed-{name}")))
        .collect();
    let mut observed = 0;
    for (index, path) in paths.iter().enumerate() {
        reduce(
            &mut repos,
            &id_alloc,
            &mut state,
            Msg::OpenRepo(path.clone()),
        );
        let repo_id = state.active_repo.unwrap();
        reduce(
            &mut repos,
            &id_alloc,
            &mut state,
            Msg::Internal(crate::msg::InternalMsg::RepoOpenedErr {
                repo_id,
                spec: RepoSpec {
                    workdir: path.clone(),
                },
                error: Error::new(ErrorKind::NotARepository),
            }),
        );
        if index == 1 {
            observed = *state.repo_open_failures.values().max().unwrap();
        }
    }
    reduce(
        &mut repos,
        &id_alloc,
        &mut state,
        Msg::AcknowledgeRepoOpenFailures {
            through_revision: observed,
        },
    );
    assert!(!state.repo_open_failures.contains_key(&paths[1]));
    for path in [&paths[2], &paths[3]] {
        assert!(
            state.repo_open_failures[path] > observed,
            "a queued acknowledgement lost a newer failure"
        );
    }
    let latest = *state.repo_open_failures.values().max().unwrap();
    reduce(
        &mut repos,
        &id_alloc,
        &mut state,
        Msg::AcknowledgeRepoOpenFailures {
            through_revision: latest,
        },
    );
    assert!(
        state.repo_open_failures.is_empty(),
        "observed paths must not accumulate in every snapshot"
    );
}

#[test]
fn repo_opened_ok_sets_loading_and_emits_refresh_effects() {
    let mut repos: RepositoryRuntimes = Default::default();
    let id_alloc = AtomicU64::new(1);
    let mut state = AppState::test_default();

    reduce(
        &mut repos,
        &id_alloc,
        &mut state,
        Msg::OpenRepo(PathBuf::from("/tmp/repo")),
    );
    state.repos[0].feedback_mut().missing_on_disk = true;

    let effects = reduce(
        &mut repos,
        &id_alloc,
        &mut state,
        Msg::Internal(crate::msg::InternalMsg::RepoOpenedOk {
            repository_mode: gitcomet_core::domain::RepositoryMode::WorkingTree,
            head_commit: None,
            preferences: None,
            repo_id: RepoId(1),
            spec: RepoSpec {
                workdir: PathBuf::from("/tmp/repo"),
            },
            repo: Arc::new(DummyRepo::new("/tmp/repo")),
        }),
    );

    let repo_state = state.repos.first().unwrap();
    assert!(matches!(repo_state.open, Loadable::Ready(())));
    assert!(!repo_state.feedback.missing_on_disk);
    assert!(repo_state.head_branch.is_loading());
    assert!(repo_state.branches.is_loading());
    assert!(repo_state.tags.is_loading());
    assert!(repo_state.remote_tags.is_loading());
    assert!(repo_state.remotes.is_loading());
    assert!(repo_state.remote_branches.is_loading());
    assert!(repo_state.status.is_loading());
    assert!(repo_state.worktree_status_is_loading());
    assert!(repo_state.staged_status_is_loading());
    assert!(repo_state.history_state.log.is_loading());
    assert!(matches!(repo_state.stashes, Loadable::NotLoaded));
    assert!(matches!(repo_state.reflog, Loadable::NotLoaded));
    assert!(repo_state.upstream_divergence.is_loading());
    assert!(repo_state.rebase_in_progress.is_loading());
    assert!(repo_state.merge_commit_message.is_loading());
    assert!(repo_state.worktrees.is_loading());
    assert!(repo_state.loads_in_flight.worktree_dirty_in_flight());
    assert!(repo_state.loads_in_flight.is_in_flight(LoadKind::Worktrees));
    assert!(repo_state.submodules.is_loading());
    assert!(matches!(
        repo_state.history_state.file_history,
        Loadable::NotLoaded
    ));
    assert!(matches!(repo_state.diff_state.blame, Loadable::NotLoaded));
    assert!(has_effect_for_repo(
        &effects,
        RepoId(1),
        |effect, repo_id| {
            matches!(effect, Effect::References(ReferenceEffect::LoadHeadBranch { repo_id: candidate }) if *candidate == repo_id)
        }
    ));
    assert!(has_effect_for_repo(
        &effects,
        RepoId(1),
        |effect, repo_id| {
            matches!(
                effect,
                Effect::References(ReferenceEffect::LoadUpstreamDivergence {
                    repo_id: candidate
                }) if *candidate == repo_id
            )
        }
    ));
    assert!(has_status_refresh_effects(&effects, RepoId(1)));
    assert!(has_effect_for_repo(
        &effects,
        RepoId(1),
        |effect, repo_id| {
            matches!(effect, Effect::LoadLog { repo_id: candidate, .. } if *candidate == repo_id)
        }
    ));
    assert!(has_effect_for_repo(
        &effects,
        RepoId(1),
        |effect, repo_id| {
            matches!(effect, Effect::References(ReferenceEffect::LoadBranches { repo_id: candidate }) if *candidate == repo_id)
        }
    ));
    assert!(effects.iter().any(|effect| matches!(
        effect,
        Effect::References(ReferenceEffect::LoadTags { repo_id }) if *repo_id == RepoId(1)
    )));
    assert!(effects.iter().any(|effect| matches!(
        effect,
        Effect::References(ReferenceEffect::LoadRemoteTags { repo_id }) if *repo_id == RepoId(1)
    )));
    assert!(has_effect_for_repo(
        &effects,
        RepoId(1),
        |effect, repo_id| {
            matches!(effect, Effect::References(ReferenceEffect::LoadRemotes { repo_id: candidate }) if *candidate == repo_id)
        }
    ));
    assert!(has_effect_for_repo(
        &effects,
        RepoId(1),
        |effect, repo_id| {
            matches!(
                effect,
                Effect::References(ReferenceEffect::LoadRemoteBranches {
                    repo_id: candidate
                }) if *candidate == repo_id
            )
        }
    ));
    assert!(has_effect_for_repo(
        &effects,
        RepoId(1),
        |effect, repo_id| {
            matches!(
                effect,
                Effect::LoadRebaseAndMergeState {
                    repo_id: candidate
                } if *candidate == repo_id
            )
        }
    ));
    assert!(has_worktree_refresh_effect(&effects, RepoId(1)));
    assert_independent_worktree_list_load(&effects, RepoId(1));
    assert!(has_submodule_load_effect(&effects, RepoId(1)));
}

#[test]
fn repo_opened_ok_auto_loads_tags_when_enabled() {
    let mut repos: RepositoryRuntimes = Default::default();
    let id_alloc = AtomicU64::new(1);
    let mut state = AppState {
        git_log_settings: GitLogSettings {
            show_history_tags: true,
            tag_fetch_mode: GitLogTagFetchMode::OnRepositoryActivation,
            ..GitLogSettings::default()
        },
        ..AppState::test_default()
    };

    reduce(
        &mut repos,
        &id_alloc,
        &mut state,
        Msg::OpenRepo(PathBuf::from("/tmp/repo")),
    );

    let effects = reduce(
        &mut repos,
        &id_alloc,
        &mut state,
        Msg::Internal(crate::msg::InternalMsg::RepoOpenedOk {
            repository_mode: gitcomet_core::domain::RepositoryMode::WorkingTree,
            head_commit: None,
            preferences: None,
            repo_id: RepoId(1),
            spec: RepoSpec {
                workdir: PathBuf::from("/tmp/repo"),
            },
            repo: Arc::new(DummyRepo::new("/tmp/repo")),
        }),
    );

    let repo_state = state.repos.first().unwrap();
    assert!(repo_state.tags.is_loading());
    assert!(repo_state.remote_tags.is_loading());
    assert!(repo_state.submodules.is_loading());
    assert!(effects.iter().any(|effect| matches!(
        effect,
        Effect::References(ReferenceEffect::LoadTags { repo_id }) if *repo_id == RepoId(1)
    )));
    assert!(effects.iter().any(|effect| matches!(
        effect,
        Effect::References(ReferenceEffect::LoadRemoteTags { repo_id }) if *repo_id == RepoId(1)
    )));
    assert!(effects.iter().any(|effect| matches!(
        effect,
        Effect::LoadSubmodules { repo_id } if *repo_id == RepoId(1)
    )));
}

#[test]
fn repo_opened_ok_loads_history_tags_and_remote_tags_independently() {
    for (show_history_tags, tag_fetch_mode) in [
        (true, GitLogTagFetchMode::OnRepositoryActivation),
        (true, GitLogTagFetchMode::Disabled),
        (false, GitLogTagFetchMode::OnRepositoryActivation),
        (false, GitLogTagFetchMode::Disabled),
    ] {
        let mut repos: RepositoryRuntimes = Default::default();
        let id_alloc = AtomicU64::new(1);
        let mut state = AppState {
            git_log_settings: GitLogSettings {
                show_history_tags,
                tag_fetch_mode,
                ..GitLogSettings::default()
            },
            ..AppState::test_default()
        };
        reduce(
            &mut repos,
            &id_alloc,
            &mut state,
            Msg::OpenRepo(PathBuf::from("/tmp/repo")),
        );
        let effects = reduce(
            &mut repos,
            &id_alloc,
            &mut state,
            Msg::Internal(crate::msg::InternalMsg::RepoOpenedOk {
                repository_mode: gitcomet_core::domain::RepositoryMode::WorkingTree,
                head_commit: None,
                preferences: None,
                repo_id: RepoId(1),
                spec: RepoSpec {
                    workdir: PathBuf::from("/tmp/repo"),
                },
                repo: Arc::new(DummyRepo::new("/tmp/repo")),
            }),
        );

        // History tags are local; only the fetch setting contacts remotes.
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
fn repo_opened_ok_for_closed_repo_is_ignored() {
    let mut repos: RepositoryRuntimes = Default::default();
    let id_alloc = AtomicU64::new(1);
    let mut state = AppState::test_default();

    reduce(
        &mut repos,
        &id_alloc,
        &mut state,
        Msg::OpenRepo(PathBuf::from("/tmp/repo")),
    );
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
        Msg::Internal(crate::msg::InternalMsg::RepoOpenedOk {
            repository_mode: gitcomet_core::domain::RepositoryMode::WorkingTree,
            head_commit: None,
            preferences: None,
            repo_id: RepoId(1),
            spec: RepoSpec {
                workdir: PathBuf::from("/tmp/repo"),
            },
            repo: Arc::new(DummyRepo::new("/tmp/repo")),
        }),
    );

    assert!(effects.is_empty());
    assert!(state.repos.is_empty());
    assert!(!repos.has_repository(&RepoId(1)));
}

#[test]
fn repo_opened_err_for_closed_repo_is_ignored() {
    let mut repos: RepositoryRuntimes = Default::default();
    let id_alloc = AtomicU64::new(1);
    let mut state = AppState::test_default();

    reduce(
        &mut repos,
        &id_alloc,
        &mut state,
        Msg::OpenRepo(PathBuf::from("/tmp/not-a-repo")),
    );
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
        Msg::Internal(crate::msg::InternalMsg::RepoOpenedErr {
            repo_id: RepoId(1),
            spec: RepoSpec {
                workdir: PathBuf::from("/tmp/not-a-repo"),
            },
            error: Error::new(ErrorKind::NotARepository),
        }),
    );

    assert!(effects.is_empty());
    assert!(state.repos.is_empty());
    assert_eq!(state.active_repo, None);
    assert!(
        state.notifications.is_empty(),
        "stale open errors for a closed repo must not surface notifications"
    );
    assert!(!repos.has_repository(&RepoId(1)));
}

#[test]
fn repo_action_finished_clears_error_and_refreshes() {
    let mut repos: RepositoryRuntimes = Default::default();
    let id_alloc = AtomicU64::new(1);
    let mut state = AppState::test_default();
    state.repos.push(RepoState::new_opening(
        RepoId(1),
        RepoSpec {
            workdir: PathBuf::from("/tmp/repo"),
        },
    ));
    state.active_repo = Some(RepoId(1));
    state.repos[0].feedback_mut().last_error = Some("boom".to_string());

    let effects = reduce(
        &mut repos,
        &id_alloc,
        &mut state,
        Msg::Internal(crate::msg::InternalMsg::RepoActionFinished {
            repo_id: RepoId(1),
            action: RepoActionKind::CheckoutBranch,
            result: Ok(()),
        }),
    );

    assert!(state.repos[0].feedback.last_error.is_none());
    assert!(has_status_refresh_effects(&effects, RepoId(1)));
}

#[test]
fn repo_action_finished_err_records_diagnostic() {
    let mut repos: RepositoryRuntimes = Default::default();
    let id_alloc = AtomicU64::new(1);
    let mut state = AppState::test_default();
    state.repos.push(RepoState::new_opening(
        RepoId(1),
        RepoSpec {
            workdir: PathBuf::from("/tmp/repo"),
        },
    ));
    state.active_repo = Some(RepoId(1));

    let error = Error::new(ErrorKind::Backend("boom".to_string()));
    reduce(
        &mut repos,
        &id_alloc,
        &mut state,
        Msg::Internal(crate::msg::InternalMsg::RepoActionFinished {
            repo_id: RepoId(1),
            action: RepoActionKind::CheckoutBranch,
            result: Err(error),
        }),
    );

    let repo_state = &state.repos[0];
    assert!(
        repo_state
            .feedback
            .last_error
            .as_deref()
            .is_some_and(|s| s.contains("boom"))
    );
    assert!(
        repo_state
            .feedback
            .diagnostics
            .iter()
            .any(|d| d.message.contains("boom"))
    );
}

#[test]
fn create_branch_collision_opens_prompt_without_recording_a_repo_error() {
    let mut repos: RepositoryRuntimes = Default::default();
    let id_alloc = AtomicU64::new(1);
    let mut state = AppState::test_default();
    let repo_id = RepoId(1);
    state.repos.push(RepoState::new_opening(
        repo_id,
        RepoSpec {
            workdir: PathBuf::from("/tmp/repo"),
        },
    ));
    state.active_repo = Some(repo_id);
    state.repos[0].local_actions_in_flight = 1;

    let effects = reduce(
        &mut repos,
        &id_alloc,
        &mut state,
        Msg::Internal(crate::msg::InternalMsg::BranchAlreadyExists {
            action: crate::msg::RepoActionKind::CreateBranchAndCheckout,
            prompt: crate::model::BranchExistsPromptState {
                repo_id,
                name: "feature".to_string(),
                target: "origin/feature-one".to_string(),
                operation: crate::model::BranchExistsPromptOperation::CreateBranch,
            },
        }),
    );

    assert_eq!(
        state.branch_exists_prompt,
        Some(crate::model::BranchExistsPromptState {
            repo_id,
            name: "feature".to_string(),
            target: "origin/feature-one".to_string(),
            operation: crate::model::BranchExistsPromptOperation::CreateBranch,
        })
    );
    assert_eq!(state.repos[0].local_actions_in_flight, 0);
    assert!(state.repos[0].feedback.last_error.is_none());
    assert!(state.repos[0].feedback.diagnostics.is_empty());
    assert!(
        effects
            .iter()
            .any(|effect| matches!(effect, Effect::References(ReferenceEffect::LoadBranches { repo_id: id }) if *id == repo_id)),
        "expected collision handling to refresh the potentially stale branch snapshot"
    );
}

#[test]
fn hook_activity_owns_wrapped_repo_action_failure_diagnostic() {
    let mut repos: RepositoryRuntimes = Default::default();
    let id_alloc = AtomicU64::new(1);
    let mut state = AppState::test_default();
    let repo_id = RepoId(1);
    let operation_id = gitcomet_core::git_operation::GitOperationId(41);
    state.repos.push(RepoState::new_opening(
        repo_id,
        RepoSpec {
            workdir: PathBuf::from("/tmp/repo"),
        },
    ));
    state.active_repo = Some(repo_id);

    reduce(
        &mut repos,
        &id_alloc,
        &mut state,
        Msg::Internal(crate::msg::InternalMsg::GitOperationStarted {
            repo_id,
            operation_id,
            label: "Checkout branch".to_string(),
            context: Some("feature/hooks".to_string()),
            time: SystemTime::UNIX_EPOCH,
            progress_lane: false,
        }),
    );
    reduce(
        &mut repos,
        &id_alloc,
        &mut state,
        Msg::Internal(crate::msg::InternalMsg::GitOperationEvent {
            repo_id,
            operation_id,
            event: gitcomet_core::git_operation::GitOperationEvent::HookStarted {
                id: gitcomet_core::git_operation::HookExecutionId {
                    sid: Arc::from("diagnostic-test"),
                    child_id: 1,
                },
                name: "post-checkout".to_string(),
            },
        }),
    );
    reduce(
        &mut repos,
        &id_alloc,
        &mut state,
        Msg::Internal(crate::msg::InternalMsg::GitOperationFinished {
            repo_id,
            operation_id,
            outer_outcome: crate::model::GitOperationOuterOutcome::Failed,
            duration: Duration::from_millis(20),
            message: Box::new(crate::msg::InternalMsg::RepoActionFinished {
                repo_id,
                action: RepoActionKind::CheckoutBranch,
                result: Err(Error::new(ErrorKind::Backend(
                    "post-checkout failed".to_string(),
                ))),
            }),
        }),
    );

    let repo = &state.repos[0];
    assert_eq!(repo.feedback.hook_activity.len(), 1);
    assert!(
        repo.feedback.diagnostics.is_empty(),
        "the Activity result should replace the generic RepoAction error diagnostic"
    );
}

#[test]
fn hooked_repo_action_preserves_diagnostic_when_hooks_pass_before_git_fails() {
    let mut repos: RepositoryRuntimes = Default::default();
    let id_alloc = AtomicU64::new(1);
    let mut state = AppState::test_default();
    let repo_id = RepoId(1);
    let operation_id = gitcomet_core::git_operation::GitOperationId(42);
    let hook_id = gitcomet_core::git_operation::HookExecutionId {
        sid: Arc::from("outer-failure-test"),
        child_id: 1,
    };
    state.repos.push(RepoState::new_opening(
        repo_id,
        RepoSpec {
            workdir: PathBuf::from("/tmp/repo"),
        },
    ));
    state.active_repo = Some(repo_id);

    for message in [
        crate::msg::InternalMsg::GitOperationStarted {
            repo_id,
            operation_id,
            label: "Checkout".to_string(),
            context: Some("01234567".to_string()),
            time: SystemTime::UNIX_EPOCH,
            progress_lane: false,
        },
        crate::msg::InternalMsg::GitOperationEvent {
            repo_id,
            operation_id,
            event: gitcomet_core::git_operation::GitOperationEvent::HookStarted {
                id: hook_id.clone(),
                name: "reference-transaction".to_string(),
            },
        },
        crate::msg::InternalMsg::GitOperationEvent {
            repo_id,
            operation_id,
            event: gitcomet_core::git_operation::GitOperationEvent::HookFinished {
                id: hook_id,
                name: "reference-transaction".to_string(),
                exit_code: Some(0),
                duration: Duration::from_millis(5),
            },
        },
    ] {
        reduce(&mut repos, &id_alloc, &mut state, Msg::Internal(message));
    }
    reduce(
        &mut repos,
        &id_alloc,
        &mut state,
        Msg::Internal(crate::msg::InternalMsg::GitOperationFinished {
            repo_id,
            operation_id,
            outer_outcome: crate::model::GitOperationOuterOutcome::Failed,
            duration: Duration::from_millis(20),
            message: Box::new(crate::msg::InternalMsg::RepoActionFinished {
                repo_id,
                action: RepoActionKind::CheckoutCommit,
                result: Err(Error::new(ErrorKind::Backend(
                    "failed to update the ref after hooks passed".to_string(),
                ))),
            }),
        }),
    );

    let repo = &state.repos[0];
    assert_eq!(
        repo.feedback.hook_activity[0].hooks[0].status,
        crate::model::GitHookRunStatus::Succeeded
    );
    assert!(
        repo.feedback
            .diagnostics
            .iter()
            .any(|diagnostic| diagnostic.message.contains("failed to update the ref")),
        "the repo-action diagnostic is the only visible detail for an outer Git failure"
    );
}

#[test]
fn cherry_pick_error_completion_refreshes_status_log_and_sequencer_state() {
    let mut repos: RepositoryRuntimes = Default::default();
    let id_alloc = AtomicU64::new(1);
    let mut state = AppState::test_default();
    let repo_id = RepoId(1);
    state.repos.push(RepoState::new_opening(
        repo_id,
        RepoSpec {
            workdir: PathBuf::from("/tmp/repo"),
        },
    ));
    state.active_repo = Some(repo_id);
    state.repos[0].local_actions_in_flight = 1;

    let effects = reduce(
        &mut repos,
        &id_alloc,
        &mut state,
        Msg::Internal(crate::msg::InternalMsg::RepoActionFinished {
            repo_id,
            action: RepoActionKind::CherryPickCommit,
            result: Err(Error::new(ErrorKind::Backend("conflict".to_string()))),
        }),
    );

    assert_eq!(state.repos[0].local_actions_in_flight, 0);
    assert!(
        state.repos[0]
            .feedback
            .last_error
            .as_deref()
            .is_some_and(|error| error.contains("conflict"))
    );
    assert!(
        has_status_refresh_effects(&effects, repo_id),
        "cherry-pick errors should refresh status so conflicts are visible, got {effects:?}"
    );
    assert!(
        effects.iter().any(
            |effect| matches!(effect, Effect::LoadLog { repo_id: candidate, .. } if *candidate == repo_id)
        ),
        "cherry-pick errors should refresh the log, got {effects:?}"
    );
    assert!(
        effects.iter().any(|effect| matches!(
            effect,
            Effect::LoadRebaseAndMergeState { repo_id: candidate } if *candidate == repo_id
        )),
        "cherry-pick errors should refresh merge/rebase/cherry-pick state, got {effects:?}"
    );
}

#[test]
fn revert_error_completion_refreshes_status_log_and_sequencer_state() {
    let mut repos: RepositoryRuntimes = Default::default();
    let id_alloc = AtomicU64::new(1);
    let mut state = AppState::test_default();
    let repo_id = RepoId(1);
    state.repos.push(RepoState::new_opening(
        repo_id,
        RepoSpec {
            workdir: PathBuf::from("/tmp/repo"),
        },
    ));
    state.active_repo = Some(repo_id);
    state.repos[0].local_actions_in_flight = 1;

    let effects = reduce(
        &mut repos,
        &id_alloc,
        &mut state,
        Msg::Internal(crate::msg::InternalMsg::RepoCommandFinished {
            repo_id,
            command: crate::msg::RepoCommandKind::Revert {
                commit_id: gitcomet_core::domain::CommitId("deadbeef".into()),
                commit: true,
                mainline: None,
                summary: "revert me".into(),
            },
            result: Err(Error::new(ErrorKind::Backend("conflict".to_string()))),
        }),
    );

    assert_eq!(state.repos[0].local_actions_in_flight, 0);
    assert!(
        state.repos[0]
            .feedback
            .last_error
            .as_deref()
            .is_some_and(|error| error.contains("Revert failed") && error.contains("conflict")),
        "got {:?}",
        state.repos[0].feedback.last_error
    );
    assert!(
        has_status_refresh_effects(&effects, repo_id),
        "revert errors should refresh status so conflicts are visible, got {effects:?}"
    );
    assert!(
        effects.iter().any(
            |effect| matches!(effect, Effect::LoadLog { repo_id: candidate, .. } if *candidate == repo_id)
        ),
        "revert errors should refresh the log, got {effects:?}"
    );
    assert!(
        effects.iter().any(|effect| matches!(
            effect,
            Effect::LoadRebaseAndMergeState { repo_id: candidate } if *candidate == repo_id
        )),
        "revert errors should refresh sequencer state, got {effects:?}"
    );
}

#[test]
fn repo_action_finished_bumps_load_epoch_and_forces_fresh_status_load_when_stale_in_flight() {
    let mut repos: RepositoryRuntimes = Default::default();
    let id_alloc = AtomicU64::new(1);
    let mut state = AppState::test_default();
    let repo_id = RepoId(1);
    state.repos.push(RepoState::new_opening(
        repo_id,
        RepoSpec {
            workdir: PathBuf::from("/tmp/repo"),
        },
    ));
    state.active_repo = Some(repo_id);

    state.repos[0]
        .loads_in_flight
        .request(LoadKind::WorktreeStatus);
    state.repos[0]
        .loads_in_flight
        .request(LoadKind::StagedStatus);
    let old_epoch = state.repos[0].load_epoch;

    let effects = reduce(
        &mut repos,
        &id_alloc,
        &mut state,
        Msg::Internal(crate::msg::InternalMsg::RepoActionFinished {
            repo_id,
            action: RepoActionKind::StagePaths,
            result: Ok(()),
        }),
    );

    assert!(
        state.repos[0].load_epoch == old_epoch.next(),
        "load_epoch should be bumped to invalidate stale load results"
    );
    assert!(
        has_status_refresh_effects(&effects, repo_id),
        "a fresh status load should be dispatched even when a stale one was in-flight"
    );
    assert!(
        has_cancel_repo_loads_effect(&effects, repo_id, old_epoch),
        "the stale in-flight loads should be cancelled at the pre-bump epoch"
    );
}

#[test]
fn repo_action_finished_reissues_inflight_non_status_loads() {
    let mut repos: RepositoryRuntimes = Default::default();
    let id_alloc = AtomicU64::new(1);
    let mut state = AppState::test_default();
    let repo_id = RepoId(1);
    state.repos.push(RepoState::new_opening(
        repo_id,
        RepoSpec {
            workdir: PathBuf::from("/tmp/repo"),
        },
    ));
    state.active_repo = Some(repo_id);

    // A primary refresh plus a branch refresh are in flight when the action completes. The epoch
    // bump invalidates all of them, so they must be re-issued, not left stuck in `in_flight`.
    state.repos[0]
        .loads_in_flight
        .request(LoadKind::WorktreeStatus);
    state.repos[0]
        .loads_in_flight
        .request(LoadKind::StagedStatus);
    state.repos[0].loads_in_flight.request(LoadKind::HeadBranch);
    state.repos[0].loads_in_flight.request(LoadKind::Branches);
    state.repos[0].branches = Loadable::Loading;
    let old_epoch = state.repos[0].load_epoch;

    let effects = reduce(
        &mut repos,
        &id_alloc,
        &mut state,
        Msg::Internal(crate::msg::InternalMsg::RepoActionFinished {
            repo_id,
            action: RepoActionKind::StagePaths,
            result: Ok(()),
        }),
    );

    assert!(state.repos[0].load_epoch == old_epoch.next());
    assert!(has_cancel_repo_loads_effect(&effects, repo_id, old_epoch));
    assert!(
        effects
            .iter()
            .any(|e| matches!(e, Effect::References(ReferenceEffect::LoadHeadBranch { repo_id: r }) if *r == repo_id)),
        "head branch should be re-loaded, not stranded in flight"
    );
    assert!(
        effects
            .iter()
            .any(|e| matches!(e, Effect::References(ReferenceEffect::LoadBranches { repo_id: r }) if *r == repo_id)),
        "branch list should be re-loaded, not stranded in flight"
    );
    assert!(has_status_refresh_effects(&effects, repo_id));
}

#[test]
fn repo_action_finished_reissues_inflight_sidebar_data_loads() {
    let mut repos: RepositoryRuntimes = Default::default();
    let id_alloc = AtomicU64::new(1);
    let mut state = AppState::test_default();
    let repo_id = RepoId(1);
    state.repos.push(RepoState::new_opening(
        repo_id,
        RepoSpec {
            workdir: PathBuf::from("/tmp/repo"),
        },
    ));
    state.active_repo = Some(repo_id);
    state.repos[0].open = Loadable::Ready(());

    state.repos[0].set_sidebar_data_request(SidebarDataRequest {
        worktrees: true,
        submodules: true,
        stashes: true,
        tags: false,
    });

    state.repos[0].loads_in_flight.request(LoadKind::Worktrees);
    state.repos[0].worktrees = Loadable::Loading;

    state.repos[0].loads_in_flight.request(LoadKind::Submodules);
    state.repos[0].submodules = Loadable::Loading;

    state.repos[0].loads_in_flight.request(LoadKind::Stashes);
    state.repos[0].stashes = Loadable::Loading;

    let effects = reduce(
        &mut repos,
        &id_alloc,
        &mut state,
        Msg::Internal(crate::msg::InternalMsg::RepoActionFinished {
            repo_id,
            action: RepoActionKind::StagePaths,
            result: Ok(()),
        }),
    );

    assert!(
        has_worktree_refresh_effect(&effects, repo_id),
        "worktrees should be re-loaded after a repo action, not stranded in NotLoaded"
    );
    assert!(
        has_submodule_load_effect(&effects, repo_id),
        "submodules should be re-loaded after a repo action, not stranded in NotLoaded"
    );
    assert!(
        has_stash_load_effect(&effects, repo_id),
        "stashes should be re-loaded after a repo action, not stranded in NotLoaded"
    );
}

#[test]
fn repo_action_finished_reissues_inflight_blame_and_commit_details() {
    let mut repos: RepositoryRuntimes = Default::default();
    let id_alloc = AtomicU64::new(1);
    let mut state = AppState::test_default();
    let repo_id = RepoId(1);
    state.repos.push(RepoState::new_opening(
        repo_id,
        RepoSpec {
            workdir: PathBuf::from("/tmp/repo"),
        },
    ));
    state.active_repo = Some(repo_id);

    // The user has a blame and a commit-details view open and still loading.
    state.repos[0].diff_state.blame_path = Some(PathBuf::from("src/main.rs"));
    state.repos[0].diff_state.blame_source = Some(gitcomet_core::domain::BlameSource::Revision(
        Some("HEAD".to_string()),
    ));
    state.repos[0].diff_state.blame = Loadable::Loading;
    state.repos[0].history_state.selected_commit = Some(CommitId("abc123".into()));
    state.repos[0].history_state.commit_details = Loadable::Loading;

    let effects = reduce(
        &mut repos,
        &id_alloc,
        &mut state,
        Msg::Internal(crate::msg::InternalMsg::RepoActionFinished {
            repo_id,
            action: RepoActionKind::StagePaths,
            result: Ok(()),
        }),
    );

    assert!(
        state.repos[0].diff_state.blame.is_loading(),
        "blame should be reset and re-loaded, not stranded on a spinner"
    );
    assert!(
        state.repos[0].history_state.commit_details.is_loading(),
        "commit details should be reset and re-loaded, not stranded on a spinner"
    );
    assert!(
        effects
            .iter()
            .any(|e| matches!(e, Effect::LoadBlame { repo_id: r, .. } if *r == repo_id)),
        "a fresh blame load should be dispatched"
    );
    assert!(
        effects
            .iter()
            .any(|e| matches!(e, Effect::LoadCommitDetails { repo_id: r, .. } if *r == repo_id)),
        "a fresh commit-details load should be dispatched"
    );
}

#[test]
fn repo_action_finished_reissues_selected_commit_diff() {
    let mut repos: RepositoryRuntimes = Default::default();
    let id_alloc = AtomicU64::new(1);
    let mut state = AppState::test_default();
    let repo_id = RepoId(1);
    state.repos.push(RepoState::new_opening(
        repo_id,
        RepoSpec {
            workdir: PathBuf::from("/tmp/repo"),
        },
    ));
    state.active_repo = Some(repo_id);

    // A historical commit's diff (a non-WorkingTree target) is open and loading. The old code only
    // re-issued WorkingTree diffs, leaving this one stranded.
    state.repos[0].diff_state.diff_target = Some(DiffTarget::commit(
        CommitId("abc123".into()),
        PathBuf::from("src/main.rs"),
    ));
    state.repos[0].diff_state.diff = Loadable::Loading;

    let effects = reduce(
        &mut repos,
        &id_alloc,
        &mut state,
        Msg::Internal(crate::msg::InternalMsg::RepoActionFinished {
            repo_id,
            action: RepoActionKind::StagePaths,
            result: Ok(()),
        }),
    );

    assert!(
        effects.iter().any(|e| matches!(
            e,
            Effect::LoadDiff {
                repo_id: r,
                target: DiffTarget::Commit { .. }
            } if *r == repo_id
        )),
        "a commit diff in flight should be re-loaded when its action completes"
    );
}

#[test]
fn repo_action_finished_invalidates_but_does_not_reissue_views_for_non_active_repo() {
    let mut repos: RepositoryRuntimes = Default::default();
    let id_alloc = AtomicU64::new(1);
    let mut state = AppState::test_default();
    let background = RepoId(1);
    let active = RepoId(2);
    state.repos.push(RepoState::new_opening(
        background,
        RepoSpec {
            workdir: PathBuf::from("/tmp/bg"),
        },
    ));
    state.repos.push(RepoState::new_opening(
        active,
        RepoSpec {
            workdir: PathBuf::from("/tmp/active"),
        },
    ));
    state.active_repo = Some(active);

    // The background repo had a branch load and a blame load in flight when its action completed.
    state.repos[0].loads_in_flight.request(LoadKind::Branches);
    state.repos[0].branches = Loadable::Loading;
    state.repos[0].diff_state.blame_path = Some(PathBuf::from("src/main.rs"));
    state.repos[0].diff_state.blame_source = Some(gitcomet_core::domain::BlameSource::Revision(
        Some("HEAD".to_string()),
    ));
    state.repos[0].diff_state.blame = Loadable::Loading;
    let old_epoch = state.repos[0].load_epoch;

    let effects = reduce(
        &mut repos,
        &id_alloc,
        &mut state,
        Msg::Internal(crate::msg::InternalMsg::RepoActionFinished {
            repo_id: background,
            action: RepoActionKind::StagePaths,
            result: Ok(()),
        }),
    );

    // The background repo's stale loads are still invalidated, so nothing is left stranded ...
    assert!(state.repos[0].load_epoch == old_epoch.next());
    assert!(has_cancel_repo_loads_effect(
        &effects, background, old_epoch
    ));
    assert!(matches!(state.repos[0].branches, Loadable::NotLoaded));
    assert!(matches!(
        state.repos[0].diff_state.blame,
        Loadable::NotLoaded
    ));
    // ... but its view-specific data is not eagerly re-issued; it reloads when next activated.
    assert!(
        !effects
            .iter()
            .any(|e| matches!(e, Effect::LoadBlame { repo_id: r, .. } if *r == background)),
        "a non-active repo should not eagerly re-load blame"
    );
    assert!(
        !effects
            .iter()
            .any(|e| matches!(e, Effect::References(ReferenceEffect::LoadBranches { repo_id: r }) if *r == background)),
        "a non-active repo should not eagerly re-load its branch list"
    );
}

#[test]
fn repo_opened_err_records_diagnostic() {
    let mut repos: RepositoryRuntimes = Default::default();
    let id_alloc = AtomicU64::new(1);
    let mut state = AppState::test_default();

    reduce(
        &mut repos,
        &id_alloc,
        &mut state,
        Msg::OpenRepo(PathBuf::from("/tmp/repo")),
    );

    let error = Error::new(ErrorKind::Backend("nope".to_string()));
    reduce(
        &mut repos,
        &id_alloc,
        &mut state,
        Msg::Internal(crate::msg::InternalMsg::RepoOpenedErr {
            repo_id: RepoId(1),
            spec: RepoSpec {
                workdir: PathBuf::from("/tmp/repo"),
            },
            error,
        }),
    );

    let repo_state = &state.repos[0];
    assert!(
        repo_state
            .feedback
            .last_error
            .as_deref()
            .is_some_and(|s| s.contains("nope"))
    );
    assert!(
        repo_state
            .feedback
            .diagnostics
            .iter()
            .any(|d| d.message.contains("nope"))
    );
    assert!(!repo_state.feedback.missing_on_disk);
}

#[test]
fn repo_opened_err_not_found_marks_repo_missing_without_reporting_an_error() {
    let mut repos: RepositoryRuntimes = Default::default();
    let id_alloc = AtomicU64::new(1);
    let mut state = AppState::test_default();

    reduce(
        &mut repos,
        &id_alloc,
        &mut state,
        Msg::OpenRepo(PathBuf::from("/tmp/missing-repo")),
    );

    let error = Error::new(ErrorKind::Io(std::io::ErrorKind::NotFound));
    reduce(
        &mut repos,
        &id_alloc,
        &mut state,
        Msg::Internal(crate::msg::InternalMsg::RepoOpenedErr {
            repo_id: RepoId(1),
            spec: RepoSpec {
                workdir: PathBuf::from("/tmp/missing-repo"),
            },
            error,
        }),
    );

    let repo_state = &state.repos[0];
    assert!(repo_state.feedback.missing_on_disk);
    assert!(repo_state.feedback.last_error.is_none());
    assert!(repo_state.feedback.diagnostics.is_empty());
    assert!(matches!(repo_state.open, Loadable::Error(_)));
}

#[test]
fn repo_opened_err_not_a_repository_shows_notification_and_does_not_add_repo() {
    let mut repos: RepositoryRuntimes = Default::default();
    let id_alloc = AtomicU64::new(1);
    let mut state = AppState::test_default();

    let invalid_repo = PathBuf::from("/tmp/not-a-repo");
    let normalized_invalid_repo = crate::store::reducer::normalize_repo_path(invalid_repo.clone());
    reduce(
        &mut repos,
        &id_alloc,
        &mut state,
        Msg::OpenRepo(invalid_repo.clone()),
    );

    let error = Error::new(ErrorKind::NotARepository);
    reduce(
        &mut repos,
        &id_alloc,
        &mut state,
        Msg::Internal(crate::msg::InternalMsg::RepoOpenedErr {
            repo_id: RepoId(1),
            spec: RepoSpec {
                workdir: invalid_repo.clone(),
            },
            error,
        }),
    );

    assert!(state.repos.is_empty());
    assert_eq!(state.active_repo, None);
    assert!(state.notifications.iter().any(|notification| {
        notification.kind == AppNotificationKind::Warning
            && notification.message
                == format!(
                    "No valid Git repository was found at {}.",
                    normalized_invalid_repo.display()
                )
    }));
}

#[test]
fn repo_opened_err_not_a_repository_opens_restored_fallback_tab() {
    let mut repos: RepositoryRuntimes = Default::default();
    let id_alloc = AtomicU64::new(1);
    let mut state = AppState::test_default();

    let dir = tempfile::tempdir().expect("tempdir");
    let invalid_repo = dir.path().join("invalid");
    let fallback_repo = dir.path().join("fallback");
    std::fs::create_dir_all(&invalid_repo).expect("create invalid repo dir");
    std::fs::create_dir_all(&fallback_repo).expect("create fallback repo dir");

    reduce(
        &mut repos,
        &id_alloc,
        &mut state,
        Msg::RestoreSession {
            open_repos: vec![invalid_repo.clone(), fallback_repo],
            active_repo: Some(invalid_repo.clone()),
        },
    );
    assert_eq!(state.active_repo, Some(RepoId(1)));
    assert!(matches!(state.repos[1].open, Loadable::NotLoaded));

    let effects = reduce(
        &mut repos,
        &id_alloc,
        &mut state,
        Msg::Internal(crate::msg::InternalMsg::RepoOpenedErr {
            repo_id: RepoId(1),
            spec: RepoSpec {
                workdir: invalid_repo,
            },
            error: Error::new(ErrorKind::NotARepository),
        }),
    );

    assert_eq!(state.repos.len(), 1);
    assert_eq!(state.active_repo, Some(RepoId(2)));
    assert_eq!(state.repos[0].id, RepoId(2));
    assert!(matches!(state.repos[0].open, Loadable::Loading));
    assert!(effects.iter().any(|effect| matches!(
        effect,
        Effect::OpenRepo { repo_id, .. } if *repo_id == RepoId(2)
    )));
}

#[test]
fn repo_opened_err_not_a_repository_allows_opening_another_repo_afterwards() {
    let mut repos: RepositoryRuntimes = Default::default();
    let id_alloc = AtomicU64::new(1);
    let mut state = AppState::test_default();

    reduce(
        &mut repos,
        &id_alloc,
        &mut state,
        Msg::OpenRepo(PathBuf::from("/tmp/not-a-repo")),
    );
    reduce(
        &mut repos,
        &id_alloc,
        &mut state,
        Msg::Internal(crate::msg::InternalMsg::RepoOpenedErr {
            repo_id: RepoId(1),
            spec: RepoSpec {
                workdir: PathBuf::from("/tmp/not-a-repo"),
            },
            error: Error::new(ErrorKind::NotARepository),
        }),
    );

    let effects = reduce(
        &mut repos,
        &id_alloc,
        &mut state,
        Msg::OpenRepo(PathBuf::from("/tmp/repo")),
    );

    assert_eq!(state.repos.len(), 1);
    assert_eq!(state.repos[0].id, RepoId(2));
    assert_eq!(
        state.repos[0].spec.workdir,
        super::reducer::normalize_repo_path(PathBuf::from("/tmp/repo"))
    );
    assert!(state.repos[0].open.is_loading());
    assert_eq!(state.active_repo, Some(RepoId(2)));
    assert!(
        effects
            .iter()
            .any(|e| matches!(e, Effect::OpenRepo { repo_id, .. } if *repo_id == RepoId(2)))
    );
    assert!(effects.iter().any(|e| matches!(
        e,
        Effect::Persistence(PersistenceEffect::PersistSession { .. })
    )));
}

#[test]
fn repo_opened_ok_loads_file_browser_for_active_repo_in_files_mode() {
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
    reduce(
        &mut repos,
        &id_alloc,
        &mut state,
        Msg::SetActiveRepo {
            repo_id: repo1,
            at: None,
        },
    );
    let effects = reduce(
        &mut repos,
        &id_alloc,
        &mut state,
        Msg::SetSidebarMode {
            mode: SidebarMode::Files,
        },
    );
    assert!(
        !effects
            .iter()
            .any(|effect| matches!(effect, Effect::LoadFileBrowser { .. })),
        "the Files tab must wait for the repository handle before starting a walk"
    );

    // The repo was activated before its open completed; the open completing
    // must kick the file browser listing for the Files sidebar.
    let spec = state.repos[0].spec.clone();
    let workdir = spec.workdir.to_string_lossy().into_owned();
    let effects = reduce(
        &mut repos,
        &id_alloc,
        &mut state,
        Msg::Internal(crate::msg::InternalMsg::RepoOpenedOk {
            repository_mode: gitcomet_core::domain::RepositoryMode::WorkingTree,
            head_commit: None,
            preferences: None,
            repo_id: repo1,
            spec,
            repo: Arc::new(DummyRepo::new(&workdir)),
        }),
    );
    assert!(
        effects.iter().any(|effect| matches!(
            effect,
            Effect::LoadFileBrowser { repo_id, .. } if *repo_id == repo1
        )),
        "expected RepoOpenedOk to load the file browser, got {effects:?}"
    );
}

fn state_with_action_in_flight(repo_id: RepoId, workdir: &str) -> AppState {
    let mut state = AppState::test_default();
    state.repos.push(RepoState::new_opening(
        repo_id,
        RepoSpec {
            workdir: super::reducer::normalize_repo_path(PathBuf::from(workdir)),
        },
    ));
    state.active_repo = Some(repo_id);
    state.repos[0].local_actions_in_flight = 1;
    state
}

#[test]
fn rename_branch_collision_opens_prompt_without_recording_a_repo_error() {
    let mut repos: RepositoryRuntimes = Default::default();
    let id_alloc = AtomicU64::new(1);
    let repo_id = RepoId(1);
    let mut state = state_with_action_in_flight(repo_id, "/tmp/repo");
    let prompt = crate::model::BranchExistsPromptState {
        repo_id,
        name: "feature".to_string(),
        target: "old".to_string(),
        operation: crate::model::BranchExistsPromptOperation::RenameBranch {
            old_name: "old".to_string(),
        },
    };

    let effects = reduce(
        &mut repos,
        &id_alloc,
        &mut state,
        Msg::Internal(crate::msg::InternalMsg::BranchAlreadyExists {
            action: crate::msg::RepoActionKind::RenameBranch,
            prompt: prompt.clone(),
        }),
    );

    assert_eq!(state.branch_exists_prompt, Some(prompt));
    assert_eq!(state.repos[0].local_actions_in_flight, 0);
    assert!(state.repos[0].feedback.last_error.is_none());
    assert!(state.repos[0].feedback.diagnostics.is_empty());
    assert!(
        effects
            .iter()
            .any(|effect| matches!(effect, Effect::References(ReferenceEffect::LoadBranches { repo_id: id }) if *id == repo_id))
    );
}

#[test]
fn repo_action_finished_in_worktree_opens_new_tab_and_finishes_action() {
    let mut repos: RepositoryRuntimes = Default::default();
    let id_alloc = AtomicU64::new(2);
    let repo_id = RepoId(1);
    let mut state = state_with_action_in_flight(repo_id, "/tmp/repo");
    let worktree = super::reducer::normalize_repo_path(PathBuf::from("/tmp/repo-feature-worktree"));

    let effects = reduce(
        &mut repos,
        &id_alloc,
        &mut state,
        Msg::Internal(crate::msg::InternalMsg::RepoActionFinishedInWorktree {
            repo_id,
            action: crate::msg::RepoActionKind::CheckoutBranch,
            worktree_path: worktree.clone(),
            result: Ok(()),
        }),
    );

    assert_eq!(state.repos.len(), 2);
    let opened = state
        .repos
        .iter()
        .find(|repo| repo.spec.workdir == worktree)
        .expect("the worktree is opened as a tab");
    assert_eq!(state.active_repo, Some(opened.id));
    assert!(effects.iter().any(|effect| matches!(
        effect,
        Effect::OpenRepo { repo_id: id, path } if *id == opened.id && *path == worktree
    )));
    assert_eq!(state.repos[0].local_actions_in_flight, 0);
    assert!(state.repos[0].feedback.last_error.is_none());
    assert!(state.repos[0].feedback.diagnostics.is_empty());
}

#[test]
fn repo_action_finished_in_worktree_activates_existing_tab() {
    let mut repos: RepositoryRuntimes = Default::default();
    let id_alloc = AtomicU64::new(3);
    let repo_id = RepoId(1);
    let worktree_repo_id = RepoId(2);
    let mut state = state_with_action_in_flight(repo_id, "/tmp/repo");
    let worktree = super::reducer::normalize_repo_path(PathBuf::from("/tmp/repo-feature-worktree"));
    state.repos.push(RepoState::new_opening(
        worktree_repo_id,
        RepoSpec {
            workdir: worktree.clone(),
        },
    ));

    let effects = reduce(
        &mut repos,
        &id_alloc,
        &mut state,
        Msg::Internal(crate::msg::InternalMsg::RepoActionFinishedInWorktree {
            repo_id,
            action: crate::msg::RepoActionKind::CreateBranchAndCheckout,
            worktree_path: worktree,
            result: Ok(()),
        }),
    );

    assert_eq!(
        state.repos.len(),
        2,
        "no duplicate tab for an open worktree"
    );
    assert_eq!(state.active_repo, Some(worktree_repo_id));
    assert!(
        !effects
            .iter()
            .any(|effect| matches!(effect, Effect::OpenRepo { .. }))
    );
    assert_eq!(state.repos[0].local_actions_in_flight, 0);
}

#[test]
fn repo_action_finished_in_worktree_keeps_error_and_does_not_open_on_failure() {
    let mut repos: RepositoryRuntimes = Default::default();
    let id_alloc = AtomicU64::new(2);
    let repo_id = RepoId(1);
    let mut state = state_with_action_in_flight(repo_id, "/tmp/repo");

    let effects = reduce(
        &mut repos,
        &id_alloc,
        &mut state,
        Msg::Internal(crate::msg::InternalMsg::RepoActionFinishedInWorktree {
            repo_id,
            action: crate::msg::RepoActionKind::RenameBranch,
            worktree_path: PathBuf::from("/tmp/repo-feature-worktree"),
            result: Err(gitcomet_core::error::Error::new(
                gitcomet_core::error::ErrorKind::Backend(
                    "local changes would be overwritten".into(),
                ),
            )),
        }),
    );

    assert_eq!(state.repos.len(), 1, "a failed action opens nothing");
    assert_eq!(state.active_repo, Some(repo_id));
    assert!(
        !effects
            .iter()
            .any(|effect| matches!(effect, Effect::OpenRepo { .. }))
    );
    assert_eq!(state.repos[0].local_actions_in_flight, 0);
    assert!(state.repos[0].feedback.last_error.is_some());
    assert!(
        state.repos[0]
            .feedback
            .diagnostics
            .iter()
            .any(|diagnostic| diagnostic.kind == crate::model::DiagnosticKind::Error)
    );
}

//! Finishing, updating and integrating Git Flow branches from the store: the
//! commands, their routing from the merge and rebase controls, the
//! remembered remote-delete choice and the retry after a sign-in prompt.

use crate::model::{
    AppState, CommandLogKind, FlowFetchState, GitFlowFacts, Loadable, RepoId, RepoState,
    RepositoryPreferenceUpdate,
};
use crate::msg::{
    Effect, GitFlowCommandKind, GitFlowMsg, GitFlowRun, Msg, PersistenceEffect, ReferenceEffect,
    RepoCommandEffect, RepoCommandKind,
};
use crate::store::reduce;
use crate::store::reducer::repo_command_replay_msg_for_test;
use crate::store::repository_runtime::RepositoryRuntimes;
use gitcomet_core::domain::{CommitId, RepoSpec, RepositoryRequirement};
use gitcomet_core::error::{Error, ErrorKind};
use gitcomet_core::git_flow::facts::{FlowFacts, LocalBranch, NamedTip};
use gitcomet_core::git_flow::finish::FinishOptions;
use gitcomet_core::git_flow::inputs::{ConfigEntry, GitFlowInputs};
use gitcomet_core::git_flow::integrate::IntegrateOptions;
use gitcomet_core::git_flow::plan::{FlowCommand, FlowPlan, FlowStep, WorktreeCleanup};
use gitcomet_core::git_flow::record::{FlowPause, PausedOperation};
use gitcomet_core::git_flow::snapshot::GitFlowSnapshot;
use gitcomet_core::git_flow::update::{UpdateMethod, UpdateOptions};
use gitcomet_core::services::CommandOutput;
use std::path::PathBuf;
use std::sync::Arc;
use std::sync::atomic::AtomicU64;

const REPO: RepoId = RepoId(1);

fn state_with(paused: Option<PausedOperation>) -> AppState {
    let mut state = AppState::test_default();
    state.repos.push(RepoState::new_opening(
        REPO,
        RepoSpec {
            workdir: "/tmp/repo".into(),
        },
    ));
    let repo = &mut state.repos[0];
    repo.set_open(Loadable::Ready(()));
    repo.set_head_branch(Loadable::Ready("feature/x".into()));
    let snapshot = GitFlowSnapshot::from_inputs(&GitFlowInputs {
        config: vec![ConfigEntry::new("gitflow.branch.master", Some("main"))],
        ..GitFlowInputs::default()
    });
    repo.set_git_flow(Loadable::Ready(GitFlowSnapshot { paused, ..snapshot }));
    state.active_repo = Some(REPO);
    state
}

fn paused_finish() -> Option<PausedOperation> {
    Some(PausedOperation::Own {
        command: FlowCommand::Finish {
            type_id: "feature".to_owned(),
            branch: "feature/x".to_owned(),
            worktree: None,
        },
        pause: Some(FlowPause::Merge),
        moved: Vec::new(),
        tag: None,
    })
}

fn tip() -> CommitId {
    CommitId("a".repeat(40).into())
}

fn finish_command() -> (FinishOptions, FlowPlan) {
    let options = FinishOptions {
        type_id: "feature".to_owned(),
        branch: "feature/x".to_owned(),
        method: gitcomet_core::git_flow::finish::MergeMethod::MergeCommit,
        rebase_first: false,
        tag: None,
        update: Vec::new(),
        update_from_branch: false,
        delete_branch: true,
        remove_worktree: false,
        delete_remote: true,
        push: false,
        fast_forward_stale: true,
        merge_message: None,
        update_message: None,
        squash_message: None,
        hooks: gitcomet_core::services::GitHooks::Run,
    };
    let plan = FlowPlan {
        command: FlowCommand::Finish {
            type_id: "feature".to_owned(),
            branch: "feature/x".to_owned(),
            worktree: None,
        },
        steps: vec![
            FlowStep::Checkout {
                branch: "develop".to_owned(),
            },
            FlowStep::DeleteBranch {
                branch: "feature/x".to_owned(),
            },
        ],
        reads: Vec::new(),
    };
    (options, plan)
}

fn finish_msg() -> Msg {
    let (options, plan) = finish_command();
    Msg::GitFlow(GitFlowMsg::Finish {
        repo_id: REPO,
        options,
        plan,
    })
}

/// What a finish's local steps printed before its push failed.
fn finished_locally() -> Option<Box<CommandOutput>> {
    Some(Box::new(CommandOutput::empty_success("git flow")))
}

fn kind(command: GitFlowCommandKind) -> RepoCommandKind {
    RepoCommandKind::GitFlow(command)
}

fn update_command() -> (UpdateOptions, FlowPlan) {
    let options = UpdateOptions {
        type_id: "feature".to_owned(),
        branch: "feature/x".to_owned(),
        method: UpdateMethod::Rebase,
        fast_forward_stale: true,
    };
    let plan = FlowPlan {
        command: FlowCommand::Update {
            type_id: "feature".to_owned(),
            branch: "feature/x".to_owned(),
        },
        steps: vec![FlowStep::Rebase {
            branch: "feature/x".to_owned(),
            onto: "develop".to_owned(),
            from: tip(),
        }],
        reads: Vec::new(),
    };
    (options, plan)
}

fn integrate_command() -> (IntegrateOptions, FlowPlan) {
    let options = IntegrateOptions {
        push: true,
        ..IntegrateOptions::new("develop")
    };
    let plan = FlowPlan {
        command: FlowCommand::Integrate {
            branch: "develop".to_owned(),
            into: "main".to_owned(),
        },
        steps: vec![FlowStep::Checkout {
            branch: "develop".to_owned(),
        }],
        reads: Vec::new(),
    };
    (options, plan)
}

fn every_command() -> Vec<(Msg, GitFlowCommandKind)> {
    let (options, plan) = finish_command();
    let (update, update_plan) = update_command();
    let (integrate, integrate_plan) = integrate_command();
    vec![
        (
            Msg::GitFlow(GitFlowMsg::Update {
                repo_id: REPO,
                options: update.clone(),
                plan: update_plan.clone(),
            }),
            GitFlowCommandKind::Update {
                recorded: false,
                options: update,
                plan: update_plan,
            },
        ),
        (
            Msg::GitFlow(GitFlowMsg::Integrate {
                repo_id: REPO,
                options: integrate.clone(),
                plan: integrate_plan.clone(),
            }),
            GitFlowCommandKind::Integrate {
                recorded: false,
                options: integrate,
                plan: integrate_plan,
                finished_locally: None,
            },
        ),
        (
            finish_msg(),
            GitFlowCommandKind::Finish {
                recorded: false,
                options: Box::new(options),
                plan,
                finished_locally: None,
            },
        ),
        (
            Msg::GitFlow(GitFlowMsg::Continue { repo_id: REPO }),
            GitFlowCommandKind::Continue {
                worktree_cleanup: None,
                finished_locally: None,
            },
        ),
        (
            Msg::GitFlow(GitFlowMsg::Abort { repo_id: REPO }),
            GitFlowCommandKind::Abort,
        ),
        (
            Msg::GitFlow(GitFlowMsg::RetryPush { repo_id: REPO }),
            GitFlowCommandKind::RetryPush {
                finished_locally: None,
            },
        ),
        (
            Msg::GitFlow(GitFlowMsg::DiscardRecord { repo_id: REPO }),
            GitFlowCommandKind::DiscardRecord,
        ),
        (
            Msg::GitFlow(GitFlowMsg::Undo { repo_id: REPO }),
            GitFlowCommandKind::Undo,
        ),
    ]
}

fn run(state: &mut AppState, message: Msg) -> Vec<Effect> {
    let mut repos = RepositoryRuntimes::default();
    reduce(&mut repos, &AtomicU64::new(2), state, message)
}

fn linked_finish() -> Msg {
    let (mut options, mut plan) = finish_command();
    options.remove_worktree = true;
    plan.command = FlowCommand::Finish {
        type_id: options.type_id.clone(),
        branch: options.branch.clone(),
        worktree: Some("/tmp/main".into()),
    };
    plan.steps.insert(
        0,
        FlowStep::RemoveWorktree {
            branch: options.branch.clone(),
            path: "/tmp/repo".into(),
        },
    );
    Msg::GitFlow(GitFlowMsg::Finish {
        repo_id: REPO,
        options,
        plan,
    })
}

#[test]
fn linked_worktree_cleanup_needs_exclusive_access_even_when_resuming() {
    let (options, mut plan) = finish_command();
    let finish = |plan| {
        kind(GitFlowCommandKind::Finish {
            recorded: false,
            options: Box::new(options.clone()),
            plan,
            finished_locally: None,
        })
    };
    assert!(!finish(plan.clone()).requires_exclusive_worktree_access());
    for step in [
        FlowStep::RemoveWorktree {
            branch: options.branch.clone(),
            path: "/tmp/repo".into(),
        },
        FlowStep::DetachWorktree {
            branch: options.branch.clone(),
            path: "/tmp/repo".into(),
        },
    ] {
        plan.steps[0] = step;
        assert!(finish(plan.clone()).requires_exclusive_worktree_access());
    }
    let resume = kind(GitFlowCommandKind::Continue {
        worktree_cleanup: None,
        finished_locally: None,
    });
    assert!(resume.requires_exclusive_worktree_access());
}

#[test]
fn finish_uses_the_open_target_tab_and_closes_the_source_only_after_removal() {
    let mut state = state_with(None);
    let target = RepoId(2);
    let mut tab = RepoState::new_opening(
        target,
        RepoSpec {
            workdir: "/tmp/main".into(),
        },
    );
    tab.set_open(Loadable::Ready(()));
    state.repos.push(tab);
    let effects = run(&mut state, linked_finish());
    assert_eq!(state.active_repo, Some(target));
    assert_eq!(state.repos.len(), 2);
    let command = effects
        .into_iter()
        .find_map(|effect| match effect {
            Effect::RepoCommand(RepoCommandEffect::GitFlow(run)) if run.repo_id == target => {
                Some(run.command)
            }
            _ => None,
        })
        .unwrap();
    assert_eq!(state.repos[0].local_actions_in_flight, 0);
    assert_eq!(state.repos[1].local_actions_in_flight, 1);
    let effects = run(
        &mut state,
        Msg::Internal(kind(command).finished(target, Ok(CommandOutput::empty_success("git flow")))),
    );
    assert_eq!(state.repos.len(), 1);
    assert_eq!(state.repos[0].id, target);
    assert!(effects.iter().any(|effect| matches!(
        effect, Effect::Persistence(PersistenceEffect::PersistSession { repo_id: Some(id), .. }) if *id == target
    )));
}

#[test]
fn finish_waits_for_the_selected_branch_before_offering_cleanup() {
    let mut state = state_with(None);
    facts_listing_remote_branch(&mut state, true);
    run(
        &mut state,
        Msg::GitFlow(GitFlowMsg::LoadFacts {
            repo_id: REPO,
            request: FinishOptions::dialog_facts_request("hotfix", "hotfix/fix"),
            fetch: None,
        }),
    );
    assert_eq!(
        state.repos[0].git_flow_facts.as_ref().unwrap().facts,
        Loadable::Loading
    );
}

#[test]
fn switching_tabs_keeps_the_open_for_a_confirmed_finish_running() {
    let mut state = state_with(None);
    run(&mut state, linked_finish());
    run(&mut state, Msg::SetActiveRepo { repo_id: REPO });
    assert!(state.repos[1].open.is_loading());
    assert!(state.repos[1].pending.git_flow_finish.is_some());
}

#[test]
fn a_failed_target_open_drops_the_command_and_a_fresh_finish_retries_the_open() {
    let mut state = state_with(None);
    run(&mut state, linked_finish());
    let target = RepoId(2);
    run(
        &mut state,
        Msg::Internal(crate::msg::InternalMsg::RepoOpenedErr {
            repo_id: target,
            spec: RepoSpec {
                workdir: "/tmp/main".into(),
            },
            error: Error::new(ErrorKind::Backend("cannot open worktree".to_owned())),
        }),
    );
    assert!(state.repos[1].pending.git_flow_finish.is_none());
    state.active_repo = Some(REPO);
    let effects = run(&mut state, linked_finish());
    assert!(
        effects
            .iter()
            .any(|effect| matches!(effect, Effect::OpenRepo { repo_id, .. } if *repo_id == target))
    );
    assert!(state.repos[1].pending.git_flow_finish.is_some());
}

#[test]
fn finish_opens_a_closed_target_before_dispatching_the_command() {
    let mut state = state_with(None);
    let effects = run(&mut state, linked_finish());
    assert_eq!(state.active_repo, Some(RepoId(2)));
    assert!(effects.iter().any(|effect| matches!(
        effect, Effect::OpenRepo { repo_id: RepoId(2), path } if path == std::path::Path::new("/tmp/main")
    )));
    assert!(!effects.iter().any(|e| matches!(e, Effect::RepoCommand(_))));

    let effects = run(
        &mut state,
        Msg::Internal(crate::msg::InternalMsg::RepoOpenedOk {
            repository_mode: gitcomet_core::domain::RepositoryMode::WorkingTree,
            head_commit: None,
            preferences: None,
            repo_id: RepoId(2),
            spec: RepoSpec {
                workdir: "/tmp/main".into(),
            },
            repo: Arc::new(super::DummyRepo::new("/tmp/main")),
        }),
    );
    let command = effects
        .into_iter()
        .find_map(|effect| match effect {
            Effect::RepoCommand(RepoCommandEffect::GitFlow(run)) if run.repo_id == RepoId(2) => {
                Some(run.command)
            }
            _ => None,
        })
        .unwrap();
    assert!(matches!(command, GitFlowCommandKind::Finish { .. }));
    let error = Error::new(ErrorKind::Backend("conflict".to_owned()));
    run(
        &mut state,
        Msg::Internal(kind(command).finished(RepoId(2), Err(error))),
    );
    assert_eq!(state.repos.len(), 2);
    assert_eq!(state.active_repo, Some(RepoId(2)));
    let continued = GitFlowCommandKind::Continue {
        worktree_cleanup: Some(WorktreeCleanup::Removed("/tmp/repo".into())),
        finished_locally: None,
    };
    run(
        &mut state,
        Msg::Internal(
            kind(continued).finished(RepoId(2), Ok(CommandOutput::empty_success("git flow"))),
        ),
    );
    assert_eq!(state.repos.len(), 1);
    assert_eq!(state.repos[0].id, RepoId(2));
}

#[test]
fn each_command_message_runs_exactly_its_command() {
    for (message, expected) in every_command() {
        let mut state = state_with(None);
        state.repos[0]
            .head_gitlink_paths
            .insert(PathBuf::from("vendor/lib"));
        assert!(message.class().requires_git);
        assert_eq!(
            message.repository_requirement(),
            Some((REPO, RepositoryRequirement::WorkingTree))
        );

        let effects = run(&mut state, message);

        assert!(
            matches!(
                effects.as_slice(),
                [Effect::RepoCommand(RepoCommandEffect::GitFlow(GitFlowRun {
                    repo_id: REPO,
                    command,
                    auth: None,
                }))] if *command == expected
            ),
            "{expected:?}: {effects:?}"
        );
        let repo = &state.repos[0];
        assert_eq!(repo.local_actions_in_flight, 1, "{expected:?}");
        assert_eq!(
            repo.head_gitlink_paths.is_empty(),
            expected != GitFlowCommandKind::DiscardRecord,
            "only head-changing commands clear head caches: {expected:?}"
        );
    }
}

#[test]
fn a_finished_command_releases_its_count_and_reloads_the_snapshot_tags_and_worktrees() {
    for ix in 0..every_command().len() {
        for result in [
            Ok(CommandOutput::empty_success("git flow")),
            Err(Error::new(ErrorKind::Backend("refused".into()))),
        ] {
            let (message, command) = every_command().swap_remove(ix);
            let mut state = state_with(None);
            run(&mut state, message);

            let effects = run(
                &mut state,
                Msg::Internal(kind(command.clone()).finished(REPO, result)),
            );

            assert_eq!(state.repos[0].local_actions_in_flight, 0, "{command:?}");
            assert!(
                effects.iter().any(|effect| matches!(
                    effect,
                    Effect::GitFlow(crate::msg::GitFlowEffect::Load { repo_id: REPO })
                )),
                "{command:?}: {effects:?}"
            );
            let tags = effects.iter().any(|effect| {
                matches!(
                    effect,
                    Effect::References(ReferenceEffect::LoadTags { repo_id: REPO })
                )
            });
            assert_eq!(
                tags,
                command != GitFlowCommandKind::DiscardRecord,
                "{command:?}"
            );
            let worktrees = effects
                .iter()
                .any(|effect| matches!(effect, Effect::LoadWorktrees { repo_id: REPO }));
            assert_eq!(worktrees, tags, "checkout or detach after {command:?}");
        }
    }
}

#[test]
fn a_finish_lists_its_steps_and_a_failed_push_is_marked_for_retry() {
    let (options, plan) = finish_command();
    let mut state = state_with(None);
    run(&mut state, finish_msg());
    run(
        &mut state,
        Msg::Internal(
            kind(GitFlowCommandKind::Finish {
                recorded: false,
                options: Box::new(options.clone()),
                plan: plan.clone(),
                finished_locally: None,
            })
            .finished(REPO, Ok(CommandOutput::empty_success("git flow"))),
        ),
    );
    let entry = state.repos[0].feedback.command_log.last().expect("logged");
    assert_eq!(
        entry.summary,
        "Git Flow: Finished feature/x\n• Check out develop\n• Delete feature/x"
    );
    assert_eq!(entry.kind, CommandLogKind::GitFlowUndoableFinish);

    run(&mut state, finish_msg());
    run(
        &mut state,
        Msg::Internal(
            kind(GitFlowCommandKind::Finish {
                recorded: false,
                options: Box::new(options),
                plan,
                finished_locally: Some(Box::new(CommandOutput {
                    stdout: "Merge feature/x into develop".to_owned(),
                    stderr: "merge note".to_owned(),
                    ..CommandOutput::empty_success("git flow")
                })),
            })
            .finished(REPO, Err(Error::new(ErrorKind::Backend("rejected".into())))),
        ),
    );
    let entry = state.repos[0].feedback.command_log.last().expect("logged");
    assert_eq!(entry.kind, CommandLogKind::GitFlowPushFailed);
    assert_eq!(&*entry.stdout, "Merge feature/x into develop");
    assert_eq!(&*entry.stderr, "merge note\nrejected");
    assert!(
        entry
            .summary
            .starts_with("Git Flow: Finished locally, but the push failed"),
        "{}",
        entry.summary
    );
}

#[test]
fn only_a_finish_that_neither_pushed_nor_failed_is_marked_undoable() {
    let (options, plan) = finish_command();
    let mut pushing = plan.clone();
    pushing.steps.push(FlowStep::Push {
        remote: "origin".to_owned(),
        branches: Vec::new(),
        tag: None,
        delete: None,
    });
    let logged = |plan: FlowPlan, result| {
        let mut state = state_with(None);
        run(&mut state, finish_msg());
        let command = GitFlowCommandKind::Finish {
            recorded: false,
            options: Box::new(options.clone()),
            plan,
            finished_locally: None,
        };
        run(
            &mut state,
            Msg::Internal(kind(command).finished(REPO, result)),
        );
        state.repos[0]
            .feedback
            .command_log
            .last()
            .expect("logged")
            .kind
    };
    let ok = || Ok(CommandOutput::empty_success("git flow"));
    let refused = || Err(Error::new(ErrorKind::Backend("refused".into())));

    assert_eq!(
        logged(plan.clone(), ok()),
        CommandLogKind::GitFlowUndoableFinish
    );
    assert_eq!(logged(pushing, ok()), CommandLogKind::GitFlow);
    assert_eq!(logged(plan, refused()), CommandLogKind::GitFlow);
}

#[test]
fn an_update_and_an_integrate_list_their_steps_and_a_failed_integrate_push_is_marked() {
    let (update, update_plan) = update_command();
    let (integrate, integrate_plan) = integrate_command();
    let finished = |state: &mut AppState, command, result| {
        run(state, Msg::Internal(kind(command).finished(REPO, result)));
        state.repos[0]
            .feedback
            .command_log
            .last()
            .expect("logged")
            .clone()
    };
    let mut state = state_with(None);

    let entry = finished(
        &mut state,
        GitFlowCommandKind::Update {
            recorded: false,
            options: update,
            plan: update_plan,
        },
        Ok(CommandOutput::empty_success("git flow")),
    );
    assert_eq!(
        entry.summary,
        "Git Flow: Updated feature/x\n• Rebase feature/x onto develop"
    );
    let entry = finished(
        &mut state,
        GitFlowCommandKind::Integrate {
            recorded: false,
            options: integrate.clone(),
            plan: integrate_plan.clone(),
            finished_locally: None,
        },
        Ok(CommandOutput::empty_success("git flow")),
    );
    assert_eq!(
        entry.summary,
        "Git Flow: Integrated develop\n• Check out develop"
    );
    let entry = finished(
        &mut state,
        GitFlowCommandKind::Integrate {
            recorded: false,
            options: integrate,
            plan: integrate_plan,
            finished_locally: finished_locally(),
        },
        Err(Error::new(ErrorKind::Backend("rejected".into()))),
    );
    assert_eq!(entry.kind, CommandLogKind::GitFlowPushFailed);
    assert!(
        entry
            .summary
            .starts_with("Git Flow: Integrated locally, but the push failed"),
        "{}",
        entry.summary
    );
}

#[test]
fn continue_and_abort_of_a_merge_or_rebase_act_on_a_paused_finish() {
    for (message, expected) in [
        (
            Msg::RebaseContinue { repo_id: REPO },
            GitFlowCommandKind::Continue {
                worktree_cleanup: None,
                finished_locally: None,
            },
        ),
        (
            Msg::RebaseAbort { repo_id: REPO },
            GitFlowCommandKind::Abort,
        ),
        (Msg::MergeAbort { repo_id: REPO }, GitFlowCommandKind::Abort),
    ] {
        let mut state = state_with(paused_finish());

        let effects = run(&mut state, message);

        assert!(
            matches!(
                effects.as_slice(),
                [Effect::RepoCommand(RepoCommandEffect::GitFlow(GitFlowRun { command, .. }))]
                    if *command == expected
            ),
            "{expected:?}: {effects:?}"
        );
    }
}

#[test]
fn a_plain_merge_or_rebase_is_never_taken_for_a_paused_finish() {
    for message in [
        Msg::RebaseContinue { repo_id: REPO },
        Msg::RebaseAbort { repo_id: REPO },
        Msg::MergeAbort { repo_id: REPO },
    ] {
        let mut state = state_with(None);
        state.repos[0].set_merge_commit_message(Loadable::Ready(Some("Merge".into())));
        let name: &'static str = (&message).into();

        let effects = run(&mut state, message);

        assert!(
            matches!(
                effects.as_slice(),
                [Effect::RepoCommand(
                    RepoCommandEffect::RebaseContinue { .. }
                        | RepoCommandEffect::RebaseAbort { .. }
                        | RepoCommandEffect::MergeAbort { .. }
                )]
            ),
            "{name}: {effects:?}"
        );
    }
}

#[test]
fn a_merge_beside_a_push_paused_or_half_aborted_command_keeps_its_own_controls() {
    let command = FlowCommand::Finish {
        type_id: "feature".to_owned(),
        branch: "feature/x".to_owned(),
        worktree: None,
    };
    let paused = [
        PausedOperation::Own {
            command: command.clone(),
            pause: Some(FlowPause::Push),
            moved: Vec::new(),
            tag: None,
        },
        PausedOperation::Own {
            command: command.clone(),
            pause: None,
            moved: Vec::new(),
            tag: None,
        },
        PausedOperation::Aborting { command },
    ];
    for paused in paused {
        for message in [
            Msg::RebaseContinue { repo_id: REPO },
            Msg::RebaseAbort { repo_id: REPO },
            Msg::MergeAbort { repo_id: REPO },
        ] {
            let mut state = state_with(Some(paused.clone()));
            state.repos[0].set_merge_commit_message(Loadable::Ready(Some("Merge".into())));
            let name: &'static str = (&message).into();

            let effects = run(&mut state, message);

            assert!(
                matches!(
                    effects.as_slice(),
                    [Effect::RepoCommand(
                        RepoCommandEffect::RebaseContinue { .. }
                            | RepoCommandEffect::RebaseAbort { .. }
                            | RepoCommandEffect::MergeAbort { .. }
                    )]
                ),
                "{paused:?} {name}: {effects:?}"
            );
        }
    }
}

fn facts_listing_remote_branch(state: &mut AppState, listed: bool) {
    let (options, _) = finish_command();
    let tip = tip();
    state.repos[0].set_git_flow_facts(Some(GitFlowFacts {
        request: FinishOptions::dialog_facts_request(&options.type_id, &options.branch),
        fetch: FlowFetchState::Succeeded,
        facts: Loadable::Ready(Arc::new(FlowFacts {
            head: Some("feature/x".to_owned()),
            branches: vec![LocalBranch {
                name: "feature/x".to_owned(),
                tip: tip.clone(),
                remote: None,
            }],
            remote_branches: Some(
                listed
                    .then(|| NamedTip {
                        name: "feature/x".to_owned(),
                        tip,
                    })
                    .into_iter()
                    .collect(),
            ),
            tags: Vec::new(),
            worktrees: Vec::new(),
            main_worktree: "/repo".into(),
            home: None,
            revisions: Vec::new(),
            topic: None,
            worktree: None,
            defaults: None,
        })),
    }));
}

#[test]
fn a_finish_remembers_the_remote_delete_choice_only_when_it_was_offered() {
    for listed in [true, false] {
        let mut state = state_with(None);
        facts_listing_remote_branch(&mut state, listed);

        let effects = run(&mut state, finish_msg());

        let remembered: Vec<_> = effects
            .iter()
            .filter_map(|effect| match effect {
                Effect::Persistence(PersistenceEffect::UpdateRepositoryPreferences {
                    update: RepositoryPreferenceUpdate::FlowDeleteRemote { type_id, delete },
                    ..
                }) => Some((type_id.as_str(), *delete)),
                _ => None,
            })
            .collect();
        let expected: &[(&str, bool)] = if listed { &[("feature", true)] } else { &[] };
        assert_eq!(remembered, expected, "listed: {listed}");
        assert_eq!(effects.len(), 1 + usize::from(listed));
    }
}

#[test]
fn a_retry_after_sign_in_continues_once_the_finish_recorded_progress() {
    let (options, plan) = finish_command();
    let replay = |command| repo_command_replay_msg_for_test(REPO, kind(command));
    assert!(matches!(
        replay(GitFlowCommandKind::Finish {
            recorded: false,
            options: Box::new(options.clone()),
            plan: plan.clone(),
            finished_locally: finished_locally(),
        }),
        Some(Msg::GitFlow(GitFlowMsg::Continue { repo_id: REPO }))
    ));
    assert!(matches!(
        replay(GitFlowCommandKind::Finish {
            recorded: false,
            options: Box::new(options.clone()),
            plan: plan.clone(),
            finished_locally: None,
        }),
        Some(Msg::GitFlow(GitFlowMsg::Finish { repo_id: REPO, options: sent_options, plan: sent_plan }))
            if sent_options == options && sent_plan == plan
    ));
    assert!(matches!(
        replay(GitFlowCommandKind::Continue {
            worktree_cleanup: None,
            finished_locally: finished_locally(),
        }),
        Some(Msg::GitFlow(GitFlowMsg::Continue { repo_id: REPO }))
    ));
    assert!(matches!(
        replay(GitFlowCommandKind::RetryPush {
            finished_locally: finished_locally(),
        }),
        Some(Msg::GitFlow(GitFlowMsg::RetryPush { repo_id: REPO }))
    ));
    let (integrate, integrate_plan) = integrate_command();
    assert!(matches!(
        replay(GitFlowCommandKind::Integrate {
            recorded: false,
            options: integrate.clone(),
            plan: integrate_plan.clone(),
            finished_locally: finished_locally(),
        }),
        Some(Msg::GitFlow(GitFlowMsg::Continue { repo_id: REPO }))
    ));
    assert!(matches!(
        replay(GitFlowCommandKind::Integrate {
            recorded: false,
            options: integrate.clone(),
            plan: integrate_plan.clone(),
            finished_locally: None,
        }),
        Some(Msg::GitFlow(GitFlowMsg::Integrate { repo_id: REPO, options: sent_options, plan: sent_plan }))
            if sent_options == integrate && sent_plan == integrate_plan
    ));
    let (update, update_plan) = update_command();
    for local in [
        GitFlowCommandKind::Update {
            recorded: false,
            options: update,
            plan: update_plan,
        },
        GitFlowCommandKind::Abort,
        GitFlowCommandKind::DiscardRecord,
    ] {
        assert!(replay(local.clone()).is_none(), "{local:?}");
    }
}

#[test]
fn recorded_updates_and_integrations_retry_signing_through_continue() {
    let (update, plan) = update_command();
    let (integrate, integration) = integrate_command();
    for mut command in [
        GitFlowCommandKind::Update {
            options: update,
            plan,
            recorded: false,
        },
        GitFlowCommandKind::Integrate {
            options: integrate,
            plan: integration,
            recorded: false,
            finished_locally: None,
        },
    ] {
        command.mark_recorded();
        assert!(!command.push_failed());
        assert!(matches!(
            repo_command_replay_msg_for_test(REPO, kind(command)),
            Some(Msg::GitFlow(GitFlowMsg::Continue { repo_id: REPO }))
        ));
    }
}

#[test]
fn a_retried_command_carries_the_staged_sign_in() {
    let auth = gitcomet_core::auth::StagedGitAuth {
        kind: gitcomet_core::auth::GitAuthKind::Passphrase,
        username: None,
        secret: "s".into(),
        challenge: None,
    };
    let mut effect = Effect::RepoCommand(RepoCommandEffect::GitFlow(GitFlowRun {
        repo_id: REPO,
        command: GitFlowCommandKind::Continue {
            worktree_cleanup: None,
            finished_locally: None,
        },
        auth: None,
    }));
    *effect
        .git_auth_slot()
        .expect("Git Flow commands take a sign-in") = Some(auth);
    assert!(matches!(
        effect,
        Effect::RepoCommand(RepoCommandEffect::GitFlow(GitFlowRun { auth: Some(_), .. }))
    ));
}

fn git(repo: &std::path::Path, args: &[&str]) {
    let output = gitcomet_core::test_support::git_fixture::git_command()
        .current_dir(repo)
        .args(args)
        .output()
        .unwrap();
    assert!(output.status.success(), "git {args:?}: {output:?}");
}

fn failed_finish(sign_tag: bool) -> GitFlowCommandKind {
    use crate::store::executor::TaskExecutor;
    use crate::store::tests::effects::schedule_effect_with_state_for_test;
    use gitcomet_core::git_flow::facts::gather;
    use gitcomet_core::git_flow::finish::{MergeMethod, finish_plan};
    use gitcomet_core::git_flow::settings::FlowPreset;
    use gitcomet_core::git_flow::setup::save_settings;
    use gitcomet_core::services::{CancellationToken, GitBackend};

    let dir = tempfile::tempdir().unwrap();
    let workdir = dir.path();
    git(workdir, &["init", "-q", "-b", "main"]);
    gitcomet_core::test_support::git_fixture::append_config(
        workdir,
        &[
            ("user.name", "Test"),
            ("user.email", "test@example.com"),
            ("commit.gpgsign", "false"),
        ],
    );
    git(workdir, &["commit", "-q", "--allow-empty", "-m", "init"]);
    let backend: Arc<dyn GitBackend> = Arc::new(gitcomet_git_gix::GixBackend);
    let handle = backend.open(workdir).unwrap();
    let config = FlowPreset::Classic.config("main");
    let token = CancellationToken::new();
    save_settings(handle.as_ref(), &config, &token).unwrap();
    let (type_id, branch) = if sign_tag {
        ("release", "release/1.4")
    } else {
        ("feature", "feature/x")
    };
    git(workdir, &["checkout", "-q", "-b", branch, "develop"]);
    git(workdir, &["commit", "-q", "--allow-empty", "-m", "work"]);
    let missing = workdir.join("missing-remote.git");
    git(
        workdir,
        &["remote", "add", "origin", missing.to_str().unwrap()],
    );
    let topic = config.topics.iter().find(|topic| topic.id == type_id);
    let request = gitcomet_core::git_flow::facts::FactsRequest::for_branch(branch);
    let facts = gather(handle.as_ref(), &config, &request, &token).unwrap();
    let mut options = FinishOptions {
        method: MergeMethod::MergeCommit,
        push: !sign_tag,
        ..FinishOptions::defaults(&config, topic.unwrap(), branch, &facts, None)
    };
    if sign_tag {
        git(
            workdir,
            &["config", "gpg.program", "missing-signing-program"],
        );
        options.tag.as_mut().unwrap().signing =
            gitcomet_core::services::TagSigning::Sign { key: None };
    }
    let plan = finish_plan(&config, &facts, &options).unwrap();
    let mut state = state_with(None);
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
            command: GitFlowCommandKind::Finish {
                recorded: false,
                options: Box::new(options),
                plan,
                finished_locally: None,
            },
            auth: None,
        })),
    );
    executor.join();

    let (command, result) = receiver
        .try_iter()
        .find_map(|message| match message {
            Msg::Internal(crate::msg::InternalMsg::GitOperationFinished { message, .. }) => {
                match *message {
                    crate::msg::InternalMsg::RepoCommandFinished {
                        command, result, ..
                    } => Some((command, result)),
                    _ => None,
                }
            }
            _ => None,
        })
        .expect("the command finished");
    assert!(result.is_err());
    let RepoCommandKind::GitFlow(command) = command else {
        panic!("{command:?}");
    };
    command
}

#[test]
fn sign_in_after_tag_signing_fails_resumes_the_recorded_finish() {
    let command = failed_finish(true);
    assert!(!command.push_failed());
    assert!(matches!(
        repo_command_replay_msg_for_test(REPO, kind(command)),
        Some(Msg::GitFlow(GitFlowMsg::Continue { repo_id: REPO }))
    ));
}

#[test]
fn a_finish_whose_push_alone_fails_is_marked_for_retry_push() {
    let command = failed_finish(false);
    let local = command.finished_locally().expect("only the push failed");
    assert!(
        local.stdout.contains("Merge feature/x into develop"),
        "{local:?}"
    );
}

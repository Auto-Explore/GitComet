//! Starting a Git Flow branch: the dialog's fetch and facts, and the command.

use crate::model::{
    AppState, CommandSource, FlowFetchState, FlowPreflight, GitFlowFacts, Loadable, RepoId,
    RepoState,
};
use crate::msg::{
    Effect, GitFlowCommandKind, GitFlowEffect, GitFlowInternalMsg, GitFlowMsg, GitFlowRun,
    InternalMsg, Msg, RepoCommandEffect, RepoCommandKind,
};
use crate::store::reduce;
use crate::store::repository_runtime::RepositoryRuntimes;
use gitcomet_core::domain::{RepoSpec, RepositoryRequirement};
use gitcomet_core::error::{Error, ErrorKind};
use gitcomet_core::git_flow::facts::{FactsRequest, FlowFacts};
use gitcomet_core::git_flow::inputs::{ConfigEntry, GitFlowInputs};
use gitcomet_core::git_flow::plan::{FlowCommand, FlowFetch, FlowPlan, FlowStep, StartOptions};
use gitcomet_core::git_flow::preflight::{
    CheckAction, CheckMethod, FlowCheck, FlowPrediction, MergeInput,
};
use gitcomet_core::git_flow::snapshot::GitFlowSnapshot;
use gitcomet_core::services::CommandOutput;
use std::path::PathBuf;
use std::sync::Arc;
use std::sync::atomic::AtomicU64;

const REPO: RepoId = RepoId(1);

fn configured_state() -> AppState {
    let mut state = AppState::test_default();
    state.repos.push(RepoState::new_opening(
        REPO,
        RepoSpec {
            workdir: "/tmp/repo".into(),
        },
    ));
    let repo = &mut state.repos[0];
    repo.set_open(Loadable::Ready(()));
    repo.set_remotes(Loadable::Ready(vec![gitcomet_core::domain::Remote {
        name: "origin".into(),
        url: None,
        default_branch: None,
    }]));
    repo.set_head_branch(Loadable::Ready("develop".into()));
    repo.set_git_flow(Loadable::Ready(GitFlowSnapshot::from_inputs(
        &GitFlowInputs {
            config: vec![ConfigEntry::new("gitflow.branch.master", Some("main"))],
            ..GitFlowInputs::default()
        },
    )));
    state.active_repo = Some(REPO);
    state
}

fn request(start_point: &str) -> FactsRequest {
    FactsRequest {
        revisions: vec![start_point.to_owned()],
        ..FactsRequest::default()
    }
}

fn fetch() -> FlowFetch {
    FlowFetch {
        remote: "origin".to_owned(),
        refspecs: vec!["+refs/heads/develop:refs/remotes/origin/develop".to_owned()],
    }
}

fn load_facts(start_point: &str, fetch: Option<FlowFetch>) -> Msg {
    Msg::GitFlow(GitFlowMsg::LoadFacts {
        repo_id: REPO,
        request: request(start_point),
        fetch,
    })
}

fn facts() -> FlowFacts {
    FlowFacts {
        head: Some("develop".to_owned()),
        branches: Vec::new(),
        remote_branches: None,
        tags: Vec::new(),
        worktrees: Vec::new(),
        main_worktree: "/repo".into(),
        home: None,
        revisions: Vec::new(),
        topic: None,
        worktree: None,
        defaults: None,
    }
}

fn facts_read(revision: u64, start_point: &str, facts: FlowFacts, preliminary: bool) -> Msg {
    Msg::Internal(InternalMsg::GitFlow(GitFlowInternalMsg::FactsLoaded {
        repo_id: REPO,
        revision,
        request: request(start_point),
        result: Ok(Arc::new(facts)),
        preliminary,
    }))
}

fn facts_loads(effects: &[Effect]) -> Vec<(&FactsRequest, bool)> {
    effects
        .iter()
        .filter_map(|effect| match effect {
            Effect::GitFlow(GitFlowEffect::LoadFacts {
                repo_id: REPO,
                request,
                preliminary,
                ..
            }) => Some((request, *preliminary)),
            _ => None,
        })
        .collect()
}

fn dialog_facts(state: &AppState) -> &GitFlowFacts {
    state.repos[0].git_flow_facts.as_ref().expect("facts asked")
}

#[test]
fn closing_the_dialog_cancels_the_facts_refresh_and_ignores_its_result() {
    let mut state = configured_state();
    let mut repos = RepositoryRuntimes::default();
    let ids = AtomicU64::new(2);
    let effects = reduce(&mut repos, &ids, &mut state, load_facts("develop", None));
    let [Effect::GitFlow(GitFlowEffect::LoadFacts { cancellation, .. })] = &effects[..] else {
        panic!("expected a facts refresh");
    };
    let revision = state.repos[0].git_flow_facts_rev;
    assert!(!cancellation.is_cancelled());
    reduce(
        &mut repos,
        &ids,
        &mut state,
        Msg::GitFlow(GitFlowMsg::CancelCheck { repo_id: REPO }),
    );
    assert!(cancellation.is_cancelled());
    reduce(
        &mut repos,
        &ids,
        &mut state,
        facts_read(revision, "develop", facts(), false),
    );
    assert_ne!(
        dialog_facts(&state).facts,
        Loadable::Ready(Arc::new(facts()))
    );
}

#[test]
fn a_new_dialog_rejects_a_late_read_even_for_the_same_branch() {
    let mut state = configured_state();
    let mut repos = RepositoryRuntimes::default();
    let ids = AtomicU64::new(2);
    reduce(&mut repos, &ids, &mut state, load_facts("develop", None));
    let old = state.repos[0].git_flow_facts_rev;
    reduce(&mut repos, &ids, &mut state, load_facts("develop", None));
    reduce(
        &mut repos,
        &ids,
        &mut state,
        facts_read(old, "develop", facts(), false),
    );
    assert_eq!(dialog_facts(&state).facts, Loadable::Loading);
}

#[test]
fn editing_the_start_point_preserves_the_fetch_and_its_failure() {
    let mut state = configured_state();
    let mut repos = RepositoryRuntimes::default();
    let ids = AtomicU64::new(2);
    reduce(
        &mut repos,
        &ids,
        &mut state,
        load_facts("develop", Some(fetch())),
    );
    let edit = |point| {
        Msg::GitFlow(GitFlowMsg::ChangeStartPoint {
            repo_id: REPO,
            request: request(point),
        })
    };
    let effects = reduce(&mut repos, &ids, &mut state, edit("main"));
    assert_eq!(facts_loads(&effects), [(&request("main"), true)]);
    assert_eq!(effects.len(), 1);
    let finished = RepoCommandKind::FetchRefspecs {
        remote: fetch().remote,
        refspecs: fetch().refspecs,
    }
    .finished(REPO, Err(Error::new(ErrorKind::Backend("offline".into()))));
    let effects = reduce(&mut repos, &ids, &mut state, Msg::Internal(finished));
    assert_eq!(facts_loads(&effects), [(&request("main"), false)]);
    reduce(&mut repos, &ids, &mut state, edit("develop"));
    assert_eq!(dialog_facts(&state).fetch, FlowFetchState::Failed);
}

#[test]
fn only_the_latest_merge_preview_can_complete_and_a_refresh_invalidates_it() {
    let mut state = configured_state();
    let mut repos = RepositoryRuntimes::default();
    let ids = AtomicU64::new(2);
    reduce(&mut repos, &ids, &mut state, load_facts("develop", None));
    let rev = state.repos[0].git_flow_facts_rev;
    reduce(
        &mut repos,
        &ids,
        &mut state,
        facts_read(rev, "develop", facts(), false),
    );
    let check = |revision, method| {
        Msg::GitFlow(GitFlowMsg::CheckPlan {
            repo_id: REPO,
            revision,
            checks: Arc::from([FlowCheck {
                step: 0,
                action: CheckAction::Merge {
                    method,
                    source: MergeInput::Missing,
                    target: MergeInput::Missing,
                },
            }]),
        })
    };
    let rev = state.repos[0].git_flow_facts_rev;
    let effects = reduce(
        &mut repos,
        &ids,
        &mut state,
        check(rev, CheckMethod::Rebase),
    );
    let [
        Effect::GitFlow(GitFlowEffect::CheckPlan {
            revision,
            cancellation,
            ..
        }),
    ] = &effects[..]
    else {
        panic!("{effects:?}");
    };
    assert!(!cancellation.is_cancelled());
    assert!(
        reduce(
            &mut repos,
            &ids,
            &mut state,
            check(rev, CheckMethod::Rebase)
        )
        .is_empty()
    );
    reduce(
        &mut repos,
        &ids,
        &mut state,
        check(*revision, CheckMethod::Squash),
    );
    assert!(cancellation.is_cancelled());
    let done = |revision| {
        Msg::Internal(InternalMsg::GitFlow(GitFlowInternalMsg::PlanChecked {
            repo_id: REPO,
            revision,
            result: Ok(Arc::from([FlowPrediction::Clean])),
        }))
    };
    reduce(&mut repos, &ids, &mut state, done(*revision));
    assert!(matches!(
        state.repos[0].git_flow_preflight,
        FlowPreflight::Checking { .. }
    ));
    let rev = state.repos[0].git_flow_facts_rev;
    reduce(&mut repos, &ids, &mut state, done(rev));
    assert!(matches!(&state.repos[0].git_flow_preflight,
        FlowPreflight::Ready { checks, result: Ok(_) } if matches!(checks[0].action, CheckAction::Merge { method: CheckMethod::Squash, .. })
    ));
    reduce(&mut repos, &ids, &mut state, load_facts("develop", None));
    let rev = state.repos[0].git_flow_facts_rev;
    assert!(
        reduce(
            &mut repos,
            &ids,
            &mut state,
            check(rev, CheckMethod::Squash)
        )
        .is_empty()
    );
    assert!(matches!(
        state.repos[0].git_flow_preflight,
        FlowPreflight::Refreshing { .. }
    ));
}

#[test]
fn facts_without_a_fetch_load_at_once() {
    let mut state = configured_state();
    let mut repos = RepositoryRuntimes::default();
    let ids = AtomicU64::new(2);
    let message = load_facts("develop", None);
    assert_eq!(
        message.repository_requirement(),
        Some((REPO, RepositoryRequirement::WorkingTree))
    );

    let effects = reduce(&mut repos, &ids, &mut state, message);

    assert_eq!(facts_loads(&effects), [(&request("develop"), false)]);
    assert_eq!(effects.len(), 1, "{effects:?}");
    assert_eq!(dialog_facts(&state).fetch, FlowFetchState::Skipped);
    assert_eq!(dialog_facts(&state).facts, Loadable::Loading);
}

#[test]
fn when_remotes_are_still_loading_the_dialog_fetches_only_after_finding_its_remote() {
    for configured in [true, false] {
        let mut state = configured_state();
        state.repos[0].set_remotes(Loadable::Loading);
        let mut repos = RepositoryRuntimes::default();
        let ids = AtomicU64::new(2);
        let effects = reduce(
            &mut repos,
            &ids,
            &mut state,
            load_facts("develop", Some(fetch())),
        );
        assert!(matches!(
            effects.as_slice(),
            [Effect::GitFlow(GitFlowEffect::LoadFacts { .. })]
        ));
        let revision = state.repos[0].git_flow_facts_rev;
        let mut read = facts();
        read.remote_branches = configured.then(Vec::new);
        let effects = reduce(
            &mut repos,
            &ids,
            &mut state,
            facts_read(revision, "develop", read, false),
        );
        if configured {
            assert!(matches!(
                effects.as_slice(),
                [Effect::RepoCommand(RepoCommandEffect::FetchRefspecs { .. })]
            ));
            assert_eq!(dialog_facts(&state).fetch, FlowFetchState::Running(fetch()));
            assert!(matches!(
                state.repos[0].git_flow_preflight,
                FlowPreflight::Refreshing { .. }
            ));
        } else {
            assert!(effects.is_empty());
            assert_eq!(dialog_facts(&state).fetch, FlowFetchState::Skipped);
            assert!(matches!(
                state.repos[0].git_flow_preflight,
                FlowPreflight::Idle
            ));
        }
    }
}

#[test]
fn local_facts_load_at_once_and_again_after_the_dialog_fetch_whether_it_succeeds_or_fails() {
    for succeeded in [true, false] {
        let mut state = configured_state();
        let mut repos = RepositoryRuntimes::default();
        let ids = AtomicU64::new(2);

        let effects = reduce(
            &mut repos,
            &ids,
            &mut state,
            load_facts("develop", Some(fetch())),
        );
        assert_eq!(facts_loads(&effects), [(&request("develop"), true)]);
        assert!(
            matches!(
                effects.as_slice(),
                [_, Effect::RepoCommand(RepoCommandEffect::FetchRefspecs { repo_id: REPO, remote, refspecs, .. })]
                    if *remote == fetch().remote && *refspecs == fetch().refspecs
            ),
            "{effects:?}"
        );
        assert_eq!(dialog_facts(&state).fetch, FlowFetchState::Running(fetch()));

        let result = if succeeded {
            Ok(CommandOutput::empty_success("git fetch"))
        } else {
            Err(Error::new(ErrorKind::Backend("offline".into())))
        };
        let finished = RepoCommandKind::FetchRefspecs {
            remote: fetch().remote,
            refspecs: fetch().refspecs,
        }
        .finished(REPO, result);
        let effects = reduce(&mut repos, &ids, &mut state, Msg::Internal(finished));

        assert_eq!(facts_loads(&effects), [(&request("develop"), false)]);
        let expected = if succeeded {
            FlowFetchState::Succeeded
        } else {
            FlowFetchState::Failed
        };
        assert_eq!(dialog_facts(&state).fetch, expected);
        assert_eq!(state.repos[0].pull_in_flight, 0);
    }
}

#[test]
fn local_facts_show_during_the_fetch_but_never_replace_the_read_after_it() {
    let mut state = configured_state();
    let mut repos = RepositoryRuntimes::default();
    let ids = AtomicU64::new(2);
    reduce(
        &mut repos,
        &ids,
        &mut state,
        load_facts("develop", Some(fetch())),
    );
    let local = FlowFacts {
        head: Some("local".to_owned()),
        ..facts()
    };
    let preliminary = state.repos[0].git_flow_facts_rev;
    reduce(
        &mut repos,
        &ids,
        &mut state,
        facts_read(preliminary, "develop", local.clone(), true),
    );
    assert_eq!(
        dialog_facts(&state).facts,
        Loadable::Ready(Arc::new(local.clone()))
    );

    let finished = RepoCommandKind::FetchRefspecs {
        remote: fetch().remote,
        refspecs: fetch().refspecs,
    }
    .finished(REPO, Ok(CommandOutput::empty_success("git fetch")));
    reduce(&mut repos, &ids, &mut state, Msg::Internal(finished));
    assert!(matches!(
        state.repos[0].git_flow_preflight,
        FlowPreflight::Refreshing { .. }
    ));
    let revision = state.repos[0].git_flow_facts_rev;
    reduce(
        &mut repos,
        &ids,
        &mut state,
        facts_read(revision, "develop", facts(), false),
    );
    reduce(
        &mut repos,
        &ids,
        &mut state,
        facts_read(preliminary, "develop", local, true),
    );
    assert!(matches!(
        state.repos[0].git_flow_preflight,
        FlowPreflight::Idle
    ));

    assert_eq!(
        dialog_facts(&state).facts,
        Loadable::Ready(Arc::new(facts()))
    );
}

fn last_log_source(state: &AppState) -> CommandSource {
    state.repos[0]
        .feedback
        .command_log
        .last()
        .expect("logged")
        .source
}

#[test]
fn the_dialog_fetch_is_logged_in_the_background_whether_it_succeeds_or_fails() {
    for succeeded in [true, false] {
        let mut state = configured_state();
        let mut repos = RepositoryRuntimes::default();
        let ids = AtomicU64::new(2);
        reduce(
            &mut repos,
            &ids,
            &mut state,
            load_facts("develop", Some(fetch())),
        );
        let dialog_fetch = || RepoCommandKind::FetchRefspecs {
            remote: fetch().remote,
            refspecs: fetch().refspecs,
        };
        let result = if succeeded {
            Ok(CommandOutput::empty_success("git fetch"))
        } else {
            Err(Error::new(ErrorKind::Backend("offline".into())))
        };

        let finished = dialog_fetch().finished(REPO, result);
        reduce(&mut repos, &ids, &mut state, Msg::Internal(finished));

        assert_eq!(last_log_source(&state), CommandSource::Background);

        let again = dialog_fetch().finished(REPO, Ok(CommandOutput::empty_success("git fetch")));
        reduce(&mut repos, &ids, &mut state, Msg::Internal(again));
        assert_eq!(
            last_log_source(&state),
            CommandSource::User,
            "the same fetch once the dialog's finished"
        );
    }
}

fn needs_sign_in(command: &str) -> Error {
    use gitcomet_core::auth::{AuthChallenge, AuthOutcome, GitAuthKind};
    use gitcomet_core::error::{GitFailure, GitFailureId};
    let stderr =
        "fatal: could not read Username for 'https://example.com': terminal prompts disabled\n";
    Error::new(ErrorKind::Git(
        GitFailure::new(
            command,
            GitFailureId::CommandFailed,
            Some(128),
            Vec::new(),
            stderr.as_bytes().to_vec(),
            Some(stderr.trim_end().into()),
        )
        .with_auth_outcome(AuthOutcome::NeedsInput(AuthChallenge {
            kind: GitAuthKind::UsernamePassword,
            prompt: "Username for 'https://example.com':".into(),
            key_path: None,
            key_fingerprint: None,
            refused_credential_at: None,
        })),
    ))
}

#[test]
fn cancelling_sign_in_finishes_the_dialog_fetch_with_a_warning() {
    let _lock = crate::store::tests::staged_auth_test_lock();
    let mut state = configured_state();
    let mut repos = RepositoryRuntimes::default();
    let ids = AtomicU64::new(2);
    reduce(
        &mut repos,
        &ids,
        &mut state,
        load_facts("develop", Some(fetch())),
    );
    let finished = RepoCommandKind::FetchRefspecs {
        remote: fetch().remote,
        refspecs: fetch().refspecs,
    }
    .finished(REPO, Err(needs_sign_in("git fetch origin")));
    reduce(&mut repos, &ids, &mut state, Msg::Internal(finished));
    assert!(state.auth_prompt.is_some());
    let effects = reduce(&mut repos, &ids, &mut state, Msg::CancelAuthPrompt);
    assert_eq!(dialog_facts(&state).fetch, FlowFetchState::Failed);
    assert_eq!(facts_loads(&effects), [(&request("develop"), false)]);
}

#[test]
fn a_fetch_the_sign_in_prompt_takes_stays_running_until_its_retry_finishes() {
    let _lock = crate::store::tests::staged_auth_test_lock();
    let mut state = configured_state();
    let mut repos = RepositoryRuntimes::default();
    let ids = AtomicU64::new(2);
    let fetch_kind = || RepoCommandKind::FetchRefspecs {
        remote: fetch().remote,
        refspecs: fetch().refspecs,
    };
    reduce(
        &mut repos,
        &ids,
        &mut state,
        load_facts("develop", Some(fetch())),
    );

    let effects = reduce(
        &mut repos,
        &ids,
        &mut state,
        Msg::Internal(fetch_kind().finished(REPO, Err(needs_sign_in("git fetch origin")))),
    );
    assert!(
        state.auth_prompt.is_some(),
        "the sign-in prompt took the failure"
    );
    assert_eq!(dialog_facts(&state).fetch, FlowFetchState::Running(fetch()));
    assert_eq!(
        facts_loads(&effects),
        [(&request("develop"), true)],
        "local facts meanwhile"
    );

    let effects = reduce(
        &mut repos,
        &ids,
        &mut state,
        Msg::Internal(fetch_kind().finished(REPO, Ok(CommandOutput::empty_success("git fetch")))),
    );
    assert_eq!(dialog_facts(&state).fetch, FlowFetchState::Succeeded);
    assert_eq!(facts_loads(&effects), [(&request("develop"), false)]);
}

#[test]
fn another_fetch_finishing_does_not_load_the_facts() {
    let mut state = configured_state();
    let mut repos = RepositoryRuntimes::default();
    let ids = AtomicU64::new(2);
    reduce(
        &mut repos,
        &ids,
        &mut state,
        load_facts("develop", Some(fetch())),
    );

    let other = RepoCommandKind::FetchRefspecs {
        remote: "origin".to_owned(),
        refspecs: vec!["refs/tags/*:refs/tags/*".to_owned()],
    }
    .finished(REPO, Ok(CommandOutput::empty_success("git fetch")));
    let effects = reduce(&mut repos, &ids, &mut state, Msg::Internal(other));

    assert!(facts_loads(&effects).is_empty(), "{effects:?}");
    assert_eq!(dialog_facts(&state).fetch, FlowFetchState::Running(fetch()));
    assert_eq!(last_log_source(&state), CommandSource::User);
}

#[test]
fn only_the_facts_of_the_current_request_are_kept() {
    let mut state = configured_state();
    let mut repos = RepositoryRuntimes::default();
    let ids = AtomicU64::new(2);
    reduce(&mut repos, &ids, &mut state, load_facts("develop", None));
    reduce(&mut repos, &ids, &mut state, load_facts("v1.0", None));
    let rev = state.repos[0].git_flow_facts_rev;

    reduce(
        &mut repos,
        &ids,
        &mut state,
        facts_read(rev, "develop", facts(), false),
    );
    assert_eq!(dialog_facts(&state).facts, Loadable::Loading);
    assert_eq!(state.repos[0].git_flow_facts_rev, rev);

    reduce(
        &mut repos,
        &ids,
        &mut state,
        facts_read(rev, "v1.0", facts(), false),
    );
    assert_eq!(
        dialog_facts(&state).facts,
        Loadable::Ready(Arc::new(facts()))
    );
    assert_ne!(state.repos[0].git_flow_facts_rev, rev);

    // A new request keeps the shown facts until its own arrive.
    reduce(&mut repos, &ids, &mut state, load_facts("main", None));
    assert_eq!(
        dialog_facts(&state).facts,
        Loadable::Ready(Arc::new(facts()))
    );
}

#[test]
fn facts_are_not_asked_without_git_flow_settings() {
    let mut state = configured_state();
    state.repos[0].set_git_flow(Loadable::Ready(GitFlowSnapshot::default()));
    let mut repos = RepositoryRuntimes::default();
    let ids = AtomicU64::new(2);

    let effects = reduce(
        &mut repos,
        &ids,
        &mut state,
        load_facts("develop", Some(fetch())),
    );

    assert!(effects.is_empty(), "{effects:?}");
    assert_eq!(state.repos[0].git_flow_facts, None);
}

fn start_command() -> (StartOptions, FlowPlan) {
    let options = StartOptions {
        type_id: "feature".to_owned(),
        name: "x".to_owned(),
        start_point: "develop".to_owned(),
        fast_forward: true,
        allow_another: false,
        worktree: false,
    };
    let plan = FlowPlan {
        command: FlowCommand::Start {
            type_id: "feature".to_owned(),
            branch: "feature/x".to_owned(),
        },
        steps: vec![FlowStep::Checkout {
            branch: "feature/x".to_owned(),
        }],
        reads: Vec::new(),
    };
    (options, plan)
}

#[test]
fn start_runs_one_head_changing_command() {
    let mut state = configured_state();
    state.repos[0]
        .head_gitlink_paths
        .insert(PathBuf::from("vendor/lib"));
    let mut repos = RepositoryRuntimes::default();
    let ids = AtomicU64::new(2);
    let (options, plan) = start_command();
    let message = Msg::GitFlow(GitFlowMsg::Start {
        repo_id: REPO,
        options: options.clone(),
        plan: plan.clone(),
    });
    assert!(message.class().requires_git);
    assert_eq!(
        message.repository_requirement(),
        Some((REPO, RepositoryRequirement::WorkingTree))
    );

    let effects = reduce(&mut repos, &ids, &mut state, message);

    let expected = GitFlowCommandKind::Start { options, plan };
    assert!(
        matches!(
            effects.as_slice(),
            [Effect::RepoCommand(RepoCommandEffect::GitFlow(GitFlowRun { repo_id: REPO, command, auth: None }))]
                if *command == expected
        ),
        "{effects:?}"
    );
    let repo = &state.repos[0];
    assert_eq!(repo.local_actions_in_flight, 1);
    assert!(repo.head_gitlink_paths.is_empty(), "head caches cleared");
}

#[test]
fn a_finished_start_releases_its_count_and_reloads_the_snapshot() {
    for result in [
        Ok(CommandOutput::empty_success("git flow")),
        Err(Error::new(ErrorKind::Backend(
            "changed since the preview".into(),
        ))),
    ] {
        let succeeded = result.is_ok();
        let mut state = configured_state();
        let mut repos = RepositoryRuntimes::default();
        let ids = AtomicU64::new(2);
        let (options, plan) = start_command();
        reduce(
            &mut repos,
            &ids,
            &mut state,
            Msg::GitFlow(GitFlowMsg::Start {
                repo_id: REPO,
                options: options.clone(),
                plan: plan.clone(),
            }),
        );

        let kind = RepoCommandKind::GitFlow(GitFlowCommandKind::Start { options, plan });
        let effects = reduce(
            &mut repos,
            &ids,
            &mut state,
            Msg::Internal(kind.finished(REPO, result)),
        );

        let repo = &state.repos[0];
        assert_eq!(repo.local_actions_in_flight, 0, "succeeded: {succeeded}");
        assert!(
            effects.iter().any(|effect| matches!(
                effect,
                Effect::GitFlow(GitFlowEffect::Load { repo_id: REPO })
            )),
            "{effects:?}"
        );
        let entry = repo.feedback.command_log.last().expect("logged");
        if succeeded {
            assert_eq!(entry.summary, "Git Flow: Started feature/x");
        }
    }
}

/// A start in a new worktree, which Git has made at `path`.
fn worktree_start(path: PathBuf) -> RepoCommandKind {
    let (options, mut plan) = start_command();
    plan.steps = vec![FlowStep::AddWorktree {
        branch: "feature/x".to_owned(),
        start_point: "develop".to_owned(),
        at: gitcomet_core::domain::CommitId("b".repeat(40).into()),
        path,
    }];
    RepoCommandKind::GitFlow(GitFlowCommandKind::Start {
        options: StartOptions {
            worktree: true,
            ..options
        },
        plan,
    })
}

#[test]
fn a_start_in_a_new_worktree_opens_it_once_it_succeeds() {
    let dir = tempfile::tempdir().unwrap();
    let worktree = gitcomet_core::path_utils::canonicalize_or_original(dir.path().to_path_buf());
    let failed = Error::new(ErrorKind::Backend("git refused".into()));
    for (result, opens) in [
        (Err(failed), false),
        (Ok(CommandOutput::empty_success("git flow")), true),
    ] {
        let mut state = configured_state();
        let mut repos = RepositoryRuntimes::default();
        let ids = AtomicU64::new(2);

        let effects = reduce(
            &mut repos,
            &ids,
            &mut state,
            Msg::Internal(worktree_start(worktree.clone()).finished(REPO, result)),
        );

        let opened = state
            .repos
            .iter()
            .find(|repo| repo.spec.workdir == worktree);
        assert_eq!(opened.is_some(), opens);
        assert_eq!(
            effects
                .iter()
                .any(|effect| matches!(effect, Effect::OpenRepo { path, .. } if *path == worktree)),
            opens
        );
        if let Some(opened) = opened {
            assert_eq!(state.active_repo, Some(opened.id));
        }
    }
}

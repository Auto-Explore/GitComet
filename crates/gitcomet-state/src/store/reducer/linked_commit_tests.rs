//! A commit in a submodule tab recorded in its parent's tab and pushed
//! submodule first.
use super::linked_commit::*;
use super::test_inputs::clock;
use crate::model::{
    AppState, AuthPromptKind, AuthPromptState, AuthPromptStatus, AuthRetryOperation, CommitRequest,
    LinkedCommitStage, LinkedPushChoice, RepoId, RepoState, SubmoduleRecord, SubmoduleShelve,
    default_parent_message,
};
use crate::msg::{Effect, RepoCommandEffect, RepoCommandKind};
use crate::store::repository_runtime::RepositoryRuntimes;
use gitcomet_core::domain::{CommitId, RepoSpec, SubmodulePointer};
use gitcomet_core::error::{Error, ErrorKind};
use gitcomet_core::services::{
    CommandOutput, CommitOperationOutcome, GitHooks, PullMode, SafePushAfterCommitDecision,
};
use gitcomet_core::submodule_push::UnpushedSubmodulePointers;
use std::path::{Path, PathBuf};

const PARENT: RepoId = RepoId(1);
const CHILD: RepoId = RepoId(2);

fn repo(id: RepoId, workdir: &str, superprojects: &[&str]) -> RepoState {
    let mut repo = RepoState::new_opening(
        id,
        RepoSpec {
            workdir: PathBuf::from(workdir),
        },
    );
    repo.superprojects = superprojects.iter().map(PathBuf::from).collect();
    repo
}

/// `lib` is a submodule of `app` at `vendor/lib`, both open.
fn state() -> AppState {
    let mut state = AppState::test_default();
    state.repos.push(repo(PARENT, "/w/app", &[]));
    state
        .repos
        .push(repo(CHILD, "/w/app/vendor/lib", &["/w/app"]));
    state
}

fn request(message: &str, push: bool) -> CommitRequest {
    CommitRequest {
        message: message.into(),
        amend: false,
        push_after_commit: push,
        hooks: GitHooks::Skip,
    }
}

fn outcome(head: &str) -> CommitOperationOutcome {
    CommitOperationOutcome {
        local_branch: Some("main".into()),
        pre_head: Some(CommitId(format!("{head}-before").into())),
        post_head: Some(CommitId(head.into())),
    }
}

fn failure(message: &str) -> Error {
    Error::new(ErrorKind::Backend(message.into()))
}

fn output() -> CommandOutput {
    CommandOutput::default()
}

fn stage(state: &AppState) -> Option<&LinkedCommitStage> {
    state.linked_commit.as_ref().map(|plan| &plan.stage)
}

fn notices(state: &AppState, seq: u64) -> Vec<String> {
    state
        .notifications_after(seq)
        .iter()
        .map(|notice| notice.message.clone())
        .collect()
}

fn start(state: &mut AppState, push: bool) -> Vec<Effect> {
    commit(
        &clock(),
        state,
        CHILD,
        request("Fix x\n\nbody", push),
        "",
        None,
    )
}

/// Runs the plan up to the submodule push.
fn pushing_child(state: &mut AppState) -> RepositoryRuntimes {
    let repos = RepositoryRuntimes::default();
    start(state, true);
    child_commit_finished(&clock(), state, CHILD, &Ok(outcome("c1")));
    recorded(&clock(), &repos, state, PARENT, Ok(outcome("p1")));
    repos
}

fn safe_push_of(effects: &[Effect]) -> Option<(RepoId, Option<String>, GitHooks)> {
    effects.iter().find_map(|effect| match effect {
        Effect::RepoCommand(RepoCommandEffect::SafePushAfterCommit {
            repo_id, context, ..
        }) => Some((
            *repo_id,
            context.post_head.as_ref().map(|head| head.0.to_string()),
            context.hooks,
        )),
        _ => None,
    })
}

fn plain_push_of(effects: &[Effect]) -> Option<RepoId> {
    effects.iter().find_map(|effect| match effect {
        Effect::RepoCommand(RepoCommandEffect::Push { repo_id, .. }) => Some(*repo_id),
        _ => None,
    })
}

#[test]
fn the_parent_message_names_the_path_and_the_subject() {
    assert_eq!(
        default_parent_message(Path::new("fixtures/syntax_test"), "\n Fix x\n\nbody"),
        "Update fixtures/syntax_test: Fix x"
    );
    assert_eq!(default_parent_message(Path::new("a"), ""), "Update a");
}

#[test]
fn the_parent_is_the_nearest_superproject_with_an_open_tab() {
    let mut state = state();
    let tab = state.submodule_parent_tab(CHILD).expect("parent tab");
    assert_eq!(
        (tab.parent, tab.path),
        (PARENT, PathBuf::from("vendor/lib"))
    );
    assert_eq!(state.submodule_parent_tab(PARENT), None);

    // A grandparent cannot record a commit inside another submodule.
    state.repos.push(repo(
        RepoId(3),
        "/w/app/vendor/lib/deep",
        &["/w/app/vendor/lib/x", "/w/app"],
    ));
    assert_eq!(state.submodule_parent_tab(RepoId(3)), None);
}

#[test]
fn a_linked_commit_commits_the_submodule_without_its_push() {
    let mut state = state();
    let effects = start(&mut state, true);

    assert!(matches!(
        effects.as_slice(),
        [Effect::Commit { repo_id: CHILD, request, shelve: None, .. }]
            if !request.push_after_commit && request.message == "Fix x\n\nbody"
    ));
    let plan = state.linked_commit.as_ref().expect("plan");
    assert_eq!(plan.parent, PARENT);
    assert_eq!(plan.parent_message, "Update vendor/lib: Fix x");
    assert!(plan.push);
}

#[test]
fn shelving_the_submodules_own_submodules_happens_in_its_commit() {
    let mut state = state();
    let shelve = SubmoduleShelve {
        paths: vec![PathBuf::from("deps/inner")],
        message: "Shelved while committing lib: Fix x".into(),
    };
    let effects = commit(
        &clock(),
        &mut state,
        CHILD,
        request("Fix x", false),
        "Bump lib",
        Some(shelve.clone()),
    );

    assert!(matches!(
        effects.as_slice(),
        [Effect::Commit { repo_id: CHILD, shelve: Some(sent), .. }] if *sent == shelve
    ));
    assert_eq!(
        state
            .linked_commit
            .as_ref()
            .map(|plan| plan.parent_message.as_str()),
        Some("Bump lib")
    );
}

#[test]
fn a_committed_submodule_is_recorded_in_the_parent_alone() {
    let mut state = state();
    start(&mut state, false);
    let effects = child_commit_finished(&clock(), &mut state, CHILD, &Ok(outcome("c1")));

    assert!(matches!(
        effects.as_slice(),
        [Effect::RecordSubmoduleCommit {
            repo_id: PARENT,
            path,
            record: SubmoduleRecord::New { message },
            hooks: GitHooks::Skip,
            identity: None,
        }] if path == Path::new("vendor/lib") && message == "Update vendor/lib: Fix x"
    ));
    assert_eq!(
        state.repos[0].commit_in_flight, 1,
        "the parent's form waits"
    );
    assert_eq!(stage(&state), Some(&LinkedCommitStage::RecordInParent));

    let seq = state.notifications_seq;
    let repos = RepositoryRuntimes::default();
    recorded(&clock(), &repos, &mut state, PARENT, Ok(outcome("p1")));
    assert_eq!(state.repos[0].commit_in_flight, 0);
    assert!(state.linked_commit.is_none());
    assert_eq!(notices(&state, seq), vec!["Recorded lib in app as p1"]);
}

#[test]
fn a_failed_submodule_commit_records_nothing_in_the_parent() {
    let mut state = state();
    start(&mut state, true);
    let seq = state.notifications_seq;
    let effects = child_commit_finished(&clock(), &mut state, CHILD, &Err(failure("hook")));

    assert!(effects.is_empty());
    assert!(state.linked_commit.is_none());
    assert_eq!(state.repos[0].commit_in_flight, 0);
    assert_eq!(
        notices(&state, seq),
        vec!["Nothing was recorded in app because the commit in lib failed."]
    );
}

#[test]
fn an_interrupted_commit_with_a_changed_head_neither_pushes_nor_suggests_recommitting() {
    for in_parent in [false, true] {
        let mut state = state();
        start(&mut state, true);
        let error = Error::new(ErrorKind::CommitHeadChanged {
            head: CommitId("new".into()),
            reason: Error::new(ErrorKind::Cancelled),
        });
        let seq = state.notifications_seq;
        if in_parent {
            child_commit_finished(&clock(), &mut state, CHILD, &Ok(outcome("c1")));
            let effects = recorded(
                &clock(),
                &RepositoryRuntimes::default(),
                &mut state,
                PARENT,
                Err(error),
            );
            assert_eq!(safe_push_of(&effects), None);
            assert_eq!(
                notices(&state, seq),
                vec!["lib is committed. Check the history of app to see if it was recorded."]
            );
        } else {
            assert!(child_commit_finished(&clock(), &mut state, CHILD, &Err(error)).is_empty());
            assert_eq!(
                notices(&state, seq),
                vec!["Check the history of lib. Nothing was recorded in app."]
            );
        }
        assert!(state.linked_commit.is_none());
        assert_eq!(state.repos[0].commit_in_flight, 0);
    }
}

#[test]
fn a_failed_recording_says_how_to_record_by_hand() {
    let mut state = state();
    start(&mut state, true);
    child_commit_finished(&clock(), &mut state, CHILD, &Ok(outcome("c1")));
    let seq = state.notifications_seq;
    let effects = recorded(
        &clock(),
        &RepositoryRuntimes::default(),
        &mut state,
        PARENT,
        Err(failure("index.lock")),
    );

    assert_eq!(safe_push_of(&effects), None, "nothing is pushed");
    assert!(state.linked_commit.is_none());
    assert_eq!(
        notices(&state, seq),
        vec![
            "lib is committed, but recording it in app failed. Stage vendor/lib in app and commit to record it."
        ]
    );
}

fn passphrase_prompt(operation: AuthRetryOperation) -> AuthPromptState {
    AuthPromptState {
        generation: 1,
        challenge: None,
        status: AuthPromptStatus::AwaitingInput,
        kind: AuthPromptKind::Passphrase,
        output: None,
        operation,
    }
}

#[test]
fn a_submodule_commit_waiting_for_a_passphrase_keeps_the_plan() {
    let mut state = state();
    start(&mut state, true);
    let operation = AuthRetryOperation::Commit {
        shelve: None,
        repo_id: CHILD,
        request: request("Fix x", false),
    };
    state.auth_prompt = Some(passphrase_prompt(operation.clone()));

    let effects = child_commit_finished(&clock(), &mut state, CHILD, &Err(failure("signing")));
    assert!(effects.is_empty());
    assert_eq!(
        stage(&state),
        Some(&LinkedCommitStage::CommitChild),
        "the retried commit is recorded in the parent"
    );

    auth_cancelled(&mut state, &operation);
    assert!(state.linked_commit.is_none(), "a cancelled sign-in ends it");
}

#[test]
fn the_submodule_is_pushed_before_the_parent() {
    let mut state = state();
    let repos = RepositoryRuntimes::default();
    start(&mut state, true);
    child_commit_finished(&clock(), &mut state, CHILD, &Ok(outcome("c1")));
    let effects = recorded(&clock(), &repos, &mut state, PARENT, Ok(outcome("p1")));
    assert_eq!(
        safe_push_of(&effects),
        Some((CHILD, Some("c1".into()), GitHooks::Skip)),
        "as Commit & Push pushes, keeping its hooks choice"
    );

    let effects = command_finished(
        &clock(),
        &repos,
        &mut state,
        CHILD,
        &RepoCommandKind::Push,
        &Ok(output()),
    );
    assert_eq!(
        safe_push_of(&effects),
        Some((PARENT, Some("p1".into()), GitHooks::Skip))
    );

    let seq = state.notifications_seq;
    command_finished(
        &clock(),
        &repos,
        &mut state,
        PARENT,
        &RepoCommandKind::Push,
        &Ok(output()),
    );
    assert!(state.linked_commit.is_none());
    assert_eq!(notices(&state, seq), vec!["Pushed lib, then app"]);
}

#[test]
fn a_refused_submodule_push_holds_the_parent_push_back() {
    let mut state = state();
    let repos = pushing_child(&mut state);
    let effects = command_finished(
        &clock(),
        &repos,
        &mut state,
        CHILD,
        &RepoCommandKind::Push,
        &Err(failure("rejected: fetch first")),
    );

    assert_eq!(safe_push_of(&effects), None, "the parent is not pushed");
    assert_eq!(plain_push_of(&effects), None);
    let prompt = state
        .linked_push_prompt
        .clone()
        .expect("push stopped prompt");
    assert_eq!((prompt.child, prompt.parent), (CHILD, PARENT));
    assert!(prompt.error.contains("rejected"), "{}", prompt.error);

    let seq = state.notifications_seq;
    let effects = answer_push_prompt(
        &clock(),
        &repos,
        &mut state,
        prompt,
        LinkedPushChoice::KeepLocal,
    );
    assert!(effects.is_empty());
    assert!(state.linked_commit.is_none());
    assert!(state.linked_push_prompt.is_none());
    assert_eq!(
        notices(&state, seq),
        vec!["lib and app keep their commits local. Push lib before app."]
    );
}

#[test]
fn a_blocked_preflight_stops_the_submodule_push_too() {
    let mut state = state();
    pushing_child(&mut state);
    safe_push_finished(
        &clock(),
        &mut state,
        CHILD,
        &Ok(SafePushAfterCommitDecision::Blocked {
            summary: "Remote branch origin/main changed while committing.".into(),
            lease: None,
        }),
    );
    assert_eq!(stage(&state), Some(&LinkedCommitStage::PushStopped));
    assert!(state.linked_push_prompt.is_some());
}

#[test]
fn a_rebased_submodule_is_recorded_again_before_pushing() {
    let mut state = state();
    let repos = pushing_child(&mut state);
    command_finished(
        &clock(),
        &repos,
        &mut state,
        CHILD,
        &RepoCommandKind::Push,
        &Err(failure("rejected")),
    );
    let prompt = state.linked_push_prompt.clone().expect("prompt");
    let effects = answer_push_prompt(
        &clock(),
        &repos,
        &mut state,
        prompt,
        LinkedPushChoice::Rebase,
    );
    assert!(matches!(
        effects.as_slice(),
        [Effect::RepoCommand(RepoCommandEffect::Pull {
            repo_id: CHILD,
            mode: PullMode::Rebase,
            ..
        })]
    ));

    let effects = command_finished(
        &clock(),
        &repos,
        &mut state,
        CHILD,
        &RepoCommandKind::Pull {
            mode: PullMode::Rebase,
        },
        &Ok(output()),
    );
    assert!(matches!(
        effects.as_slice(),
        [Effect::RecordSubmoduleCommit {
            repo_id: PARENT,
            record: SubmoduleRecord::Amend { expected },
            ..
        }] if expected.0.as_ref() == "p1"
    ));

    let effects = recorded(&clock(), &repos, &mut state, PARENT, Ok(outcome("p2")));
    assert_eq!(plain_push_of(&effects), Some(CHILD), "the rebased commit");
    let effects = command_finished(
        &clock(),
        &repos,
        &mut state,
        CHILD,
        &RepoCommandKind::Push,
        &Ok(output()),
    );
    assert_eq!(
        safe_push_of(&effects),
        Some((PARENT, Some("p2".into()), GitHooks::Skip)),
        "the amended recording commit"
    );
}

#[test]
fn a_merged_submodule_is_pushed_without_recording_again() {
    let mut state = state();
    let repos = pushing_child(&mut state);
    command_finished(
        &clock(),
        &repos,
        &mut state,
        CHILD,
        &RepoCommandKind::Push,
        &Err(failure("rejected")),
    );
    let prompt = state.linked_push_prompt.clone().expect("prompt");
    answer_push_prompt(
        &clock(),
        &repos,
        &mut state,
        prompt,
        LinkedPushChoice::Merge,
    );
    let effects = command_finished(
        &clock(),
        &repos,
        &mut state,
        CHILD,
        &RepoCommandKind::Pull {
            mode: PullMode::Merge,
        },
        &Ok(output()),
    );
    assert_eq!(plain_push_of(&effects), Some(CHILD));
    assert_eq!(stage(&state), Some(&LinkedCommitStage::PushChild));
}

#[test]
fn the_unpushed_submodule_guard_on_the_parent_push_keeps_the_plan_until_dismissed() {
    let mut state = state();
    let repos = pushing_child(&mut state);
    command_finished(
        &clock(),
        &repos,
        &mut state,
        CHILD,
        &RepoCommandKind::Push,
        &Ok(output()),
    );
    let refusal = Error::new(ErrorKind::UnpushedSubmodulePointers(
        UnpushedSubmodulePointers(vec![SubmodulePointer {
            path: PathBuf::from("vendor/other"),
            commit: CommitId("o1".into()),
        }]),
    ));
    let push = RepoCommandKind::PushAfterCommit {
        target: gitcomet_core::services::SafePushAfterCommitTarget {
            remote: "origin".into(),
            branch: "main".into(),
            local_branch: "main".into(),
            local_head: CommitId("p1".into()),
        },
        set_upstream: false,
        hooks: GitHooks::Skip,
    };
    command_finished(&clock(), &repos, &mut state, PARENT, &push, &Err(refusal));
    assert_eq!(
        stage(&state),
        Some(&LinkedCommitStage::PushParent),
        "the guard's answers run the parent push again"
    );
    assert!(state.linked_push_prompt.is_none());

    unpushed_prompt_dismissed(&mut state, PARENT);
    assert!(state.linked_commit.is_none());
}

#[test]
fn closing_the_parent_tab_drops_the_stopped_push() {
    let mut state = state();
    let repos = pushing_child(&mut state);
    command_finished(
        &clock(),
        &repos,
        &mut state,
        CHILD,
        &RepoCommandKind::Push,
        &Err(failure("rejected")),
    );
    assert!(state.linked_push_prompt.is_some());

    forget_repo(&mut state, PARENT);
    assert!(state.linked_commit.is_none());
    assert!(state.linked_push_prompt.is_none());
}

#[test]
fn a_second_linked_commit_while_one_runs_is_not_recorded_and_says_so() {
    let mut state = state();
    start(&mut state, true);
    let first = state.linked_commit.clone();
    let seq = state.notifications_seq;
    state.repos[1].commit_in_flight = 0;

    let effects = commit(&clock(), &mut state, CHILD, request("y", true), "", None);

    assert!(
        matches!(
            effects.as_slice(),
            [Effect::Commit { repo_id: CHILD, request, .. }] if request.push_after_commit
        ),
        "the submodule commits, and pushes, alone"
    );
    assert_eq!(state.linked_commit, first);
    assert_eq!(
        notices(&state, seq),
        vec![
            "lib is committed without recording it in app: the commit in lib is still being recorded and pushed."
        ]
    );
}

#[test]
fn an_amend_is_never_linked() {
    let mut state = state();
    let amend = CommitRequest {
        amend: true,
        ..request("Fix x", true)
    };
    let effects = commit(&clock(), &mut state, CHILD, amend, "", None);
    assert!(matches!(
        effects.as_slice(),
        [Effect::Commit { repo_id: CHILD, request, .. }] if request.amend && request.push_after_commit
    ));
    assert!(state.linked_commit.is_none());
}

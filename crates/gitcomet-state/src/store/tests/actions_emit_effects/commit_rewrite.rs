use super::reword::signing_error;
use super::*;
use crate::msg::InternalMsg;
use gitcomet_core::domain::{Commit, LogPage, RepoStatus};
use gitcomet_core::services::{CheckedOutHead, CommitRewrite};

const REPO: RepoId = RepoId(1);

fn id(value: u8) -> CommitId {
    CommitId(format!("{value:02x}").repeat(20).into())
}

fn detached(commit: u8) -> CheckedOutHead {
    CheckedOutHead {
        commit: id(commit),
        branch: None,
    }
}

/// 3 (HEAD) - 2 - 1 - 0, detached, with a clean checkout.
fn fixture() -> (RepositoryRuntimes, AppState) {
    let mut repo = RepoState::new_opening(
        REPO,
        RepoSpec {
            workdir: "/tmp/commit-rewrite".into(),
        },
    );
    repo.head_branch = Loadable::Ready("HEAD".into());
    repo.detached_head_commit = Some(id(3));
    repo.status = Loadable::Ready(Arc::new(RepoStatus::default()));
    let commits = (0..=3)
        .rev()
        .map(|value| Commit {
            id: id(value),
            parent_ids: value.checked_sub(1).map(id).into_iter().collect(),
            author: "Author".into(),
            summary: "Subject".into(),
            time: std::time::UNIX_EPOCH,
        })
        .collect();
    repo.set_log(Loadable::Ready(Arc::new(LogPage {
        commits,
        next_cursor: None,
    })));
    let mut state = AppState::test_default();
    state.repos.push(repo);
    state.active_repo = Some(REPO);
    (Default::default(), state)
}

fn send(repos: &mut RepositoryRuntimes, state: &mut AppState, msg: Msg) -> Vec<Effect> {
    reduce(repos, &AtomicU64::new(1), state, msg)
}

fn rewrite(commit: u8, expected_head: u8, rewrite: CommitRewrite) -> Msg {
    Msg::RewriteCommit {
        repo_id: REPO,
        commit_id: id(commit),
        expected_head: detached(expected_head),
        rewrite,
    }
}

fn finished(result: Result<CommandOutput>) -> Msg {
    Msg::Internal(InternalMsg::RepoCommandFinished {
        repo_id: REPO,
        command: RepoCommandKind::RewriteCommit {
            commit_id: id(2),
            expected_head: detached(3),
            rewrite: CommitRewrite::Drop,
        },
        result,
    })
}

fn assert_starts(effects: &[Effect], commit: u8, action: CommitRewrite) {
    assert!(
        matches!(
            effects,
            [Effect::RepoCommand(RepoCommandEffect::RewriteCommit {
                repo_id: REPO,
                commit_id,
                expected_head,
                rewrite,
                ..
            })] if *commit_id == id(commit) && *expected_head == detached(3) && *rewrite == action
        ),
        "{effects:?}"
    );
}

#[test]
fn a_rewrite_runs_for_a_commit_that_is_not_the_selected_one() {
    let (mut repos, mut state) = fixture();
    let effects = send(&mut repos, &mut state, rewrite(2, 3, CommitRewrite::Fold));
    assert_starts(&effects, 2, CommitRewrite::Fold);
    assert_eq!(state.repos[0].local_actions_in_flight, 1);

    // The first one is still running.
    let effects = send(&mut repos, &mut state, rewrite(3, 3, CommitRewrite::Drop));
    assert!(effects.is_empty(), "{effects:?}");
    assert_eq!(state.repos[0].local_actions_in_flight, 1);
}

#[test]
fn a_moved_head_or_a_blocked_commit_starts_nothing_and_says_so() {
    for (msg, text) in [
        (rewrite(2, 2, CommitRewrite::Drop), "HEAD has moved"),
        (
            rewrite(0, 3, CommitRewrite::Drop),
            "The first commit cannot",
        ),
    ] {
        let (mut repos, mut state) = fixture();
        assert!(send(&mut repos, &mut state, msg).is_empty());
        assert_eq!(state.repos[0].local_actions_in_flight, 0);
        let notification = state.notifications.last().expect("the user is told");
        assert!(notification.message.starts_with("Drop commit: "));
        assert!(notification.message.contains(text), "{notification:?}");
    }
}

/// The dialog was opened on `feature`, and `main` was checked out in a
/// terminal before it was confirmed.
#[test]
fn a_rewrite_does_not_follow_a_switch_to_a_branch_at_the_same_commit() {
    let (mut repos, mut state) = fixture();
    let branch = |name: &str| gitcomet_core::domain::Branch {
        name: name.into(),
        target: id(3),
        upstream: None,
        divergence: None,
        publication: Default::default(),
        committed_at: None,
    };
    let repo = &mut state.repos[0];
    repo.branches = Loadable::Ready(Arc::new(vec![branch("feature"), branch("main")]));
    repo.detached_head_commit = None;
    repo.head_branch = Loadable::Ready("feature".into());
    let expected_head = repo.checked_out_head().unwrap();
    assert_eq!(expected_head.branch.as_deref(), Some("feature"));
    let msg = || Msg::RewriteCommit {
        repo_id: REPO,
        commit_id: id(2),
        expected_head: expected_head.clone(),
        rewrite: CommitRewrite::Drop,
    };

    state.repos[0].head_branch = Loadable::Ready("main".into());
    assert!(send(&mut repos, &mut state, msg()).is_empty());
    let notification = state.notifications.last().expect("the user is told");
    assert!(
        notification.message.contains("not checked out"),
        "{notification:?}"
    );

    state.repos[0].head_branch = Loadable::Ready("feature".into());
    assert_eq!(send(&mut repos, &mut state, msg()).len(), 1);
}

#[test]
fn the_log_tells_a_finished_drop_from_one_paused_at_a_conflict() {
    for (exit_code, summary) in [
        (0, "Drop commit: Completed"),
        (1, "Drop commit: Paused at a conflict"),
    ] {
        let (mut repos, mut state) = fixture();
        send(&mut repos, &mut state, rewrite(2, 3, CommitRewrite::Drop));
        let mut output = CommandOutput::empty_success("git rebase -i");
        output.exit_code = Some(exit_code);
        send(&mut repos, &mut state, finished(Ok(output)));
        assert_eq!(state.repos[0].local_actions_in_flight, 0);
        let entry = state.repos[0].feedback.command_log.last().unwrap();
        assert_eq!(entry.summary, summary);
    }
}

#[test]
fn a_signing_prompt_runs_the_same_rewrite_again() {
    let (mut repos, mut state) = fixture();
    send(&mut repos, &mut state, rewrite(2, 3, CommitRewrite::Drop));
    send(&mut repos, &mut state, finished(Err(signing_error(false))));
    let generation = state.auth_prompt.as_ref().expect("asks").generation;
    assert_eq!(state.repos[0].local_actions_in_flight, 0);

    let effects = send(
        &mut repos,
        &mut state,
        Msg::SubmitAuthPrompt {
            generation,
            username: None,
            secret: "passphrase".into(),
        },
    );
    assert_starts(&effects, 2, CommitRewrite::Drop);
    let [Effect::RepoCommand(RepoCommandEffect::RewriteCommit { auth, .. })] = &effects[..] else {
        unreachable!()
    };
    assert!(auth.is_some(), "the retry carries the passphrase");
}

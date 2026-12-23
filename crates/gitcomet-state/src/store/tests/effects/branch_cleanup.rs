//! Cleaning up branches from the message to the closed worktree tabs.

use super::*;
use crate::model::CommandLogKind;
use crate::msg::{FetchMsg, InternalMsg, RepoCommandEffect, RepoCommandKind};
use crate::store::reducer::repo_command_replay_msg_for_test;
use gitcomet_core::branch_cleanup::{
    BranchCleanupOutcome, BranchCleanupResult, BranchCleanupTarget, LostCommits,
};
use gitcomet_core::test_support::git_fixture::git_command;

const WORKTREE: &str = "/tmp/worktree";

fn target(name: &str, worktree: Option<&str>) -> BranchCleanupTarget {
    BranchCleanupTarget {
        name: name.into(),
        tip: CommitId("a".repeat(40).into()),
        lost_commits: LostCommits::Counted(0),
        worktree: worktree.map(PathBuf::from),
    }
}

fn command(outcomes: Vec<BranchCleanupOutcome>) -> RepoCommandKind {
    RepoCommandKind::CleanUpBranches {
        choice: chosen_branches(&[target("a", Some(WORKTREE)), target("b", None)]),
        outcomes,
    }
}

fn tab(id: u64, workdir: &str) -> RepoState {
    let workdir = PathBuf::from(workdir);
    RepoState::new_opening(RepoId(id), RepoSpec { workdir })
}

#[test]
fn it_needs_the_worktrees_to_itself_only_when_it_removes_one() {
    assert!(command(Vec::new()).requires_exclusive_worktree_access());
    let without_worktree =
        RepoCommandKind::clean_up_branches(chosen_branches(&[target("a", None)]));
    assert!(!without_worktree.requires_exclusive_worktree_access());
}

/// The clean-up failed as a whole, yet the folder of the open tab is gone.
#[test]
fn a_partly_failed_clean_up_closes_the_tabs_of_the_worktrees_it_removed() {
    let mut repos: RepositoryRuntimes = Default::default();
    let mut state = AppState::test_default();
    state.repos.push(tab(1, "/tmp/repo"));
    state.repos.push(tab(2, WORKTREE));
    state.repos.push(tab(3, "/tmp/other"));
    state.active_repo = Some(RepoId(2));
    let outcome = |name: &str, removed: Option<&str>, problem: Option<&str>| BranchCleanupOutcome {
        name: name.into(),
        tip: CommitId("a".repeat(40).into()),
        removed_worktree: removed.map(PathBuf::from),
        result: problem.map_or(BranchCleanupResult::Deleted, |reason| {
            BranchCleanupResult::Kept(reason.into())
        }),
    };
    let command = command(vec![
        outcome("a", Some(WORKTREE), None),
        outcome("b", None, Some("cancelled")),
    ]);

    reduce(
        &mut repos,
        &AtomicU64::new(1),
        &mut state,
        Msg::Internal(InternalMsg::RepoCommandFinished {
            repo_id: RepoId(1),
            command,
            result: Err(Error::new(ErrorKind::Backend("Kept b: cancelled".into()))),
        }),
    );

    let open: Vec<_> = state.repos.iter().map(|repo| repo.id).collect();
    assert_eq!(open, [RepoId(1), RepoId(3)]);
    assert_eq!(state.active_repo, Some(RepoId(1)));
}

#[test]
fn a_partial_result_names_what_was_deleted_and_what_stayed() {
    let dir = tempfile::tempdir().unwrap();
    let git = |args: &[&str]| {
        let output = git_command().arg("-C").arg(dir.path()).args(args).output();
        let output = output.unwrap();
        assert!(output.status.success(), "git {args:?}: {output:?}");
        String::from_utf8(output.stdout).unwrap().trim().to_owned()
    };
    git(&["init", "-q", "-b", "main"]);
    git(&[
        "-c",
        "user.name=T",
        "-c",
        "user.email=t@example.com",
        "-c",
        "commit.gpgsign=false",
        "commit",
        "-q",
        "--allow-empty",
        "-m",
        "base",
    ]);
    git(&["branch", "goes"]);
    let tip = CommitId(git(&["rev-parse", "main"]).into());
    let backend: Arc<dyn GitBackend> = Arc::new(gitcomet_git_gix::GixBackend);
    let mut repos: RepositoryRuntimes = Default::default();
    let mut state = AppState::test_default();
    let repo = tab(1, &dir.path().to_string_lossy());
    let opened = backend.open(dir.path()).unwrap();
    repos.opened(RepoId(1), repo.lifetime_id(), opened);
    state.repos.push(repo);
    state.active_repo = Some(RepoId(1));
    let targets = ["goes", "never-was"].map(|name| BranchCleanupTarget {
        tip: tip.clone(),
        lost_commits: LostCommits::Counted(1),
        ..target(name, None)
    });

    let effects = reduce(
        &mut repos,
        &AtomicU64::new(1),
        &mut state,
        Msg::CleanUpBranches {
            repo_id: RepoId(1),
            choice: chosen_branches(&targets),
        },
    );
    assert_eq!(state.repos[0].pull_in_flight, 1);
    let executor = crate::store::executor::TaskExecutor::new(1);
    let (tx, replies) = std::sync::mpsc::channel();
    for effect in effects {
        let (state, tx) = (state.clone(), tx.clone());
        schedule_effect_with_state_for_test(
            &executor, &executor, &backend, &mut repos, state, tx, effect,
        );
    }
    drop(tx);
    let mut shows_progress = false;
    for reply in replies {
        if let Msg::Internal(InternalMsg::GitOperationStarted { progress_lane, .. }) = reply {
            shows_progress = progress_lane;
        }
        reduce(&mut repos, &AtomicU64::new(9600), &mut state, reply);
    }
    assert!(shows_progress, "the card has the Stop button");

    assert_eq!(state.repos[0].pull_in_flight, 0);
    let entry = state.repos[0].feedback.command_log.last().unwrap();
    assert!(!entry.ok);
    assert_eq!(entry.kind, CommandLogKind::Other);
    // The message is all the user sees, so it also says how to get "goes" back.
    let said: Vec<&str> = entry
        .summary
        .lines()
        .map(str::trim)
        .filter(|line| !line.is_empty())
        .collect();
    assert_eq!(
        said[1..],
        [
            "Deleted 1 of 2 branches. Kept never-was: it changed since the list was read",
            &format!("Deleted goes (was {tip})"),
        ]
    );
    assert_eq!(git(&["branch", "--format=%(refname:short)"]), "main");
}

/// The branch is gone with its reflog, so only the message knows its commit.
#[test]
fn a_full_success_names_the_commit_of_each_deleted_branch() {
    let tip = CommitId("a".repeat(40).into());
    for (lost, kind) in [
        (LostCommits::Counted(0), CommandLogKind::Other),
        (LostCommits::Counted(2), CommandLogKind::CommitsLost),
        (LostCommits::Unknown, CommandLogKind::CommitsLost),
    ] {
        let mut repos: RepositoryRuntimes = Default::default();
        let mut state = AppState::test_default();
        state.repos.push(tab(1, "/tmp/repo"));
        let gone = BranchCleanupTarget {
            lost_commits: lost,
            ..target("gone", None)
        };
        let command = RepoCommandKind::CleanUpBranches {
            choice: chosen_branches(&[gone]),
            outcomes: vec![BranchCleanupOutcome {
                name: "gone".into(),
                tip: tip.clone(),
                removed_worktree: None,
                result: BranchCleanupResult::Deleted,
            }],
        };
        reduce(
            &mut repos,
            &AtomicU64::new(1),
            &mut state,
            Msg::Internal(InternalMsg::RepoCommandFinished {
                repo_id: RepoId(1),
                command,
                result: Ok(CommandOutput::empty_success("Clean up branches")),
            }),
        );
        let entry = state.repos[0].feedback.command_log.last().unwrap();
        assert_eq!(
            entry.summary,
            format!("Deleted 1 branch\nDeleted gone (was {tip})")
        );
        assert_eq!(entry.kind, kind, "{lost:?}");
        assert!(entry.announce_success);
    }
}

#[test]
fn fetch_and_prune_prunes_whatever_the_setting_says() {
    let mut repos: RepositoryRuntimes = Default::default();
    let mut state = AppState::test_default();
    state.repos.push(tab(1, "/tmp/repo"));
    state.remote_settings.prune_deleted_remote_branches_on_fetch = false;
    // Also when the fetch asked for a password and is sent again.
    let mut pruned = |mut message| {
        for _ in 0..2 {
            let effects = reduce(&mut repos, &AtomicU64::new(1), &mut state, message);
            let [Effect::RepoCommand(fetch @ RepoCommandEffect::FetchAll { prune, .. })] =
                effects.as_slice()
            else {
                panic!("expected one fetch, got {effects:?}");
            };
            let prune = *prune;
            let error = Error::new(ErrorKind::Backend("sign in".into()));
            let Some(InternalMsg::RepoCommandFinished { command, .. }) =
                fetch.clone().failed(error)
            else {
                panic!("a fetch answers");
            };
            assert_eq!(command, RepoCommandKind::FetchAll { prune });
            message = repo_command_replay_msg_for_test(RepoId(1), command).unwrap();
        }
        matches!(message, Msg::Fetch(FetchMsg::AllAndPrune { .. }))
    };
    let repo_id = RepoId(1);
    assert!(pruned(Msg::Fetch(FetchMsg::AllAndPrune { repo_id })));
    assert!(!pruned(Msg::Fetch(FetchMsg::All { repo_id })));
}

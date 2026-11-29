use crate::repo::GixRepo;
use crate::test_support::{git_stdout, git_success, init_test_repo, open_repo};
use gitcomet_core::domain::{CommitId, Worktree};
use gitcomet_core::services::{CancellationToken, GitRepository as _};
use gitcomet_core::worktree_merge::{
    MergeBase, WorktreeMergeState, WorktreeMergeUnknown, default_base, resolve_merge_base,
};
use std::path::{Path, PathBuf};

fn repository() -> (tempfile::TempDir, GixRepo) {
    let root = tempfile::tempdir().unwrap();
    let path = root.path().join("repo");
    std::fs::create_dir(&path).unwrap();
    init_test_repo(&path);
    commit(&path, "initial");
    git_success(&path, &["branch", "-M", "main"]);
    (root, open_repo(&path))
}

fn commit(workdir: &Path, message: &str) {
    git_success(workdir, &["commit", "--allow-empty", "-q", "-m", message]);
}

fn head_of(workdir: &Path, rev: &str) -> CommitId {
    CommitId(git_stdout(workdir, &["rev-parse", rev]).trim().into())
}

fn on_branch(workdir: &Path, branch: &str) -> Worktree {
    Worktree {
        path: PathBuf::from(format!("/worktrees/{branch}")),
        bare: false,
        head: Some(head_of(workdir, branch)),
        branch: Some(branch.to_owned()),
        detached: false,
        last_activity: None,
    }
}

fn states(repo: &GixRepo, worktrees: &[Worktree]) -> Vec<WorktreeMergeState> {
    let cancellation = CancellationToken::new();
    let base = resolve_merge_base(repo, &cancellation).expect("main resolves");
    assert_eq!(base.name, "main");
    repo.worktree_merge_states(worktrees, &base, &cancellation)
        .unwrap()
}

fn merge_into_main(workdir: &Path, branch: &str) {
    git_success(workdir, &["merge", "--no-ff", "-q", "-m", "merge", branch]);
}

#[test]
fn the_worktree_on_the_base_branch_is_the_base() {
    let (_root, repo) = repository();
    let main = on_branch(&repo.spec.workdir, "main");
    assert_eq!(states(&repo, &[main]), [WorktreeMergeState::Base]);
}

/// Branches at every depth reach each arm of the doubling and halving search.
#[test]
fn a_branch_left_behind_on_the_bases_line_has_nothing_to_merge() {
    let (_root, repo) = repository();
    let workdir = &repo.spec.workdir;
    let mut behind = Vec::new();
    for depth in 0..18 {
        let branch = format!("behind-{depth}");
        git_success(workdir, &["branch", &branch]);
        behind.push(on_branch(workdir, &branch));
        commit(workdir, &branch);
    }
    git_success(workdir, &["checkout", "-q", "-b", "forwarded"]);
    commit(workdir, "forwarded work");
    git_success(workdir, &["checkout", "-q", "main"]);
    git_success(workdir, &["merge", "--ff-only", "-q", "forwarded"]);
    behind.push(on_branch(workdir, "forwarded"));
    commit(workdir, "after");
    git_success(workdir, &["branch", "fresh"]);
    behind.push(on_branch(workdir, "fresh"));
    let states = states(&repo, &behind);
    for (worktree, state) in behind.iter().zip(&states) {
        assert_eq!(
            state,
            &WorktreeMergeState::NothingToMerge,
            "{:?}",
            worktree.branch
        );
    }
}

#[test]
fn finding_an_old_merge_asks_git_a_few_times_not_once_per_commit() {
    let (_root, repo) = repository();
    let workdir = &repo.spec.workdir;
    git_success(workdir, &["checkout", "-q", "-b", "topic"]);
    commit(workdir, "topic work");
    git_success(workdir, &["checkout", "-q", "main"]);
    merge_into_main(workdir, "topic");
    for after in 0..64 {
        commit(workdir, &format!("after {after}"));
    }
    let topic = on_branch(workdir, "topic");
    let (merged, trace) = crate::command_trace::capture(|| states(&repo, &[topic]));
    assert_eq!(
        merged,
        [WorktreeMergeState::MergedViaMergeCommit {
            into: "main".to_owned()
        }]
    );
    assert!(trace.len() <= 16, "{} git calls: {trace:?}", trace.len());
}

#[test]
fn a_branch_a_merge_commit_brought_in_is_merged_into_the_base() {
    let (_root, repo) = repository();
    let workdir = &repo.spec.workdir;
    git_success(workdir, &["checkout", "-q", "-b", "topic"]);
    commit(workdir, "topic work");
    commit(workdir, "more topic work");
    git_success(workdir, &["checkout", "-q", "main"]);
    commit(workdir, "main moves on");
    merge_into_main(workdir, "topic");
    for message in ["after 1", "after 2", "after 3", "after 4", "after 5"] {
        commit(workdir, message);
    }
    let mut detached = on_branch(workdir, "topic");
    detached.branch = None;
    detached.detached = true;
    let merged = WorktreeMergeState::MergedViaMergeCommit {
        into: "main".to_owned(),
    };
    assert_eq!(
        states(&repo, &[on_branch(workdir, "topic"), detached]),
        [merged.clone(), merged]
    );
}

#[test]
fn a_branch_with_commits_the_base_lacks_is_not_merged() {
    let (_root, repo) = repository();
    let workdir = &repo.spec.workdir;
    git_success(workdir, &["checkout", "-q", "-b", "topic"]);
    commit(workdir, "merged part");
    git_success(workdir, &["checkout", "-q", "main"]);
    merge_into_main(workdir, "topic");
    git_success(workdir, &["checkout", "-q", "topic"]);
    commit(workdir, "work after the merge");
    git_success(workdir, &["checkout", "-q", "main"]);
    assert_eq!(
        states(&repo, &[on_branch(workdir, "topic")]),
        [WorktreeMergeState::NotMerged]
    );
}

#[test]
fn a_head_git_cannot_read_is_unknown() {
    let (_root, repo) = repository();
    let mut missing = on_branch(&repo.spec.workdir, "main");
    missing.branch = Some("gone".to_owned());
    missing.head = Some(CommitId("1".repeat(40).into()));
    let mut unborn = missing.clone();
    unborn.head = None;
    assert_eq!(
        states(&repo, &[missing, unborn]),
        [
            WorktreeMergeState::Unknown(WorktreeMergeUnknown::GitFailed),
            WorktreeMergeState::Unknown(WorktreeMergeUnknown::NoCommit)
        ]
    );
}

#[test]
fn a_cancelled_read_returns_no_states() {
    let (_root, repo) = repository();
    let main = on_branch(&repo.spec.workdir, "main");
    let base = MergeBase {
        name: "main".to_owned(),
        commit: main.head.clone().unwrap(),
    };
    let cancellation = CancellationToken::new();
    cancellation.cancel();
    assert!(
        repo.worktree_merge_states(&[main], &base, &cancellation)
            .is_err()
    );
}

/// The remote's own default branch wins over the usual names, even where
/// one of those exists on the remote too.
#[test]
fn the_base_is_the_branch_origin_names_as_its_default() {
    let (_root, repo) = repository();
    let workdir = &repo.spec.workdir;
    git_success(workdir, &["branch", "stable", "main"]);
    git_success(
        workdir,
        &["remote", "add", "origin", &workdir.display().to_string()],
    );
    git_success(workdir, &["fetch", "-q", "origin"]);
    git_success(workdir, &["remote", "set-head", "origin", "stable"]);
    assert_eq!(
        default_base(&repo, &CancellationToken::new()).as_deref(),
        Some("origin/stable")
    );
}

#[test]
fn without_an_origin_default_the_base_is_the_first_usual_name_that_exists() {
    let (_root, repo) = repository();
    let workdir = &repo.spec.workdir;
    git_success(workdir, &["branch", "-m", "main", "trunk"]);
    git_success(workdir, &["branch", "develop"]);
    assert_eq!(
        default_base(&repo, &CancellationToken::new()).as_deref(),
        Some("trunk")
    );
    git_success(workdir, &["branch", "-m", "trunk", "elsewhere"]);
    git_success(workdir, &["branch", "-D", "develop"]);
    assert_eq!(default_base(&repo, &CancellationToken::new()), None);
}

use crate::git_cli::{git_command, run_checked, stdout_text};
use gitcomet_core::domain::CommitId;
use gitcomet_core::services::{CancellationToken, GitBackend, GitRepository};
use gitcomet_core::test_support::git_fixture::append_config;
use gitcomet_core::worktree_update::{
    HAS_OWN_COMMITS, WORKTREE_MOVED, WorktreeUpdate, WorktreeUpdateOutcome, WorktreeUpdateStrategy,
};
use gitcomet_git_gix::GixBackend;
use std::fs;
use std::path::{Path, PathBuf};
use std::sync::Arc;

fn git(repo: &Path, args: &[&str]) -> String {
    let mut cmd = git_command();
    cmd.arg("-C").arg(repo);
    stdout_text(run_checked(&mut cmd, args)).trim().to_owned()
}

fn tip(repo: &Path, rev: &str) -> CommitId {
    CommitId(git(repo, &["rev-parse", rev]).into())
}

fn commit(repo: &Path, file: &str, text: &str) -> CommitId {
    fs::write(repo.join(file), text).unwrap();
    git(repo, &["add", "--", file]);
    git(repo, &["commit", "-q", "-m", text]);
    tip(repo, "HEAD")
}

fn open(repo: &Path) -> Arc<dyn GitRepository> {
    GixBackend.open(repo).unwrap()
}

struct Fixture {
    _dir: tempfile::TempDir,
    main: PathBuf,
    linked: PathBuf,
}

/// `main` with a linked worktree on `feature`, branched from `main`'s first
/// commit, and two more commits on `main` since.
fn fixture() -> Fixture {
    let dir = tempfile::tempdir().unwrap();
    let main = dir.path().join("main");
    let linked = dir.path().join("linked");
    fs::create_dir_all(&main).unwrap();
    git(&main, &["init", "-q", "-b", "main"]);
    append_config(
        &main,
        &[
            ("user.email", "you@example.com"),
            ("user.name", "You"),
            ("commit.gpgsign", "false"),
        ],
    );
    commit(&main, "shared.txt", "one\n");
    git(
        &main,
        &[
            "worktree",
            "add",
            "-q",
            "-b",
            "feature",
            linked.to_str().unwrap(),
        ],
    );
    commit(&main, "a.txt", "main two");
    commit(&main, "b.txt", "main three");
    Fixture {
        _dir: dir,
        main,
        linked,
    }
}

fn update(fx: &Fixture, strategy: WorktreeUpdateStrategy, autostash: bool) -> WorktreeUpdate {
    WorktreeUpdate {
        path: fx.linked.clone(),
        expected_head: tip(&fx.linked, "HEAD"),
        base: tip(&fx.main, "main"),
        strategy,
        autostash,
    }
}

fn run(
    fx: &Fixture,
    update: &WorktreeUpdate,
) -> gitcomet_core::services::Result<WorktreeUpdateOutcome> {
    open(&fx.main).update_worktree(update, &CancellationToken::new())
}

#[test]
fn locks_record_their_reason_and_unlock() {
    let fx = fixture();
    let repo = open(&fx.main);
    let locked = |repo: &Arc<dyn GitRepository>| {
        repo.list_worktrees(&CancellationToken::new())
            .unwrap()
            .into_iter()
            .find(|worktree| worktree.branch.as_deref() == Some("feature"))
            .unwrap()
            .locked
    };
    assert_eq!(locked(&repo), None);
    repo.lock_worktree_with_output(&fx.linked, Some("on a USB drive"))
        .unwrap();
    assert_eq!(locked(&repo).as_deref(), Some("on a USB drive"));
    repo.unlock_worktree_with_output(&fx.linked).unwrap();
    assert_eq!(locked(&repo), None);
    repo.lock_worktree_with_output(&fx.linked, Some("  "))
        .unwrap();
    assert_eq!(locked(&repo).as_deref(), Some(""));
    assert!(
        repo.remove_worktree_with_output(&fx.linked).is_err(),
        "Git refuses a locked worktree"
    );
}

#[test]
fn the_preview_counts_against_the_main_worktrees_branch() {
    let fx = fixture();
    commit(&fx.linked, "c.txt", "feature one");
    fs::write(fx.linked.join("dirty.txt"), "x").unwrap();
    let preview = open(&fx.main)
        .preview_worktree_update(&fx.linked, &CancellationToken::new())
        .unwrap();
    assert_eq!((preview.ahead, preview.behind), (1, 2));
    assert_eq!(preview.base_branch, "main");
    assert_eq!(preview.base, tip(&fx.main, "main"));
    assert_eq!(preview.branch.as_deref(), Some("feature"));
    let subjects: Vec<_> = preview
        .incoming
        .iter()
        .map(|c| c.summary.as_str())
        .collect();
    assert_eq!(subjects, ["main three", "main two"]);
    assert_eq!(preview.dirty_files, 1);
    assert_eq!(preview.blocker, None);
    assert_eq!(preview.recommended(), WorktreeUpdateStrategy::Rebase);

    let error = open(&fx.main)
        .preview_worktree_update(&fx.main, &CancellationToken::new())
        .unwrap_err();
    assert!(error.to_string().contains("main worktree"), "{error}");
}

#[test]
fn fast_forward_moves_only_the_linked_worktree() {
    let fx = fixture();
    let main_before = tip(&fx.main, "HEAD");
    let outcome = run(
        &fx,
        &update(&fx, WorktreeUpdateStrategy::FastForward, false),
    )
    .unwrap();
    assert_eq!(outcome, WorktreeUpdateOutcome::FastForwarded);
    assert_eq!(tip(&fx.linked, "HEAD"), main_before);
    assert_eq!(tip(&fx.main, "HEAD"), main_before);
    assert_eq!(git(&fx.main, &["symbolic-ref", "--short", "HEAD"]), "main");
    assert_eq!(
        run(&fx, &update(&fx, WorktreeUpdateStrategy::Merge, false)).unwrap(),
        WorktreeUpdateOutcome::UpToDate
    );
}

#[test]
fn rebase_and_merge_keep_the_worktrees_commits() {
    let fx = fixture();
    commit(&fx.linked, "c.txt", "feature one");
    let fast = run(
        &fx,
        &update(&fx, WorktreeUpdateStrategy::FastForward, false),
    )
    .unwrap_err();
    assert!(fast.to_string().contains(HAS_OWN_COMMITS), "{fast}");

    let outcome = run(&fx, &update(&fx, WorktreeUpdateStrategy::Rebase, false)).unwrap();
    assert_eq!(outcome, WorktreeUpdateOutcome::Rebased);
    assert_eq!(tip(&fx.linked, "HEAD~1"), tip(&fx.main, "main"));

    commit(&fx.main, "d.txt", "main four");
    let outcome = run(&fx, &update(&fx, WorktreeUpdateStrategy::Merge, false)).unwrap();
    assert_eq!(outcome, WorktreeUpdateOutcome::Merged);
    assert_eq!(tip(&fx.linked, "HEAD^2"), tip(&fx.main, "main"));
    assert_eq!(
        git(&fx.linked, &["log", "-1", "--format=%s"]),
        "Merge branch 'main'"
    );
}

#[test]
fn conflicts_stop_the_update_in_the_linked_worktree() {
    for strategy in [
        WorktreeUpdateStrategy::Merge,
        WorktreeUpdateStrategy::Rebase,
    ] {
        let fx = fixture();
        commit(&fx.main, "shared.txt", "main side\n");
        commit(&fx.linked, "shared.txt", "feature side\n");
        let outcome = run(&fx, &update(&fx, strategy, false)).unwrap();
        let expected = match strategy {
            WorktreeUpdateStrategy::Merge => WorktreeUpdateOutcome::MergeConflict,
            _ => WorktreeUpdateOutcome::RebaseConflict,
        };
        assert_eq!(outcome, expected);
        assert!(outcome.needs_attention());
        assert_eq!(
            git(&fx.main, &["status", "--porcelain"]),
            "",
            "main untouched"
        );
        let preview = open(&fx.main)
            .preview_worktree_update(&fx.linked, &CancellationToken::new())
            .unwrap();
        assert!(preview.blocker.unwrap().contains("in progress"));
    }
}

#[test]
fn uncommitted_changes_block_an_overlapping_update_unless_stashed() {
    let fx = fixture();
    commit(&fx.main, "shared.txt", "main side\n");
    fs::write(fx.linked.join("shared.txt"), "local edit\n").unwrap();
    let error = run(
        &fx,
        &update(&fx, WorktreeUpdateStrategy::FastForward, false),
    )
    .unwrap_err();
    assert!(
        error.to_string().contains("shared.txt"),
        "Git's own message: {error}"
    );

    let outcome = run(&fx, &update(&fx, WorktreeUpdateStrategy::FastForward, true)).unwrap();
    assert_eq!(outcome, WorktreeUpdateOutcome::StashConflict);
    assert_eq!(tip(&fx.linked, "HEAD"), tip(&fx.main, "main"));
    assert_eq!(
        git(&fx.linked, &["stash", "list"]).lines().count(),
        1,
        "kept in the stash"
    );

    let fx = fixture();
    fs::write(fx.linked.join("shared.txt"), "one\nlocal\n").unwrap();
    let outcome = run(&fx, &update(&fx, WorktreeUpdateStrategy::FastForward, true)).unwrap();
    assert_eq!(outcome, WorktreeUpdateOutcome::FastForwarded);
    assert_eq!(
        fs::read_to_string(fx.linked.join("shared.txt")).unwrap(),
        "one\nlocal\n"
    );
    assert_eq!(git(&fx.linked, &["stash", "list"]), "");
}

#[test]
fn a_head_that_moved_after_the_preview_is_refused() {
    let fx = fixture();
    let stale = update(&fx, WorktreeUpdateStrategy::Merge, false);
    commit(&fx.main, "d.txt", "main four");
    let error = run(&fx, &stale).unwrap_err();
    assert!(error.to_string().contains(WORKTREE_MOVED), "{error}");
    assert_eq!(
        tip(&fx.linked, "HEAD"),
        stale.expected_head,
        "nothing moved"
    );
}

/// With `--squash`, Git stages the changes, reports success and leaves the
/// branch where it was.
#[test]
fn merge_options_of_the_branch_do_not_apply() {
    for strategy in [
        WorktreeUpdateStrategy::FastForward,
        WorktreeUpdateStrategy::Merge,
    ] {
        let fx = fixture();
        git(
            &fx.main,
            &["config", "branch.feature.mergeoptions", "--squash"],
        );
        if strategy == WorktreeUpdateStrategy::Merge {
            commit(&fx.linked, "c.txt", "feature one");
        }
        run(&fx, &update(&fx, strategy, false)).unwrap();
        let updated = match strategy {
            WorktreeUpdateStrategy::Merge => "HEAD^2",
            _ => "HEAD",
        };
        assert_eq!(tip(&fx.linked, updated), tip(&fx.main, "main"));
        assert_eq!(git(&fx.linked, &["status", "--porcelain"]), "");
    }
}

#[test]
fn a_published_branch_is_merged_rather_than_rebased() {
    let fx = fixture();
    commit(&fx.linked, "c.txt", "feature one");
    let preview = || {
        open(&fx.main)
            .preview_worktree_update(&fx.linked, &CancellationToken::new())
            .unwrap()
    };
    assert!(!preview().has_upstream);

    let head = tip(&fx.linked, "HEAD");
    git(
        &fx.main,
        &["update-ref", "refs/remotes/origin/feature", head.as_ref()],
    );
    git(&fx.main, &["remote", "add", "origin", "../origin.git"]);
    git(
        &fx.main,
        &[
            "branch",
            "-q",
            "--set-upstream-to=origin/feature",
            "feature",
        ],
    );
    // A tag of the same name is not the branch.
    git(&fx.main, &["tag", "feature", "main"]);
    assert!(preview().has_upstream);
    assert_eq!(preview().recommended(), WorktreeUpdateStrategy::Merge);
}

//! Folding one commit into the one before it, and dropping one.

use crate::git_cli::{git_stdout, git_stdout_raw, run_git};
use crate::in_isolated_auth_test;
use crate::squash::{
    commit_file, commit_id, git_path, init_repo, linear_repo, open_backend, rev_parse,
    write_reword_hook,
};
use crate::ssh_signing_passphrase::{PASSPHRASE, init_signing_repo, ssh_signing_available};
use gitcomet_core::auth::{
    AuthOutcome, GitAuthKind, StagedGitAuth, clear_staged_git_auth,
    stage_git_auth_for_current_thread,
};
use gitcomet_core::error::ErrorKind;
use gitcomet_core::services::{
    CancellationToken, CheckedOutHead, CommandOutput, CommitRewrite, Result,
};
use std::fs;
use std::path::{Path, PathBuf};

fn rewrite(repo: &Path, commit: &str, rewrite: CommitRewrite) -> Result<CommandOutput> {
    let head = checked_out(repo);
    open_backend(repo).rewrite_commit_with_output(&commit_id(commit), &head, rewrite)
}

fn checked_out(repo: &Path) -> CheckedOutHead {
    let branch = git_stdout(repo, &["branch", "--show-current"]);
    CheckedOutHead {
        commit: commit_id(&rev_parse(repo, "HEAD")),
        branch: (!branch.is_empty()).then_some(branch),
    }
}

fn subjects(repo: &Path) -> String {
    git_stdout(repo, &["log", "--format=%s"])
}

fn tree(repo: &Path, spec: &str) -> String {
    rev_parse(repo, &format!("{spec}^{{tree}}"))
}

fn paused(repo: &Path) -> bool {
    open_backend(repo)
        .rebase_in_progress(&CancellationToken::new())
        .unwrap()
}

/// The branch, HEAD, index and files, to show that a refusal changed nothing.
fn snapshot(repo: &Path) -> (String, String, String) {
    (
        git_stdout(repo, &["rev-parse", "--symbolic-full-name", "HEAD"]),
        rev_parse(repo, "HEAD"),
        git_stdout_raw(repo, &["status", "--porcelain"]),
    )
}

/// One new file per commit, so that any of them can be dropped.
fn files_repo(repo: &Path, names: &[&str]) -> Vec<String> {
    init_repo(repo);
    names
        .iter()
        .map(|name| {
            commit_file(repo, name, name, name);
            rev_parse(repo, "HEAD")
        })
        .collect()
}

fn temp_repo() -> (tempfile::TempDir, PathBuf) {
    let dir = tempfile::tempdir().unwrap();
    let repo = dir.path().join("repo");
    (dir, repo)
}

#[test]
fn folding_an_older_commit_keeps_the_previous_commits_message_and_author() {
    let (_dir, repo) = temp_repo();
    let (_root, a, _b, c, _d) = linear_repo(&repo);
    run_git(&repo, &["checkout", "-q", "-b", "work"]);
    let (c_tree, d_tree) = (tree(&repo, &c), tree(&repo, "HEAD"));

    let output = rewrite(&repo, &c, CommitRewrite::Fold).unwrap();

    assert_eq!(output.exit_code, Some(0));
    assert_eq!(subjects(&repo), "Commit D\nCommit B\nCommit A\nRoot commit");
    assert_eq!(rev_parse(&repo, "HEAD~2"), a);
    assert_eq!(
        (tree(&repo, "HEAD~1"), tree(&repo, "HEAD")),
        (c_tree, d_tree)
    );
    assert_eq!(
        git_stdout(
            &repo,
            &[
                "log",
                "-1",
                "--format=%an|%ae|%ad|%B",
                "--date=raw",
                "HEAD~1"
            ]
        ),
        "Oldest Author|oldest@example.com|1600000000 +0230|Commit B\n\nBody of B"
    );
    assert_eq!(git_stdout(&repo, &["branch", "--show-current"]), "work");
    assert!(!paused(&repo));
}

#[test]
fn folding_keeps_a_message_line_that_looks_like_a_comment() {
    for on_head in [true, false] {
        let (_dir, repo) = temp_repo();
        files_repo(&repo, &["root"]);
        commit_file(&repo, "a", "a", "Fix\n\n#42 is the ticket");
        commit_file(&repo, "b", "b", "b");
        let b = rev_parse(&repo, "HEAD");
        if !on_head {
            commit_file(&repo, "c", "c", "c");
        }
        rewrite(&repo, &b, CommitRewrite::Fold).unwrap();
        let folded = if on_head { "HEAD" } else { "HEAD~1" };
        assert_eq!(
            git_stdout(&repo, &["log", "-1", "--format=%B", folded]),
            "Fix\n\n#42 is the ticket"
        );
    }
}

#[test]
fn folding_head_leaves_uncommitted_changes_alone() {
    let (_dir, repo) = temp_repo();
    let (_root, _a, b, c, d) = linear_repo(&repo);
    let head_tree = tree(&repo, "HEAD");
    fs::write(repo.join("staged.txt"), "staged\n").unwrap();
    run_git(&repo, &["add", "staged.txt"]);
    fs::write(repo.join("file.txt"), "dirty\n").unwrap();
    let status = git_stdout_raw(&repo, &["status", "--porcelain"]);

    rewrite(&repo, &d, CommitRewrite::Fold).unwrap();

    assert_eq!(subjects(&repo), "Commit C\nCommit B\nCommit A\nRoot commit");
    assert_ne!(rev_parse(&repo, "HEAD"), c);
    assert_eq!(rev_parse(&repo, "HEAD~1"), b);
    assert_eq!(tree(&repo, "HEAD"), head_tree);
    assert_eq!(git_stdout_raw(&repo, &["status", "--porcelain"]), status);
    assert_eq!(
        fs::read_to_string(repo.join("file.txt")).unwrap(),
        "dirty\n"
    );
}

#[test]
fn folding_head_into_a_latin_1_commit_keeps_its_bytes() {
    let (dir, repo) = temp_repo();
    files_repo(&repo, &["root", "a"]);
    let message = dir.path().join("message");
    fs::write(&message, b"Caf\xe9\n").unwrap();
    run_git(
        &repo,
        &[
            "-c",
            "i18n.commitEncoding=ISO-8859-1",
            "commit",
            "--amend",
            "-F",
            message.to_str().unwrap(),
        ],
    );
    commit_file(&repo, "b", "b", "b");
    let b = rev_parse(&repo, "HEAD");

    // This one needs a rebase, which Git refuses over uncommitted changes.
    fs::write(repo.join("a"), "dirty").unwrap();
    let before = snapshot(&repo);
    rewrite(&repo, &b, CommitRewrite::Fold).unwrap_err();
    assert_eq!(snapshot(&repo), before);
    assert!(!paused(&repo));

    fs::write(repo.join("a"), "a").unwrap();
    rewrite(&repo, &b, CommitRewrite::Fold).unwrap();
    assert_eq!(git_stdout(&repo, &["rev-list", "--count", "HEAD"]), "2");
    // Git shows the message in UTF-8, which only works while the commit still
    // says how its bytes are encoded.
    assert_eq!(subjects(&repo), "Café\nroot");
}

/// The folded message is UTF-8, whatever this user's own commits are.
#[test]
fn folding_head_under_a_legacy_commit_encoding_keeps_a_utf_8_message() {
    let (_dir, repo) = temp_repo();
    files_repo(&repo, &["root", "a"]);
    run_git(&repo, &["commit", "--amend", "-m", "Café"]);
    commit_file(&repo, "b", "b", "b");
    run_git(&repo, &["config", "i18n.commitEncoding", "ISO-8859-1"]);
    run_git(&repo, &["config", "i18n.logOutputEncoding", "UTF-8"]);

    let b = rev_parse(&repo, "HEAD");
    rewrite(&repo, &b, CommitRewrite::Fold).unwrap();
    assert_eq!(subjects(&repo), "Café\nroot");
    let commit = git_stdout(&repo, &["cat-file", "commit", "HEAD"]);
    assert!(!commit.contains("\nencoding "), "{commit}");
}

#[test]
fn folding_a_commit_into_the_one_it_undoes_is_refused() {
    for later in [false, true] {
        let (_dir, repo) = temp_repo();
        files_repo(&repo, &["root", "a"]);
        run_git(&repo, &["revert", "--no-edit", "HEAD"]);
        let undo = rev_parse(&repo, "HEAD");
        if later {
            commit_file(&repo, "b", "b", "b");
        }
        let before = snapshot(&repo);
        let error = rewrite(&repo, &undo, CommitRewrite::Fold).unwrap_err();
        assert!(error.to_string().contains("drop both instead"), "{error}");
        assert_eq!(snapshot(&repo), before);
        assert!(!paused(&repo));
    }
}

#[test]
fn dropping_a_commit_replays_the_ones_after_it() {
    let (_dir, repo) = temp_repo();
    let commits = files_repo(&repo, &["root", "a", "b", "c"]);

    rewrite(&repo, &commits[2], CommitRewrite::Drop).unwrap();
    assert_eq!(subjects(&repo), "c\na\nroot");
    assert!(!repo.join("b").exists());
    assert_eq!(rev_parse(&repo, "HEAD~1"), commits[1]);

    // HEAD, which leaves a plan of nothing but the drop.
    let head = rev_parse(&repo, "HEAD");
    rewrite(&repo, &head, CommitRewrite::Drop).unwrap();
    assert_eq!(rev_parse(&repo, "HEAD"), commits[1]);
    assert!(!repo.join("c").exists());
}

#[test]
fn dropping_a_commit_also_removes_a_later_one_that_only_undid_it() {
    let (_dir, repo) = temp_repo();
    let commits = files_repo(&repo, &["root", "a"]);
    run_git(&repo, &["revert", "--no-edit", "HEAD"]);
    commit_file(&repo, "b", "b", "b");
    rewrite(&repo, &commits[1], CommitRewrite::Drop).unwrap();
    assert_eq!(subjects(&repo), "b\nroot");
}

#[test]
fn a_drop_that_conflicts_stays_paused_and_can_be_aborted() {
    let (_dir, repo) = temp_repo();
    let (_root, _a, _b, c, _d) = linear_repo(&repo);
    let before = snapshot(&repo);

    let output = rewrite(&repo, &c, CommitRewrite::Drop).unwrap();

    assert_ne!(output.exit_code, Some(0));
    assert!(paused(&repo));
    assert!(
        git_stdout_raw(&repo, &["status", "--porcelain"]).contains("UU file.txt"),
        "the conflict is there to resolve"
    );
    open_backend(&repo).rebase_abort_with_output().unwrap();
    assert_eq!(snapshot(&repo), before);
}

#[test]
fn a_hook_that_fails_midway_puts_everything_back() {
    for action in [CommitRewrite::Fold, CommitRewrite::Drop] {
        let (_dir, repo) = temp_repo();
        let commits = files_repo(&repo, &["root", "a", "b", "c", "d"]);
        let before = snapshot(&repo);
        write_reword_hook(
            &repo,
            "prepare-commit-msg",
            "#!/bin/sh\nif grep -q '^d$' \"$1\"; then echo 'hook says no' >&2; exit 1; fi\n",
        );
        let error = rewrite(&repo, &commits[2], action).unwrap_err();
        assert!(error.to_string().contains("hook says no"), "{error}");
        assert_eq!(snapshot(&repo), before, "{action:?}");
        assert!(!paused(&repo), "{action:?}");
    }
}

#[test]
fn an_untracked_file_in_the_way_puts_everything_back() {
    let (_dir, repo) = temp_repo();
    init_repo(&repo);
    commit_file(&repo, "root", "root", "root");
    commit_file(&repo, "a", "a", "a");
    let a = rev_parse(&repo, "HEAD");
    commit_file(&repo, "x", "x", "add x");
    run_git(&repo, &["rm", "-q", "x"]);
    run_git(&repo, &["commit", "-m", "remove x"]);
    fs::write(repo.join("x"), "mine").unwrap();
    let before = snapshot(&repo);

    rewrite(&repo, &a, CommitRewrite::Drop).unwrap_err();

    assert_eq!(snapshot(&repo), before);
    assert_eq!(fs::read_to_string(repo.join("x")).unwrap(), "mine");
    assert!(!paused(&repo));
}

#[test]
fn a_failed_rollback_is_reported_with_the_first_error() {
    let (_dir, repo) = temp_repo();
    let commits = files_repo(&repo, &["root", "a", "b"]);
    write_reword_hook(
        &repo,
        "prepare-commit-msg",
        "#!/bin/sh\necho 'hook says no' >&2\nprintf hold >\"$(git rev-parse --git-path HEAD.lock)\"\nexit 1\n",
    );
    let error = rewrite(&repo, &commits[1], CommitRewrite::Drop)
        .unwrap_err()
        .to_string();
    assert!(error.contains("hook says no"), "{error}");
    assert!(error.contains("Rollback also failed"), "{error}");
    fs::remove_file(git_path(&repo, "HEAD.lock")).unwrap();
    run_git(&repo, &["rebase", "--abort"]);
}

#[test]
fn a_moved_head_or_a_paused_operation_refuses() {
    let (_dir, repo) = temp_repo();
    let commits = files_repo(&repo, &["root", "a", "b"]);
    let before = snapshot(&repo);
    let moved = CheckedOutHead {
        commit: commit_id(&commits[1]),
        ..checked_out(&repo)
    };
    let error = open_backend(&repo)
        .rewrite_commit_with_output(&moved.commit, &moved, CommitRewrite::Drop)
        .unwrap_err();
    assert!(error.to_string().contains("HEAD has moved"), "{error}");
    assert_eq!(snapshot(&repo), before);

    run_git(&repo, &["revert", "--no-commit", "HEAD"]);
    let error = rewrite(&repo, &commits[1], CommitRewrite::Drop).unwrap_err();
    assert!(
        error.to_string().contains("a revert is in progress"),
        "{error}"
    );
    assert_eq!(rev_parse(&repo, "HEAD"), commits[2]);
}

#[test]
fn another_branch_at_the_same_commit_is_not_rewritten() {
    let (_dir, repo) = temp_repo();
    let commits = files_repo(&repo, &["root", "a", "b"]);
    let main = checked_out(&repo);
    run_git(&repo, &["checkout", "-q", "-b", "feature"]);
    let feature = checked_out(&repo);
    run_git(&repo, &["checkout", "-q", "--detach"]);
    let detached = checked_out(&repo);
    assert_eq!(main.commit, feature.commit);
    let refs = || git_stdout(&repo, &["for-each-ref", "refs/heads"]);
    let before = refs();

    let main_name = main.branch.clone().unwrap();
    for (checkout, chosen_on) in [
        (&[main_name.as_str()][..], [&feature, &detached]),
        (&["--detach"], [&main, &feature]),
    ] {
        run_git(&repo, &[&["checkout", "-q"], checkout].concat());
        for expected in chosen_on {
            for (commit, action) in [
                (&commits[1], CommitRewrite::Drop),
                (&commits[2], CommitRewrite::Drop),
                (&commits[2], CommitRewrite::Fold),
            ] {
                let head = snapshot(&repo);
                let error = open_backend(&repo)
                    .rewrite_commit_with_output(&commit_id(commit), expected, action)
                    .unwrap_err();
                assert!(error.to_string().contains("not checked out"), "{error}");
                assert_eq!(snapshot(&repo), head);
            }
        }
    }
    assert_eq!(refs(), before);

    run_git(&repo, &["checkout", "-q", "feature"]);
    rewrite(&repo, &commits[2], CommitRewrite::Drop).unwrap();
    assert_eq!(rev_parse(&repo, "feature"), commits[1]);
    assert_eq!(rev_parse(&repo, &main_name), commits[2]);
}

#[test]
fn the_root_commit_and_merges_cannot_be_rewritten() {
    let (_dir, repo) = temp_repo();
    let commits = files_repo(&repo, &["root", "a", "b"]);
    for (commit, action) in [
        (&commits[0], CommitRewrite::Drop),
        (&commits[0], CommitRewrite::Fold),
        (&commits[1], CommitRewrite::Fold),
    ] {
        let error = rewrite(&repo, commit, action).unwrap_err();
        assert!(error.to_string().contains("root commit"), "{error}");
    }

    run_git(&repo, &["checkout", "-q", "-b", "side", "HEAD~1"]);
    commit_file(&repo, "side", "side", "side");
    run_git(&repo, &["checkout", "-q", "-"]);
    run_git(&repo, &["merge", "--no-ff", "-m", "Merge", "side"]);
    commit_file(&repo, "c", "c", "c");
    let c = rev_parse(&repo, "HEAD");
    commit_file(&repo, "d", "d", "d");
    for (commit, action, reason) in [
        (
            rev_parse(&repo, "HEAD~2"),
            CommitRewrite::Drop,
            "is a merge commit",
        ),
        (c, CommitRewrite::Fold, "is a merge commit"),
        (
            commits[1].clone(),
            CommitRewrite::Drop,
            "a merge commit lies between",
        ),
    ] {
        let error = rewrite(&repo, &commit, action).unwrap_err();
        assert!(error.to_string().contains(reason), "{error}");
    }
}

#[test]
fn a_linked_worktree_or_detached_head_moves_no_other_branch() {
    let (dir, repo) = temp_repo();
    let commits = files_repo(&repo, &["root", "a", "b", "c"]);
    // Git would move `other` along if the plan kept its own update lines.
    run_git(&repo, &["config", "rebase.updateRefs", "true"]);
    run_git(&repo, &["branch", "other", &commits[2]]);
    let main = git_stdout(&repo, &["branch", "--show-current"]);
    let linked = dir.path().join("linked");
    run_git(
        &repo,
        &[
            "worktree",
            "add",
            "-q",
            "-b",
            "work",
            linked.to_str().unwrap(),
        ],
    );

    rewrite(&linked, &commits[1], CommitRewrite::Drop).unwrap();
    assert_eq!(subjects(&linked), "c\nb\nroot");
    assert_eq!(git_stdout(&linked, &["branch", "--show-current"]), "work");

    run_git(&repo, &["checkout", "-q", "--detach"]);
    rewrite(&repo, &commits[2], CommitRewrite::Fold).unwrap();
    assert_eq!(subjects(&repo), "c\na\nroot");
    assert_eq!(git_stdout(&repo, &["branch", "--show-current"]), "");
    assert_eq!(rev_parse(&repo, &main), commits[3]);
    assert_eq!(rev_parse(&repo, "other"), commits[2]);
}

#[test]
fn a_missing_passphrase_puts_everything_back_and_the_retry_signs_every_commit() {
    if !in_isolated_auth_test(
        module_path!(),
        "a_missing_passphrase_puts_everything_back_and_the_retry_signs_every_commit",
    ) {
        return;
    }
    if !ssh_signing_available() {
        eprintln!("skipping: ssh-keygen with `-Y sign` is unavailable");
        return;
    }
    crate::test_git_env::ensure_initialized();
    for action in [CommitRewrite::Fold, CommitRewrite::Drop] {
        let dir = tempfile::tempdir().unwrap();
        let repo = init_signing_repo(dir.path());
        run_git(
            &repo,
            &["-c", "commit.gpgsign=false", "commit", "-m", "root"],
        );
        for name in ["a", "b", "c", "d"] {
            commit_file(&repo, name, name, name);
        }
        let target = rev_parse(&repo, "HEAD~2");
        let before = snapshot(&repo);

        let error = rewrite(&repo, &target, action).unwrap_err();
        let ErrorKind::Git(failure) = error.kind() else {
            panic!("expected a signing failure: {error}");
        };
        assert!(
            matches!(failure.auth_outcome(), Some(AuthOutcome::NeedsInput(_))),
            "the prompt opens from this error"
        );
        assert_eq!(snapshot(&repo), before, "{action:?}");
        assert!(!paused(&repo), "{action:?}");

        stage_git_auth_for_current_thread(StagedGitAuth {
            challenge: None,
            kind: GitAuthKind::Passphrase,
            username: None,
            secret: PASSPHRASE.into(),
        });
        rewrite(&repo, &target, action).unwrap();
        clear_staged_git_auth();
        assert_eq!(subjects(&repo), "d\nc\na\nroot");
        let replayed = match action {
            CommitRewrite::Fold => 3,
            CommitRewrite::Drop => 2,
        };
        for age in 0..4 {
            let commit = git_stdout(&repo, &["cat-file", "-p", &format!("HEAD~{age}")]);
            assert_eq!(
                commit.contains("gpgsig"),
                age < replayed,
                "{action:?} {age}"
            );
        }
    }
}

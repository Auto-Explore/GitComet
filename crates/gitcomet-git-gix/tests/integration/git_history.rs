//! Rewording and squashing through `git history`, which only the tests that ask
//! for the Git version reach under nextest: the rewrites in the other modules
//! run a rebase there.

use crate::git_cli::{
    configure_test_commits, git_cmd, git_command, git_stdout, run_checked, run_git,
};
use crate::git_is_at_least;
use crate::squash::{
    commit_file, commit_id, init_repo, linear_repo, open_backend, rev_parse, write_reword_hook,
};
use gitcomet_core::process::GitVersion;
use gitcomet_core::services::{GitRepository, InteractiveRebaseAction, InteractiveRebaseEntry};
use gitcomet_core::test_support::git_fixture::{append_config, append_config_file};
use std::fs;
use std::io::Write as _;
use std::path::Path;
use std::process::Stdio;

/// What a rewrite must leave alone: trees and authors, newest first.
fn trees_and_authors(repo: &Path) -> String {
    git_stdout(repo, &["log", "--format=%T|%an|%ae|%aI"])
}

fn message(repo: &Path, revision: &str) -> String {
    git_stdout(repo, &["log", "-1", "--format=%B", revision])
}

fn status(repo: &Path) -> String {
    git_stdout(repo, &["status", "--porcelain"])
}

/// Leaves a staged, an unstaged and an untracked change, and returns the status.
fn make_dirty(repo: &Path) -> String {
    fs::write(repo.join("staged.txt"), "staged\n").unwrap();
    run_git(repo, &["add", "staged.txt"]);
    fs::write(repo.join("file.txt"), "unstaged\n").unwrap();
    fs::write(repo.join("untracked.txt"), "untracked\n").unwrap();
    status(repo)
}

#[test]
fn rewording_an_older_commit_leaves_uncommitted_changes_and_other_refs_alone() {
    if !git_is_at_least(GitVersion::HISTORY_REWORD) {
        return;
    }
    let dir = tempfile::tempdir().unwrap();
    let repo = dir.path().join("a repo");
    let (_root, a, b, _c, d) = linear_repo(&repo);
    run_git(&repo, &["branch", "other"]);
    run_git(&repo, &["tag", "v1"]);
    let before = trees_and_authors(&repo);
    let changes = make_dirty(&repo);

    let backend = open_backend(&repo);
    assert!(backend.can_reword_in_place(&commit_id(&b)));
    let new_message = "It's B's message\n\n# not a comment";
    let outcome = backend
        .reword_commit_with_output(&commit_id(&b), new_message)
        .unwrap();

    assert!(
        outcome.output.command.starts_with("git history reword"),
        "{}",
        outcome.output.command
    );
    assert_eq!(
        outcome.rewritten_id,
        Some(commit_id(&rev_parse(&repo, "HEAD~2")))
    );
    assert_eq!(message(&repo, "HEAD~2"), new_message);
    assert_eq!(rev_parse(&repo, "HEAD~3"), a);
    assert_eq!(trees_and_authors(&repo), before);
    assert_eq!(status(&repo), changes);
    assert_eq!(rev_parse(&repo, "other"), d);
    assert_eq!(rev_parse(&repo, "v1"), d);
}

#[test]
fn rewording_in_place_takes_an_older_merge_and_an_older_root() {
    if !git_is_at_least(GitVersion::HISTORY_REWORD) {
        return;
    }
    let dir = tempfile::tempdir().unwrap();
    let repo = dir.path().join("repo");
    init_repo(&repo);
    commit_file(&repo, "root.txt", "root\n", "Root");
    let root = rev_parse(&repo, "HEAD");
    commit_file(&repo, "main.txt", "main\n", "Main work");

    let backend = open_backend(&repo);
    backend
        .reword_commit_with_output(&commit_id(&root), "New root")
        .unwrap();
    assert_eq!(
        git_stdout(&repo, &["log", "--format=%s"]),
        "Main work\nNew root"
    );

    run_git(&repo, &["checkout", "-b", "feature", "HEAD^"]);
    commit_file(&repo, "feature.txt", "feature\n", "Feature");
    run_git(&repo, &["checkout", "-"]);
    run_git(&repo, &["merge", "-m", "Merge feature", "feature"]);
    let merge = rev_parse(&repo, "HEAD");
    commit_file(&repo, "after.txt", "after\n", "After merge");
    let parents = git_stdout(&repo, &["log", "-1", "--format=%P", "HEAD^"]);
    let before = trees_and_authors(&repo);

    backend
        .reword_commit_with_output(&commit_id(&merge), "New merge")
        .unwrap();
    assert_eq!(message(&repo, "HEAD^"), "New merge");
    assert_eq!(
        git_stdout(&repo, &["log", "-1", "--format=%P", "HEAD^"]),
        parents
    );
    assert_eq!(trees_and_authors(&repo), before);

    let head = rev_parse(&repo, "HEAD");
    let error = backend
        .reword_commit_with_output(&commit_id(&rev_parse(&repo, "HEAD~2")), "Below the merge")
        .unwrap_err();
    assert!(
        error.to_string().contains("merge commit lies between"),
        "{error}"
    );
    assert_eq!(rev_parse(&repo, "HEAD"), head);
}

/// As in a rebase: empty commits stay, and a detached HEAD moves without the
/// branch it came from.
#[test]
fn rewording_in_place_keeps_empty_commits_and_the_branch_a_detached_head_left() {
    if !git_is_at_least(GitVersion::HISTORY_REWORD) {
        return;
    }
    let dir = tempfile::tempdir().unwrap();
    let repo = dir.path().join("repo");
    init_repo(&repo);
    commit_file(&repo, "a", "base\n", "Base");
    run_git(&repo, &["commit", "--allow-empty", "-m", "Empty target"]);
    let target = rev_parse(&repo, "HEAD");
    commit_file(&repo, "a", "later\n", "Later");
    run_git(
        &repo,
        &["commit", "--allow-empty", "-m", "Empty descendant"],
    );
    let branch = git_stdout(&repo, &["branch", "--show-current"]);
    let tip = rev_parse(&repo, "HEAD");
    let before = trees_and_authors(&repo);
    run_git(&repo, &["checkout", "--detach"]);

    let outcome = open_backend(&repo)
        .reword_commit_with_output(&commit_id(&target), "New empty message")
        .unwrap();

    assert!(
        outcome.output.command.starts_with("git history reword"),
        "{}",
        outcome.output.command
    );
    assert_eq!(
        git_stdout(&repo, &["log", "--format=%s"]),
        "Empty descendant\nLater\nNew empty message\nBase"
    );
    assert_eq!(trees_and_authors(&repo), before);
    assert_eq!(git_stdout(&repo, &["branch", "--show-current"]), "");
    assert_eq!(rev_parse(&repo, &branch), tip);
}

#[test]
fn rewording_in_place_needs_no_working_tree() {
    if !git_is_at_least(GitVersion::HISTORY_REWORD) {
        return;
    }
    let dir = tempfile::tempdir().unwrap();
    let source = dir.path().join("source");
    linear_repo(&source);
    let bare = dir.path().join("bare.git");
    run_checked(
        git_command()
            .args(["clone", "--bare"])
            .arg(&source)
            .arg(&bare),
        &[],
    );
    append_config_file(
        &bare.join("config"),
        &[
            ("user.email", "you@example.com"),
            ("user.name", "You"),
            ("commit.gpgsign", "false"),
        ],
    );
    let before = trees_and_authors(&bare);

    let backend = open_backend(&bare);
    for (revision, new_message) in [("HEAD", "New D"), ("HEAD~2", "New B")] {
        let outcome = backend
            .reword_commit_with_output(&commit_id(&rev_parse(&bare, revision)), new_message)
            .unwrap();
        assert_eq!(
            outcome.rewritten_id,
            Some(commit_id(&rev_parse(&bare, revision)))
        );
        assert_eq!(message(&bare, revision), new_message);
    }
    assert_eq!(trees_and_authors(&bare), before);

    // A worktree that has the branch checked out would be left behind by it.
    let branch = git_stdout(&bare, &["symbolic-ref", "--short", "HEAD"]);
    let worktree = dir.path().join("worktree");
    run_git(
        &bare,
        &["worktree", "add", worktree.to_str().unwrap(), &branch],
    );
    let head = rev_parse(&bare, "HEAD");
    backend
        .reword_commit_with_output(&commit_id(&head), "Nope")
        .unwrap_err();
    assert_eq!(rev_parse(&bare, "HEAD"), head);
}

#[test]
fn rewording_stays_a_rebase_where_git_history_would_do_less() {
    if !git_is_at_least(GitVersion::HISTORY_REWORD) {
        return;
    }
    let dir = tempfile::tempdir().unwrap();
    let repo = dir.path().join("repo");
    let (_root, _a, b, _c, _d) = linear_repo(&repo);
    let backend = open_backend(&repo);
    let target = commit_id(&b);
    let signs = git_is_at_least(GitVersion::HISTORY_SQUASH);
    for (key, value, in_place) in [
        ("commit.gpgsign", "true", signs),
        ("commit.cleanup", "verbatim", false),
        ("commit.cleanup", "whitespace", true),
        ("notes.rewriteRef", "refs/notes/*", false),
        ("hook.check.event", "commit-msg", false),
        // Git LFS installs this one, for the files a commit changes.
        ("hook.lfs.event", "post-commit", true),
    ] {
        let config = fs::read(repo.join(".git/config")).unwrap();
        append_config(&repo, &[(key, value)]);
        assert_eq!(
            backend.can_reword_in_place(&target),
            in_place,
            "{key}={value}"
        );
        fs::write(repo.join(".git/config"), config).unwrap();
    }
    write_reword_hook(&repo, "post-commit", "#!/bin/sh\n");
    assert!(backend.can_reword_in_place(&target));
    write_reword_hook(&repo, "pre-rebase", "#!/bin/sh\n");
    assert!(!backend.can_reword_in_place(&target));

    let outcome = backend.reword_commit_with_output(&target, "New B").unwrap();
    assert!(
        outcome.output.command.starts_with("git rebase"),
        "{}",
        outcome.output.command
    );
    assert_eq!(message(&repo, "HEAD~2"), "New B");
}

/// `git history` drops the encoding that the author's name is in.
#[test]
fn rewording_a_commit_in_a_legacy_encoding_keeps_its_author() {
    if !git_is_at_least(GitVersion::HISTORY_REWORD) {
        return;
    }
    let dir = tempfile::tempdir().unwrap();
    let repo = dir.path().join("repo");
    let (_root, _a, _b, _c, d) = linear_repo(&repo);
    // "Šimon" and "Œuvre" in ISO-8859-15, one of the few encodings that the
    // Git of a bare Fedora image converts. ISO-8859-1 has neither letter, and
    // it is what Git takes the bytes for once their encoding is dropped.
    let mut commit = format!(
        "tree {}\nparent {d}\nauthor ",
        rev_parse(&repo, "HEAD^{tree}")
    )
    .into_bytes();
    commit.extend(b"\xa6imon <simon@example.com> 1600000000 +0000\n");
    commit.extend(b"committer You <you@example.com> 1600000000 +0000\n");
    commit.extend(b"encoding ISO-8859-15\n\n\xbcuvre\n");
    let mut child = git_cmd(&repo)
        .args(["hash-object", "-t", "commit", "-w", "--stdin"])
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .spawn()
        .unwrap();
    child.stdin.take().unwrap().write_all(&commit).unwrap();
    let output = child.wait_with_output().unwrap();
    assert!(output.status.success());
    let target = String::from_utf8(output.stdout).unwrap().trim().to_string();
    run_git(&repo, &["reset", "--soft", &target]);
    commit_file(&repo, "later.txt", "later\n", "Later");
    assert_eq!(message(&repo, "HEAD^"), "Œuvre");
    let before = trees_and_authors(&repo);
    assert!(before.contains("Šimon"), "{before}");

    let backend = open_backend(&repo);
    assert!(backend.can_reword_in_place(&commit_id(&d)));
    assert!(!backend.can_reword_in_place(&commit_id(&target)));
    backend
        .reword_commit_with_output(&commit_id(&target), "À bientôt")
        .unwrap();

    assert_eq!(message(&repo, "HEAD^"), "À bientôt");
    assert_eq!(trees_and_authors(&repo), before);
}

/// `git history` would write it as a root commit, which shares no history with
/// the remote.
#[test]
fn rewording_the_oldest_commit_of_a_shallow_clone_changes_nothing() {
    if !git_is_at_least(GitVersion::HISTORY_REWORD) {
        return;
    }
    let dir = tempfile::tempdir().unwrap();
    let source = dir.path().join("source");
    linear_repo(&source);
    let repo = dir.path().join("shallow");
    run_checked(
        git_command()
            .args(["clone", "--no-local", "--depth=2"])
            .arg(&source)
            .arg(&repo),
        &[],
    );
    configure_test_commits(&repo);
    let head = rev_parse(&repo, "HEAD");
    let oldest = commit_id(&rev_parse(&repo, "HEAD^"));
    let backend = open_backend(&repo);
    assert!(backend.can_reword_in_place(&commit_id(&head)));
    assert!(!backend.can_reword_in_place(&oldest));
    backend
        .reword_commit_with_output(&oldest, "Nope")
        .unwrap_err();
    assert_eq!(rev_parse(&repo, "HEAD"), head);
    assert_eq!(status(&repo), "");
}

/// The branch's commits after `base`, with `actions` on the first ones.
fn plan(
    backend: &dyn GitRepository,
    base: &str,
    actions: &[InteractiveRebaseAction],
) -> Vec<InteractiveRebaseEntry> {
    let mut entries = backend.list_commits_for_interactive_rebase(base).unwrap();
    for (entry, action) in entries.iter_mut().zip(actions) {
        entry.action = *action;
        if *action == InteractiveRebaseAction::Reword {
            entry.new_message = Some("Squashed\n\n# not a comment".into());
        }
    }
    entries
}

const SQUASH_TWO: [InteractiveRebaseAction; 2] = [
    InteractiveRebaseAction::Reword,
    InteractiveRebaseAction::Fixup,
];

#[test]
fn squashing_older_commits_leaves_uncommitted_changes_alone() {
    if !git_is_at_least(GitVersion::HISTORY_SQUASH) {
        return;
    }
    let dir = tempfile::tempdir().unwrap();
    let repo = dir.path().join("repo");
    let (_root, a, b, c, d) = linear_repo(&repo);
    // A branch inside the range is no obstacle and stays where it is.
    run_git(&repo, &["branch", "inside", &b]);
    let tree = rev_parse(&repo, &format!("{c}^{{tree}}"));
    let changes = make_dirty(&repo);

    let backend = open_backend(&repo);
    let output = backend
        .interactive_rebase_with_output(&a, &plan(&*backend, &a, &SQUASH_TWO))
        .unwrap();

    assert!(
        output.command.starts_with("git history squash"),
        "{}",
        output.command
    );
    assert_eq!(
        git_stdout(&repo, &["log", "--format=%s"]),
        "Commit D\nSquashed\nCommit A\nRoot commit"
    );
    assert_eq!(message(&repo, "HEAD^"), "Squashed\n\n# not a comment");
    assert_eq!(rev_parse(&repo, "HEAD^^{tree}"), tree);
    assert_eq!(
        git_stdout(
            &repo,
            &["log", "-1", "--format=%an|%ad", "--date=raw", "HEAD^"]
        ),
        "Oldest Author|1600000000 +0230"
    );
    assert_eq!(status(&repo), changes);
    assert_eq!(rev_parse(&repo, "inside"), b);
    assert_eq!(
        rev_parse(&repo, "HEAD^{tree}"),
        rev_parse(&repo, &format!("{d}^{{tree}}"))
    );
}

#[test]
fn a_squash_git_history_cannot_do_stays_a_rebase() {
    if !git_is_at_least(GitVersion::HISTORY_SQUASH) {
        return;
    }
    let dir = tempfile::tempdir().unwrap();
    let repo = dir.path().join("repo");
    init_repo(&repo);
    for (name, subject) in [
        ("root.txt", "Root"),
        ("a.txt", "A"),
        ("b.txt", "B"),
        ("c.txt", "fixup! Root"),
        ("d.txt", "D"),
    ] {
        commit_file(&repo, name, "content\n", subject);
    }
    let start = rev_parse(&repo, "HEAD");
    let a = rev_parse(&repo, "HEAD~3");
    let root = rev_parse(&repo, "HEAD~4");
    let backend = open_backend(&repo);
    let squash = plan(&*backend, &root, &SQUASH_TWO);
    let mut reordered = squash.clone();
    reordered.swap(2, 3);
    let mut dropped = squash.clone();
    dropped[3].action = InteractiveRebaseAction::Drop;
    // Git refuses to squash a fixup for a commit outside the range.
    let refused = plan(&*backend, &a, &SQUASH_TWO);
    for (base, entries, expected) in [
        (&root, reordered, "fixup! Root\nD\nSquashed\nRoot"),
        (&root, dropped, "fixup! Root\nSquashed\nRoot"),
        (&a, refused, "D\nSquashed\nA\nRoot"),
    ] {
        let output = backend
            .interactive_rebase_with_output(base, &entries)
            .unwrap();
        assert!(
            output.command.starts_with("git rebase"),
            "{}",
            output.command
        );
        assert_eq!(git_stdout(&repo, &["log", "--format=%s"]), expected);
        run_git(&repo, &["reset", "--hard", &start]);
    }

    // The branch has moved on since this one was planned.
    commit_file(&repo, "e.txt", "content\n", "E");
    let head = rev_parse(&repo, "HEAD");
    backend
        .interactive_rebase_with_output(&root, &squash)
        .unwrap_err();
    assert_eq!(rev_parse(&repo, "HEAD"), head);
}

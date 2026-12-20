//! Committing ticked files, hunks and lines while the rest of the staging
//! area stays as it was and the working folder is never written.

use super::{
    CancellationToken, GitBackend, GixBackend, Path, fs, init_conflict_fixture, run_git,
    run_git_output, test_git_env, write,
};
use gitcomet_core::services::{GitHooks, GitRepository};
use gitcomet_core::stash::{CommitSelection, StashDiff, StashLines, StashSelection};
use std::sync::Arc;

fn empty_repo() -> tempfile::TempDir {
    test_git_env::ensure_initialized();
    let dir = tempfile::tempdir().unwrap();
    init_conflict_fixture(dir.path());
    dir
}

fn committed_repo() -> tempfile::TempDir {
    let dir = empty_repo();
    let repo = dir.path();
    write(repo, "file", "a\nb\nc\nd\n");
    write(repo, "other", "x\n");
    run_git(repo, &["add", "."]);
    run_git(repo, &["commit", "-m", "initial"]);
    dir
}

fn selection(repo: &dyn GitRepository, paths: &[&str]) -> CommitSelection {
    CommitSelection {
        snapshot: Arc::new(
            repo.commit_selection_snapshot(&CancellationToken::new())
                .unwrap(),
        ),
        selected: paths
            .iter()
            .map(|p| ((*p).into(), StashSelection::Whole))
            .collect(),
    }
}

fn pick(repo: &dyn GitRepository, selection: &mut CommitSelection, path: &str, lines: StashLines) {
    let path = Path::new(path);
    let diff = StashDiff::load(
        repo,
        path,
        &selection.snapshot.files[path],
        &CancellationToken::new(),
    )
    .unwrap();
    selection.selected.insert(
        path.to_owned(),
        StashSelection::Partial {
            diff: Arc::new(diff),
            lines,
        },
    );
}

fn commit(repo: &dyn GitRepository, selection: &CommitSelection, amend: bool) {
    let outcome = repo
        .commit_selected(selection, "picked", None, GitHooks::Run, amend)
        .unwrap();
    assert_eq!(outcome.staging_note, None);
    assert_ne!(outcome.pre_head, outcome.post_head);
}

fn changed_in_head(repo: &Path) -> String {
    run_git_output(repo, &["show", "--name-status", "--format=", "HEAD"])
}

#[test]
fn a_ticked_untracked_file_commits_and_another_staged_file_stays_staged() {
    let dir = committed_repo();
    let repo = dir.path();
    write(repo, "other", "staged but not ticked\n");
    run_git(repo, &["add", "other"]);
    write(repo, "new", "brand new\n");
    let opened = GixBackend.open(repo).unwrap();
    commit(
        opened.as_ref(),
        &selection(opened.as_ref(), &["new"]),
        false,
    );
    assert_eq!(changed_in_head(repo), "A\tnew");
    assert_eq!(
        run_git_output(repo, &["log", "-1", "--format=%s"]),
        "picked"
    );
    assert_eq!(run_git_output(repo, &["status", "--porcelain"]), "M  other");
    assert_eq!(
        fs::read_to_string(repo.join("other")).unwrap(),
        "staged but not ticked\n"
    );
}

#[test]
fn a_ticked_deletion_and_a_ticked_rename_record_both_paths() {
    let dir = committed_repo();
    let repo = dir.path();
    fs::remove_file(repo.join("other")).unwrap();
    run_git(repo, &["mv", "file", "moved"]);
    write(repo, "untouched", "left alone\n");
    let opened = GixBackend.open(repo).unwrap();
    commit(
        opened.as_ref(),
        &selection(opened.as_ref(), &["other", "moved"]),
        false,
    );
    let changes = changed_in_head(repo);
    assert!(changes.contains("D\tother"), "{changes}");
    assert!(
        changes.contains("R100\tfile\tmoved") || changes.contains("D\tfile"),
        "{changes}"
    );
    assert_eq!(
        run_git_output(repo, &["status", "--porcelain"]),
        "?? untouched"
    );
}

#[test]
fn picked_lines_commit_head_plus_those_lines_and_leave_the_rest_unstaged() {
    let dir = committed_repo();
    let repo = dir.path();
    write(repo, "file", "a\nb\nc\nd\nfirst\nsecond\n");
    let opened = GixBackend.open(repo).unwrap();
    let mut chosen = selection(opened.as_ref(), &[]);
    let mut lines = StashLines::default();
    lines.unstaged.new.insert(5);
    pick(opened.as_ref(), &mut chosen, "file", lines);
    commit(opened.as_ref(), &chosen, false);
    assert_eq!(
        run_git_output(repo, &["show", "HEAD:file"]),
        "a\nb\nc\nd\nfirst"
    );
    assert_eq!(
        run_git_output(repo, &["show", ":file"]),
        "a\nb\nc\nd\nfirst"
    );
    assert_eq!(
        fs::read_to_string(repo.join("file")).unwrap(),
        "a\nb\nc\nd\nfirst\nsecond\n"
    );
    assert_eq!(
        run_git_output(repo, &["diff", "--cached", "--name-only"]),
        ""
    );
    assert_eq!(run_git_output(repo, &["diff", "--name-only"]), "file");
}

#[test]
fn the_first_commit_of_an_empty_repository_takes_only_the_ticked_files() {
    let dir = empty_repo();
    let repo = dir.path();
    write(repo, "one", "1\n");
    write(repo, "two", "2\n");
    run_git(repo, &["add", "two"]);
    let opened = GixBackend.open(repo).unwrap();
    let chosen = selection(opened.as_ref(), &["one"]);
    let outcome = opened
        .commit_selected(&chosen, "first", None, GitHooks::Run, false)
        .unwrap();
    assert_eq!(outcome.pre_head, None);
    assert!(outcome.post_head.is_some());
    assert_eq!(
        run_git_output(repo, &["ls-tree", "--name-only", "HEAD"]),
        "one"
    );
    assert_eq!(run_git_output(repo, &["status", "--porcelain"]), "A  two");
}

#[test]
fn amend_adds_the_ticked_change_to_the_last_commit() {
    let dir = committed_repo();
    let repo = dir.path();
    let parent = run_git_output(repo, &["rev-parse", "HEAD"]);
    write(repo, "second", "2\n");
    run_git(repo, &["add", "second"]);
    run_git(repo, &["commit", "-m", "second"]);
    write(repo, "extra", "added later\n");
    let opened = GixBackend.open(repo).unwrap();
    commit(
        opened.as_ref(),
        &selection(opened.as_ref(), &["extra"]),
        true,
    );
    assert_eq!(run_git_output(repo, &["rev-parse", "HEAD^"]), parent);
    assert_eq!(run_git_output(repo, &["show", "HEAD:extra"]), "added later");
    assert_eq!(run_git_output(repo, &["show", "HEAD:second"]), "2");
    assert_eq!(
        run_git_output(repo, &["log", "-1", "--format=%s"]),
        "picked"
    );
}

#[test]
fn a_stale_selection_commits_nothing() {
    let dir = committed_repo();
    let repo = dir.path();
    write(repo, "new", "before\n");
    let opened = GixBackend.open(repo).unwrap();
    let chosen = selection(opened.as_ref(), &["new"]);
    write(repo, "new", "after the snapshot\n");
    let head = run_git_output(repo, &["rev-parse", "HEAD"]);
    let error = opened
        .commit_selected(&chosen, "picked", None, GitHooks::Run, false)
        .unwrap_err();
    assert!(
        error
            .to_string()
            .contains("Files changed. Review your selection."),
        "{error}"
    );
    assert_eq!(run_git_output(repo, &["rev-parse", "HEAD"]), head);
}

#[test]
fn a_held_index_lock_refuses_without_committing() {
    let dir = committed_repo();
    let repo = dir.path();
    write(repo, "new", "contents\n");
    let opened = GixBackend.open(repo).unwrap();
    let chosen = selection(opened.as_ref(), &["new"]);
    fs::write(repo.join(".git/index.lock"), "").unwrap();
    let head = run_git_output(repo, &["rev-parse", "HEAD"]);
    let error = opened
        .commit_selected(&chosen, "picked", None, GitHooks::Run, false)
        .unwrap_err();
    assert!(error.to_string().contains("staging area"), "{error}");
    assert_eq!(run_git_output(repo, &["rev-parse", "HEAD"]), head);
    fs::remove_file(repo.join(".git/index.lock")).unwrap();
}

#[test]
fn a_pre_commit_hook_sees_only_the_ticked_changes() {
    let dir = committed_repo();
    let repo = dir.path();
    write(repo, "other", "staged elsewhere\n");
    run_git(repo, &["add", "other"]);
    write(repo, "new", "ticked\n");
    write(
        repo,
        ".git/hooks/pre-commit",
        "#!/bin/sh\ngit diff --cached --name-only > seen-by-hook\n",
    );
    make_executable(&repo.join(".git/hooks/pre-commit"));
    let opened = GixBackend.open(repo).unwrap();
    commit(
        opened.as_ref(),
        &selection(opened.as_ref(), &["new"]),
        false,
    );
    let seen = fs::read_to_string(repo.join("seen-by-hook")).unwrap();
    assert_eq!(seen.trim(), "new");
    assert_eq!(
        run_git_output(repo, &["show", ":other"]),
        "staged elsewhere"
    );
}

#[test]
fn a_hook_that_rewrites_a_ticked_file_leaves_the_index_matching_the_commit() {
    let dir = committed_repo();
    let repo = dir.path();
    write(repo, "new", "messy\n");
    write(
        repo,
        ".git/hooks/pre-commit",
        "#!/bin/sh\nprintf 'tidy\\n' > new\ngit add new\n",
    );
    make_executable(&repo.join(".git/hooks/pre-commit"));
    let opened = GixBackend.open(repo).unwrap();
    commit(
        opened.as_ref(),
        &selection(opened.as_ref(), &["new"]),
        false,
    );
    assert_eq!(run_git_output(repo, &["show", "HEAD:new"]), "tidy");
    assert_eq!(run_git_output(repo, &["show", ":new"]), "tidy");
}

#[test]
fn a_selected_commit_is_refused_while_a_merge_is_in_progress() {
    let dir = committed_repo();
    let repo = dir.path();
    write(repo, "new", "contents\n");
    let opened = GixBackend.open(repo).unwrap();
    let chosen = selection(opened.as_ref(), &["new"]);
    let head = run_git_output(repo, &["rev-parse", "HEAD"]);
    fs::write(repo.join(".git/MERGE_HEAD"), format!("{head}\n")).unwrap();
    let error = opened
        .commit_selected(&chosen, "picked", None, GitHooks::Run, false)
        .unwrap_err();
    assert!(
        error.to_string().contains("operation in progress"),
        "{error}"
    );
}

#[test]
fn a_linked_worktree_commits_to_its_branch_and_keeps_its_own_staging_area() {
    let dir = committed_repo();
    let main = dir.path();
    let linked = main.join("linked");
    run_git(
        main,
        &[
            "worktree",
            "add",
            "-q",
            "-b",
            "side",
            linked.to_str().unwrap(),
        ],
    );
    write(&linked, "other", "staged in the worktree\n");
    run_git(&linked, &["add", "other"]);
    write(&linked, "new", "ticked\n");
    let opened = GixBackend.open(&linked).unwrap();
    commit(
        opened.as_ref(),
        &selection(opened.as_ref(), &["new"]),
        false,
    );
    assert_eq!(
        run_git_output(&linked, &["log", "-1", "--format=%s", "side"]),
        "picked"
    );
    assert_eq!(
        run_git_output(main, &["log", "-1", "--format=%s"]),
        "initial"
    );
    assert_eq!(
        run_git_output(&linked, &["diff", "--cached", "--name-only"]),
        "other"
    );
    assert_eq!(
        run_git_output(main, &["diff", "--cached", "--name-only"]),
        ""
    );
}

fn make_executable(path: &Path) {
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt as _;
        let mut permissions = fs::metadata(path).unwrap().permissions();
        permissions.set_mode(0o755);
        fs::set_permissions(path, permissions).unwrap();
    }
    #[cfg(not(unix))]
    let _ = path;
}

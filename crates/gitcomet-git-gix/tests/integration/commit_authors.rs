//! The author shown before a commit is the one Git then records.
use crate::git_cli::{git_command, git_stdout, run_git, run_git_with_env};
use gitcomet_core::commit_identity::{CommitAuthorSource, CommitAuthors, CommitIdentityState};
use gitcomet_core::services::{CancellationToken, GitBackend, GitRepository};
use gitcomet_git_gix::GixBackend;
use std::path::Path;
use std::sync::Arc;

const OTHER: [(&str, &str); 2] = [
    ("GIT_AUTHOR_NAME", "Other"),
    ("GIT_AUTHOR_EMAIL", "other@example.invalid"),
];

fn commit_file(root: &Path, text: &str, envs: &[(&str, &str)]) {
    std::fs::write(root.join("file"), text).unwrap();
    run_git(root, &["add", "file"]);
    run_git_with_env(root, &["commit", "-qm", text], envs);
}

/// `main` and `topic` change one line differently; Other wrote `topic`'s.
fn diverged_repo() -> (tempfile::TempDir, Arc<dyn GitRepository>) {
    let root = tempfile::tempdir().unwrap();
    let path = root.path();
    git_stdout(path, &["init", "-q", "-b", "main"]);
    run_git(path, &["config", "user.name", "Me"]);
    run_git(path, &["config", "user.email", "me@example.invalid"]);
    commit_file(path, "base", &[]);
    run_git(path, &["switch", "-qc", "topic"]);
    commit_file(path, "topic", &OTHER);
    run_git(path, &["switch", "-q", "main"]);
    commit_file(path, "main", &[]);
    let repository = GixBackend.open(path).unwrap();
    (root, repository)
}

fn authors(repository: &Arc<dyn GitRepository>) -> CommitAuthors {
    repository
        .commit_authors(&CancellationToken::new())
        .unwrap()
}

/// What the form would show, in the shape [`recorded`] reads back.
fn shown(repository: &Arc<dyn GitRepository>, amend: bool) -> (String, CommitAuthorSource) {
    let authors = authors(repository);
    let commit = authors.for_commit(amend).unwrap();
    (
        format!(
            "{} <{}>|{} <{}>",
            commit.author.name, commit.author.email, commit.committer.name, commit.committer.email
        ),
        commit.source,
    )
}

fn recorded(root: &Path) -> String {
    git_stdout(root, &["log", "-1", "--format=%an <%ae>|%cn <%ce>"])
}

/// Runs a command that must stop at a conflict, then resolves the file.
fn stop_at_conflict(root: &Path, args: &[&str]) {
    let output = git_command()
        .arg("-C")
        .arg(root)
        .args(args)
        .output()
        .unwrap();
    assert!(!output.status.success(), "{args:?} should stop");
    std::fs::write(root.join("file"), "resolved").unwrap();
    run_git(root, &["add", "file"]);
}

#[test]
fn an_ordinary_commit_is_from_the_configured_author_and_committer() {
    let (root, repository) = diverged_repo();
    let path = root.path();
    run_git(path, &["config", "author.name", "Writer"]);
    run_git(path, &["config", "author.email", "writer@example.invalid"]);
    let (expected, source) = shown(&repository, false);
    assert_eq!(
        expected,
        "Writer <writer@example.invalid>|Me <me@example.invalid>"
    );
    assert_eq!(source, CommitAuthorSource::User);

    std::fs::write(path.join("file"), "new").unwrap();
    run_git(path, &["add", "file"]);
    repository.commit_with_identity("new", None).unwrap();
    assert_eq!(recorded(path), expected);
}

#[test]
fn an_amend_keeps_the_amended_author() {
    let (root, repository) = diverged_repo();
    run_git(root.path(), &["switch", "-q", "topic"]);
    let (expected, source) = shown(&repository, true);
    assert_eq!(source, CommitAuthorSource::AmendedCommit);
    assert!(expected.starts_with("Other <other@example.invalid>|Me "));

    repository
        .commit_amend_with_identity("amended", None)
        .unwrap();
    assert_eq!(recorded(root.path()), expected);
}

#[test]
fn a_stopped_cherry_pick_keeps_the_picked_author() {
    let (root, repository) = diverged_repo();
    stop_at_conflict(root.path(), &["cherry-pick", "topic"]);
    let (expected, source) = shown(&repository, false);
    assert_eq!(source, CommitAuthorSource::PickedCommit);

    repository.commit_with_identity("picked", None).unwrap();
    assert_eq!(recorded(root.path()), expected);
    assert!(expected.starts_with("Other <other@example.invalid>|Me "));
}

/// Git versions differ on whether a stopped rebase keeps the author, so this
/// only holds the two answers together.
#[test]
fn a_stopped_rebase_shows_the_author_git_records() {
    let (root, repository) = diverged_repo();
    run_git(root.path(), &["switch", "-q", "topic"]);
    stop_at_conflict(root.path(), &["rebase", "main"]);
    let (expected, _) = shown(&repository, false);

    repository.commit_with_identity("rebased", None).unwrap();
    assert_eq!(recorded(root.path()), expected);
}

#[test]
fn a_missing_identity_is_told_from_a_broken_config() {
    let root = tempfile::tempdir().unwrap();
    let path = root.path();
    git_stdout(path, &["init", "-q"]);
    // The test environment's own identity must not fill in.
    for key in ["user.name", "user.email"] {
        run_git(path, &["config", key, ""]);
    }
    run_git(path, &["config", "user.useConfigOnly", "true"]);
    let repository = GixBackend.open(path).unwrap();
    let nobody = authors(&repository);
    let CommitIdentityState::Missing { reason } = &nobody.author else {
        panic!("expected no author, got {nobody:?}");
    };
    assert!(
        !reason.is_empty() && !reason.starts_with("fatal:"),
        "{reason}"
    );
    assert_eq!(nobody.amended, None);
    assert_eq!(nobody.for_commit(false), Err(reason.as_str()));

    // Git also needs a committer.
    run_git(path, &["config", "author.name", "Writer"]);
    run_git(path, &["config", "author.email", "writer@example.invalid"]);
    let no_committer = authors(&repository);
    assert!(matches!(no_committer.author, CommitIdentityState::Known(_)));
    assert!(no_committer.for_commit(false).is_err());
    std::fs::write(path.join("file"), "new").unwrap();
    run_git(path, &["add", "file"]);
    assert!(repository.commit_with_identity("refused", None).is_err());

    let config = path.join(".git/config");
    let mut text = std::fs::read_to_string(&config).unwrap();
    text.push_str("[broken\n");
    std::fs::write(&config, text).unwrap();
    assert!(
        repository
            .commit_authors(&CancellationToken::new())
            .is_err()
    );
}

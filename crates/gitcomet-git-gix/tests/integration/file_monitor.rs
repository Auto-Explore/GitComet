use crate::git_cli::git_stdout;
use gitcomet_core::domain::DiffArea;
use gitcomet_core::services::{CancellationToken, GitBackend};
use gitcomet_core::test_support::script::write_executable;
use gitcomet_git_gix::GixBackend;
use std::fs;
use std::path::{Path, PathBuf};

fn shell_path(path: &Path) -> String {
    path.to_string_lossy().replace('\\', "/")
}

fn repository(root: &Path, name: &str) -> PathBuf {
    let path = root.join(name);
    fs::create_dir_all(&path).expect("create fixture repository");
    git_stdout(&path, &["init", "-b", "main"]);
    for (key, value) in [
        ("user.name", "Test"),
        ("user.email", "test@example.com"),
        ("commit.gpgsign", "false"),
    ] {
        git_stdout(&path, &["config", key, value]);
    }
    fs::write(path.join("file.txt"), "one\n").expect("write fixture file");
    git_stdout(&path, &["add", "file.txt"]);
    git_stdout(&path, &["commit", "-m", "one"]);
    path
}

/// Names a file monitor program in `repo`'s own config, as a repository
/// somebody else prepared can. The program leaves the returned marker behind
/// when Git starts it.
fn configure_file_monitor_marker(repo: &Path) -> PathBuf {
    let marker = repo.join(".git/file-monitor-ran");
    let program = repo.join(".git/file-monitor");
    write_executable(
        &program,
        &format!("#!/bin/sh\n: > '{}'\n", shell_path(&marker)),
    );
    let setting = format!("'{}'", shell_path(&program));
    git_stdout(repo, &["config", "core.fsmonitor", &setting]);
    marker
}

/// Git starts the program for its own `status`, so a marker that stays away
/// in a test is the backend's doing.
fn assert_git_itself_starts_the_file_monitor(repo: &Path, marker: &Path) {
    git_stdout(repo, &["status", "--porcelain"]);
    assert!(marker.exists(), "the fixture's file monitor never runs");
}

#[test]
fn blame_of_a_working_tree_file_does_not_start_the_file_monitor() {
    let root = tempfile::tempdir().expect("fixture directory");
    let repo = repository(root.path(), "repo");
    fs::write(repo.join("file.txt"), "one\ntwo\n").expect("edit fixture file");
    let marker = configure_file_monitor_marker(&repo);
    let opened = GixBackend.open(&repo).expect("open repository");

    let unstaged = opened
        .blame_worktree_file(Path::new("file.txt"), DiffArea::Unstaged)
        .expect("blame the unstaged file");
    assert_eq!(unstaged.len(), 2);
    assert!(!marker.exists(), "unstaged blame started the file monitor");

    let staged = opened
        .blame_worktree_file(Path::new("file.txt"), DiffArea::Staged)
        .expect("blame the staged file");
    assert_eq!(staged.len(), 1);
    assert!(!marker.exists(), "staged blame started the file monitor");

    assert_git_itself_starts_the_file_monitor(&repo, &marker);
}

#[test]
fn fetch_does_not_start_the_file_monitor() {
    let root = tempfile::tempdir().expect("fixture directory");
    let origin = repository(root.path(), "origin");
    let repo = repository(root.path(), "repo");
    let url = if cfg!(windows) {
        format!("file:///{}", shell_path(&origin))
    } else {
        shell_path(&origin)
    };
    git_stdout(&repo, &["remote", "add", "origin", &url]);
    let marker = configure_file_monitor_marker(&repo);
    let opened = GixBackend.open(&repo).expect("open repository");

    opened
        .fetch_all_background(false, &CancellationToken::new())
        .expect("background fetch");
    assert!(
        !marker.exists(),
        "background fetch started the file monitor"
    );
    opened.fetch_all(false).expect("fetch");
    assert!(!marker.exists(), "fetch started the file monitor");
    let fetched = git_stdout(&repo, &["rev-parse", "--verify", "origin/main"]);
    assert_eq!(fetched, git_stdout(&origin, &["rev-parse", "main"]));

    assert_git_itself_starts_the_file_monitor(&repo, &marker);
}

//! Reading `commit.template`, against what Git itself makes of the same file.

use crate::git_cli::{configure_test_commits, git_cmd, git_stdout, run_checked, run_git};
use gitcomet_core::services::{GitBackend, GitRepository};
use gitcomet_git_gix::{GixBackend, open_test_repo_with_trusted_config};
use std::fs;
use std::path::Path;
use std::sync::Arc;

/// The developer's own global template must not decide what a test sees.
fn open(path: &Path) -> Arc<dyn GitRepository> {
    open_test_repo_with_trusted_config(path, &[])
}

fn repository() -> (tempfile::TempDir, Arc<dyn GitRepository>) {
    let dir = tempfile::tempdir().unwrap();
    run_git(dir.path(), &["init", "-q", "-b", "main"]);
    configure_test_commits(dir.path());
    let repo = open(dir.path());
    (dir, repo)
}

#[test]
fn a_template_is_followed_on_an_open_repository() {
    let (dir, repo) = repository();
    assert_eq!(repo.commit_template(), None);

    fs::create_dir(dir.path().join("docs")).unwrap();
    let relative = dir.path().join("docs/template");
    fs::write(&relative, "one\n").unwrap();
    run_git(dir.path(), &["config", "commit.template", "docs/template"]);
    assert_eq!(repo.commit_template().as_deref(), Some("one\n"));

    fs::write(&relative, "two\n").unwrap();
    assert_eq!(repo.commit_template().as_deref(), Some("two\n"));

    let outside = tempfile::tempdir().unwrap();
    let absolute = outside.path().join("template");
    fs::write(&absolute, "three\n").unwrap();
    let absolute = absolute.to_str().unwrap();
    run_git(dir.path(), &["config", "commit.template", absolute]);
    assert_eq!(repo.commit_template().as_deref(), Some("three\n"));

    run_git(dir.path(), &["config", "--unset", "commit.template"]);
    assert_eq!(repo.commit_template(), None);
}

#[test]
fn a_relative_template_is_read_from_the_linked_worktree() {
    let (dir, _) = repository();
    run_git(dir.path(), &["commit", "-q", "--allow-empty", "-m", "root"]);
    let linked = dir.path().join("linked");
    let args = ["worktree", "add", "-q", "-b", "other"];
    run_git(
        dir.path(),
        &[&args[..], &[linked.to_str().unwrap()]].concat(),
    );
    fs::write(dir.path().join("template"), "main\n").unwrap();
    fs::write(linked.join("template"), "linked\n").unwrap();
    run_git(dir.path(), &["config", "commit.template", "template"]);
    assert_eq!(open(&linked).commit_template().as_deref(), Some("linked\n"));
}

#[test]
fn a_template_from_an_included_file_counts() {
    let (dir, _) = repository();
    // The isolated configuration of the other tests follows no includes.
    let repo = GixBackend.open(dir.path()).unwrap();
    let shared = tempfile::tempdir().unwrap();
    let template = shared.path().join("template");
    fs::write(&template, "shared\n").unwrap();
    let config = shared.path().join("config");
    let config = config.to_str().unwrap();
    let template = template.to_str().unwrap();
    run_git(
        dir.path(),
        &["config", "-f", config, "commit.template", template],
    );
    run_git(dir.path(), &["config", "include.path", config]);
    assert_eq!(repo.commit_template().as_deref(), Some("shared\n"));
}

/// Git's editor adds a line, since Git refuses an untouched template.
#[cfg(unix)]
#[test]
fn comment_lines_are_left_out_as_git_leaves_them_out() {
    let text = "Subject\n\n# hash\n; semicolon\n// slashes\n  # indented\nauto\nbody#\n";
    let (dir, repo) = repository();
    fs::write(dir.path().join("template"), text).unwrap();
    run_git(dir.path(), &["config", "commit.template", "template"]);
    let mut kept = Vec::new();
    for prefix in [None, Some(";"), Some("auto")] {
        if let Some(prefix) = prefix {
            run_git(dir.path(), &["config", "core.commentChar", prefix]);
        }
        run_checked(
            git_cmd(dir.path()).env("GIT_EDITOR", "sh -c 'echo typed >> \"$1\"' -"),
            &["commit", "-q", "--allow-empty", "--no-status"],
        );
        let committed = git_stdout(dir.path(), &["log", "-1", "--format=%B"]);
        let ours = repo.commit_template().expect("a template");
        assert_eq!(format!("{ours}typed"), committed, "prefix {prefix:?}");
        kept.push(ours.lines().count());
    }
    assert_eq!(kept, [7, 7, 8]);
}

#[test]
fn an_unusable_template_is_no_template() {
    let (dir, repo) = repository();
    run_git(dir.path(), &["config", "commit.template", "template"]);
    let template = dir.path().join("template");
    assert_eq!(repo.commit_template(), None, "a missing file");
    fs::write(&template, b"caf\xe9").unwrap();
    assert_eq!(repo.commit_template(), None, "not UTF-8");

    let largest = "a".repeat(64 * 1024);
    fs::write(&template, &largest).unwrap();
    assert_eq!(repo.commit_template(), Some(largest.clone()));
    fs::write(&template, largest + "a").unwrap();
    assert_eq!(repo.commit_template(), None, "over the limit");

    fs::remove_file(&template).unwrap();
    fs::create_dir(&template).unwrap();
    assert_eq!(repo.commit_template(), None, "a folder");
}

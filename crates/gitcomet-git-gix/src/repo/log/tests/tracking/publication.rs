use super::*;
use crate::test_support::git_reftable_available;
use gitcomet_core::domain::BranchPublication;
use std::path::Path;

fn unpushed(repo: &dyn GitRepository, branch: &str) -> usize {
    let rows = repo.list_branches(&CancellationToken::new()).unwrap();
    let row = rows.iter().find(|row| row.name == branch).unwrap();
    let BranchPublication::Unpushed { commits } = row.publication else {
        panic!("no count for {branch}: {:?}", row.publication);
    };
    commits
}

fn skewed_branch(tail: usize) -> tempfile::TempDir {
    let dir = graphless_skew(tail);
    let root = dir.path();
    git_success(root, &["update-ref", "refs/remotes/origin/main", "right"]);
    for branch in ["right", "base"] {
        git_success(root, &["update-ref", "-d", &format!("refs/heads/{branch}")]);
    }
    dir
}

#[test]
fn unpushed_count_excludes_a_common_root_newer_than_both_tips() {
    let temp = skewed_branch(0);
    assert_eq!(unpushed(&open_repo(temp.path()), "left"), 1);
}

#[test]
fn unpushed_count_excludes_a_long_skewed_common_tail() {
    let temp = skewed_branch(301);
    assert_eq!(unpushed(&open_repo(temp.path()), "left"), 1);
}

fn untracked_branch(root: &Path) {
    init_test_repo(root);
    git_success(root, &["symbolic-ref", "HEAD", "refs/heads/local"]);
    for name in ["one", "two", "three"] {
        commit_file(root, name, name, name);
    }
    git_success(root, &["update-ref", "refs/remotes/origin/main", "HEAD~2"]);
}

fn check_replacement(root: &Path, packed: bool) {
    let repo = open_repo(root);
    assert_eq!(unpushed(&repo, "local"), 2);
    git_success(root, &["replace", "--graft", "HEAD"]);
    if packed {
        git_success(root, &["pack-refs", "--all"]);
    }
    assert_eq!(unpushed(&repo, "local"), 1);
    git_success(root, &["replace", "-d", "HEAD"]);
    assert_eq!(unpushed(&repo, "local"), 2);
}

#[test]
fn unpushed_count_observes_loose_replacements_without_moving_tips() {
    let temp = tempfile::tempdir().unwrap();
    untracked_branch(temp.path());
    check_replacement(temp.path(), false);
}

#[test]
fn unpushed_count_observes_packed_replacements_without_moving_tips() {
    let temp = tempfile::tempdir().unwrap();
    untracked_branch(temp.path());
    check_replacement(temp.path(), true);
}

#[test]
fn unpushed_count_observes_reftable_replacements_without_moving_tips() {
    if !git_reftable_available() {
        return;
    }
    let temp = tempfile::tempdir().unwrap();
    untracked_branch(temp.path());
    git_success(temp.path(), &["refs", "migrate", "--ref-format=reftable"]);
    check_replacement(temp.path(), false);
}

#[test]
fn unpushed_count_observes_grafts_without_moving_tips() {
    let temp = tempfile::tempdir().unwrap();
    let root = temp.path();
    untracked_branch(root);
    let repo = open_repo(root);
    assert_eq!(unpushed(&repo, "local"), 2);
    let file = root.join(".git/info/grafts");
    let head = git_stdout(root, &["rev-parse", "HEAD"]);
    fs::write(&file, format!("{head}\n")).unwrap();
    assert_eq!(unpushed(&repo, "local"), 1);
    fs::remove_file(file).unwrap();
    assert_eq!(unpushed(&repo, "local"), 2);
}

fn replace_tip(root: &Path) {
    let output = git_command()
        .current_dir(root)
        .env("GIT_COMMITTER_DATE", "1234567890 +0000")
        .args(["commit-tree", "HEAD^{tree}", "-m", "replacement"])
        .output()
        .unwrap();
    assert!(output.status.success());
    let id = String::from_utf8(output.stdout).unwrap();
    git_success(root, &["replace", "HEAD", id.trim()]);
}

#[test]
fn branch_date_follows_a_replacement_without_moving_the_tip() {
    let temp = tempfile::tempdir().unwrap();
    let root = temp.path();
    untracked_branch(root);
    let repo = open_repo(root);
    let date = || repo.list_branches(&CancellationToken::new()).unwrap()[0].committed_at;
    let before = date();
    replace_tip(root);
    assert_eq!(date(), Some(1_234_567_890));
    git_success(root, &["replace", "-d", "HEAD"]);
    assert_eq!(date(), before);
}

#[test]
fn branch_picker_summary_follows_a_replacement_without_moving_the_tip() {
    let temp = tempfile::tempdir().unwrap();
    let root = temp.path();
    untracked_branch(root);
    let repo = open_repo(root);
    let summary = || {
        repo.list_ref_metadata(&CancellationToken::new()).unwrap()["local"]
            .summary
            .clone()
    };
    assert_eq!(summary(), "three");
    replace_tip(root);
    assert_eq!(summary(), "replacement");
    git_success(root, &["replace", "-d", "HEAD"]);
    assert_eq!(summary(), "three");
}

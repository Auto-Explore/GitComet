use crate::git_cli::{configure_test_commits, git_stdout, run_git};
use gitcomet_core::domain::CommitId;
use gitcomet_core::error::ErrorKind;
use gitcomet_core::services::{CancellationToken, GitBackend};
use gitcomet_git_gix::GixBackend;
use std::path::Path;

/// `old` is in every ref below; `new` only in `main` and what was made after it.
fn repo(dir: &Path) -> [CommitId; 3] {
    let commit = |message: &str| {
        run_git(dir, &["commit", "-q", "--allow-empty", "-m", message]);
        CommitId(git_stdout(dir, &["rev-parse", "HEAD"]).into())
    };
    run_git(dir, &["init", "-q", "-b", "main"]);
    configure_test_commits(dir);
    let old = commit("old");
    run_git(dir, &["branch", "at-old"]);
    run_git(dir, &["tag", "v1"]);
    run_git(dir, &["branch", "side"]);
    let new = commit("new");
    run_git(dir, &["remote", "add", "origin", "."]);
    run_git(dir, &["update-ref", "refs/remotes/origin/main", "HEAD"]);
    run_git(dir, &["tag", "v2"]);
    run_git(dir, &["tag", "-a", "-m", "annotated", "v2-annotated"]);
    run_git(
        dir,
        &["tag", "-a", "-m", "of a tag", "v2-nested", "v2-annotated"],
    );
    run_git(dir, &["checkout", "-q", "side"]);
    let lost = commit("lost");
    run_git(dir, &["checkout", "-q", "main"]);
    run_git(dir, &["branch", "-qf", "side", "at-old"]);
    [old, new, lost]
}

/// The names in the loaded lists whose commit is among the tips.
fn containing(dir: &Path, commit: &CommitId) -> Vec<String> {
    let repo = GixBackend.open(dir).unwrap();
    let cancellation = CancellationToken::new();
    let tips = repo.tips_containing(commit, &cancellation).unwrap();
    let local = repo.list_branches(&cancellation).unwrap().into_iter();
    let remote = repo
        .list_remote_branches(&cancellation)
        .unwrap()
        .into_iter();
    let tags = repo.list_tags(&cancellation).unwrap().into_iter();
    let mut names: Vec<_> = local
        .map(|branch| (branch.name, branch.target))
        .chain(remote.map(|branch| (format!("{}/{}", branch.remote, branch.name), branch.target)))
        .chain(tags.map(|tag| (tag.name, tag.target)))
        .filter(|(_, target)| tips.contains(target))
        .map(|(name, _)| name)
        .collect();
    names.sort();
    names
}

#[test]
fn the_tips_name_every_branch_and_tag_that_has_the_commit() {
    let dir = tempfile::tempdir().unwrap();
    let [old, new, lost] = repo(dir.path());
    for graph in [false, true] {
        if graph {
            run_git(dir.path(), &["commit-graph", "write", "--reachable"]);
        }
        assert_eq!(
            containing(dir.path(), &old),
            [
                "at-old",
                "main",
                "origin/main",
                "side",
                "v1",
                "v2",
                "v2-annotated",
                "v2-nested"
            ]
        );
        assert_eq!(
            containing(dir.path(), &new),
            ["main", "origin/main", "v2", "v2-annotated", "v2-nested"]
        );
        assert!(containing(dir.path(), &lost).is_empty());
    }
}

#[test]
fn a_cancelled_query_and_an_id_that_is_not_one_fail() {
    let dir = tempfile::tempdir().unwrap();
    let [old, ..] = repo(dir.path());
    let repo = GixBackend.open(dir.path()).unwrap();
    let cancelled = CancellationToken::new();
    cancelled.cancel();
    let error = repo.tips_containing(&old, &cancelled).unwrap_err();
    assert!(matches!(error.kind(), ErrorKind::Cancelled), "{error}");

    let option = CommitId("--sort=refname".into());
    let error = repo
        .tips_containing(&option, &CancellationToken::new())
        .unwrap_err();
    assert!(error.to_string().contains("hexadecimal"), "{error}");
}

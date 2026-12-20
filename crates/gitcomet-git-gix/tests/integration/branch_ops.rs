use crate::git_cli::{git_command, run_checked, stdout_text};
use gitcomet_core::branch_ops::{
    BRANCH_CHANGED, DIVERGED, FastForwardBranch, PushBranchTo, REMOTE_AHEAD,
};
use gitcomet_core::domain::{CommitId, Upstream};
use gitcomet_core::services::{GitBackend, GitRepository};
use gitcomet_core::test_support::git_fixture::append_config;
use gitcomet_git_gix::GixBackend;
use std::fs;
use std::path::{Path, PathBuf};
use std::sync::Arc;

fn git(repo: &Path, args: &[&str]) -> String {
    let mut cmd = git_command();
    cmd.env("GIT_ALLOW_PROTOCOL", "file").arg("-C").arg(repo);
    stdout_text(run_checked(&mut cmd, args)).trim().to_owned()
}

fn tip(repo: &Path, rev: &str) -> CommitId {
    CommitId(git(repo, &["rev-parse", rev]).into())
}

fn identity(repo: &Path) {
    append_config(
        repo,
        &[
            ("user.email", "you@example.com"),
            ("user.name", "You"),
            ("commit.gpgsign", "false"),
        ],
    );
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
    remote: PathBuf,
    work: PathBuf,
    other: PathBuf,
}

/// A remote with `main` and `topic`, a clone `work` on `main` that tracks
/// `topic`, and a second clone `other` to move the remote with.
fn fixture() -> Fixture {
    let dir = tempfile::tempdir().unwrap();
    let remote = dir.path().join("remote.git");
    let work = dir.path().join("work");
    let other = dir.path().join("other");
    fs::create_dir_all(&work).unwrap();
    git(
        dir.path(),
        &["init", "-q", "--bare", "-b", "main", "remote.git"],
    );
    git(&work, &["init", "-q", "-b", "main"]);
    identity(&work);
    commit(&work, "a.txt", "one");
    git(
        &work,
        &["remote", "add", "origin", remote.to_str().unwrap()],
    );
    git(&work, &["push", "-q", "-u", "origin", "main"]);
    git(&work, &["branch", "topic"]);
    git(&work, &["push", "-q", "-u", "origin", "topic"]);
    git(
        dir.path(),
        &["clone", "-q", remote.to_str().unwrap(), "other"],
    );
    identity(&other);
    Fixture {
        _dir: dir,
        remote,
        work,
        other,
    }
}

/// Adds a commit to the remote's `topic` from the other clone.
fn advance_remote_topic(fx: &Fixture, text: &str) -> CommitId {
    git(&fx.other, &["checkout", "-q", "topic"]);
    git(&fx.other, &["pull", "-q", "--ff-only"]);
    let id = commit(&fx.other, "b.txt", text);
    git(&fx.other, &["push", "-q", "origin", "topic"]);
    id
}

fn fast_forward(fx: &Fixture, fetch: bool) -> FastForwardBranch {
    FastForwardBranch {
        branch: "topic".into(),
        expected_tip: tip(&fx.work, "topic"),
        upstream: Upstream {
            remote: "origin".into(),
            branch: "topic".into(),
        },
        fetch,
    }
}

fn error_text<T: std::fmt::Debug>(result: gitcomet_core::services::Result<T>) -> String {
    result.unwrap_err().to_string()
}

#[test]
fn fetch_and_fast_forward_moves_only_that_branch() {
    let fx = fixture();
    let remote_tip = advance_remote_topic(&fx, "two");
    let main_before = tip(&fx.work, "main");
    git(&fx.other, &["checkout", "-q", "main"]);
    commit(&fx.other, "c.txt", "elsewhere");
    git(&fx.other, &["push", "-q", "origin", "main"]);

    open(&fx.work)
        .fast_forward_branch_with_output(&fast_forward(&fx, true))
        .unwrap();

    assert_eq!(tip(&fx.work, "topic"), remote_tip);
    assert_eq!(tip(&fx.work, "main"), main_before, "HEAD stays put");
    assert_eq!(
        tip(&fx.work, "origin/main"),
        main_before,
        "only the upstream's tracking ref is fetched"
    );
    assert_eq!(git(&fx.work, &["status", "--porcelain"]), "");
}

#[test]
fn fast_forward_without_fetch_uses_the_tracking_ref() {
    let fx = fixture();
    let remote_tip = advance_remote_topic(&fx, "two");
    let repo = open(&fx.work);
    let request = fast_forward(&fx, false);
    let output = repo.fast_forward_branch_with_output(&request).unwrap();
    assert!(output.stdout.contains("already up to date"), "{output:?}");

    git(&fx.work, &["fetch", "-q", "origin"]);
    repo.fast_forward_branch_with_output(&request).unwrap();
    assert_eq!(tip(&fx.work, "topic"), remote_tip);
}

#[test]
fn fast_forward_refuses_a_moved_diverged_or_checked_out_branch() {
    let fx = fixture();
    advance_remote_topic(&fx, "two");
    let repo = open(&fx.work);
    let stale = fast_forward(&fx, true);

    git(&fx.work, &["checkout", "-q", "topic"]);
    let local = commit(&fx.work, "d.txt", "local");
    assert!(error_text(repo.fast_forward_branch_with_output(&stale)).contains("checked out here"));
    git(&fx.work, &["checkout", "-q", "main"]);

    assert!(error_text(repo.fast_forward_branch_with_output(&stale)).contains(BRANCH_CHANGED));
    assert!(
        error_text(repo.fast_forward_branch_with_output(&fast_forward(&fx, true)))
            .contains(DIVERGED)
    );
    assert_eq!(tip(&fx.work, "topic"), local, "a refusal moves nothing");

    let linked = fx.work.parent().unwrap().join("linked");
    git(&fx.work, &["reset", "-q", "--hard"]);
    git(&fx.work, &["branch", "-f", "topic", "main"]);
    git(
        &fx.work,
        &["worktree", "add", "-q", linked.to_str().unwrap(), "topic"],
    );
    let error = error_text(repo.fast_forward_branch_with_output(&fast_forward(&fx, true)));
    assert!(error.contains("Checked out in"), "{error}");
}

#[test]
fn fast_forward_in_a_bare_repository_moves_its_head_branch() {
    let fx = fixture();
    let mirror = fx.work.parent().unwrap().join("mirror.git");
    git(
        fx.work.parent().unwrap(),
        &[
            "clone",
            "-q",
            "--bare",
            fx.remote.to_str().unwrap(),
            "mirror.git",
        ],
    );
    git(
        &mirror,
        &[
            "config",
            "remote.origin.fetch",
            "+refs/heads/*:refs/remotes/origin/*",
        ],
    );
    git(&mirror, &["fetch", "-q", "origin"]);
    let remote_tip = advance_remote_topic(&fx, "two");
    git(&fx.other, &["checkout", "-q", "main"]);
    git(&fx.other, &["merge", "-q", "--ff-only", "topic"]);
    git(&fx.other, &["push", "-q", "origin", "main"]);

    open(&mirror)
        .fast_forward_branch_with_output(&FastForwardBranch {
            branch: "main".into(),
            expected_tip: tip(&mirror, "main"),
            upstream: Upstream {
                remote: "origin".into(),
                branch: "main".into(),
            },
            fetch: true,
        })
        .unwrap();
    assert_eq!(tip(&mirror, "main"), remote_tip);
}

fn push(fx: &Fixture, new_tip: CommitId) -> PushBranchTo {
    PushBranchTo {
        remote: "origin".into(),
        remote_branch: "topic".into(),
        expected_remote_tip: Some(tip(&fx.work, "origin/topic")),
        new_tip,
        local_branch: "topic".into(),
        local_tip: tip(&fx.work, "topic"),
        set_upstream: false,
    }
}

#[test]
fn a_branch_or_part_of_it_pushes_without_checkout() {
    let fx = fixture();
    git(&fx.work, &["checkout", "-q", "topic"]);
    let first = commit(&fx.work, "d.txt", "first");
    let second = commit(&fx.work, "e.txt", "second");
    git(&fx.work, &["checkout", "-q", "main"]);
    let repo = open(&fx.work);

    let partial = push(&fx, first.clone());
    assert!(partial.partial());
    repo.push_branch_to_with_output(&partial).unwrap();
    assert_eq!(git(&fx.remote, &["rev-parse", "topic"]), first.as_ref());

    let again = error_text(repo.push_branch_to_with_output(&push(&fx, first.clone())));
    assert!(again.contains("already published"), "{again}");

    repo.push_branch_to_with_output(&push(&fx, second.clone()))
        .unwrap();
    assert_eq!(git(&fx.remote, &["rev-parse", "topic"]), second.as_ref());
    assert_eq!(tip(&fx.work, "main"), tip(&fx.work, "HEAD"));
}

#[test]
fn a_push_refuses_to_drop_remote_commits_or_push_foreign_commits() {
    let fx = fixture();
    git(&fx.work, &["checkout", "-q", "topic"]);
    let local = commit(&fx.work, "d.txt", "local");
    git(&fx.work, &["checkout", "-q", "main"]);
    let foreign = commit(&fx.work, "f.txt", "on main");
    let remote_tip = advance_remote_topic(&fx, "two");
    git(&fx.work, &["fetch", "-q", "origin"]);
    let repo = open(&fx.work);

    let ahead = error_text(repo.push_branch_to_with_output(&push(&fx, local.clone())));
    assert!(ahead.contains(REMOTE_AHEAD), "{ahead}");
    let off_branch = error_text(repo.push_branch_to_with_output(&push(&fx, foreign)));
    assert!(off_branch.contains("not on topic"), "{off_branch}");

    let mut moved = push(&fx, local);
    moved.local_tip = remote_tip.clone();
    assert!(error_text(repo.push_branch_to_with_output(&moved)).contains(BRANCH_CHANGED));
    assert_eq!(
        git(&fx.remote, &["rev-parse", "topic"]),
        remote_tip.as_ref()
    );
}

#[test]
fn a_new_remote_branch_can_become_the_upstream() {
    let fx = fixture();
    git(&fx.work, &["branch", "fresh", "main"]);
    let main = tip(&fx.work, "main");
    open(&fx.work)
        .push_branch_to_with_output(&PushBranchTo {
            remote: "origin".into(),
            remote_branch: "fresh".into(),
            expected_remote_tip: None,
            new_tip: main.clone(),
            local_branch: "fresh".into(),
            local_tip: main.clone(),
            set_upstream: true,
        })
        .unwrap();
    assert_eq!(git(&fx.remote, &["rev-parse", "fresh"]), main.as_ref());
    assert_eq!(
        git(&fx.work, &["rev-parse", "--abbrev-ref", "fresh@{upstream}"]),
        "origin/fresh"
    );
}

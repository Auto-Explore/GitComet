use crate::git_cli::{git_command, git_output, run_checked, stdout_text};
use gitcomet_core::branch_ops::{
    BRANCH_CHANGED, DIVERGED, FastForwardBranch, PushBranchTo, REMOTE_AHEAD, UPSTREAM_GONE,
};
use gitcomet_core::domain::{BranchPublication, CommitId, Upstream};
use gitcomet_core::path_utils::canonicalize_or_original;
use gitcomet_core::services::{
    CancellationToken, CommitPushGuard, GitBackend, GitHooks, GitRepository,
    SafePushAfterCommitContext, SafePushAfterCommitDecision,
};
use gitcomet_core::test_support::git_fixture::append_config;
use gitcomet_core::test_support::script::{install_hook, write_executable};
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
    fixture_with_format(&[])
}

fn fixture_with_format(format: &[&str]) -> Fixture {
    let dir = tempfile::tempdir().unwrap();
    let root = canonicalize_or_original(dir.path().to_path_buf());
    let remote = root.join("remote.git");
    let work = root.join("work");
    let other = root.join("other");
    fs::create_dir_all(&work).unwrap();
    let mut init = vec!["init", "-q", "-b", "main"];
    init.extend_from_slice(format);
    git(&work, &init);
    init.extend(["--bare", "remote.git"]);
    git(dir.path(), &init);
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
        expected_worktree: None,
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
    let fetch_head = fx.work.join(".git/FETCH_HEAD");
    fs::write(&fetch_head, b"previous fetch\n").unwrap();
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
    assert_eq!(fs::read(fetch_head).unwrap(), b"previous fetch\n");
}

#[test]
fn a_prepared_update_refuses_a_replaced_tracking_tip() {
    let fx = fixture();
    advance_remote_topic(&fx, "fetched");
    let repo = open(&fx.work);
    let request = fast_forward(&fx, true);
    let update = repo.prepare_branch_fast_forward(&request).unwrap();
    let other = commit(&fx.work, "unrelated", "not the fetched tip");
    git(
        &fx.work,
        &["update-ref", "refs/remotes/origin/topic", other.as_ref()],
    );
    assert!(error_text(update()).contains(BRANCH_CHANGED));
    assert_eq!(tip(&fx.work, "topic"), request.expected_tip);
}

#[test]
fn fetch_restores_the_configured_upstream_after_pruning() {
    let fx = fixture();
    git(&fx.work, &["branch", "-m", "topic", "local"]);
    git(&fx.work, &["update-ref", "-d", "refs/remotes/origin/topic"]);
    let remote_tip = advance_remote_topic(&fx, "recreated");
    let repo = open(&fx.work);
    let branch = repo
        .list_branches(&CancellationToken::new())
        .unwrap()
        .into_iter()
        .find(|branch| branch.name == "local")
        .unwrap();
    assert_eq!(branch.upstream, None);
    let BranchPublication::UpstreamGone(upstream) = branch.publication else {
        panic!("expected a pruned tracking ref");
    };
    assert_eq!(upstream.branch, "topic");
    repo.fast_forward_branch_with_output(&FastForwardBranch {
        branch: branch.name,
        expected_tip: branch.target,
        expected_worktree: None,
        upstream: (*upstream).clone(),
        fetch: true,
    })
    .unwrap();
    assert_eq!(tip(&fx.work, "local"), remote_tip);
    assert_eq!(tip(&fx.work, "origin/topic"), remote_tip);
}

#[test]
fn branch_updates_and_pushes_use_native_reftable_refs_and_full_sha256_ids() {
    if !crate::formats::reftable_available() {
        return;
    }
    let fx = fixture_with_format(&["--ref-format=reftable", "--object-format=sha256"]);
    let repo = open(&fx.work);
    let new_tip = advance_remote_topic(&fx, "two");
    repo.fast_forward_branch_with_output(&fast_forward(&fx, true))
        .unwrap();
    assert_eq!(tip(&fx.work, "topic"), new_tip);
    let linked = checkout_topic(&fx);
    let mut request = fast_forward(&fx, true);
    request.expected_worktree = Some(linked.clone());
    let next = advance_remote_topic(&fx, "three");
    repo.fast_forward_branch_with_output(&request).unwrap();
    assert_eq!(tip(&linked, "HEAD"), next);
    let request = first_push(&fx);
    repo.push_branch_to_with_output(&request).unwrap();
    assert_eq!(tip(&fx.remote, "fresh"), request.new_tip);
}

#[test]
fn fast_forward_uses_the_configured_tracking_ref_and_fetches_no_tags() {
    let fx = fixture();
    let remote_tip = advance_remote_topic(&fx, "two");
    git(&fx.other, &["tag", "release"]);
    git(&fx.other, &["push", "-q", "origin", "release"]);
    git(
        &fx.work,
        &[
            "config",
            "remote.origin.fetch",
            "+refs/heads/*:refs/remotes/cache/*",
        ],
    );
    let repo = open(&fx.work);
    let request = fast_forward(&fx, true);
    repo.fast_forward_branch_with_output(&request).unwrap();
    assert_eq!(tip(&fx.work, "topic"), remote_tip);
    assert_eq!(tip(&fx.work, "origin/topic"), request.expected_tip);
    assert_eq!(tip(&fx.work, "refs/remotes/cache/topic"), remote_tip);
    assert!(git(&fx.work, &["tag", "-l"]).is_empty());

    git(&fx.work, &["branch", "-f", "topic", "main"]);
    repo.fast_forward_branch_with_output(&fast_forward(&fx, false))
        .unwrap();
    assert_eq!(tip(&fx.work, "topic"), remote_tip);
}

#[test]
fn a_branch_fetch_cannot_update_an_unrelated_local_branch() {
    let fx = fixture();
    advance_remote_topic(&fx, "two");
    git(&fx.work, &["branch", "keep"]);
    git(
        &fx.work,
        &[
            "config",
            "--add",
            "remote.origin.fetch",
            "+refs/heads/topic:refs/heads/keep",
        ],
    );
    let request = fast_forward(&fx, true);
    let result = open(&fx.work).fast_forward_branch_with_output(&request);
    assert_eq!(tip(&fx.work, "keep"), request.expected_tip);
    assert!(result.is_err());
    assert_eq!(tip(&fx.work, "topic"), request.expected_tip);
    assert_eq!(tip(&fx.work, "origin/topic"), request.expected_tip);
}

#[test]
fn fast_forward_refuses_a_tracking_destination_shared_by_two_remotes() {
    let fx = fixture();
    let request = fast_forward(&fx, true);
    git(
        &fx.work,
        &["remote", "add", "other", fx.remote.to_str().unwrap()],
    );
    git(
        &fx.work,
        &[
            "config",
            "remote.other.fetch",
            "+refs/heads/*:refs/remotes/origin/*",
        ],
    );
    advance_remote_topic(&fx, "two");
    let error = error_text(open(&fx.work).fast_forward_branch_with_output(&request));
    assert!(error.contains("multiple upstreams"), "{error}");
    assert_eq!(tip(&fx.work, "origin/topic"), request.expected_tip);
}

#[test]
fn changing_the_upstream_invalidates_a_fast_forward_before_or_during_fetch() {
    let fx = fixture();
    let remote_tip = advance_remote_topic(&fx, "two");
    let request = fast_forward(&fx, true);
    let repo = open(&fx.work);
    git(&fx.work, &["branch", "-u", "origin/main", "topic"]);
    assert!(error_text(repo.fast_forward_branch_with_output(&request)).contains(BRANCH_CHANGED));
    assert_eq!(tip(&fx.work, "origin/topic"), request.expected_tip);
    git(&fx.work, &["branch", "-u", "origin/topic", "topic"]);
    fs::create_dir_all(fx.work.join(".git/hooks")).unwrap();
    install_hook(
        &fx.work,
        "reference-transaction",
        r#"#!/bin/sh
if test "$1" = committed && grep -q 'refs/remotes/origin/topic$'; then
    git config branch.topic.merge refs/heads/main
fi
"#,
    );
    assert!(error_text(repo.fast_forward_branch_with_output(&request)).contains(BRANCH_CHANGED));
    assert_eq!(tip(&fx.work, "origin/topic"), remote_tip);
    assert_eq!(tip(&fx.work, "topic"), request.expected_tip);
}

#[test]
fn a_symbolic_tracking_ref_cannot_redirect_a_branch_update() {
    let fx = fixture();
    advance_remote_topic(&fx, "two");
    let request = fast_forward(&fx, true);
    git(
        &fx.work,
        &[
            "symbolic-ref",
            "refs/remotes/origin/topic",
            "refs/heads/main",
        ],
    );
    let result = open(&fx.work).fast_forward_branch_with_output(&request);
    assert!(result.is_err());
    assert_eq!(tip(&fx.work, "main"), request.expected_tip);
    assert_eq!(tip(&fx.work, "topic"), request.expected_tip);
}

#[test]
fn a_local_branch_ahead_of_its_upstream_is_already_up_to_date() {
    let fx = fixture();
    let local = commit(&fx.work, "next", "unpublished");
    git(&fx.work, &["branch", "-f", "topic", "HEAD"]);
    let output = open(&fx.work)
        .fast_forward_branch_with_output(&fast_forward(&fx, true))
        .unwrap();
    assert!(output.stdout.contains("already up to date"));
    assert_eq!(tip(&fx.work, "topic"), local);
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

    git(&fx.work, &["reset", "-q", "--hard"]);
    git(&fx.work, &["branch", "-f", "topic", "main"]);
    let stale = fast_forward(&fx, true);
    checkout_topic(&fx);
    assert!(error_text(repo.fast_forward_branch_with_output(&stale)).contains(BRANCH_CHANGED));
}

fn checkout_topic(fx: &Fixture) -> PathBuf {
    let linked = fx.work.parent().unwrap().join("linked");
    git(
        &fx.work,
        &["worktree", "add", "-q", linked.to_str().unwrap(), "topic"],
    );
    linked
}

#[test]
fn fast_forward_refuses_multiple_checkouts_before_fetch() {
    let fx = fixture();
    let mut request = fast_forward(&fx, true);
    request.expected_worktree = Some(checkout_topic(&fx));
    git(
        &fx.work,
        &["worktree", "add", "-q", "--force", "../second", "topic"],
    );
    advance_remote_topic(&fx, "two");
    let error = error_text(open(&fx.work).fast_forward_branch_with_output(&request));
    assert!(error.contains("multiple worktrees"), "{error}");
    assert_eq!(tip(&fx.work, "origin/topic"), request.expected_tip);
    assert_eq!(tip(&fx.work, "topic"), request.expected_tip);
}

#[test]
fn fast_forward_leaves_a_branch_reserved_by_rebase_update_refs_alone() {
    let fx = fixture();
    let request = fast_forward(&fx, true);
    advance_remote_topic(&fx, "two");
    let rebase = fx.work.join(".git/rebase-merge");
    fs::create_dir(&rebase).unwrap();
    fs::write(rebase.join("head-name"), "refs/heads/main\n").unwrap();
    fs::write(
        rebase.join("update-refs"),
        format!(
            "refs/heads/topic\n{}\n{}\n",
            request.expected_tip,
            "0".repeat(40)
        ),
    )
    .unwrap();
    assert!(
        open(&fx.work)
            .fast_forward_branch_with_output(&request)
            .is_err()
    );
    assert_eq!(tip(&fx.work, "topic"), request.expected_tip);
    assert_eq!(tip(&fx.work, "origin/topic"), request.expected_tip);
}

#[test]
fn a_linked_fast_forward_does_not_overwrite_an_ignored_file() {
    let fx = fixture();
    let linked = checkout_topic(&fx);
    let mut request = fast_forward(&fx, true);
    request.expected_worktree = Some(linked.clone());
    advance_remote_topic(&fx, "remote");
    fs::write(fx.work.join(".git/info/exclude"), "b.txt\n").unwrap();
    fs::write(linked.join("b.txt"), "keep this file").unwrap();
    assert!(
        open(&fx.work)
            .fast_forward_branch_with_output(&request)
            .is_err()
    );
    assert_eq!(
        fs::read_to_string(linked.join("b.txt")).unwrap(),
        "keep this file"
    );
    assert_eq!(tip(&linked, "HEAD"), request.expected_tip);
}

#[test]
fn fast_forward_updates_the_linked_checkout_and_leaves_the_caller_alone() {
    for fetch in [true, false] {
        let fx = fixture();
        let linked = checkout_topic(&fx);
        let remote_tip = advance_remote_topic(&fx, "two");
        if !fetch {
            git(&fx.work, &["fetch", "-q", "origin"]);
        }
        let main = tip(&fx.work, "HEAD");
        fs::write(fx.work.join("a.txt"), "local edit").unwrap();
        let mut request = fast_forward(&fx, fetch);
        request.expected_worktree = Some(linked.clone());
        open(&fx.work)
            .fast_forward_branch_with_output(&request)
            .unwrap();
        assert_eq!(tip(&linked, "HEAD"), remote_tip);
        assert_eq!(git(&linked, &["status", "--porcelain"]), "");
        assert_eq!(fs::read_to_string(linked.join("b.txt")).unwrap(), "two");
        assert_eq!(tip(&fx.work, "HEAD"), main);
        assert_eq!(
            fs::read_to_string(fx.work.join("a.txt")).unwrap(),
            "local edit"
        );
    }
}

#[test]
fn fast_forward_refuses_local_changes_in_the_linked_checkout_before_fetch() {
    let fx = fixture();
    let linked = checkout_topic(&fx);
    advance_remote_topic(&fx, "two");
    let repo = open(&fx.work);
    let mut request = fast_forward(&fx, true);
    request.expected_worktree = Some(linked.clone());
    for file in ["untracked", "a.txt", "staged"] {
        fs::write(linked.join(file), "mine").unwrap();
        if file == "staged" {
            git(&linked, &["add", file]);
        }
        let error = error_text(repo.fast_forward_branch_with_output(&request));
        assert!(error.contains("local changes"), "{error}");
        assert_eq!(tip(&linked, "HEAD"), request.expected_tip);
        assert_eq!(tip(&fx.work, "origin/topic"), request.expected_tip);
        assert_eq!(fs::read_to_string(linked.join(file)).unwrap(), "mine");
        if file == "a.txt" {
            git(&linked, &["restore", "a.txt"]);
        } else if file == "untracked" {
            fs::remove_file(linked.join(file)).unwrap();
        }
    }
}

#[test]
fn fast_forward_rechecks_the_linked_checkout_after_fetch() {
    let fx = fixture();
    let linked = checkout_topic(&fx);
    let remote_tip = advance_remote_topic(&fx, "two");
    let mut request = fast_forward(&fx, true);
    request.expected_worktree = Some(linked.clone());
    fs::create_dir_all(fx.work.join(".git/hooks")).unwrap();
    install_hook(
        &fx.work,
        "reference-transaction",
        r#"#!/bin/sh
if test "$1" = committed && grep -q 'refs/remotes/origin/topic$'; then
    printf 'edited during fetch' > ../linked/a.txt
fi
"#,
    );
    let error = error_text(open(&fx.work).fast_forward_branch_with_output(&request));
    assert!(error.contains("local changes"), "{error}");
    assert_eq!(tip(&fx.work, "origin/topic"), remote_tip);
    assert_eq!(tip(&linked, "HEAD"), request.expected_tip);
    assert_eq!(
        fs::read_to_string(linked.join("a.txt")).unwrap(),
        "edited during fetch"
    );
    assert!(!linked.join("b.txt").exists());
}

#[test]
fn fast_forward_refuses_a_busy_or_reassigned_worktree() {
    let fx = fixture();
    let linked = checkout_topic(&fx);
    advance_remote_topic(&fx, "two");
    let repo = open(&fx.work);
    let mut request = fast_forward(&fx, true);
    request.expected_worktree = Some(linked.clone());
    let git_dir = PathBuf::from(git(&linked, &["rev-parse", "--absolute-git-dir"]));
    let marker = git_dir.join("MERGE_HEAD");
    fs::write(&marker, format!("{}\n", request.expected_tip)).unwrap();
    let error = error_text(repo.fast_forward_branch_with_output(&request));
    assert!(error.contains("Git operation"), "{error}");
    assert!(marker.exists());
    fs::remove_file(marker).unwrap();
    git(&linked, &["switch", "-q", "-c", "replacement"]);
    assert!(error_text(repo.fast_forward_branch_with_output(&request)).contains(BRANCH_CHANGED));
    assert_eq!(tip(&linked, "HEAD"), request.expected_tip);
    assert_eq!(tip(&fx.work, "topic"), request.expected_tip);
    assert_eq!(tip(&fx.work, "origin/topic"), request.expected_tip);
}

#[test]
fn fast_forward_from_a_linked_worktree_can_update_the_main_checkout() {
    let fx = fixture();
    let linked = checkout_topic(&fx);
    let remote_tip = commit(&fx.other, "next.txt", "next");
    git(&fx.other, &["push", "-q", "origin", "main"]);
    let topic = tip(&linked, "HEAD");
    let request = FastForwardBranch {
        branch: "main".into(),
        expected_tip: tip(&fx.work, "main"),
        expected_worktree: Some(fx.work.clone()),
        upstream: Upstream {
            remote: "origin".into(),
            branch: "main".into(),
        },
        fetch: true,
    };
    open(&linked)
        .fast_forward_branch_with_output(&request)
        .unwrap();
    assert_eq!(tip(&linked, "HEAD"), topic);
    assert_eq!(tip(&fx.work, "HEAD"), remote_tip);
    assert_eq!(git(&fx.work, &["status", "--porcelain"]), "");
    assert_eq!(
        fs::read_to_string(fx.work.join("next.txt")).unwrap(),
        "next"
    );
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
    git(&mirror, &["branch", "-u", "origin/main", "main"]);
    let remote_tip = advance_remote_topic(&fx, "two");
    git(&fx.other, &["checkout", "-q", "main"]);
    git(&fx.other, &["merge", "-q", "--ff-only", "topic"]);
    git(&fx.other, &["push", "-q", "origin", "main"]);

    open(&mirror)
        .fast_forward_branch_with_output(&FastForwardBranch {
            branch: "main".into(),
            expected_tip: tip(&mirror, "main"),
            expected_worktree: None,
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
        check_default_branch: false,
        remote: "origin".into(),
        expected_destinations: None,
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
fn a_local_replacement_cannot_turn_a_divergent_push_into_a_fast_forward() {
    let fx = fixture();
    let local = commit(&fx.work, "local.txt", "local");
    git(&fx.work, &["branch", "-f", "topic", "HEAD"]);
    let remote = advance_remote_topic(&fx, "published");
    git(&fx.work, &["fetch", "-q", "origin"]);
    git(&fx.work, &["replace", "--graft", "topic", "origin/topic"]);

    let request = push(&fx, local.clone());
    let result = open(&fx.work).push_branch_to_with_output(&request);
    assert_eq!(tip(&fx.remote, "topic"), remote);
    assert_eq!(tip(&fx.work, "topic"), local);
    assert!(error_text(result).contains(REMOTE_AHEAD));
}

#[test]
fn a_local_graft_cannot_turn_divergent_branches_into_a_fast_forward() {
    let fx = fixture();
    let local = commit(&fx.work, "local.txt", "local");
    git(&fx.work, &["branch", "-f", "topic", "HEAD"]);
    let remote = advance_remote_topic(&fx, "published");
    git(&fx.work, &["fetch", "-q", "origin"]);
    let info = fx.work.join(".git/info");
    fs::create_dir_all(&info).unwrap();
    fs::write(info.join("grafts"), format!("{remote} {local}\n")).unwrap();

    let result = open(&fx.work).fast_forward_branch_with_output(&fast_forward(&fx, false));
    assert_eq!(tip(&fx.work, "topic"), local);
    assert!(error_text(result).contains(DIVERGED));
}

#[test]
fn a_stale_push_cannot_publish_to_the_previous_upstream() {
    let fx = fixture();
    let local = commit(&fx.work, "next", "unpublished");
    git(&fx.work, &["branch", "-f", "topic", "HEAD"]);
    let request = push(&fx, local);
    let repo = open(&fx.work);
    git(&fx.work, &["branch", "-u", "origin/main", "topic"]);
    assert!(error_text(repo.push_branch_to_with_output(&request)).contains(BRANCH_CHANGED));
    assert_eq!(Some(tip(&fx.remote, "topic")), request.expected_remote_tip);
}

#[test]
fn a_stale_push_cannot_publish_to_a_new_push_url() {
    let fx = fixture();
    let mut request = first_push(&fx);
    let repo = open(&fx.work);
    let listing = repo
        .list_remotes_with_push_destinations(&CancellationToken::new())
        .unwrap();
    request.expected_destinations = Some(listing.push_destinations["origin"]);
    git(
        &fx.work,
        &[
            "remote",
            "set-url",
            "--push",
            "origin",
            fx.other.to_str().unwrap(),
        ],
    );
    let error = error_text(repo.push_branch_to_with_output(&request));
    assert!(error.contains("destinations changed"), "{error}");
    assert!(git(&fx.other, &["branch", "--list", "fresh"]).is_empty());
}

#[test]
fn a_stale_remote_lease_cannot_replace_new_remote_commits() {
    let fx = fixture();
    let local = commit(&fx.work, "next", "unpublished");
    git(&fx.work, &["branch", "-f", "topic", "HEAD"]);
    let request = push(&fx, local);
    let remote_tip = advance_remote_topic(&fx, "concurrent");
    let error = open(&fx.work)
        .push_branch_to_with_output(&request)
        .unwrap_err();
    assert_eq!(tip(&fx.remote, "topic"), remote_tip);
    assert_eq!(tip(&fx.work, "topic"), request.local_tip);
    let gitcomet_core::error::ErrorKind::Git(failure) = error.kind() else {
        panic!("expected a structured refusal from Git, got {error}");
    };
    let detail = failure.detail().unwrap();
    assert!(detail.contains("topic"), "{detail}");
    assert!(detail.contains("Fetch"), "{detail}");
    assert!(!failure.stdout().is_empty());
    assert!(!failure.stderr().is_empty());
}

fn first_push(fx: &Fixture) -> PushBranchTo {
    git(&fx.work, &["branch", "fresh", "main"]);
    let main = tip(&fx.work, "main");
    PushBranchTo {
        check_default_branch: false,
        remote: "origin".into(),
        expected_destinations: None,
        remote_branch: "fresh".into(),
        expected_remote_tip: None,
        new_tip: main.clone(),
        local_branch: "fresh".into(),
        local_tip: main,
        set_upstream: true,
    }
}

#[test]
fn a_new_remote_branch_can_become_the_upstream() {
    let fx = fixture();
    let request = first_push(&fx);
    open(&fx.work).push_branch_to_with_output(&request).unwrap();
    assert_eq!(tip(&fx.remote, "fresh"), request.new_tip);
    assert_eq!(
        git(&fx.work, &["rev-parse", "--abbrev-ref", "fresh@{upstream}"]),
        "origin/fresh"
    );
}

#[test]
fn a_submodule_only_push_cannot_set_an_unpublished_branch_as_upstream() {
    let fx = fixture();
    let request = first_push(&fx);
    git(&fx.work, &["config", "push.recurseSubmodules", "only"]);
    let repo = open(&fx.work);
    let result = repo.push_branch_to_with_output(&request);
    assert!(
        !git_output(&fx.remote, &["rev-parse", "--verify", "refs/heads/fresh"])
            .status
            .success()
    );
    assert!(
        !git_output(&fx.work, &["config", "branch.fresh.remote"])
            .status
            .success()
    );
    assert!(error_text(result).contains("push.recurseSubmodules"));

    git(&fx.work, &["config", "push.recurseSubmodules", "check"]);
    repo.push_branch_to_with_output(&request).unwrap();
    assert_eq!(tip(&fx.remote, "fresh"), request.new_tip);
    assert_eq!(tip(&fx.work, "fresh@{upstream}"), request.new_tip);
}

#[test]
fn an_upstream_config_failure_preserves_the_successful_push() {
    let fx = fixture();
    let request = first_push(&fx);
    fs::write(fx.work.join(".git/config.lock"), "").unwrap();
    let output = open(&fx.work).push_branch_to_with_output(&request).unwrap();
    assert_eq!(tip(&fx.remote, "fresh"), request.new_tip);
    assert!(
        output
            .stderr
            .contains("unable to write upstream branch configuration")
    );
    assert!(
        !git_output(&fx.work, &["config", "branch.fresh.remote"])
            .status
            .success()
    );
}

#[test]
fn a_first_push_does_not_replace_an_upstream_chosen_during_the_push() {
    let fx = fixture();
    let request = first_push(&fx);
    fs::create_dir_all(fx.work.join(".git/hooks")).unwrap();
    install_hook(
        &fx.work,
        "pre-push",
        "#!/bin/sh\ngit branch -u origin/main fresh\n",
    );
    let output = open(&fx.work).push_branch_to_with_output(&request).unwrap();
    assert_eq!(tip(&fx.remote, "fresh"), request.new_tip);
    assert_eq!(
        git(&fx.work, &["config", "branch.fresh.merge"]),
        "refs/heads/main"
    );
    assert!(
        output
            .stderr
            .contains("unable to write upstream branch configuration")
    );
}

#[test]
fn publishing_a_pending_upstream_clears_its_marker() {
    let fx = fixture();
    let mut request = first_push(&fx);
    let repo = open(&fx.work);
    let upstream = Upstream {
        remote: "origin".into(),
        branch: "review/fresh".into(),
    };
    repo.set_upstream_branch_with_output("fresh", &upstream)
        .unwrap();
    let marker = ["config", "--get", "branch.fresh.gitcometPendingUpstream"];
    assert_eq!(git(&fx.work, &marker), "true");
    request.set_upstream = false;
    request.remote_branch = upstream.branch;
    repo.push_branch_to_with_output(&request).unwrap();
    assert_eq!(tip(&fx.remote, "review/fresh"), request.new_tip);
    assert!(!git_output(&fx.work, &marker).status.success());
}

#[test]
fn confirmed_head_push_checks_branch_tip_upstream_and_push_urls() {
    let fx = fixture();
    let repo = open(&fx.work);
    git(&fx.work, &["remote", "set-head", "origin", "main"]);
    git(
        &fx.work,
        &["checkout", "-qb", "feat/one", "--track", "origin/main"],
    );
    let old = tip(&fx.remote, "main");
    let new = commit(&fx.work, "a.txt", "two");
    let listing = repo
        .list_remotes_with_push_destinations(&CancellationToken::new())
        .unwrap();
    assert_eq!(listing.remotes[0].default_branch.as_deref(), Some("main"));
    let request = gitcomet_core::branch_ops::PushHead {
        previous_upstream: None,
        check_default_branch: false,
        local_branch: "feat/one".into(),
        local_head: Some(new.clone()),
        destination: Upstream {
            remote: "origin".into(),
            branch: "main".into(),
        },
        expected_destinations: Some(listing.push_destinations["origin"]),
        set_upstream: false,
    };

    let mut unconfirmed = request.clone();
    unconfirmed.check_default_branch = true;
    let error = repo.push_head_with_output(&unconfirmed).unwrap_err();
    assert!(error.to_string().contains("default branch"), "{error}");

    git(&fx.work, &["branch", "-u", "origin/topic"]);
    let error = repo.push_head_with_output(&request).unwrap_err();
    assert!(error.to_string().contains("upstream changed"), "{error}");
    git(&fx.work, &["branch", "-u", "origin/main"]);
    git(
        &fx.work,
        &[
            "config",
            "remote.origin.pushurl",
            fx.other.to_str().unwrap(),
        ],
    );
    let error = repo.push_head_with_output(&request).unwrap_err();
    assert!(
        error.to_string().contains("destinations changed"),
        "{error}"
    );
    git(&fx.work, &["config", "--unset", "remote.origin.pushurl"]);
    git(&fx.work, &["checkout", "-qb", "feat/two"]);
    repo.push_head_with_output(&request).unwrap_err();
    git(&fx.work, &["checkout", "-q", "feat/one"]);
    commit(&fx.work, "b.txt", "three");
    repo.push_head_with_output(&request).unwrap_err();
    assert_eq!(tip(&fx.remote, "main"), old);
    git(&fx.work, &["reset", "--hard", new.as_ref()]);
    repo.push_head_with_output(&request).unwrap();
    assert_eq!(tip(&fx.remote, "main"), new);
    assert_eq!(tip(&fx.remote, "topic"), old);
    assert_eq!(git(&fx.work, &["branch", "--show-current"]), "feat/one");
}

#[test]
fn commit_and_push_rechecks_the_approved_destination_before_and_after_preflight() {
    let fx = fixture();
    let repo = open(&fx.work);
    git(&fx.work, &["remote", "set-head", "origin", "main"]);
    git(
        &fx.work,
        &["checkout", "-qb", "feat/one", "--track", "origin/main"],
    );
    let old = tip(&fx.remote, "main");
    let listing = repo
        .list_remotes_with_push_destinations(&CancellationToken::new())
        .unwrap();
    let expected = gitcomet_core::branch_ops::PushHead {
        previous_upstream: None,
        check_default_branch: false,
        local_branch: "feat/one".into(),
        local_head: Some(old.clone()),
        destination: Upstream {
            remote: "origin".into(),
            branch: "main".into(),
        },
        expected_destinations: Some(listing.push_destinations["origin"]),
        set_upstream: false,
    };
    let guard = CommitPushGuard::Expected(Arc::new(expected));
    repo.check_commit_push(&guard).unwrap();
    let error = error_text(repo.check_commit_push(&CommitPushGuard::CheckDefault));
    assert!(error.contains("default branch"), "{error}");
    let mut context = SafePushAfterCommitContext {
        guard,
        local_branch: Some("feat/one".into()),
        pre_head: Some(old.clone()),
        post_head: Some(commit(&fx.work, "a.txt", "two")),
        amend: false,
        hooks: GitHooks::Run,
    };
    git(&fx.work, &["branch", "-u", "origin/topic"]);
    let error = error_text(repo.safe_push_after_commit(&context));
    assert!(error.contains("destination changed"), "{error}");
    git(&fx.work, &["branch", "-u", "origin/main"]);
    let SafePushAfterCommitDecision::Push { target } =
        repo.safe_push_after_commit(&context).unwrap()
    else {
        panic!("approved main was a fast forward");
    };
    git(&fx.work, &["branch", "-u", "origin/topic"]);
    let error = error_text(repo.push_after_commit_with_output(&target));
    assert!(error.contains("upstream changed"), "{error}");
    git(&fx.work, &["branch", "-u", "origin/main"]);
    context.guard = CommitPushGuard::CheckDefault;
    let error = error_text(repo.safe_push_after_commit(&context));
    assert!(error.contains("default branch"), "{error}");
    assert_eq!(tip(&fx.remote, "main"), old);
    assert_eq!(tip(&fx.remote, "topic"), old);
}

#[test]
fn branch_and_tag_pushes_stop_when_the_destination_becomes_the_default() {
    use gitcomet_core::tag_push::{TagPushMode, TagPushRequest};
    let fx = fixture();
    git(&fx.work, &["checkout", "-q", "topic"]);
    git(&fx.work, &["branch", "-u", "origin/main"]);
    git(&fx.work, &["remote", "set-head", "origin", "topic"]);
    let old = tip(&fx.remote, "main");
    let new = commit(&fx.work, "a.txt", "two");
    git(&fx.work, &["tag", "v2"]);
    let mut branch = push(&fx, new.clone());
    branch.remote_branch = "main".into();
    branch.check_default_branch = true;
    let mut tags = TagPushRequest {
        check_default_branch: true,
        mode: TagPushMode::All,
        local_branch: branch.local_branch.clone(),
        head: new.clone(),
        remote: branch.remote.clone(),
        branch: branch.remote_branch.clone(),
        expected_destinations: None,
        previous_upstream: Some(Upstream {
            remote: branch.remote.clone(),
            branch: branch.remote_branch.clone(),
        }),
        set_upstream: false,
    };
    let repo = open(&fx.work);
    git(&fx.work, &["remote", "set-head", "origin", "main"]);
    let error = error_text(repo.push_branch_to_with_output(&branch));
    assert!(error.contains("default branch"), "{error}");
    let error = error_text(repo.push_with_tags(&tags));
    assert!(error.contains("default branch"), "{error}");
    assert_eq!(tip(&fx.remote, "main"), old);
    assert_eq!(git(&fx.remote, &["tag", "-l"]), "");

    branch.check_default_branch = false;
    repo.push_branch_to_with_output(&branch).unwrap();
    tags.check_default_branch = false;
    repo.push_with_tags(&tags).unwrap();
    assert_eq!(tip(&fx.remote, "main"), new);
    assert_eq!(tip(&fx.remote, "v2"), new);
}

#[test]
fn a_same_name_force_push_refuses_a_changed_upstream() {
    let fx = fixture();
    let old = tip(&fx.remote, "main");
    let lease = gitcomet_core::services::ForcePushLease {
        check_default_branch: false,
        expected_destinations: None,
        remote: "origin".into(),
        branch: "main".into(),
        expected: old.clone(),
        local_branch: "main".into(),
        local_head: commit(&fx.work, "a.txt", "two"),
    };
    git(&fx.work, &["branch", "-u", "origin/topic"]);

    let error = error_text(open(&fx.work).push_force_with_lease_with_output(&lease));

    assert!(error.contains("upstream changed"), "{error}");
    assert_eq!(tip(&fx.remote, "main"), old);
}

#[test]
fn an_untracked_amend_can_still_use_the_offered_lease() {
    let fx = fixture();
    let old = tip(&fx.remote, "main");
    git(&fx.work, &["branch", "--unset-upstream"]);
    git(&fx.work, &["commit", "--amend", "-qm", "amended"]);
    let amended = tip(&fx.work, "HEAD");
    let context = SafePushAfterCommitContext {
        guard: CommitPushGuard::CheckDefault,
        local_branch: Some("main".into()),
        pre_head: Some(old),
        post_head: Some(amended.clone()),
        amend: true,
        hooks: GitHooks::Run,
    };
    let repo = open(&fx.work);
    let SafePushAfterCommitDecision::Blocked {
        lease: Some(lease), ..
    } = repo.safe_push_after_commit(&context).unwrap()
    else {
        panic!("a published amend needs a lease");
    };

    repo.push_force_with_lease_with_output(&lease).unwrap();
    assert_eq!(tip(&fx.remote, "main"), amended);
}

#[test]
fn a_force_push_to_a_differently_named_upstream_refuses_a_changed_tracking_branch() {
    let fx = fixture();
    git(&fx.work, &["remote", "set-head", "origin", "topic"]);
    git(
        &fx.work,
        &["checkout", "-qb", "feat/one", "--track", "origin/main"],
    );
    let old = tip(&fx.remote, "main");
    let mut lease = gitcomet_core::services::ForcePushLease {
        check_default_branch: true,
        local_branch: "feat/one".into(),
        local_head: commit(&fx.work, "a.txt", "two"),
        remote: "origin".into(),
        branch: "main".into(),
        expected: old.clone(),
        expected_destinations: None,
    };
    let repo = open(&fx.work);
    git(&fx.work, &["remote", "set-head", "origin", "main"]);
    let error = error_text(repo.push_force_with_lease_with_output(&lease));
    assert!(error.contains("default branch"), "{error}");
    lease.check_default_branch = false;
    git(&fx.work, &["branch", "-u", "origin/topic"]);
    let error = error_text(repo.push_force_with_lease_with_output(&lease));
    assert!(error.contains("upstream changed"), "{error}");
    assert_eq!(tip(&fx.remote, "main"), old);
    git(&fx.work, &["branch", "-u", "origin/main"]);
    repo.push_force_with_lease_with_output(&lease).unwrap();
    assert_eq!(tip(&fx.remote, "main"), lease.local_head);
    assert_eq!(tip(&fx.remote, "topic"), old);
}

fn first_head_push(fx: &Fixture) -> gitcomet_core::branch_ops::PushHead {
    git(&fx.work, &["checkout", "-qb", "feat/first"]);
    gitcomet_core::branch_ops::PushHead {
        local_branch: "feat/first".into(),
        set_upstream: true,
        ..head_push(Some(commit(&fx.work, "a.txt", "two")))
    }
}

#[test]
fn confirmed_first_push_sets_only_the_selected_upstream() {
    let fx = fixture();
    let request = first_head_push(&fx);
    let repo = open(&fx.work);
    let old = tip(&fx.remote, "main");
    git(&fx.work, &["branch", "-u", "origin/topic"]);
    let error = repo.push_head_with_output(&request).unwrap_err();
    assert!(error.to_string().contains("upstream changed"), "{error}");
    assert_eq!(tip(&fx.remote, "main"), old);
    assert_eq!(
        git(&fx.work, &["rev-parse", "--abbrev-ref", "@{u}"]),
        "origin/topic"
    );
    git(&fx.work, &["branch", "--unset-upstream"]);
    repo.push_head_with_output(&request).unwrap();
    assert_eq!(Some(tip(&fx.remote, "main")), request.local_head);
    assert_eq!(
        git(&fx.work, &["rev-parse", "--abbrev-ref", "@{u}"]),
        "origin/main"
    );
}

#[test]
fn a_first_head_push_preserves_an_upstream_chosen_by_a_hook() {
    let fx = fixture();
    let request = first_head_push(&fx);
    fs::create_dir_all(fx.work.join(".git/hooks")).unwrap();
    install_hook(
        &fx.work,
        "pre-push",
        "#!/bin/sh\ngit branch -u origin/topic\n",
    );

    let output = open(&fx.work).push_head_with_output(&request).unwrap();

    assert_eq!(Some(tip(&fx.remote, "main")), request.local_head);
    assert_eq!(
        git(&fx.work, &["config", "branch.feat/first.merge"]),
        "refs/heads/topic"
    );
    assert!(
        output.stderr.contains("upstream changed"),
        "{}",
        output.stderr
    );
}

#[test]
fn a_first_head_push_refuses_a_local_upstream_added_after_confirmation() {
    let fx = fixture();
    let request = first_head_push(&fx);
    let old = tip(&fx.remote, "main");
    git(&fx.work, &["branch", "-u", "topic"]);

    let error = error_text(open(&fx.work).push_head_with_output(&request));

    assert!(error.contains("upstream"), "{error}");
    assert_eq!(tip(&fx.remote, "main"), old);
    assert_eq!(git(&fx.work, &["config", "branch.feat/first.remote"]), ".");
}

#[test]
fn a_first_head_push_cannot_set_an_upstream_when_only_submodules_are_pushed() {
    let fx = fixture();
    let request = first_head_push(&fx);
    let old = tip(&fx.remote, "main");
    git(&fx.work, &["config", "push.recurseSubmodules", "only"]);

    let error = error_text(open(&fx.work).push_head_with_output(&request));

    assert!(error.contains("push.recurseSubmodules"), "{error}");
    assert_eq!(tip(&fx.remote, "main"), old);
    assert!(
        !git_output(&fx.work, &["config", "branch.feat/first.remote"])
            .status
            .success()
    );
}

#[test]
fn a_first_push_after_commit_rechecks_the_upstream_and_submodule_mode() {
    let fx = fixture();
    let request = first_head_push(&fx);
    let repo = open(&fx.work);
    let context = SafePushAfterCommitContext {
        guard: CommitPushGuard::CheckDefault,
        local_branch: Some(request.local_branch),
        pre_head: None,
        post_head: request.local_head,
        amend: false,
        hooks: GitHooks::Run,
    };
    let SafePushAfterCommitDecision::PushSetUpstream { target } =
        repo.safe_push_after_commit(&context).unwrap()
    else {
        panic!("a new branch needs an upstream");
    };
    git(&fx.work, &["config", "push.recurseSubmodules", "only"]);
    let error = error_text(repo.push_after_commit_set_upstream_with_output(&target));
    assert!(error.contains("push.recurseSubmodules"), "{error}");
    assert!(
        !git_output(&fx.work, &["config", "branch.feat/first.remote"])
            .status
            .success()
    );

    git(&fx.work, &["config", "--unset", "push.recurseSubmodules"]);
    git(&fx.work, &["branch", "-u", "origin/topic"]);
    let error = error_text(repo.push_after_commit_set_upstream_with_output(&target));
    assert!(error.contains("upstream changed"), "{error}");
    assert!(
        !git_output(
            &fx.remote,
            &["rev-parse", "--verify", "refs/heads/feat/first"]
        )
        .status
        .success()
    );
    assert_eq!(
        git(&fx.work, &["config", "branch.feat/first.merge"]),
        "refs/heads/topic"
    );
}

#[test]
fn a_first_head_push_can_replace_the_missing_upstream_shown_at_confirmation() {
    let fx = fixture();
    let mut request = first_head_push(&fx);
    git(&fx.work, &["branch", "-u", "origin/topic"]);
    git(&fx.work, &["update-ref", "-d", "refs/remotes/origin/topic"]);
    request.previous_upstream = Some(Upstream {
        remote: "origin".into(),
        branch: "topic".into(),
    });

    open(&fx.work).push_head_with_output(&request).unwrap();

    assert_eq!(Some(tip(&fx.remote, "main")), request.local_head);
    assert_eq!(
        git(&fx.work, &["config", "branch.feat/first.merge"]),
        "refs/heads/main"
    );
}

#[test]
fn a_first_push_names_upstream_settings_that_are_not_a_remote_branch() {
    let fx = fixture();
    let request = first_push(&fx);
    git(&fx.work, &["branch", "--set-upstream-to=main", "fresh"]);
    assert_eq!(git(&fx.work, &["config", "branch.fresh.remote"]), ".");
    let error = error_text(open(&fx.work).push_branch_to_with_output(&request));
    assert_eq!(
        error,
        "This branch tracks something other than a remote branch. Set its upstream branch first."
    );
    assert!(
        !git_output(&fx.remote, &["rev-parse", "--verify", "refs/heads/fresh"])
            .status
            .success()
    );
    assert_eq!(git(&fx.work, &["config", "branch.fresh.remote"]), ".");
}

#[test]
fn a_first_push_publishes_a_branch_the_fetch_mapping_leaves_out() {
    let fx = fixture();
    let request = first_push(&fx);
    git(
        &fx.work,
        &[
            "config",
            "remote.origin.fetch",
            "+refs/heads/main:refs/remotes/origin/main",
        ],
    );
    open(&fx.work).push_branch_to_with_output(&request).unwrap();
    assert_eq!(tip(&fx.remote, "fresh"), request.new_tip);
    assert_eq!(git(&fx.work, &["config", "branch.fresh.remote"]), "origin");
    assert_eq!(
        git(&fx.work, &["config", "branch.fresh.merge"]),
        "refs/heads/fresh"
    );
}

#[test]
fn an_unmapped_push_still_refuses_a_remote_branch_it_did_not_expect() {
    let fx = fixture();
    let mut request = first_push(&fx);
    request.remote_branch = "topic".into();
    let newer = commit(&fx.work, "b.txt", "two");
    git(&fx.work, &["branch", "-f", "fresh", newer.as_ref()]);
    request.new_tip = newer.clone();
    request.local_tip = newer;
    let old = tip(&fx.remote, "topic");
    git(
        &fx.work,
        &[
            "config",
            "remote.origin.fetch",
            "+refs/heads/main:refs/remotes/origin/main",
        ],
    );
    assert!(open(&fx.work).push_branch_to_with_output(&request).is_err());
    assert_eq!(tip(&fx.remote, "topic"), old);
}

#[test]
fn a_first_push_saves_the_upstream_when_the_branch_moves_during_the_push() {
    let fx = fixture();
    let request = first_push(&fx);
    let newer = commit(&fx.work, "b.txt", "two");
    fs::create_dir_all(fx.work.join(".git/hooks")).unwrap();
    install_hook(
        &fx.work,
        "pre-push",
        &format!("#!/bin/sh\ngit update-ref refs/heads/fresh {newer}\n"),
    );
    let output = open(&fx.work).push_branch_to_with_output(&request).unwrap();
    assert_eq!(tip(&fx.work, "fresh"), newer);
    assert_eq!(tip(&fx.remote, "fresh"), request.new_tip);
    assert_eq!(
        git(&fx.work, &["config", "branch.fresh.merge"]),
        "refs/heads/fresh"
    );
    assert!(
        !output
            .stderr
            .contains("unable to write upstream branch configuration"),
        "{}",
        output.stderr
    );
}

/// The fetch and the checkout's merge are two commands. A filter that
/// downloads content during the merge needs the same sign-in as the fetch.
#[cfg(unix)]
#[test]
fn fetch_and_fast_forward_shares_staged_credentials_with_the_linked_checkout() {
    use gitcomet_core::auth::{GitAuthKind, ScopedStagedGitAuth, StagedGitAuth};
    let fx = fixture();
    let linked = checkout_topic(&fx);
    git(
        &fx.work,
        &[
            "config",
            "filter.signin.smudge",
            r#"sh -c 'secret=$("$GIT_ASKPASS" "Password:" 2>/dev/null); [ "$secret" = "ff-test-secret" ] || exit 1; cat'"#,
        ],
    );
    git(&fx.work, &["config", "filter.signin.required", "true"]);
    git(&fx.other, &["checkout", "-q", "topic"]);
    fs::write(fx.other.join(".gitattributes"), "*.bin filter=signin\n").unwrap();
    git(&fx.other, &["add", ".gitattributes"]);
    let remote_tip = commit(&fx.other, "b.bin", "payload");
    git(&fx.other, &["push", "-q", "origin", "topic"]);
    let mut request = fast_forward(&fx, true);
    request.expected_worktree = Some(linked.clone());
    let repo = open(&fx.work);
    let _auth_lock = crate::auth_test_lock();
    let _auth = ScopedStagedGitAuth::stage(StagedGitAuth {
        challenge: None,
        kind: GitAuthKind::UsernamePassword,
        username: Some("test".into()),
        secret: "ff-test-secret".into(),
    });
    let update = repo.prepare_branch_fast_forward(&request).unwrap();
    update().unwrap();
    assert_eq!(tip(&linked, "HEAD"), remote_tip);
    assert_eq!(fs::read_to_string(linked.join("b.bin")).unwrap(), "payload");
}

fn head_push(local_head: Option<CommitId>) -> gitcomet_core::branch_ops::PushHead {
    gitcomet_core::branch_ops::PushHead {
        previous_upstream: None,
        check_default_branch: false,
        local_branch: "main".into(),
        local_head,
        destination: Upstream {
            remote: "origin".into(),
            branch: "main".into(),
        },
        expected_destinations: None,
        set_upstream: false,
    }
}

#[test]
fn an_unpinned_head_push_publishes_a_commit_made_after_the_request() {
    let fx = fixture();
    let repo = open(&fx.work);
    let request = head_push(None);
    let newer = commit(&fx.work, "a.txt", "two");
    repo.push_head_with_output(&request).unwrap();
    assert_eq!(tip(&fx.remote, "main"), newer);

    commit(&fx.work, "a.txt", "three");
    git(&fx.work, &["checkout", "-q", "topic"]);
    let error = error_text(repo.push_head_with_output(&request));
    assert!(error.contains("current branch is topic"), "{error}");
    assert_eq!(tip(&fx.remote, "main"), newer);
}

#[test]
fn a_commit_and_push_plan_holds_after_another_commit_on_the_branch() {
    let fx = fixture();
    let repo = open(&fx.work);
    let stale = tip(&fx.work, "main");
    commit(&fx.work, "a.txt", "two");
    repo.check_commit_push(&CommitPushGuard::Expected(Arc::new(head_push(None))))
        .unwrap();
    let error = error_text(
        repo.check_commit_push(&CommitPushGuard::Expected(Arc::new(head_push(Some(stale))))),
    );
    assert!(error.contains("stale Commit & Push"), "{error}");
    git(&fx.work, &["checkout", "-q", "topic"]);
    let error =
        error_text(repo.check_commit_push(&CommitPushGuard::Expected(Arc::new(head_push(None)))));
    assert!(error.contains("current branch is topic"), "{error}");
}

#[test]
fn a_tag_named_like_the_approved_head_cannot_redirect_the_push() {
    let fx = fixture();
    git(
        &fx.work,
        &["checkout", "-qb", "feature", "--track", "origin/main"],
    );
    let approved = commit(&fx.work, "a.txt", "approved");
    let other = commit(&fx.work, "b.txt", "not approved");
    git(&fx.work, &["reset", "--hard", approved.as_ref()]);
    git(&fx.work, &["tag", approved.as_ref(), other.as_ref()]);
    let mut request = head_push(Some(approved.clone()));
    request.local_branch = "feature".into();

    open(&fx.work).push_head_with_output(&request).unwrap();

    assert_eq!(tip(&fx.remote, "main"), approved);
}

#[test]
fn a_tag_named_like_the_selected_commit_cannot_redirect_the_push() {
    let fx = fixture();
    git(&fx.work, &["checkout", "-q", "topic"]);
    let selected = commit(&fx.work, "d.txt", "selected");
    let later = commit(&fx.work, "e.txt", "later");
    git(&fx.work, &["checkout", "-q", "main"]);
    git(&fx.work, &["tag", selected.as_ref(), later.as_ref()]);

    open(&fx.work)
        .push_branch_to_with_output(&push(&fx, selected.clone()))
        .unwrap();

    assert_eq!(tip(&fx.remote, "topic"), selected);
}

#[test]
fn a_push_url_changed_during_the_ancestry_walk_receives_nothing() {
    let fx = fixture();
    let root = fx.work.parent().unwrap();
    let published = tip(&fx.work, "topic");
    git(
        root,
        &["clone", "-q", "--bare", "remote.git", "elsewhere.git"],
    );
    git(&fx.work, &["checkout", "-q", "topic"]);
    let local = commit(&fx.work, "d.txt", "local");
    git(&fx.work, &["checkout", "-q", "main"]);
    let repo = open(&fx.work);
    let listing = repo
        .list_remotes_with_push_destinations(&CancellationToken::new())
        .unwrap();
    let mut request = push(&fx, local);
    request.expected_destinations = Some(listing.push_destinations["origin"]);
    // The walk has to download the published commit again, which runs the
    // remote's upload-pack command: the moment another client edits the remote.
    write_executable(
        &root.join("change-push-url.sh"),
        "#!/bin/sh\n\
         git config remote.origin.pushurl ../elsewhere.git\n\
         exec git upload-pack \"$@\"\n",
    );
    append_config(
        &fx.work,
        &[
            ("remote.origin.promisor", "true"),
            ("remote.origin.uploadpack", "sh ../change-push-url.sh"),
        ],
    );
    let (fanout, object) = published.as_ref().split_at(2);
    fs::remove_file(fx.work.join(".git/objects").join(fanout).join(object)).unwrap();

    let error = error_text(repo.push_branch_to_with_output(&request));

    assert!(error.contains("destinations changed"), "{error}");
    assert_eq!(tip(&root.join("elsewhere.git"), "topic"), published);
    assert_eq!(tip(&fx.remote, "topic"), published);
}

#[test]
fn a_fetch_refuses_a_remote_ref_that_only_resembles_the_upstream() {
    for lookalike in ["refs/heads/refs/heads/topic", "refs/tags/refs/heads/topic"] {
        let fx = fixture();
        let request = fast_forward(&fx, true);
        let remote_tip = advance_remote_topic(&fx, "two");
        git(&fx.remote, &["update-ref", lookalike, remote_tip.as_ref()]);
        git(&fx.remote, &["update-ref", "-d", "refs/heads/topic"]);

        let error = error_text(open(&fx.work).fast_forward_branch_with_output(&request));

        assert!(error.contains(UPSTREAM_GONE), "{lookalike}: {error}");
        assert_eq!(tip(&fx.work, "topic"), request.expected_tip, "{lookalike}");
        assert_eq!(
            tip(&fx.work, "origin/topic"),
            request.expected_tip,
            "{lookalike}"
        );
    }
}

/// Counts the connections that read from the remote, and runs `then` after
/// the first one has answered.
fn count_remote_reads(fx: &Fixture, then: &str) -> PathBuf {
    let root = fx.work.parent().unwrap();
    write_executable(
        &root.join("count-reads.sh"),
        &format!(
            "#!/bin/sh\n\
             echo read >> ../remote-reads\n\
             if mkdir ../first-read 2>/dev/null; then\n\
             \x20   git upload-pack \"$@\"\n\
             \x20   status=$?\n\
             \x20   {then}\n\
             \x20   exit $status\n\
             fi\n\
             exec git upload-pack \"$@\"\n"
        ),
    );
    append_config(
        &fx.work,
        &[("remote.origin.uploadpack", "sh ../count-reads.sh")],
    );
    root.join("remote-reads")
}

#[test]
fn a_tracking_ref_already_at_the_advertised_tip_is_not_fetched_again() {
    let fx = fixture();
    let remote_tip = advance_remote_topic(&fx, "two");
    git(&fx.work, &["fetch", "-q", "origin"]);
    let reads = count_remote_reads(&fx, ":");

    open(&fx.work)
        .fast_forward_branch_with_output(&fast_forward(&fx, true))
        .unwrap();

    assert_eq!(tip(&fx.work, "topic"), remote_tip);
    assert_eq!(fs::read_to_string(reads).unwrap(), "read\n");
}

#[test]
fn an_upstream_that_moves_between_the_listing_and_the_fetch_is_refused() {
    let fx = fixture();
    let request = fast_forward(&fx, true);
    git(&fx.other, &["checkout", "-q", "-b", "side", "origin/topic"]);
    let moved = commit(&fx.other, "side.txt", "side");
    git(&fx.other, &["push", "-q", "origin", "side:moved"]);
    advance_remote_topic(&fx, "listed");
    let reads = count_remote_reads(&fx, "git -C \"$1\" update-ref refs/heads/topic moved");

    let error = error_text(open(&fx.work).fast_forward_branch_with_output(&request));

    assert!(error.contains(BRANCH_CHANGED), "{error}");
    assert_eq!(fs::read_to_string(reads).unwrap(), "read\nread\n");
    assert_eq!(tip(&fx.work, "origin/topic"), moved, "the fetch ran");
    assert_eq!(tip(&fx.work, "topic"), request.expected_tip);
}

#[test]
fn a_checkout_reassigned_during_the_status_check_is_left_alone() {
    let fx = fixture();
    let linked = checkout_topic(&fx);
    advance_remote_topic(&fx, "two");
    git(&fx.work, &["fetch", "-q", "origin"]);
    git(&fx.work, &["branch", "other", "topic"]);
    let mut request = fast_forward(&fx, false);
    request.expected_worktree = Some(linked.clone());
    // Git runs the clean filter while `git status` compares the rewritten
    // file, which is when another client switches the checkout.
    write_executable(
        &linked.parent().unwrap().join("reassign.sh"),
        "#!/bin/sh\n\
         if mkdir ../reassigned 2>/dev/null; then\n\
         \x20   env -u GIT_DIR -u GIT_WORK_TREE -u GIT_INDEX_FILE -u GIT_PREFIX \\\n\
         \x20       git switch -q other\n\
         fi\n\
         cat\n",
    );
    git(
        &fx.work,
        &["config", "filter.reassign.clean", "sh ../reassign.sh"],
    );
    fs::write(
        fx.work.join(".git/info/attributes"),
        "a.txt filter=reassign\n",
    )
    .unwrap();
    fs::write(linked.join("a.txt"), "one").unwrap();

    let error = error_text(open(&fx.work).fast_forward_branch_with_output(&request));

    assert!(error.contains(BRANCH_CHANGED), "{error}");
    assert_eq!(git(&linked, &["symbolic-ref", "HEAD"]), "refs/heads/other");
    assert_eq!(tip(&fx.work, "other"), request.expected_tip);
    assert_eq!(tip(&fx.work, "topic"), request.expected_tip);
}

#[test]
fn a_linked_merge_that_leaves_the_branch_behind_is_an_error() {
    let fx = fixture();
    let linked = checkout_topic(&fx);
    let remote_tip = advance_remote_topic(&fx, "two");
    git(&fx.work, &["fetch", "-q", "origin"]);
    let mut request = fast_forward(&fx, false);
    request.expected_worktree = Some(linked.clone());
    // The replacement makes the upstream tip look like an ancestor of the
    // branch, so Git answers "Already up to date" and moves nothing.
    git(
        &fx.work,
        &[
            "replace",
            "--graft",
            request.expected_tip.as_ref(),
            remote_tip.as_ref(),
        ],
    );

    let error = error_text(open(&fx.work).fast_forward_branch_with_output(&request));

    assert!(error.contains("did not move topic"), "{error}");
    assert_eq!(tip(&fx.work, "topic"), request.expected_tip);
}

#[test]
fn a_cancelled_fetch_does_not_apply_its_prepared_update() {
    use gitcomet_core::git_operation::{self, GitOperationContext};

    let fx = fixture();
    let remote_tip = advance_remote_topic(&fx, "two");
    let request = fast_forward(&fx, true);
    let repo = open(&fx.work);
    let operation = GitOperationContext::new("Fetch and fast-forward", |_, _| {});
    let _scope = git_operation::attach(&operation);
    let update = repo.prepare_branch_fast_forward(&request).unwrap();
    operation.cancellation().cancel();

    let error = update().unwrap_err();

    assert!(
        matches!(error.kind(), gitcomet_core::error::ErrorKind::Cancelled),
        "{error}"
    );
    assert_eq!(tip(&fx.work, "origin/topic"), remote_tip, "the fetch ran");
    assert_eq!(tip(&fx.work, "topic"), request.expected_tip);
}

#[test]
fn the_linked_merge_runs_with_the_credentials_staged_for_the_fetch() {
    use gitcomet_core::auth::{GitAuthKind, ScopedStagedGitAuth, StagedGitAuth};

    let _guard = crate::auth_test_lock();
    let fx = fixture();
    let linked = checkout_topic(&fx);
    advance_remote_topic(&fx, "two");
    let mut request = fast_forward(&fx, true);
    request.expected_worktree = Some(linked.clone());
    fs::create_dir_all(fx.work.join(".git/hooks")).unwrap();
    install_hook(
        &fx.work,
        "post-merge",
        "#!/bin/sh\nprintf '%s' \"${GITCOMET_AUTH_KIND:-none}\" > ../merge-auth\n",
    );
    let _staged = ScopedStagedGitAuth::stage(StagedGitAuth {
        kind: GitAuthKind::UsernamePassword,
        username: Some("fixture-user".into()),
        secret: "test-merge-secret".into(),
        challenge: None,
    });

    open(&fx.work)
        .fast_forward_branch_with_output(&request)
        .unwrap();

    assert_eq!(
        fs::read_to_string(linked.parent().unwrap().join("merge-auth")).unwrap(),
        "username_password"
    );
}

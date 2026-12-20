use crate::git_cli::{git_command, git_output, run_checked, stdout_text};
use gitcomet_core::branch_ops::{
    BRANCH_CHANGED, DIVERGED, FastForwardBranch, PushBranchTo, REMOTE_AHEAD,
};
use gitcomet_core::domain::{BranchPublication, CommitId, Upstream};
use gitcomet_core::path_utils::canonicalize_or_original;
use gitcomet_core::services::{CancellationToken, GitBackend, GitRepository};
use gitcomet_core::test_support::git_fixture::append_config;
use gitcomet_core::test_support::script::install_hook;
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

use crate::git_cli::{git_cmd, run_checked, stdout_text};
use gitcomet_core::error::{ErrorKind, GitFailureId};
use gitcomet_core::remote_url::{RemoteProtocol, RemoteUrlPolicy};
use gitcomet_core::services::{
    GitBackend, GitHooks, MergeFastForward, MergeOptions, PullFetchScope, PullMode, RemoteUrlKind,
};
use gitcomet_core::test_support::git_fixture::{FixtureTimer, append_config, init_repository};
use gitcomet_git_gix::GixBackend;
use std::fs;
use std::path::Path;
use std::process::Command;
use std::sync::{Mutex, MutexGuard, OnceLock};

mod scoped_pull;

// Local bare remotes require file protocol to be permitted.
fn git_with_file_protocol(repo: &Path) -> Command {
    let mut cmd = git_cmd(repo);
    cmd.env("GIT_ALLOW_PROTOCOL", "file");
    cmd
}

fn run_git(repo: &Path, args: &[&str]) {
    run_checked(&mut git_with_file_protocol(repo), args);
}

fn run_git_capture(repo: &Path, args: &[&str]) -> String {
    stdout_text(run_checked(&mut git_with_file_protocol(repo), args))
}

fn run_git_status(repo: &Path, args: &[&str]) -> std::process::ExitStatus {
    let _timer = FixtureTimer::new("subprocess", args.first().copied().unwrap_or("git"));
    git_with_file_protocol(repo)
        .args(args)
        .output()
        .expect("git command to run")
        .status
}

fn git_remote_url(path: &Path) -> String {
    if cfg!(windows) {
        // Ensure Windows drive-letter paths are never treated as scp-style host:path.
        let normalized = path.to_string_lossy().replace('\\', "/");
        format!("file:///{normalized}")
    } else {
        path.to_string_lossy().into_owned()
    }
}

fn remote_management_test_lock() -> MutexGuard<'static, ()> {
    static LOCK: OnceLock<Mutex<()>> = OnceLock::new();
    LOCK.get_or_init(|| Mutex::new(()))
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner())
}

fn configure_repo_with_user(repo: &Path) {
    // Clones may already contain these keys. Keep Git's replacement semantics.
    run_git(repo, &["config", "user.email", "you@example.com"]);
    run_git(repo, &["config", "user.name", "You"]);
    run_git(repo, &["config", "commit.gpgsign", "false"]);
    run_git(repo, &["config", "core.autocrlf", "false"]);
    run_git(repo, &["config", "core.eol", "lf"]);
}

fn init_repo_with_user(repo: &Path) {
    init_repository(repo, |repo| {
        run_git(repo, &["init"]);
        append_config(
            repo,
            &[
                ("user.email", "you@example.com"),
                ("user.name", "You"),
                ("commit.gpgsign", "false"),
                ("core.autocrlf", "false"),
                ("core.eol", "lf"),
            ],
        );
    });
}

#[test]
fn remote_add_set_url_and_remove_round_trip() {
    let _guard = remote_management_test_lock();
    let dir = tempfile::tempdir().expect("create tempdir");
    let root = dir.path();

    let repo = root.join("repo");
    let fetch_remote = root.join("fetch.git");
    let push_remote = root.join("push.git");

    fs::create_dir_all(&repo).expect("create repo dir");
    fs::create_dir_all(&fetch_remote).expect("create fetch remote dir");
    fs::create_dir_all(&push_remote).expect("create push remote dir");

    run_git(&fetch_remote, &["init", "--bare"]);
    run_git(&push_remote, &["init", "--bare"]);

    init_repo_with_user(&repo);

    fs::write(repo.join("seed.txt"), "seed\n").expect("write seed file");
    run_git(&repo, &["add", "seed.txt"]);
    run_git(
        &repo,
        &["-c", "commit.gpgsign=false", "commit", "-m", "seed"],
    );

    let fetch_remote_str = git_remote_url(&fetch_remote);
    let push_remote_str = git_remote_url(&push_remote);

    let backend = GixBackend;
    let opened = backend.open(&repo).expect("open repository");

    let add_output = opened
        .add_remote_with_output(
            "origin",
            &fetch_remote_str,
            gitcomet_core::remote_url::RemoteUrlPolicy::default(),
        )
        .expect("add remote");
    assert_eq!(add_output.exit_code, Some(0));

    let remotes = opened
        .list_remotes(&gitcomet_core::services::CancellationToken::new())
        .expect("list remotes after add");
    assert_eq!(remotes.len(), 1);
    assert_eq!(remotes[0].name, "origin");
    assert_eq!(remotes[0].url.as_deref(), Some(fetch_remote_str.as_str()));

    let fetch_set_output = opened
        .set_remote_url_with_output(
            "origin",
            &push_remote_str,
            RemoteUrlKind::Fetch,
            gitcomet_core::remote_url::RemoteUrlPolicy::default(),
        )
        .expect("set fetch url");
    assert_eq!(fetch_set_output.exit_code, Some(0));

    let remotes_after_fetch = opened
        .list_remotes(&gitcomet_core::services::CancellationToken::new())
        .expect("list remotes after fetch url update");
    assert_eq!(remotes_after_fetch.len(), 1);
    assert_eq!(
        remotes_after_fetch[0].url.as_deref(),
        Some(push_remote_str.as_str())
    );

    let push_set_output = opened
        .set_remote_url_with_output(
            "origin",
            &fetch_remote_str,
            RemoteUrlKind::Push,
            gitcomet_core::remote_url::RemoteUrlPolicy::default(),
        )
        .expect("set push url");
    assert_eq!(push_set_output.exit_code, Some(0));

    let push_url = run_git_capture(&repo, &["config", "--get", "remote.origin.pushurl"])
        .trim()
        .to_string();
    assert_eq!(push_url, fetch_remote_str);

    let remove_output = opened
        .remove_remote_with_output("origin")
        .expect("remove remote");
    assert_eq!(remove_output.exit_code, Some(0));

    let remotes_after_remove = opened
        .list_remotes(&gitcomet_core::services::CancellationToken::new())
        .expect("list remotes after remove");
    assert!(remotes_after_remove.is_empty());
}

#[test]
fn remote_management_honors_the_selected_protocol_policy() {
    let _guard = remote_management_test_lock();
    let dir = tempfile::tempdir().expect("create tempdir");
    let repo = dir.path().join("repo");
    fs::create_dir_all(&repo).expect("create repo dir");
    init_repo_with_user(&repo);

    let backend = GixBackend;
    let opened = backend.open(&repo).expect("open repository");
    let http_url = "http://git.internal/example.git";
    let blocked = opened
        .add_remote_with_output("origin", http_url, RemoteUrlPolicy::default())
        .expect_err("HTTP must be blocked by default");
    assert!(
        blocked.to_string().contains("Allowed remote protocols"),
        "unexpected policy error: {blocked}"
    );

    let http_allowed = RemoteUrlPolicy::default().with_allowed(RemoteProtocol::Http, true);
    opened
        .add_remote_with_output("origin", http_url, http_allowed)
        .expect("explicitly allowed HTTP remote");

    let ftp_url = "ftp://git.internal/example.git";
    assert!(
        opened
            .set_remote_url_with_output(
                "origin",
                ftp_url,
                RemoteUrlKind::Fetch,
                RemoteUrlPolicy::default(),
            )
            .is_err(),
        "FTP must be blocked by default"
    );
    let ftp_allowed = RemoteUrlPolicy::default().with_allowed(RemoteProtocol::Ftp, true);
    opened
        .set_remote_url_with_output("origin", ftp_url, RemoteUrlKind::Fetch, ftp_allowed)
        .expect("explicitly allowed FTP remote");
    assert_eq!(
        run_git_capture(&repo, &["config", "--get", "remote.origin.url"]).trim(),
        ftp_url
    );
}

#[test]
fn push_with_output_sets_upstream_when_missing() {
    let _guard = remote_management_test_lock();
    let dir = tempfile::tempdir().expect("create tempdir");
    let root = dir.path();

    let remote_repo = root.join("remote.git");
    let work_repo = root.join("work");
    fs::create_dir_all(&remote_repo).expect("create remote repo dir");
    fs::create_dir_all(&work_repo).expect("create work repo dir");

    run_git(&remote_repo, &["init", "--bare"]);
    init_repo_with_user(&work_repo);

    let remote_str = git_remote_url(&remote_repo);
    run_git(&work_repo, &["remote", "add", "origin", &remote_str]);

    fs::write(work_repo.join("file.txt"), "hi\n").expect("write base file");
    run_git(&work_repo, &["add", "file.txt"]);
    run_git(
        &work_repo,
        &["-c", "commit.gpgsign=false", "commit", "-m", "base"],
    );

    run_git(&work_repo, &["checkout", "-b", "feature"]);
    fs::write(work_repo.join("feature.txt"), "feature\n").expect("write feature file");
    run_git(&work_repo, &["add", "feature.txt"]);
    run_git(
        &work_repo,
        &["-c", "commit.gpgsign=false", "commit", "-m", "feature"],
    );

    let backend = GixBackend;
    let opened = backend.open(&work_repo).expect("open work repo");

    let output = opened.push_with_output().expect("push with output");
    assert_eq!(output.exit_code, Some(0));

    let upstream = run_git_capture(
        &work_repo,
        &[
            "for-each-ref",
            "--format=%(upstream:short)",
            "refs/heads/feature",
        ],
    )
    .trim()
    .to_string();
    assert_eq!(upstream, "origin/feature");

    let remote_head = run_git_capture(&work_repo, &["ls-remote", "--heads", "origin", "feature"]);
    assert!(
        !remote_head.trim().is_empty(),
        "expected pushed feature branch on origin"
    );
}

#[test]
fn push_with_output_uses_tracked_upstream_when_branch_names_differ() {
    let _guard = remote_management_test_lock();
    let dir = tempfile::tempdir().expect("create tempdir");
    let root = dir.path();

    let remote_repo = root.join("remote.git");
    let work_repo = root.join("work");
    fs::create_dir_all(&remote_repo).expect("create remote repo dir");
    fs::create_dir_all(&work_repo).expect("create work repo dir");

    run_git(&remote_repo, &["init", "--bare", "-b", "main"]);
    run_git(&work_repo, &["init", "-b", "main"]);
    configure_repo_with_user(&work_repo);

    let remote_str = git_remote_url(&remote_repo);
    run_git(&work_repo, &["remote", "add", "origin", &remote_str]);
    run_git(&work_repo, &["config", "push.default", "simple"]);

    fs::write(work_repo.join("file.txt"), "base\n").expect("write base file");
    run_git(&work_repo, &["add", "file.txt"]);
    run_git(
        &work_repo,
        &["-c", "commit.gpgsign=false", "commit", "-m", "base"],
    );
    run_git(&work_repo, &["push", "-u", "origin", "main"]);

    run_git(&work_repo, &["checkout", "-b", "main2"]);
    run_git(
        &work_repo,
        &["branch", "--set-upstream-to", "origin/main", "main2"],
    );

    fs::write(work_repo.join("file.txt"), "base\nnext\n").expect("write updated file");
    run_git(&work_repo, &["add", "file.txt"]);
    run_git(
        &work_repo,
        &["-c", "commit.gpgsign=false", "commit", "-m", "next"],
    );

    let local_head = run_git_capture(&work_repo, &["rev-parse", "HEAD"])
        .trim()
        .to_string();

    let backend = GixBackend;
    let opened = backend.open(&work_repo).expect("open work repo");
    let output = opened.push_with_output().expect("push tracked upstream");
    assert_eq!(output.exit_code, Some(0));

    let remote_head = run_git_capture(&remote_repo, &["rev-parse", "refs/heads/main"])
        .trim()
        .to_string();
    assert_eq!(remote_head, local_head);
}

#[test]
fn delete_remote_branch_with_output_deletes_remote_and_tracking_ref() {
    let _guard = remote_management_test_lock();
    let dir = tempfile::tempdir().expect("create tempdir");
    let root = dir.path();

    let remote_repo = root.join("remote.git");
    let work_repo = root.join("work");
    fs::create_dir_all(&remote_repo).expect("create remote repo dir");
    fs::create_dir_all(&work_repo).expect("create work repo dir");

    run_git(&remote_repo, &["init", "--bare"]);
    init_repo_with_user(&work_repo);

    let remote_str = git_remote_url(&remote_repo);
    run_git(&work_repo, &["remote", "add", "origin", &remote_str]);

    fs::write(work_repo.join("file.txt"), "base\n").expect("write base file");
    run_git(&work_repo, &["add", "file.txt"]);
    run_git(
        &work_repo,
        &["-c", "commit.gpgsign=false", "commit", "-m", "base"],
    );
    run_git(&work_repo, &["push", "-u", "origin", "HEAD"]);
    let base = run_git_capture(&work_repo, &["rev-parse", "--abbrev-ref", "HEAD"])
        .trim()
        .to_string();

    run_git(&work_repo, &["checkout", "-b", "feature"]);
    fs::write(work_repo.join("feature.txt"), "feature\n").expect("write feature file");
    run_git(&work_repo, &["add", "feature.txt"]);
    run_git(
        &work_repo,
        &["-c", "commit.gpgsign=false", "commit", "-m", "feature"],
    );
    run_git(&work_repo, &["push", "-u", "origin", "feature"]);

    // Ensure remote-tracking refs are present before deletion.
    run_git(&work_repo, &["fetch", "--all"]);
    // Direct deletion is authoritative even if this repository subsequently
    // narrows its fetch refspec so feature would not be pruned automatically.
    run_git(
        &work_repo,
        &["config", "--unset-all", "remote.origin.fetch"],
    );
    let narrow_refspec = format!("+refs/heads/{base}:refs/remotes/origin/{base}");
    run_git(
        &work_repo,
        &["config", "--add", "remote.origin.fetch", &narrow_refspec],
    );

    let backend = GixBackend;
    let opened = backend.open(&work_repo).expect("open work repo");
    let output = opened
        .delete_remote_branch_with_output("origin", "feature")
        .expect("delete remote branch");
    assert_eq!(output.exit_code, Some(0));

    let remote_head = run_git_capture(&work_repo, &["ls-remote", "--heads", "origin", "feature"]);
    assert!(
        remote_head.trim().is_empty(),
        "expected feature branch to be deleted from origin"
    );

    let tracking_ref_status = run_git_status(
        &work_repo,
        &[
            "show-ref",
            "--verify",
            "--quiet",
            "refs/remotes/origin/feature",
        ],
    );
    assert!(
        !tracking_ref_status.success(),
        "expected local tracking ref to be removed"
    );
    assert_eq!(
        run_git_capture(
            &work_repo,
            &[
                "for-each-ref",
                "--format=%(upstream:short)",
                "refs/heads/feature",
            ],
        )
        .trim(),
        "",
        "deleting a remote branch must unlink its surviving local branch"
    );
}

#[test]
fn delete_remote_branches_with_output_deletes_every_branch_in_one_push() {
    let _guard = remote_management_test_lock();
    let dir = tempfile::tempdir().expect("create tempdir");
    let root = dir.path();

    let remote_repo = root.join("remote.git");
    let work_repo = root.join("work");
    fs::create_dir_all(&remote_repo).expect("create remote repo dir");
    fs::create_dir_all(&work_repo).expect("create work repo dir");

    run_git(&remote_repo, &["init", "--bare"]);
    init_repo_with_user(&work_repo);

    let remote_str = git_remote_url(&remote_repo);
    run_git(&work_repo, &["remote", "add", "origin", &remote_str]);

    fs::write(work_repo.join("file.txt"), "base\n").expect("write base file");
    run_git(&work_repo, &["add", "file.txt"]);
    run_git(
        &work_repo,
        &["-c", "commit.gpgsign=false", "commit", "-m", "base"],
    );
    run_git(&work_repo, &["push", "-u", "origin", "HEAD"]);

    // The initial branch name depends on the host git config, so read it back
    // rather than assuming `main`.
    let base = run_git_capture(&work_repo, &["rev-parse", "--abbrev-ref", "HEAD"])
        .trim()
        .to_string();
    for branch in ["feat/a", "feat/b", "keep"] {
        run_git(&work_repo, &["checkout", "-b", branch, &base]);
        run_git(&work_repo, &["push", "-u", "origin", branch]);
    }
    run_git(&work_repo, &["checkout", &base]);
    run_git(&work_repo, &["fetch", "--all"]);

    let backend = GixBackend;
    let opened = backend.open(&work_repo).expect("open work repo");
    let output = opened
        .delete_remote_branches_with_output("origin", &["feat/a".to_string(), "feat/b".to_string()])
        .expect("delete remote branches");
    assert_eq!(output.exit_code, Some(0));

    for branch in ["feat/a", "feat/b"] {
        let remote_head = run_git_capture(&work_repo, &["ls-remote", "--heads", "origin", branch]);
        assert!(
            remote_head.trim().is_empty(),
            "expected {branch} to be deleted from origin"
        );
        let tracking = run_git_status(
            &work_repo,
            &[
                "show-ref",
                "--verify",
                "--quiet",
                &format!("refs/remotes/origin/{branch}"),
            ],
        );
        assert!(
            !tracking.success(),
            "expected the local tracking ref for {branch} to be removed"
        );
        assert_eq!(
            run_git_capture(
                &work_repo,
                &[
                    "for-each-ref",
                    "--format=%(upstream:short)",
                    &format!("refs/heads/{branch}"),
                ],
            )
            .trim(),
            "",
            "expected {branch} to be unlinked"
        );
    }

    // A branch outside the batch is untouched, both on the remote and locally.
    assert!(
        !run_git_capture(&work_repo, &["ls-remote", "--heads", "origin", "keep"])
            .trim()
            .is_empty(),
        "expected `keep` to survive the batch delete"
    );
    assert!(
        run_git_status(
            &work_repo,
            &[
                "show-ref",
                "--verify",
                "--quiet",
                "refs/remotes/origin/keep"
            ],
        )
        .success(),
        "expected the tracking ref for `keep` to survive"
    );
    assert_eq!(
        run_git_capture(
            &work_repo,
            &[
                "for-each-ref",
                "--format=%(upstream:short)",
                "refs/heads/keep",
            ],
        )
        .trim(),
        "origin/keep",
        "a branch outside the deletion batch must keep its upstream"
    );
}

/// A failed batch must not prune the tracking refs of branches that are still on
/// the remote.
///
/// When the server rejects the push it deletes nothing, so blanket-pruning on
/// failure — the obvious shortcut — would erase the sidebar rows for branches
/// that very much still exist. (Deletes name `refs/heads/<branch>` in full, so
/// a branch that is already gone no longer fails the batch: the server treats
/// it as deleted. A `pre-receive` hook stands in for a protected-branch rule.)
#[test]
fn delete_remote_branches_keeps_tracking_refs_when_the_batch_deletes_nothing() {
    let _guard = remote_management_test_lock();
    let dir = tempfile::tempdir().expect("create tempdir");
    let root = dir.path();

    let remote_repo = root.join("remote.git");
    let work_repo = root.join("work");
    fs::create_dir_all(&remote_repo).expect("create remote repo dir");
    fs::create_dir_all(&work_repo).expect("create work repo dir");

    run_git(&remote_repo, &["init", "--bare"]);
    init_repo_with_user(&work_repo);

    let remote_str = git_remote_url(&remote_repo);
    run_git(&work_repo, &["remote", "add", "origin", &remote_str]);

    fs::write(work_repo.join("file.txt"), "base\n").expect("write base file");
    run_git(&work_repo, &["add", "file.txt"]);
    run_git(
        &work_repo,
        &["-c", "commit.gpgsign=false", "commit", "-m", "base"],
    );
    run_git(&work_repo, &["push", "-u", "origin", "HEAD"]);

    let base = run_git_capture(&work_repo, &["rev-parse", "--abbrev-ref", "HEAD"])
        .trim()
        .to_string();
    run_git(&work_repo, &["checkout", "-b", "feat/a", &base]);
    run_git(&work_repo, &["push", "-u", "origin", "feat/a"]);
    run_git(&work_repo, &["push", "origin", "feat/a:feat/b"]);
    run_git(&work_repo, &["checkout", &base]);
    run_git(&work_repo, &["fetch", "--all"]);

    let hooks = remote_repo.join("hooks");
    fs::create_dir_all(&hooks).expect("create remote hooks dir");
    let hook = hooks.join("pre-receive");
    gitcomet_core::test_support::script::write_executable(
        &hook,
        "#!/bin/sh\necho 'branch deletion is not allowed' >&2\nexit 1\n",
    );

    let backend = GixBackend;
    let opened = backend.open(&work_repo).expect("open work repo");
    let result = opened.delete_remote_branches_with_output(
        "origin",
        &["feat/a".to_string(), "feat/b".to_string()],
    );
    assert!(result.is_err(), "a rejected push must surface as an error");

    // The server refused the whole push, so `feat/a` survives...
    assert!(
        !run_git_capture(&work_repo, &["ls-remote", "--heads", "origin", "feat/a"])
            .trim()
            .is_empty(),
        "expected feat/a to survive a rejected batch"
    );
    // ...and its tracking ref must survive with it.
    assert!(
        run_git_status(
            &work_repo,
            &[
                "show-ref",
                "--verify",
                "--quiet",
                "refs/remotes/origin/feat/a",
            ],
        )
        .success(),
        "a failed batch must not prune a branch that is still on the remote"
    );
}

#[test]
fn prune_merged_branches_with_output_reports_noop_when_nothing_to_prune() {
    let _guard = remote_management_test_lock();
    let dir = tempfile::tempdir().expect("create tempdir");
    let root = dir.path();

    let remote_repo = root.join("remote.git");
    let work_repo = root.join("work");
    fs::create_dir_all(&remote_repo).expect("create remote repo dir");
    fs::create_dir_all(&work_repo).expect("create work repo dir");

    run_git(&remote_repo, &["init", "--bare"]);
    init_repo_with_user(&work_repo);

    let remote_str = git_remote_url(&remote_repo);
    run_git(&work_repo, &["remote", "add", "origin", &remote_str]);

    fs::write(work_repo.join("file.txt"), "seed\n").expect("write seed file");
    run_git(&work_repo, &["add", "file.txt"]);
    run_git(
        &work_repo,
        &["-c", "commit.gpgsign=false", "commit", "-m", "seed"],
    );
    run_git(&work_repo, &["push", "-u", "origin", "HEAD"]);

    let backend = GixBackend;
    let opened = backend.open(&work_repo).expect("open work repo");
    let output = opened
        .prune_merged_branches_with_output()
        .expect("prune merged branches");

    assert_eq!(output.exit_code, Some(0));
    assert!(
        output.stdout.contains("No merged local branches to prune."),
        "unexpected prune stdout: {}",
        output.stdout
    );
}

/// `git branch --track topic main` gives the branch an upstream outside
/// `refs/remotes`. It read as gone, so the merged branch was deleted.
#[test]
fn prune_merged_branches_keeps_a_merged_branch_that_tracks_a_local_branch() {
    let _guard = remote_management_test_lock();
    let dir = tempfile::tempdir().expect("create tempdir");
    let root = dir.path();

    let remote_repo = root.join("remote.git");
    let work_repo = root.join("work");
    fs::create_dir_all(&remote_repo).expect("create remote repo dir");
    fs::create_dir_all(&work_repo).expect("create work repo dir");
    run_git(&remote_repo, &["init", "--bare"]);
    init_repo_with_user(&work_repo);

    let remote_str = git_remote_url(&remote_repo);
    run_git(&work_repo, &["remote", "add", "origin", &remote_str]);
    fs::write(work_repo.join("file.txt"), "base\n").expect("write base file");
    run_git(&work_repo, &["add", "file.txt"]);
    run_git(
        &work_repo,
        &["-c", "commit.gpgsign=false", "commit", "-m", "base"],
    );
    run_git(&work_repo, &["push", "-u", "origin", "HEAD"]);
    let base = run_git_capture(&work_repo, &["rev-parse", "--abbrev-ref", "HEAD"])
        .trim()
        .to_string();
    run_git(&work_repo, &["branch", "--track", "topic", &base]);
    assert_eq!(
        run_git_capture(&work_repo, &["config", "--get", "branch.topic.remote"]).trim(),
        "."
    );

    let backend = GixBackend;
    let opened = backend.open(&work_repo).expect("open work repo");
    let output = opened
        .prune_merged_branches_with_output()
        .expect("prune merged branches");

    assert!(
        output.stdout.contains("No merged local branches to prune."),
        "a branch whose local upstream exists must not be deleted: {}",
        output.stdout
    );
    assert!(
        run_git_status(
            &work_repo,
            &["show-ref", "--verify", "--quiet", "refs/heads/topic"],
        )
        .success(),
        "the branch tracking a local branch must survive"
    );
    assert_eq!(
        run_git_capture(&work_repo, &["config", "--get", "branch.topic.merge"]).trim(),
        format!("refs/heads/{base}"),
        "its upstream must stay configured"
    );
}

#[test]
fn prune_merged_branches_unlinks_but_keeps_an_unmerged_local_branch() {
    let _guard = remote_management_test_lock();
    let dir = tempfile::tempdir().expect("create tempdir");
    let root = dir.path();

    let remote_repo = root.join("remote.git");
    let work_repo = root.join("work");
    fs::create_dir_all(&remote_repo).expect("create remote repo dir");
    fs::create_dir_all(&work_repo).expect("create work repo dir");
    run_git(&remote_repo, &["init", "--bare"]);
    init_repo_with_user(&work_repo);

    let remote_str = git_remote_url(&remote_repo);
    run_git(&work_repo, &["remote", "add", "origin", &remote_str]);
    fs::write(work_repo.join("file.txt"), "base\n").expect("write base file");
    run_git(&work_repo, &["add", "file.txt"]);
    run_git(
        &work_repo,
        &["-c", "commit.gpgsign=false", "commit", "-m", "base"],
    );
    run_git(&work_repo, &["push", "-u", "origin", "HEAD"]);
    let base = run_git_capture(&work_repo, &["rev-parse", "--abbrev-ref", "HEAD"])
        .trim()
        .to_string();

    run_git(&work_repo, &["checkout", "-b", "feature"]);
    fs::write(work_repo.join("feature.txt"), "feature\n").expect("write feature file");
    run_git(&work_repo, &["add", "feature.txt"]);
    run_git(
        &work_repo,
        &["-c", "commit.gpgsign=false", "commit", "-m", "feature"],
    );
    run_git(&work_repo, &["push", "-u", "origin", "feature"]);
    run_git(&work_repo, &["checkout", &base]);
    run_git(&remote_repo, &["update-ref", "-d", "refs/heads/feature"]);

    let backend = GixBackend;
    let opened = backend.open(&work_repo).expect("open work repo");
    let output = opened
        .prune_merged_branches_with_output()
        .expect("prune merged branches");

    assert!(
        output.stdout.contains("No merged local branches to prune."),
        "the unmerged local branch must not be deleted: {}",
        output.stdout
    );
    assert!(
        output
            .stdout
            .contains("Unlinked deleted upstream branches:\n- feature"),
        "the stale upstream must be reported: {}",
        output.stdout
    );
    assert!(
        run_git_status(
            &work_repo,
            &["show-ref", "--verify", "--quiet", "refs/heads/feature"],
        )
        .success(),
        "the unmerged local branch must survive"
    );
    assert!(
        !run_git_status(&work_repo, &["config", "--get", "branch.feature.remote"],).success(),
        "the surviving branch must no longer track the deleted remote branch"
    );
    assert!(
        opened
            .list_remote_branches(&gitcomet_core::services::CancellationToken::new())
            .expect("list remote branches")
            .iter()
            .all(|branch| !(branch.remote == "origin" && branch.name == "feature")),
        "the deleted remote branch must disappear from the backend list"
    );
}

#[test]
fn fetch_all_variants_prune_deleted_remote_tracking_branches() {
    let _guard = remote_management_test_lock();
    let dir = tempfile::tempdir().expect("create tempdir");
    let root = dir.path();

    let remote_repo = root.join("remote.git");
    let work_repo = root.join("work");
    fs::create_dir_all(&remote_repo).expect("create remote repo dir");
    fs::create_dir_all(&work_repo).expect("create work repo dir");

    run_git(&remote_repo, &["init", "--bare"]);
    init_repo_with_user(&work_repo);

    let remote_str = git_remote_url(&remote_repo);
    run_git(&work_repo, &["remote", "add", "origin", &remote_str]);

    fs::write(work_repo.join("file.txt"), "base\n").expect("write base file");
    run_git(&work_repo, &["add", "file.txt"]);
    run_git(
        &work_repo,
        &["-c", "commit.gpgsign=false", "commit", "-m", "base"],
    );
    run_git(&work_repo, &["push", "-u", "origin", "HEAD"]);

    run_git(&work_repo, &["checkout", "-b", "feature"]);
    fs::write(work_repo.join("feature.txt"), "feature\n").expect("write feature file");
    run_git(&work_repo, &["add", "feature.txt"]);
    run_git(
        &work_repo,
        &["-c", "commit.gpgsign=false", "commit", "-m", "feature"],
    );
    run_git(&work_repo, &["push", "-u", "origin", "feature"]);

    let feature_commit = run_git_capture(&work_repo, &["rev-parse", "HEAD"])
        .trim()
        .to_string();

    run_git(&work_repo, &["tag", "obsolete-remote-tag"]);
    run_git(&work_repo, &["push", "origin", "obsolete-remote-tag"]);
    run_git(&work_repo, &["pack-refs", "--all", "--prune"]);

    let tracking_ref = "refs/remotes/origin/feature";
    let tracking_ref_present = || {
        run_git_status(
            &work_repo,
            &["show-ref", "--verify", "--quiet", tracking_ref],
        )
    };
    let feature_upstream = || {
        run_git_capture(
            &work_repo,
            &[
                "for-each-ref",
                "--format=%(upstream:short)",
                "refs/heads/feature",
            ],
        )
        .trim()
        .to_string()
    };

    assert!(
        tracking_ref_present().success(),
        "expected local tracking ref to exist before remote deletion"
    );
    assert_eq!(feature_upstream(), "origin/feature");

    run_git(&remote_repo, &["update-ref", "-d", "refs/heads/feature"]);
    run_git(
        &remote_repo,
        &["update-ref", "-d", "refs/tags/obsolete-remote-tag"],
    );
    assert!(
        tracking_ref_present().success(),
        "expected local tracking ref to remain stale until fetch --prune"
    );

    let backend = GixBackend;
    let opened = backend.open(&work_repo).expect("open work repo");
    assert!(
        opened
            .list_remote_branches(&gitcomet_core::services::CancellationToken::new())
            .expect("prime packed remote branch snapshot")
            .iter()
            .any(|branch| branch.remote == "origin" && branch.name == "feature"),
        "expected the stale tracking branch to be visible before pruning"
    );
    let output = opened.fetch_all(false).expect("fetch all without pruning");
    assert_eq!(output.exit_code, Some(0));
    assert_eq!(output.command, "git fetch --all --no-prune --no-prune-tags");
    assert!(
        tracking_ref_present().success(),
        "expected fetch with pruning disabled to preserve stale tracking refs"
    );
    assert_eq!(
        feature_upstream(),
        "origin/feature",
        "a non-pruning fetch must preserve upstream configuration"
    );

    let output = opened.fetch_all(true).expect("fetch all with pruning");
    assert_eq!(output.exit_code, Some(0));
    assert_eq!(output.command, "git fetch --all --prune --no-prune-tags");
    assert!(
        output
            .stdout
            .contains("Unlinked deleted upstream branches:\n- feature"),
        "expected fetch output to report the unlinked local branch: {}",
        output.stdout
    );
    assert!(
        !tracking_ref_present().success(),
        "expected fetch with pruning enabled to prune stale remote-tracking refs"
    );
    assert!(
        opened
            .list_remote_branches(&gitcomet_core::services::CancellationToken::new())
            .expect("refresh remote branch list after pruning")
            .iter()
            .all(|branch| !(branch.remote == "origin" && branch.name == "feature")),
        "expected the backend refresh to omit the pruned tracking branch"
    );
    assert!(
        run_git_status(
            &work_repo,
            &["show-ref", "--verify", "--quiet", "refs/heads/feature"],
        )
        .success(),
        "pruning must preserve the local branch"
    );
    assert_eq!(
        feature_upstream(),
        "",
        "a successful pruning fetch must unlink the deleted upstream"
    );
    assert!(
        run_git_status(
            &work_repo,
            &[
                "show-ref",
                "--verify",
                "--quiet",
                "refs/tags/obsolete-remote-tag"
            ],
        )
        .success(),
        "expected branch pruning to preserve a locally present tag deleted from the remote"
    );

    run_git(
        &work_repo,
        &["update-ref", tracking_ref, feature_commit.as_str()],
    );
    assert!(
        tracking_ref_present().success(),
        "expected stale tracking ref recreation to succeed"
    );

    opened.fetch_all(true).expect("fetch all");
    assert!(
        !tracking_ref_present().success(),
        "expected fetch_all to prune stale remote-tracking refs"
    );
}

#[test]
fn fetch_remote_fetches_and_prunes_only_the_named_remote() {
    let _guard = remote_management_test_lock();
    let dir = tempfile::tempdir().expect("create tempdir");
    let root = dir.path();
    let work_repo = root.join("work");
    fs::create_dir_all(&work_repo).expect("create work repo dir");
    init_repo_with_user(&work_repo);
    fs::write(work_repo.join("file.txt"), "base\n").expect("write base file");
    run_git(&work_repo, &["add", "file.txt"]);
    run_git(&work_repo, &["commit", "-m", "base"]);

    for remote in ["origin", "fork"] {
        let remote_repo = root.join(format!("{remote}.git"));
        fs::create_dir_all(&remote_repo).expect("create remote repo dir");
        run_git(&remote_repo, &["init", "--bare"]);
        run_git(
            &work_repo,
            &["remote", "add", remote, &git_remote_url(&remote_repo)],
        );
        run_git(&work_repo, &["push", remote, "HEAD:refs/heads/stale"]);
        run_git(&work_repo, &["fetch", remote]);
        run_git(&remote_repo, &["update-ref", "-d", "refs/heads/stale"]);
        run_git(&work_repo, &["push", remote, "HEAD:refs/heads/fresh"]);
        run_git(
            &work_repo,
            &["update-ref", "-d", &format!("refs/remotes/{remote}/fresh")],
        );
    }
    let has_ref = |name: &str| {
        run_git_status(&work_repo, &["show-ref", "--verify", "--quiet", name]).success()
    };

    let opened = GixBackend.open(&work_repo).expect("open work repo");
    let output = opened
        .fetch_remote("origin", true)
        .expect("fetch origin with pruning");

    assert_eq!(output.exit_code, Some(0));
    assert_eq!(
        output.command,
        "git fetch --prune --no-prune-tags -- origin"
    );
    assert!(has_ref("refs/remotes/origin/fresh"));
    assert!(!has_ref("refs/remotes/origin/stale"));
    assert!(!has_ref("refs/remotes/fork/fresh"));
    assert!(has_ref("refs/remotes/fork/stale"));
}

#[test]
fn fetch_remote_fetches_the_remote_even_when_a_group_shares_its_name() {
    let _guard = remote_management_test_lock();
    let dir = tempfile::tempdir().expect("create tempdir");
    let root = dir.path();
    let work_repo = root.join("work");
    fs::create_dir_all(&work_repo).expect("create work repo dir");
    init_repo_with_user(&work_repo);
    fs::write(work_repo.join("file.txt"), "base\n").expect("write base file");
    run_git(&work_repo, &["add", "file.txt"]);
    run_git(&work_repo, &["commit", "-m", "base"]);
    for remote in ["origin", "fork"] {
        let remote_repo = root.join(format!("{remote}.git"));
        fs::create_dir_all(&remote_repo).expect("create remote repo dir");
        run_git(&remote_repo, &["init", "--bare"]);
        run_git(
            &work_repo,
            &["remote", "add", remote, &git_remote_url(&remote_repo)],
        );
        run_git(&work_repo, &["push", remote, "HEAD:refs/heads/main"]);
        run_git(
            &work_repo,
            &["update-ref", "-d", &format!("refs/remotes/{remote}/main")],
        );
    }
    // `git fetch --multiple` resolves a remote group before a remote.
    run_git(&work_repo, &["config", "remotes.origin", "fork"]);
    let has_ref = |name: &str| {
        run_git_status(&work_repo, &["show-ref", "--verify", "--quiet", name]).success()
    };

    GixBackend
        .open(&work_repo)
        .expect("open work repo")
        .fetch_remote("origin", true)
        .expect("fetch origin");

    assert!(has_ref("refs/remotes/origin/main"), "origin was fetched");
    assert!(!has_ref("refs/remotes/fork/main"), "the group was not");
}

#[test]
fn background_fetch_of_several_remotes_never_expands_a_remote_group() {
    let _guard = remote_management_test_lock();
    let dir = tempfile::tempdir().expect("create tempdir");
    let root = dir.path();
    let work_repo = root.join("work");
    fs::create_dir_all(&work_repo).expect("create work repo dir");
    init_repo_with_user(&work_repo);
    fs::write(work_repo.join("file.txt"), "base\n").expect("write base file");
    run_git(&work_repo, &["add", "file.txt"]);
    run_git(&work_repo, &["commit", "-m", "base"]);
    for remote in ["origin", "second", "paused"] {
        let remote_repo = root.join(format!("{remote}.git"));
        fs::create_dir_all(&remote_repo).expect("create remote repo dir");
        run_git(&remote_repo, &["init", "--bare"]);
        run_git(
            &work_repo,
            &["remote", "add", remote, &git_remote_url(&remote_repo)],
        );
        run_git(&work_repo, &["push", remote, "HEAD:refs/heads/main"]);
        run_git(
            &work_repo,
            &["update-ref", "-d", &format!("refs/remotes/{remote}/main")],
        );
    }
    run_git(&work_repo, &["config", "remotes.origin", "paused"]);
    let has_ref = |name: &str| {
        run_git_status(&work_repo, &["show-ref", "--verify", "--quiet", name]).success()
    };

    GixBackend
        .open(&work_repo)
        .expect("open work repo")
        .fetch_all_background_except(
            false,
            &["paused".to_string()],
            &gitcomet_core::services::CancellationToken::new(),
        )
        .expect("fetch origin and second");

    assert!(has_ref("refs/remotes/origin/main"), "origin was fetched");
    assert!(has_ref("refs/remotes/second/main"), "second was fetched");
    assert!(
        !has_ref("refs/remotes/paused/main"),
        "the skipped remote was not"
    );

    // A failure still names its remote, as `git fetch --multiple` would.
    run_git(
        &work_repo,
        &[
            "remote",
            "add",
            "offline",
            &git_remote_url(&root.join("missing.git")),
        ],
    );
    let error = GixBackend
        .open(&work_repo)
        .expect("open work repo")
        .fetch_all_background_except(
            false,
            &["paused".to_string()],
            &gitcomet_core::services::CancellationToken::new(),
        )
        .expect_err("offline cannot be fetched");
    let gitcomet_core::error::ErrorKind::Git(failure) = error.kind() else {
        panic!("{error:?}");
    };
    let stderr = String::from_utf8_lossy(failure.stderr());
    assert!(
        stderr.contains("error: could not fetch offline"),
        "{stderr}"
    );
    assert!(!stderr.contains("could not fetch origin"), "{stderr}");
}

// Pointing `origin` at a fork without the branch `origin/HEAD` names makes the
// pruning fetch leave that symref dangling, exactly as Git does.
#[test]
fn pruning_after_switching_to_a_fork_leaves_remote_branches_listable() {
    let _guard = remote_management_test_lock();
    let dir = tempfile::tempdir().expect("create tempdir");
    let root = dir.path();
    let upstream = root.join("upstream.git");
    let fork = root.join("fork.git");
    let work = root.join("work");
    for path in [&upstream, &fork, &work] {
        fs::create_dir_all(path).expect("create repo dir");
    }
    run_git(&upstream, &["init", "--bare", "-b", "main"]);
    run_git(&fork, &["init", "--bare", "-b", "master"]);

    run_git(&work, &["init", "-b", "main"]);
    configure_repo_with_user(&work);
    fs::write(work.join("file.txt"), "base\n").expect("write base file");
    run_git(&work, &["add", "file.txt"]);
    run_git(&work, &["commit", "-m", "base"]);
    run_git(
        &work,
        &["remote", "add", "origin", &git_remote_url(&upstream)],
    );
    run_git(&work, &["push", "-u", "origin", "main"]);
    run_git(&work, &["remote", "set-head", "origin", "main"]);
    run_git(&work, &["push", &git_remote_url(&fork), "main:master"]);
    run_git(&work, &["checkout", "-b", "upgrade_deps"]);
    run_git(
        &work,
        &["remote", "set-url", "origin", &git_remote_url(&fork)],
    );
    run_git(&work, &["push", "-u", "origin", "upgrade_deps"]);
    run_git(&work, &["pack-refs", "--all"]);

    let opened = GixBackend.open(&work).expect("open work repo");
    let cancellation = gitcomet_core::services::CancellationToken::new();
    let remote_branches = || {
        opened
            .list_remote_branches(&cancellation)
            .expect("list remote branches")
            .into_iter()
            .map(|branch| format!("{}/{}", branch.remote, branch.name))
            .collect::<Vec<_>>()
    };

    opened.fetch_all(true).expect("fetch with pruning");
    assert_eq!(
        run_git_capture(&work, &["symbolic-ref", "refs/remotes/origin/HEAD"]).trim(),
        "refs/remotes/origin/main"
    );
    assert!(
        !run_git_status(
            &work,
            &[
                "show-ref",
                "--verify",
                "--quiet",
                "refs/remotes/origin/main"
            ]
        )
        .success(),
        "the pruning pull must delete the branch origin/HEAD names"
    );
    assert_eq!(remote_branches(), ["origin/master", "origin/upgrade_deps"]);

    opened.fetch_all(true).expect("fetch all with pruning");
    assert_eq!(remote_branches(), ["origin/master", "origin/upgrade_deps"]);
}

#[test]
fn pruning_fetch_preserves_upstreams_outside_a_narrow_fetch_refspec() {
    let _guard = remote_management_test_lock();
    let dir = tempfile::tempdir().expect("create tempdir");
    let root = dir.path();

    let remote_repo = root.join("remote.git");
    let work_repo = root.join("work");
    fs::create_dir_all(&remote_repo).expect("create remote repo dir");
    fs::create_dir_all(&work_repo).expect("create work repo dir");

    run_git(&remote_repo, &["init", "--bare"]);
    init_repo_with_user(&work_repo);

    let remote_str = git_remote_url(&remote_repo);
    run_git(&work_repo, &["remote", "add", "origin", &remote_str]);
    fs::write(work_repo.join("file.txt"), "base\n").expect("write base file");
    run_git(&work_repo, &["add", "file.txt"]);
    run_git(
        &work_repo,
        &["-c", "commit.gpgsign=false", "commit", "-m", "base"],
    );
    run_git(&work_repo, &["push", "-u", "origin", "HEAD"]);
    let base = run_git_capture(&work_repo, &["rev-parse", "--abbrev-ref", "HEAD"])
        .trim()
        .to_string();

    run_git(&work_repo, &["checkout", "-b", "feature"]);
    run_git(&work_repo, &["push", "-u", "origin", "feature"]);

    // This clone only fetches the base branch. A missing origin/feature ref is
    // therefore not evidence that the remote deleted feature.
    run_git(
        &work_repo,
        &["config", "--unset-all", "remote.origin.fetch"],
    );
    let narrow_refspec = format!("+refs/heads/{base}:refs/remotes/origin/{base}");
    run_git(
        &work_repo,
        &["config", "--add", "remote.origin.fetch", &narrow_refspec],
    );
    run_git(
        &work_repo,
        &["update-ref", "-d", "refs/remotes/origin/feature"],
    );

    let backend = GixBackend;
    let opened = backend.open(&work_repo).expect("open work repo");
    opened
        .fetch_all(true)
        .expect("pruning fetch with narrow refspec");

    assert_eq!(
        run_git_capture(&work_repo, &["config", "--get", "branch.feature.remote"]).trim(),
        "origin",
        "fetch must preserve an upstream outside its authoritative refspec"
    );
    assert_eq!(
        run_git_capture(&work_repo, &["config", "--get", "branch.feature.merge"]).trim(),
        "refs/heads/feature"
    );
    let feature = opened
        .list_branches(&gitcomet_core::services::CancellationToken::new())
        .expect("list branches")
        .into_iter()
        .find(|branch| branch.name == "feature")
        .expect("feature branch");
    assert_eq!(
        feature.upstream, None,
        "an excluded, missing tracking ref is not a live upstream in the UI"
    );
}

#[test]
fn push_force_updates_remote_head_after_rewrite() {
    let _guard = remote_management_test_lock();
    let dir = tempfile::tempdir().expect("create tempdir");
    let root = dir.path();

    let remote_repo = root.join("remote.git");
    let work_repo = root.join("work");
    fs::create_dir_all(&remote_repo).expect("create remote repo dir");
    fs::create_dir_all(&work_repo).expect("create work repo dir");

    run_git(&remote_repo, &["init", "--bare", "-b", "main"]);
    run_git(&work_repo, &["init", "-b", "main"]);
    configure_repo_with_user(&work_repo);

    let remote_str = git_remote_url(&remote_repo);
    run_git(&work_repo, &["remote", "add", "origin", &remote_str]);

    fs::write(work_repo.join("file.txt"), "base\n").expect("write base file");
    run_git(&work_repo, &["add", "file.txt"]);
    run_git(
        &work_repo,
        &["-c", "commit.gpgsign=false", "commit", "-m", "base"],
    );
    run_git(&work_repo, &["push", "-u", "origin", "main"]);

    fs::write(work_repo.join("file.txt"), "base\nnext\n").expect("write updated file");
    run_git(&work_repo, &["add", "file.txt"]);
    run_git(
        &work_repo,
        &["-c", "commit.gpgsign=false", "commit", "-m", "next"],
    );
    run_git(&work_repo, &["push"]);

    let remote_head_before = run_git_capture(&remote_repo, &["rev-parse", "refs/heads/main"])
        .trim()
        .to_string();

    run_git(&work_repo, &["reset", "--hard", "HEAD~1"]);
    fs::write(work_repo.join("file.txt"), "base\nrewritten\n").expect("write rewritten file");
    run_git(&work_repo, &["add", "file.txt"]);
    run_git(
        &work_repo,
        &["-c", "commit.gpgsign=false", "commit", "-m", "rewritten"],
    );

    let local_head = run_git_capture(&work_repo, &["rev-parse", "HEAD"])
        .trim()
        .to_string();

    let backend = GixBackend;
    let opened = backend.open(&work_repo).expect("open work repo");
    opened.push_force_with_output().expect("force push");

    let remote_head_after = run_git_capture(&remote_repo, &["rev-parse", "refs/heads/main"])
        .trim()
        .to_string();
    assert_ne!(remote_head_before, remote_head_after);
    assert_eq!(remote_head_after, local_head);
}

#[test]
fn push_force_with_output_uses_tracked_upstream_when_branch_names_differ() {
    let _guard = remote_management_test_lock();
    let dir = tempfile::tempdir().expect("create tempdir");
    let root = dir.path();

    let remote_repo = root.join("remote.git");
    let work_repo = root.join("work");
    fs::create_dir_all(&remote_repo).expect("create remote repo dir");
    fs::create_dir_all(&work_repo).expect("create work repo dir");

    run_git(&remote_repo, &["init", "--bare", "-b", "main"]);
    run_git(&work_repo, &["init", "-b", "main"]);
    configure_repo_with_user(&work_repo);

    let remote_str = git_remote_url(&remote_repo);
    run_git(&work_repo, &["remote", "add", "origin", &remote_str]);
    run_git(&work_repo, &["config", "push.default", "simple"]);

    fs::write(work_repo.join("file.txt"), "base\n").expect("write base file");
    run_git(&work_repo, &["add", "file.txt"]);
    run_git(
        &work_repo,
        &["-c", "commit.gpgsign=false", "commit", "-m", "base"],
    );
    run_git(&work_repo, &["push", "-u", "origin", "main"]);

    run_git(&work_repo, &["checkout", "-b", "main2"]);
    run_git(
        &work_repo,
        &["branch", "--set-upstream-to", "origin/main", "main2"],
    );

    fs::write(work_repo.join("file.txt"), "base\nnext\n").expect("write updated file");
    run_git(&work_repo, &["add", "file.txt"]);
    run_git(
        &work_repo,
        &["-c", "commit.gpgsign=false", "commit", "-m", "next"],
    );
    run_git(&work_repo, &["push", "origin", "HEAD:refs/heads/main"]);
    run_git(&work_repo, &["fetch", "origin"]);

    run_git(&work_repo, &["reset", "--hard", "HEAD~1"]);
    fs::write(work_repo.join("file.txt"), "base\nrewritten\n").expect("write rewritten file");
    run_git(&work_repo, &["add", "file.txt"]);
    run_git(
        &work_repo,
        &["-c", "commit.gpgsign=false", "commit", "-m", "rewritten"],
    );

    let local_head = run_git_capture(&work_repo, &["rev-parse", "HEAD"])
        .trim()
        .to_string();

    let backend = GixBackend;
    let opened = backend.open(&work_repo).expect("open work repo");
    let output = opened
        .push_force_with_output()
        .expect("force push tracked upstream");
    assert_eq!(output.exit_code, Some(0));

    let remote_head = run_git_capture(&remote_repo, &["rev-parse", "refs/heads/main"])
        .trim()
        .to_string();
    assert_eq!(remote_head, local_head);
}

#[test]
fn pull_non_output_supports_all_modes_when_upstream_exists() {
    let _guard = remote_management_test_lock();
    let dir = tempfile::tempdir().expect("create tempdir");
    let root = dir.path();

    let origin = root.join("origin.git");
    let repo_a = root.join("repo-a");
    let repo_b = root.join("repo-b");
    fs::create_dir_all(&origin).expect("create origin dir");
    fs::create_dir_all(&repo_a).expect("create repo-a dir");

    run_git(&origin, &["init", "--bare", "-b", "main"]);

    run_git(&repo_a, &["init", "-b", "main"]);
    configure_repo_with_user(&repo_a);
    fs::write(repo_a.join("a.txt"), "one\n").expect("write initial file");
    run_git(&repo_a, &["add", "a.txt"]);
    run_git(
        &repo_a,
        &["-c", "commit.gpgsign=false", "commit", "-m", "init"],
    );
    let origin_url = git_remote_url(&origin);
    run_git(&repo_a, &["remote", "add", "origin", origin_url.as_str()]);
    run_git(&repo_a, &["push", "-u", "origin", "main"]);

    run_git(
        root,
        &[
            "clone",
            origin_url.as_str(),
            repo_b.to_string_lossy().as_ref(),
        ],
    );
    configure_repo_with_user(&repo_b);

    fs::write(repo_a.join("a.txt"), "one\ntwo\n").expect("write updated file");
    run_git(&repo_a, &["add", "a.txt"]);
    run_git(
        &repo_a,
        &["-c", "commit.gpgsign=false", "commit", "-m", "second"],
    );
    run_git(&repo_a, &["push"]);

    let backend = GixBackend;
    let opened_b = backend.open(&repo_b).expect("open repo-b");
    let stale_target = run_git_capture(&repo_b, &["rev-parse", "HEAD"])
        .trim()
        .to_string();
    run_git(
        &repo_b,
        &["update-ref", "refs/remotes/origin/deleted", &stale_target],
    );
    opened_b
        .pull(PullMode::Default, PullFetchScope::UpstreamBranch)
        .expect("pull without pruning stale tracking refs");
    assert!(
        run_git_status(
            &repo_b,
            &[
                "show-ref",
                "--verify",
                "--quiet",
                "refs/remotes/origin/deleted",
            ],
        )
        .success(),
        "Pull must leave stale remote-tracking refs for Fetch All"
    );
    opened_b
        .pull(
            PullMode::FastForwardIfPossible,
            PullFetchScope::UpstreamBranch,
        )
        .expect("pull ff-if-possible");
    opened_b
        .pull(PullMode::Merge, PullFetchScope::UpstreamBranch)
        .expect("pull merge");
    opened_b
        .pull(PullMode::FastForwardOnly, PullFetchScope::UpstreamBranch)
        .expect("pull ff-only");
    opened_b
        .pull(PullMode::Rebase, PullFetchScope::UpstreamBranch)
        .expect("pull rebase");
    opened_b
        .pull(PullMode::Default, PullFetchScope::UpstreamBranch)
        .expect("pull default");
}

#[test]
fn failed_pull_preserves_a_deleted_upstreams_configuration_and_tracking_ref() {
    let _guard = remote_management_test_lock();
    let dir = tempfile::tempdir().expect("create tempdir");
    let root = dir.path();

    let remote_repo = root.join("origin.git");
    let work_repo = root.join("work");
    fs::create_dir_all(&remote_repo).expect("create remote repo dir");
    fs::create_dir_all(&work_repo).expect("create work repo dir");
    run_git(&remote_repo, &["init", "--bare", "-b", "main"]);
    run_git(&work_repo, &["init", "-b", "main"]);
    configure_repo_with_user(&work_repo);

    fs::write(work_repo.join("file.txt"), "base\n").expect("write base file");
    run_git(&work_repo, &["add", "file.txt"]);
    run_git(
        &work_repo,
        &["-c", "commit.gpgsign=false", "commit", "-m", "base"],
    );
    let remote_url = git_remote_url(&remote_repo);
    run_git(
        &work_repo,
        &["remote", "add", "origin", remote_url.as_str()],
    );
    run_git(&work_repo, &["push", "-u", "origin", "main"]);

    let backend = GixBackend;
    let opened = backend.open(&work_repo).expect("open work repo");
    run_git(&remote_repo, &["update-ref", "-d", "refs/heads/main"]);

    opened
        .pull(PullMode::Default, PullFetchScope::UpstreamBranch)
        .expect_err("pull must fail after its upstream is deleted");

    assert!(
        run_git_status(
            &work_repo,
            &[
                "show-ref",
                "--verify",
                "--quiet",
                "refs/remotes/origin/main",
            ],
        )
        .success(),
        "Pull must leave pruning to Fetch All"
    );
    assert!(
        run_git_status(&work_repo, &["config", "--get", "branch.main.remote"],).success(),
        "a failed Pull must preserve the configured upstream"
    );
    assert!(
        run_git_status(
            &work_repo,
            &["show-ref", "--verify", "--quiet", "refs/heads/main"],
        )
        .success(),
        "a failed Pull must preserve the local branch"
    );
}

#[test]
fn failed_pull_preserves_an_upstream_whose_tracking_ref_was_already_missing() {
    let _guard = remote_management_test_lock();
    let dir = tempfile::tempdir().expect("create tempdir");
    let (remote_repo, work_repo) = init_work_repo_with_remote(dir.path(), "origin");

    assert!(
        ref_exists(&remote_repo, "refs/heads/main"),
        "the upstream branch must still exist at the real remote endpoint"
    );
    run_git(
        &work_repo,
        &["update-ref", "-d", "refs/remotes/origin/main"],
    );
    let unavailable_url = git_remote_url(&dir.path().join("unavailable.git"));
    run_git(
        &work_repo,
        &["remote", "set-url", "origin", unavailable_url.as_str()],
    );

    let backend = GixBackend;
    let opened = backend.open(&work_repo).expect("open work repo");
    let error = opened
        .pull(PullMode::Default, PullFetchScope::UpstreamBranch)
        .expect_err("an unavailable remote must fail the pull");

    assert!(
        !error.to_string().contains("no longer exists"),
        "the original transport failure must not be reclassified as a deletion: {error}"
    );
    assert_eq!(
        run_git_capture(&work_repo, &["config", "--get", "branch.main.remote"]).trim(),
        "origin",
        "a failed fetch cannot prove that an already-untracked upstream was deleted"
    );
    assert_eq!(
        run_git_capture(&work_repo, &["config", "--get", "branch.main.merge"]).trim(),
        "refs/heads/main"
    );
    assert!(
        ref_exists(&work_repo, "refs/heads/main"),
        "the local branch must survive the network failure"
    );
    assert!(
        ref_exists(&remote_repo, "refs/heads/main"),
        "the live remote branch must be untouched"
    );
}

#[test]
fn push_without_origin_uses_first_remote_name_for_upstream() {
    let _guard = remote_management_test_lock();
    let dir = tempfile::tempdir().expect("create tempdir");
    let root = dir.path();

    let remote_repo = root.join("backup.git");
    let work_repo = root.join("work");
    fs::create_dir_all(&remote_repo).expect("create remote repo dir");
    fs::create_dir_all(&work_repo).expect("create work repo dir");

    run_git(&remote_repo, &["init", "--bare"]);
    init_repo_with_user(&work_repo);

    let remote_str = git_remote_url(&remote_repo);
    run_git(&work_repo, &["remote", "add", "backup", &remote_str]);

    fs::write(work_repo.join("file.txt"), "base\n").expect("write base file");
    run_git(&work_repo, &["add", "file.txt"]);
    run_git(
        &work_repo,
        &["-c", "commit.gpgsign=false", "commit", "-m", "base"],
    );

    run_git(&work_repo, &["checkout", "-b", "feature"]);
    fs::write(work_repo.join("feature.txt"), "feature\n").expect("write feature file");
    run_git(&work_repo, &["add", "feature.txt"]);
    run_git(
        &work_repo,
        &["-c", "commit.gpgsign=false", "commit", "-m", "feature"],
    );

    let backend = GixBackend;
    let opened = backend.open(&work_repo).expect("open work repo");
    opened.push_with_output().expect("push branch");

    let upstream = run_git_capture(
        &work_repo,
        &[
            "for-each-ref",
            "--format=%(upstream:short)",
            "refs/heads/feature",
        ],
    )
    .trim()
    .to_string();
    assert_eq!(upstream, "backup/feature");
}

#[test]
fn pull_without_remotes_on_local_branch_returns_error() {
    let _guard = remote_management_test_lock();
    let dir = tempfile::tempdir().expect("create tempdir");
    let repo = dir.path();
    init_repo_with_user(repo);

    fs::write(repo.join("a.txt"), "one\n").expect("write file");
    run_git(repo, &["add", "a.txt"]);
    run_git(
        repo,
        &["-c", "commit.gpgsign=false", "commit", "-m", "init"],
    );

    let backend = GixBackend;
    let opened = backend.open(repo).expect("open repository");
    assert!(
        opened
            .pull(PullMode::Default, PullFetchScope::UpstreamBranch)
            .is_err()
    );
}

#[test]
fn pull_on_detached_head_returns_error() {
    let _guard = remote_management_test_lock();
    let dir = tempfile::tempdir().expect("create tempdir");
    let repo = dir.path();
    init_repo_with_user(repo);

    fs::write(repo.join("a.txt"), "one\n").expect("write file");
    run_git(repo, &["add", "a.txt"]);
    run_git(
        repo,
        &["-c", "commit.gpgsign=false", "commit", "-m", "init"],
    );
    run_git(repo, &["checkout", "--detach", "HEAD"]);

    let backend = GixBackend;
    let opened = backend.open(repo).expect("open repository");
    assert!(
        opened
            .pull(PullMode::Default, PullFetchScope::UpstreamBranch)
            .is_err()
    );
}

#[test]
fn pull_local_branch_does_not_require_a_named_remote() {
    let _guard = remote_management_test_lock();
    let dir = tempfile::tempdir().expect("create tempdir");
    let repo = dir.path();
    init_repo_with_user(repo);
    run_git(repo, &["branch", "-m", "main"]);

    fs::write(repo.join("base.txt"), "base\n").expect("write base file");
    run_git(repo, &["add", "base.txt"]);
    run_git(
        repo,
        &["-c", "commit.gpgsign=false", "commit", "-m", "base"],
    );
    run_git(repo, &["checkout", "-b", "dev"]);
    fs::write(repo.join("dev.txt"), "dev\n").expect("write dev file");
    run_git(repo, &["add", "dev.txt"]);
    run_git(repo, &["-c", "commit.gpgsign=false", "commit", "-m", "dev"]);
    run_git(repo, &["checkout", "main"]);

    let backend = GixBackend;
    let opened = backend.open(repo).expect("open repository");
    let output = opened
        .pull_branch_with_output(".", "dev")
        .expect("pull local branch without a named remote");

    assert_eq!(output.exit_code, Some(0));
    assert!(repo.join("dev.txt").exists(), "expected dev to be merged");
}

/// `main` and `dev` both rewrite base.txt, so integrating one into the other conflicts.
fn init_conflicting_local_branches(repo: &Path) {
    init_repo_with_user(repo);
    run_git(repo, &["branch", "-m", "main"]);
    fs::write(repo.join("base.txt"), "base\n").expect("write base file");
    run_git(repo, &["add", "base.txt"]);
    run_git(repo, &["commit", "-m", "base"]);
    run_git(repo, &["checkout", "-b", "dev"]);
    fs::write(repo.join("base.txt"), "dev\n").expect("write dev change");
    run_git(repo, &["commit", "-am", "dev"]);
    run_git(repo, &["checkout", "main"]);
    fs::write(repo.join("base.txt"), "main\n").expect("write main change");
    run_git(repo, &["commit", "-am", "main"]);
}

fn stopped_at_conflicts_detail(error: &gitcomet_core::error::Error) -> String {
    match error.kind() {
        ErrorKind::Git(failure) if failure.id() == GitFailureId::StoppedAtConflicts => {
            failure.detail().expect("conflict detail").to_string()
        }
        other => panic!("expected a stopped-at-conflicts failure, got {other:?}"),
    }
}

#[test]
fn pull_local_branch_stopped_at_conflicts_says_so() {
    let _guard = remote_management_test_lock();
    let dir = tempfile::tempdir().expect("create tempdir");
    let repo = dir.path();
    init_conflicting_local_branches(repo);

    let backend = GixBackend;
    let opened = backend.open(repo).expect("open repository");
    let error = opened
        .pull_branch_with_output(".", "dev")
        .expect_err("conflicting pull");

    let detail = stopped_at_conflicts_detail(&error);
    assert!(
        detail.starts_with(
            "Merge conflict in base.txt. Resolve it, then commit, or abort the merge."
        ),
        "{detail}"
    );
    // Git's own output follows, conflict lines included.
    assert!(detail.contains("CONFLICT (content)"), "{detail}");
    assert!(repo.join(".git/MERGE_HEAD").exists());

    // With the merge in progress git refuses to pull; that is a plain failure.
    let error = opened
        .pull_branch_with_output(".", "dev")
        .expect_err("pull during a merge");
    assert!(
        matches!(error.kind(), ErrorKind::Git(failure) if failure.id() == GitFailureId::CommandFailed),
        "{error:?}"
    );
}

#[test]
fn pull_rebase_stopped_at_conflicts_says_so() {
    let _guard = remote_management_test_lock();
    let dir = tempfile::tempdir().expect("create tempdir");
    let repo = dir.path();
    init_conflicting_local_branches(repo);
    run_git(repo, &["branch", "--set-upstream-to=dev", "main"]);

    let backend = GixBackend;
    let opened = backend.open(repo).expect("open repository");
    let error = opened
        .pull(PullMode::Rebase, PullFetchScope::UpstreamBranch)
        .expect_err("conflicting rebase pull");

    let detail = stopped_at_conflicts_detail(&error);
    assert!(
        detail.starts_with(
            "Rebase stopped at a conflict in base.txt. Resolve it and continue the rebase, or abort it."
        ),
        "{detail}"
    );
}

#[test]
fn pull_stopped_at_conflicts_keeps_a_local_branch_upstream() {
    let _guard = remote_management_test_lock();
    let dir = tempfile::tempdir().expect("create tempdir");
    let origin = dir.path().join("origin");
    let clone = dir.path().join("clone");
    fs::create_dir(&origin).expect("create origin");
    init_repo_with_user(&origin);
    run_git(&origin, &["branch", "-m", "main"]);
    fs::write(origin.join("base.txt"), "base\n").expect("write base");
    run_git(&origin, &["add", "base.txt"]);
    run_git(&origin, &["commit", "-m", "base"]);
    run_git(&origin, &["checkout", "-b", "feature"]);
    fs::write(origin.join("base.txt"), "origin\n").expect("write origin change");
    run_git(&origin, &["commit", "-am", "origin feature"]);
    run_git(&origin, &["checkout", "main"]);

    let origin_url = origin.to_string_lossy().to_string();
    run_git(dir.path(), &["clone", "-q", &origin_url, "clone"]);
    run_git(&clone, &["config", "user.email", "you@example.com"]);
    run_git(&clone, &["config", "user.name", "You"]);
    run_git(&clone, &["config", "commit.gpgsign", "false"]);
    run_git(
        &clone,
        &["checkout", "-q", "-b", "feature", "--track", "main"],
    );
    fs::write(clone.join("base.txt"), "local\n").expect("write local change");
    run_git(&clone, &["commit", "-am", "local feature"]);
    run_git(&clone, &["checkout", "main"]);
    fs::write(clone.join("base.txt"), "main\n").expect("write main change");
    run_git(&clone, &["commit", "-am", "local main"]);
    run_git(&clone, &["checkout", "feature"]);

    let backend = GixBackend;
    let opened = backend.open(&clone).expect("open repository");
    let error = opened
        .pull(PullMode::Merge, PullFetchScope::UpstreamBranch)
        .expect_err("conflicting pull");
    stopped_at_conflicts_detail(&error);
    run_git(&clone, &["merge", "--abort"]);

    assert_eq!(
        run_git_capture(&clone, &["config", "branch.feature.remote"]).trim(),
        ".",
        "a pull that stopped at conflicts must not rewrite the branch's tracking"
    );
}

#[test]
fn pull_after_a_committed_cherry_pick_step_still_reports_conflicts() {
    let _guard = remote_management_test_lock();
    let dir = tempfile::tempdir().expect("create tempdir");
    let repo = dir.path();
    init_conflicting_local_branches(repo);
    // A two-commit cherry-pick that stops at its first, conflicting, step.
    run_git(repo, &["checkout", "-q", "-b", "side", "main~1"]);
    fs::write(repo.join("base.txt"), "side\n").expect("write side change");
    run_git(repo, &["commit", "-am", "side A"]);
    fs::write(repo.join("extra.txt"), "x\n").expect("write extra");
    run_git(repo, &["add", "extra.txt"]);
    run_git(repo, &["commit", "-m", "side B"]);
    run_git(repo, &["checkout", "-q", "main"]);
    assert!(!run_git_status(repo, &["cherry-pick", "side~1", "side"]).success());
    fs::write(repo.join("base.txt"), "resolved\n").expect("resolve");
    run_git(repo, &["add", "base.txt"]);
    // Committing the step clears CHERRY_PICK_HEAD but keeps .git/sequencer.
    run_git(repo, &["commit", "--no-edit"]);
    assert!(repo.join(".git/sequencer").exists());

    let backend = GixBackend;
    let opened = backend.open(repo).expect("open repository");
    let error = opened
        .pull_branch_with_output(".", "dev")
        .expect_err("conflicting pull");
    stopped_at_conflicts_detail(&error);
}

#[test]
fn pull_with_rerere_resolved_conflicts_reports_the_merge_in_progress() {
    let _guard = remote_management_test_lock();
    let dir = tempfile::tempdir().expect("create tempdir");
    let repo = dir.path();
    init_conflicting_local_branches(repo);
    run_git(repo, &["config", "rerere.enabled", "true"]);
    run_git(repo, &["config", "rerere.autoUpdate", "true"]);
    // Record a resolution, then undo the merge so the conflict recurs.
    assert!(!run_git_status(repo, &["merge", "dev"]).success());
    fs::write(repo.join("base.txt"), "resolved\n").expect("resolve");
    run_git(repo, &["add", "base.txt"]);
    run_git(repo, &["commit", "--no-edit"]);
    run_git(repo, &["reset", "-q", "--hard", "HEAD~1"]);

    let backend = GixBackend;
    let opened = backend.open(repo).expect("open repository");
    let error = opened
        .pull_branch_with_output(".", "dev")
        .expect_err("pull stopped by rerere");
    let detail = stopped_at_conflicts_detail(&error);
    assert!(detail.contains("base.txt"), "{detail}");
    assert!(repo.join(".git/MERGE_HEAD").exists());
}

/// `-c color.ui=false` loses to a user's `color.diff=always`, so the diffstat
/// a merge, squash or pull prints reached the command log in colour escapes.
#[test]
fn integrating_commands_print_no_colour_under_color_diff_always() {
    let _guard = remote_management_test_lock();
    let dir = tempfile::tempdir().expect("create tempdir");
    let repo = dir.path();
    init_repo_with_user(repo);
    run_git(repo, &["branch", "-m", "main"]);
    fs::write(repo.join("base.txt"), "base\n").expect("write base file");
    run_git(repo, &["add", "base.txt"]);
    run_git(repo, &["commit", "-m", "base"]);
    run_git(repo, &["checkout", "-b", "dev"]);
    fs::write(repo.join("base.txt"), "base\ndev\n").expect("write dev change");
    run_git(repo, &["commit", "-am", "dev"]);
    run_git(repo, &["checkout", "main"]);
    run_git(repo, &["config", "color.diff", "always"]);

    let opened = GixBackend.open(repo).expect("open repository");
    let merged = opened
        .merge_ref_with_output("dev", &MergeOptions::default())
        .expect("merge");
    run_git(repo, &["reset", "-q", "--hard", "HEAD~1"]);
    let squashed = opened.squash_ref_with_output("dev").expect("squash");
    run_git(repo, &["reset", "-q", "--hard", "HEAD"]);
    let pulled = opened.pull_branch_with_output(".", "dev").expect("pull");
    for (what, output) in [("merge", merged), ("squash", squashed), ("pull", pulled)] {
        assert!(output.stdout.contains("base.txt"), "{what}: {output:?}");
        assert!(!output.stdout.contains('\x1b'), "{what}: {output:?}");
    }
}

#[test]
fn merge_ref_without_fast_forward_creates_a_merge_commit_where_fast_forward_would_not() {
    let _guard = remote_management_test_lock();
    for (fast_forward, expected_command, expected_parents) in [
        (MergeFastForward::Allow, "git merge --ff --no-edit dev", 1),
        (
            MergeFastForward::Never,
            "git merge --no-ff --no-edit dev",
            2,
        ),
    ] {
        let dir = tempfile::tempdir().expect("create tempdir");
        let repo = dir.path();
        init_repo_with_user(repo);
        run_git(repo, &["branch", "-m", "main"]);
        fs::write(repo.join("base.txt"), "base\n").expect("write base file");
        run_git(repo, &["add", "base.txt"]);
        run_git(repo, &["commit", "-m", "base"]);
        run_git(repo, &["checkout", "-b", "dev"]);
        fs::write(repo.join("base.txt"), "base\ndev\n").expect("write dev change");
        run_git(repo, &["commit", "-am", "dev"]);
        run_git(repo, &["checkout", "main"]);

        let opened = GixBackend.open(repo).expect("open repository");
        let output = opened
            .merge_ref_with_output(
                "dev",
                &MergeOptions {
                    fast_forward,
                    ..MergeOptions::default()
                },
            )
            .expect("merge");

        assert_eq!(output.command, expected_command);
        let parents = run_git_capture(repo, &["rev-list", "--parents", "-n", "1", "HEAD"]);
        assert_eq!(
            parents.split_whitespace().count() - 1,
            expected_parents,
            "{fast_forward:?}: {parents}"
        );
        assert_eq!(
            run_git_capture(repo, &["rev-parse", "HEAD^{tree}"]),
            run_git_capture(repo, &["rev-parse", "dev^{tree}"])
        );
    }
}

#[test]
fn merge_ref_stopped_at_conflicts_says_so() {
    let _guard = remote_management_test_lock();
    let dir = tempfile::tempdir().expect("create tempdir");
    let repo = dir.path();
    init_conflicting_local_branches(repo);

    let backend = GixBackend;
    let opened = backend.open(repo).expect("open repository");
    let error = opened
        .merge_ref_with_output("dev", &MergeOptions::default())
        .expect_err("conflicting merge");

    let detail = stopped_at_conflicts_detail(&error);
    assert!(
        detail.starts_with("Merge conflict in base.txt."),
        "{detail}"
    );
}

#[test]
fn merge_ref_takes_a_message_and_a_hook_choice() {
    let _guard = remote_management_test_lock();
    let dir = tempfile::tempdir().expect("create tempdir");
    let repo = dir.path();
    init_conflicting_local_branches(repo);
    run_git(repo, &["reset", "-q", "--hard", "HEAD~1"]);
    gitcomet_core::test_support::script::install_hook(repo, "commit-msg", "#!/bin/sh\nexit 1\n");
    let opened = GixBackend.open(repo).expect("open repository");
    let options = |hooks| MergeOptions {
        fast_forward: MergeFastForward::Never,
        message: Some("Merge branch 'dev' into main".to_owned()),
        hooks,
    };

    opened
        .merge_ref_with_output("dev", &options(GitHooks::Run))
        .expect_err("the commit-msg hook refuses the merge commit");
    run_git(repo, &["merge", "--abort"]);
    let output = opened
        .merge_ref_with_output("dev", &options(GitHooks::Skip))
        .expect("merge without hooks");

    assert_eq!(
        output.command,
        "git merge --no-ff --no-edit --no-verify -m <message> dev"
    );
    assert_eq!(
        run_git_capture(repo, &["log", "-1", "--format=%P"])
            .split_whitespace()
            .count(),
        2
    );
    assert_eq!(
        run_git_capture(repo, &["log", "-1", "--format=%s"]).trim(),
        "Merge branch 'dev' into main"
    );
}

#[test]
fn merge_ref_fast_forward_only_refuses_a_diverged_branch_and_changes_nothing() {
    let _guard = remote_management_test_lock();
    let dir = tempfile::tempdir().expect("create tempdir");
    let repo = dir.path();
    init_conflicting_local_branches(repo);
    let before = run_git_capture(repo, &["rev-parse", "HEAD"]);
    let opened = GixBackend.open(repo).expect("open repository");
    let only = MergeOptions {
        fast_forward: MergeFastForward::Only,
        ..MergeOptions::default()
    };

    let error = opened
        .merge_ref_with_output("dev", &only)
        .expect_err("not a fast-forward");

    assert!(
        matches!(error.kind(), ErrorKind::Git(failure) if failure.id() == GitFailureId::CommandFailed),
        "{error}"
    );
    assert_eq!(run_git_capture(repo, &["rev-parse", "HEAD"]), before);
    assert!(!repo.join(".git/MERGE_HEAD").exists());

    run_git(repo, &["reset", "-q", "--hard", "HEAD~1"]);
    let output = opened
        .merge_ref_with_output("dev", &only)
        .expect("fast-forward");
    assert_eq!(output.command, "git merge --ff-only --no-edit dev");
    assert_eq!(
        run_git_capture(repo, &["rev-parse", "HEAD"]),
        run_git_capture(repo, &["rev-parse", "dev"])
    );
}

#[test]
fn squash_ref_stopped_at_conflicts_says_so_without_a_merge_in_progress() {
    let _guard = remote_management_test_lock();
    let dir = tempfile::tempdir().expect("create tempdir");
    let repo = dir.path();
    init_conflicting_local_branches(repo);

    let opened = GixBackend.open(repo).expect("open repository");
    let error = opened
        .squash_ref_with_output("dev")
        .expect_err("conflicting squash");

    let detail = stopped_at_conflicts_detail(&error);
    assert!(
        detail.starts_with("Squash conflict in base.txt."),
        "{detail}"
    );
    assert!(!repo.join(".git/MERGE_HEAD").exists());

    let again = opened
        .squash_ref_with_output("dev")
        .expect_err("unmerged files refuse a second squash");
    assert!(
        matches!(again.kind(), ErrorKind::Git(failure) if failure.id() == GitFailureId::CommandFailed),
        "{again}"
    );
}

#[test]
fn pull_branch_with_output_merges_named_remote_branch() {
    let _guard = remote_management_test_lock();
    let dir = tempfile::tempdir().expect("create tempdir");
    let root = dir.path();

    let remote_repo = root.join("remote.git");
    let work_repo = root.join("work");
    fs::create_dir_all(&remote_repo).expect("create remote repo dir");
    fs::create_dir_all(&work_repo).expect("create work repo dir");

    run_git(&remote_repo, &["init", "--bare", "-b", "main"]);
    run_git(&work_repo, &["init", "-b", "main"]);
    configure_repo_with_user(&work_repo);

    let remote_str = git_remote_url(&remote_repo);
    run_git(&work_repo, &["remote", "add", "origin", &remote_str]);

    fs::write(work_repo.join("file.txt"), "base\n").expect("write base file");
    run_git(&work_repo, &["add", "file.txt"]);
    run_git(
        &work_repo,
        &["-c", "commit.gpgsign=false", "commit", "-m", "base"],
    );
    run_git(&work_repo, &["push", "-u", "origin", "main"]);

    run_git(&work_repo, &["checkout", "-b", "feature"]);
    fs::write(work_repo.join("feature.txt"), "feature\n").expect("write feature file");
    run_git(&work_repo, &["add", "feature.txt"]);
    run_git(
        &work_repo,
        &["-c", "commit.gpgsign=false", "commit", "-m", "feature"],
    );
    run_git(&work_repo, &["push", "-u", "origin", "feature"]);
    run_git(&work_repo, &["checkout", "main"]);

    let stale_target = run_git_capture(&work_repo, &["rev-parse", "HEAD"])
        .trim()
        .to_string();
    run_git(
        &work_repo,
        &["update-ref", "refs/remotes/origin/deleted", &stale_target],
    );

    let backend = GixBackend;
    let opened = backend.open(&work_repo).expect("open work repo");
    let output = opened
        .pull_branch_with_output("origin", "feature")
        .expect("pull branch with output");
    assert_eq!(output.exit_code, Some(0));
    assert!(
        run_git_status(
            &work_repo,
            &[
                "show-ref",
                "--verify",
                "--quiet",
                "refs/remotes/origin/deleted",
            ],
        )
        .success(),
        "Pull into current must preserve unrelated tracking refs"
    );

    let merged = run_git_capture(&work_repo, &["show-ref", "--verify", "refs/heads/main"]);
    assert!(
        !merged.trim().is_empty(),
        "expected main branch to remain valid"
    );

    run_git(&remote_repo, &["update-ref", "-d", "refs/heads/feature"]);
    let error = opened
        .pull_branch_with_output("origin", "feature")
        .expect_err("deleted remote branch should not be merged");
    assert!(
        error.to_string().contains("refs/heads/feature"),
        "the failed command must name the requested branch: {error}"
    );
    assert!(
        run_git_status(
            &work_repo,
            &[
                "show-ref",
                "--verify",
                "--quiet",
                "refs/remotes/origin/feature",
            ],
        )
        .success(),
        "Pull must leave the deleted requested branch for Fetch All to prune"
    );
}

#[test]
fn pull_preserves_tags_and_tracking_refs_from_explicit_fetch_refspecs() {
    let _guard = remote_management_test_lock();
    let dir = tempfile::tempdir().expect("create tempdir");
    let root = dir.path();

    let remote_repo = root.join("remote.git");
    let work_repo = root.join("work");
    fs::create_dir_all(&remote_repo).expect("create remote repo dir");
    fs::create_dir_all(&work_repo).expect("create work repo dir");
    run_git(&remote_repo, &["init", "--bare", "-b", "main"]);
    run_git(&work_repo, &["init", "-b", "main"]);
    configure_repo_with_user(&work_repo);

    fs::write(work_repo.join("file.txt"), "base\n").expect("write base file");
    run_git(&work_repo, &["add", "file.txt"]);
    run_git(
        &work_repo,
        &["-c", "commit.gpgsign=false", "commit", "-m", "base"],
    );
    let remote_url = git_remote_url(&remote_repo);
    run_git(
        &work_repo,
        &["remote", "add", "origin", remote_url.as_str()],
    );
    run_git(&work_repo, &["push", "-u", "origin", "main"]);

    run_git(
        &work_repo,
        &[
            "config",
            "--add",
            "remote.origin.fetch",
            "+refs/tags/*:refs/tags/*",
        ],
    );
    run_git(&work_repo, &["update-ref", "refs/tags/local-only", "HEAD"]);
    run_git(
        &work_repo,
        &["update-ref", "refs/remotes/origin/deleted", "HEAD"],
    );

    let backend = GixBackend;
    let opened = backend.open(&work_repo).expect("open work repo");
    opened
        .pull(PullMode::Default, PullFetchScope::UpstreamBranch)
        .expect("pull without pruning");

    assert!(
        run_git_status(
            &work_repo,
            &["show-ref", "--verify", "--quiet", "refs/tags/local-only"],
        )
        .success(),
        "branch pruning must never delete a tag selected by a configured refspec"
    );
    assert!(
        run_git_status(
            &work_repo,
            &[
                "show-ref",
                "--verify",
                "--quiet",
                "refs/remotes/origin/deleted",
            ],
        )
        .success(),
        "Pull must leave stale remote-tracking branches for Fetch All"
    );
}

#[test]
fn pull_branch_fetches_a_requested_branch_excluded_by_remote_refspecs() {
    let _guard = remote_management_test_lock();
    let dir = tempfile::tempdir().expect("create tempdir");
    let root = dir.path();

    let remote_repo = root.join("remote.git");
    let work_repo = root.join("work");
    let publisher_repo = root.join("publisher");
    fs::create_dir_all(&remote_repo).expect("create remote repo dir");
    fs::create_dir_all(&work_repo).expect("create work repo dir");
    run_git(&remote_repo, &["init", "--bare", "-b", "main"]);
    run_git(&work_repo, &["init", "-b", "main"]);
    configure_repo_with_user(&work_repo);

    fs::write(work_repo.join("base.txt"), "base\n").expect("write base file");
    run_git(&work_repo, &["add", "base.txt"]);
    run_git(
        &work_repo,
        &["-c", "commit.gpgsign=false", "commit", "-m", "base"],
    );
    let remote_url = git_remote_url(&remote_repo);
    run_git(
        &work_repo,
        &["remote", "add", "origin", remote_url.as_str()],
    );
    run_git(&work_repo, &["push", "-u", "origin", "main"]);
    run_git(&work_repo, &["checkout", "-b", "feature"]);
    fs::write(work_repo.join("feature.txt"), "old\n").expect("write feature file");
    run_git(&work_repo, &["add", "feature.txt"]);
    run_git(
        &work_repo,
        &["-c", "commit.gpgsign=false", "commit", "-m", "old feature"],
    );
    run_git(&work_repo, &["push", "-u", "origin", "feature"]);
    run_git(&work_repo, &["checkout", "main"]);

    run_git(
        root,
        &[
            "clone",
            remote_url.as_str(),
            publisher_repo.to_string_lossy().as_ref(),
        ],
    );
    configure_repo_with_user(&publisher_repo);
    run_git(&publisher_repo, &["checkout", "feature"]);
    fs::write(publisher_repo.join("remote-new.txt"), "new\n").expect("write remote update");
    run_git(&publisher_repo, &["add", "remote-new.txt"]);
    run_git(
        &publisher_repo,
        &["-c", "commit.gpgsign=false", "commit", "-m", "new feature"],
    );
    run_git(&publisher_repo, &["push", "origin", "feature"]);
    let remote_feature = run_git_capture(&remote_repo, &["rev-parse", "refs/heads/feature"])
        .trim()
        .to_string();

    run_git(
        &work_repo,
        &["config", "--unset-all", "remote.origin.fetch"],
    );
    run_git(
        &work_repo,
        &[
            "config",
            "--add",
            "remote.origin.fetch",
            "+refs/heads/main:refs/remotes/origin/main",
        ],
    );

    let backend = GixBackend;
    let opened = backend.open(&work_repo).expect("open work repo");
    opened
        .pull_branch_with_output("origin", "feature")
        .expect("pull excluded branch into current");

    assert_eq!(
        run_git_capture(&work_repo, &["rev-parse", "HEAD"]).trim(),
        remote_feature,
        "pull-into-current must merge the freshly fetched remote tip, not a stale tracking ref"
    );
    assert!(
        work_repo.join("remote-new.txt").exists(),
        "the newest remote commit must be present in the worktree"
    );
}

/// `feature` is pushed and tracked, but outside the remote's fetch refspec.
#[cfg(unix)]
fn feature_outside_the_fetch_refspec(root: &Path) -> (std::path::PathBuf, std::path::PathBuf) {
    let (remote_repo, work_repo) = init_work_repo_with_remote(root, "origin");
    run_git(&work_repo, &["checkout", "-b", "feature"]);
    fs::write(work_repo.join("feature.txt"), "feature\n").expect("write feature file");
    run_git(&work_repo, &["add", "feature.txt"]);
    run_git(
        &work_repo,
        &["-c", "commit.gpgsign=false", "commit", "-m", "feature"],
    );
    run_git(&work_repo, &["push", "-u", "origin", "feature"]);
    run_git(&work_repo, &["checkout", "main"]);
    run_git(
        &work_repo,
        &["config", "--unset-all", "remote.origin.fetch"],
    );
    run_git(
        &work_repo,
        &[
            "config",
            "--add",
            "remote.origin.fetch",
            "+refs/heads/main:refs/remotes/origin/main",
        ],
    );
    (remote_repo, work_repo)
}

#[cfg(unix)]
#[test]
fn pull_branch_preserves_a_localized_missing_remote_ref_error() {
    gitcomet_core::test_support::localized_git::run(
        module_path!(),
        "pull_branch_preserves_a_localized_missing_remote_ref_error",
        r#"#!/bin/sh
saw_pull=false
saw_feature=false
for argument in "$@"; do
    if [ "$argument" = "pull" ]; then
        saw_pull=true
    fi
    if [ "$argument" = "refs/heads/feature" ]; then
        saw_feature=true
    fi
done
if [ "$saw_pull" = true ] && [ "$saw_feature" = true ]; then
    printf '%s\n' 'ödesdigert: kunde inte hitta fjärr-referensen refs/heads/feature' >&2
    exit 128
fi
exec git "$@"
"#,
        || {
            let _guard = remote_management_test_lock();
            let dir = tempfile::tempdir().expect("create tempdir");
            let (remote_repo, work_repo) = feature_outside_the_fetch_refspec(dir.path());
            run_git(&remote_repo, &["update-ref", "-d", "refs/heads/feature"]);
            assert!(
                ref_exists(&work_repo, "refs/remotes/origin/feature"),
                "the narrow refspec must leave a stale tracking ref for the explicit probe"
            );

            let opened = GixBackend.open(&work_repo).expect("open work repo");
            let error = opened
                .pull_branch_with_output("origin", "feature")
                .expect_err("the deleted remote branch must not be merged");

            assert!(
                error
                    .to_string()
                    .contains("kunde inte hitta fjärr-referensen refs/heads/feature"),
                "localized missing-ref output must remain visible: {error}"
            );
            assert!(
                ref_exists(&work_repo, "refs/remotes/origin/feature"),
                "a failed Pull must preserve the tracking ref"
            );
            assert!(
                run_git_status(&work_repo, &["config", "--get", "branch.feature.remote"]).success(),
                "a failed Pull must preserve the configured upstream"
            );
        },
    );
}

#[test]
fn pull_branch_merges_the_full_ref_when_a_short_ref_is_ambiguous() {
    let _guard = remote_management_test_lock();
    let dir = tempfile::tempdir().expect("create tempdir");
    let root = dir.path();

    let remote_repo = root.join("remote.git");
    let work_repo = root.join("work");
    fs::create_dir_all(&remote_repo).expect("create remote repo dir");
    fs::create_dir_all(&work_repo).expect("create work repo dir");
    run_git(&remote_repo, &["init", "--bare", "-b", "main"]);
    run_git(&work_repo, &["init", "-b", "main"]);
    configure_repo_with_user(&work_repo);

    fs::write(work_repo.join("base.txt"), "base\n").expect("write base file");
    run_git(&work_repo, &["add", "base.txt"]);
    run_git(
        &work_repo,
        &["-c", "commit.gpgsign=false", "commit", "-m", "base"],
    );
    let remote_url = git_remote_url(&remote_repo);
    run_git(
        &work_repo,
        &["remote", "add", "origin", remote_url.as_str()],
    );
    run_git(&work_repo, &["push", "-u", "origin", "main"]);

    run_git(&work_repo, &["checkout", "-b", "feature"]);
    fs::write(work_repo.join("remote-only.txt"), "remote\n").expect("write remote-only file");
    run_git(&work_repo, &["add", "remote-only.txt"]);
    run_git(
        &work_repo,
        &[
            "-c",
            "commit.gpgsign=false",
            "commit",
            "-m",
            "remote feature",
        ],
    );
    run_git(&work_repo, &["push", "-u", "origin", "feature"]);
    let remote_feature = run_git_capture(&remote_repo, &["rev-parse", "refs/heads/feature"])
        .trim()
        .to_string();

    run_git(&work_repo, &["checkout", "main"]);
    run_git(&work_repo, &["checkout", "-b", "origin/feature"]);
    fs::write(work_repo.join("local-only.txt"), "local\n").expect("write colliding local file");
    run_git(&work_repo, &["add", "local-only.txt"]);
    run_git(
        &work_repo,
        &[
            "-c",
            "commit.gpgsign=false",
            "commit",
            "-m",
            "ambiguous local branch",
        ],
    );
    run_git(&work_repo, &["checkout", "main"]);

    let backend = GixBackend;
    let opened = backend.open(&work_repo).expect("open work repo");
    opened
        .pull_branch_with_output("origin", "feature")
        .expect("pull unambiguous fetched commit");

    assert_eq!(
        run_git_capture(&work_repo, &["rev-parse", "HEAD"]).trim(),
        remote_feature,
        "a local origin/feature branch must not shadow refs/remotes/origin/feature"
    );
    assert!(work_repo.join("remote-only.txt").exists());
    assert!(!work_repo.join("local-only.txt").exists());
}

#[test]
fn failed_fetch_all_cleans_up_refs_pruned_before_a_later_remote_fails() {
    let _guard = remote_management_test_lock();
    let dir = tempfile::tempdir().expect("create tempdir");
    let root = dir.path();

    let good_remote = root.join("good.git");
    let missing_remote = root.join("missing.git");
    let work_repo = root.join("work");
    fs::create_dir_all(&good_remote).expect("create good remote dir");
    fs::create_dir_all(&work_repo).expect("create work repo dir");
    run_git(&good_remote, &["init", "--bare", "-b", "main"]);
    run_git(&work_repo, &["init", "-b", "main"]);
    configure_repo_with_user(&work_repo);

    fs::write(work_repo.join("base.txt"), "base\n").expect("write base file");
    run_git(&work_repo, &["add", "base.txt"]);
    run_git(
        &work_repo,
        &["-c", "commit.gpgsign=false", "commit", "-m", "base"],
    );
    let good_url = git_remote_url(&good_remote);
    run_git(&work_repo, &["remote", "add", "a-good", good_url.as_str()]);
    run_git(&work_repo, &["push", "-u", "a-good", "main"]);
    run_git(&work_repo, &["checkout", "-b", "feature"]);
    run_git(&work_repo, &["push", "-u", "a-good", "feature"]);
    run_git(&work_repo, &["checkout", "main"]);
    let missing_url = git_remote_url(&missing_remote);
    run_git(
        &work_repo,
        &["remote", "add", "z-broken", missing_url.as_str()],
    );
    run_git(&good_remote, &["update-ref", "-d", "refs/heads/feature"]);

    let backend = GixBackend;
    let opened = backend.open(&work_repo).expect("open work repo");
    opened
        .fetch_all(true)
        .expect_err("the later inaccessible remote must fail fetch --all");

    assert!(
        !run_git_status(
            &work_repo,
            &[
                "show-ref",
                "--verify",
                "--quiet",
                "refs/remotes/a-good/feature",
            ],
        )
        .success(),
        "the earlier remote should already have pruned its deleted tracking ref"
    );
    assert!(
        !run_git_status(&work_repo, &["config", "--get", "branch.feature.remote"],).success(),
        "a partial fetch failure must still unlink an upstream whose tracking ref disappeared"
    );
}

#[test]
fn remote_deletion_preserves_fetch_tracking_when_pushurl_is_different() {
    let _guard = remote_management_test_lock();
    let dir = tempfile::tempdir().expect("create tempdir");
    let root = dir.path();

    let fetch_remote = root.join("fetch.git");
    let push_remote = root.join("push.git");
    let work_repo = root.join("work");
    fs::create_dir_all(&fetch_remote).expect("create fetch remote dir");
    fs::create_dir_all(&push_remote).expect("create push remote dir");
    fs::create_dir_all(&work_repo).expect("create work repo dir");
    run_git(&fetch_remote, &["init", "--bare", "-b", "main"]);
    run_git(&push_remote, &["init", "--bare", "-b", "main"]);
    run_git(&work_repo, &["init", "-b", "main"]);
    configure_repo_with_user(&work_repo);

    fs::write(work_repo.join("base.txt"), "base\n").expect("write base file");
    run_git(&work_repo, &["add", "base.txt"]);
    run_git(
        &work_repo,
        &["-c", "commit.gpgsign=false", "commit", "-m", "base"],
    );
    let fetch_url = git_remote_url(&fetch_remote);
    let push_url = git_remote_url(&push_remote);
    run_git(&work_repo, &["remote", "add", "origin", fetch_url.as_str()]);
    run_git(&work_repo, &["push", "-u", "origin", "main"]);
    run_git(
        &work_repo,
        &["push", push_url.as_str(), "main:refs/heads/main"],
    );

    for branch in ["single", "batch/a", "batch/b"] {
        run_git(&work_repo, &["checkout", "-b", branch, "main"]);
        run_git(&work_repo, &["push", "-u", "origin", branch]);
        let refspec = format!("{branch}:refs/heads/{branch}");
        run_git(&work_repo, &["push", push_url.as_str(), &refspec]);
    }
    run_git(&work_repo, &["checkout", "main"]);
    run_git(
        &work_repo,
        &["config", "remote.origin.pushurl", push_url.as_str()],
    );

    let backend = GixBackend;
    let opened = backend.open(&work_repo).expect("open work repo");
    opened
        .delete_remote_branch_with_output("origin", "single")
        .expect("delete single branch from push endpoint");
    opened
        .delete_remote_branches_with_output(
            "origin",
            &["batch/a".to_string(), "batch/b".to_string()],
        )
        .expect("delete batch from push endpoint");

    for branch in ["single", "batch/a", "batch/b"] {
        let remote_ref = format!("refs/heads/{branch}");
        assert!(
            run_git_status(
                &fetch_remote,
                &["show-ref", "--verify", "--quiet", &remote_ref],
            )
            .success(),
            "{branch} must remain on the fetch endpoint"
        );
        assert!(
            !run_git_status(
                &push_remote,
                &["show-ref", "--verify", "--quiet", &remote_ref],
            )
            .success(),
            "{branch} should be deleted from the push endpoint"
        );
        let tracking_ref = format!("refs/remotes/origin/{branch}");
        assert!(
            run_git_status(
                &work_repo,
                &["show-ref", "--verify", "--quiet", &tracking_ref],
            )
            .success(),
            "{branch}'s fetch tracking ref must remain"
        );
        let branch_remote_key = format!("branch.{branch}.remote");
        assert_eq!(
            run_git_capture(&work_repo, &["config", "--get", &branch_remote_key]).trim(),
            "origin",
            "{branch}'s upstream must remain linked to the live fetch endpoint"
        );
    }
}

/// Set up a work repo with one commit pushed to a bare remote named `remote_name`.
fn init_work_repo_with_remote(
    root: &Path,
    remote_name: &str,
) -> (std::path::PathBuf, std::path::PathBuf) {
    let remote_repo = root.join("remote.git");
    let work_repo = root.join("work");
    fs::create_dir_all(&remote_repo).expect("create remote repo dir");
    fs::create_dir_all(&work_repo).expect("create work repo dir");
    run_git(&remote_repo, &["init", "--bare", "-b", "main"]);
    run_git(&work_repo, &["init", "-b", "main"]);
    configure_repo_with_user(&work_repo);

    fs::write(work_repo.join("file.txt"), "base\n").expect("write base file");
    run_git(&work_repo, &["add", "file.txt"]);
    run_git(
        &work_repo,
        &["-c", "commit.gpgsign=false", "commit", "-m", "base"],
    );
    let remote_url = git_remote_url(&remote_repo);
    run_git(
        &work_repo,
        &["remote", "add", remote_name, remote_url.as_str()],
    );
    run_git(&work_repo, &["push", "-u", remote_name, "main"]);
    (remote_repo, work_repo)
}

fn ref_exists(repo: &Path, ref_name: &str) -> bool {
    run_git_status(repo, &["show-ref", "--verify", "--quiet", ref_name]).success()
}

fn assert_fetch_all_preserves_upstream_for_skipped_remote(
    root: &Path,
    remote_name: &str,
    skip_key: &str,
) {
    let (_remote_repo, work_repo) = init_work_repo_with_remote(root, "origin");
    let unavailable_url = git_remote_url(&root.join("unavailable.git"));
    run_git(
        &work_repo,
        &["remote", "add", remote_name, unavailable_url.as_str()],
    );
    let skip_config = format!("remote.{remote_name}.{skip_key}");
    run_git(&work_repo, &["config", skip_config.as_str(), "true"]);
    run_git(&work_repo, &["branch", "offline", "main"]);
    run_git(
        &work_repo,
        &["config", "branch.offline.remote", remote_name],
    );
    run_git(
        &work_repo,
        &["config", "branch.offline.merge", "refs/heads/offline"],
    );

    let backend = GixBackend;
    let opened = backend.open(&work_repo).expect("open work repo");
    opened
        .fetch_all(true)
        .expect("fetch --all must skip the unavailable remote");

    assert_eq!(
        run_git_capture(&work_repo, &["config", "--get", "branch.offline.remote"]).trim(),
        remote_name,
        "a fetch that skips {remote_name:?} via {skip_key} cannot prove its upstream was deleted"
    );
    assert_eq!(
        run_git_capture(&work_repo, &["config", "--get", "branch.offline.merge"]).trim(),
        "refs/heads/offline"
    );
}

#[test]
fn pruning_fetch_all_preserves_tags_from_explicit_fetch_refspecs() {
    let _guard = remote_management_test_lock();
    let dir = tempfile::tempdir().expect("create tempdir");
    let (_remote_repo, work_repo) = init_work_repo_with_remote(dir.path(), "origin");

    // `--no-prune-tags` only disables Git's implicit tag refspec. This explicit
    // destination used to let `git fetch --all --prune` delete the tag.
    run_git(
        &work_repo,
        &[
            "config",
            "--add",
            "remote.origin.fetch",
            "+refs/tags/*:refs/tags/*",
        ],
    );
    run_git(&work_repo, &["update-ref", "refs/tags/local-only", "HEAD"]);
    run_git(
        &work_repo,
        &["update-ref", "refs/remotes/origin/deleted", "HEAD"],
    );

    let backend = GixBackend;
    let opened = backend.open(&work_repo).expect("open work repo");
    opened.fetch_all(true).expect("fetch all with pruning");

    assert!(
        ref_exists(&work_repo, "refs/tags/local-only"),
        "branch pruning must never delete a tag selected by a configured refspec"
    );
    assert!(
        !ref_exists(&work_repo, "refs/remotes/origin/deleted"),
        "the same fetch must still prune stale remote-tracking branches"
    );
}

#[test]
fn pruning_fetch_all_keeps_upstreams_of_remotes_it_does_not_fetch() {
    let _guard = remote_management_test_lock();
    let dir = tempfile::tempdir().expect("create tempdir");
    let (_remote_repo, work_repo) = init_work_repo_with_remote(dir.path(), "origin");

    // A second remote that `git fetch --all` never contacts, so it says nothing
    // about whether its branches still exist.
    let skipped_repo = dir.path().join("skipped.git");
    fs::create_dir_all(&skipped_repo).expect("create skipped remote dir");
    run_git(&skipped_repo, &["init", "--bare", "-b", "main"]);
    let skipped_url = git_remote_url(&skipped_repo);
    run_git(
        &work_repo,
        &["remote", "add", "skipped", skipped_url.as_str()],
    );
    run_git(
        &work_repo,
        &["config", "remote.skipped.skipFetchAll", "true"],
    );
    run_git(&work_repo, &["branch", "offline", "main"]);
    run_git(&work_repo, &["config", "branch.offline.remote", "skipped"]);
    run_git(
        &work_repo,
        &["config", "branch.offline.merge", "refs/heads/offline"],
    );

    let backend = GixBackend;
    let opened = backend.open(&work_repo).expect("open work repo");
    opened.fetch_all(true).expect("fetch all with pruning");

    assert_eq!(
        run_git_capture(&work_repo, &["config", "--get", "branch.offline.remote"]).trim(),
        "skipped",
        "a fetch that skips a remote must not unlink upstreams pointing at it"
    );
}

#[test]
fn pruning_fetch_all_keeps_upstreams_skipped_by_skip_default_update() {
    let _guard = remote_management_test_lock();
    let dir = tempfile::tempdir().expect("create tempdir");
    assert_fetch_all_preserves_upstream_for_skipped_remote(
        dir.path(),
        "skip-default",
        "skipDefaultUpdate",
    );
}

#[test]
fn pruning_fetch_all_keeps_upstreams_of_unsafe_remote_names_skipped_by_fetch_all() {
    let _guard = remote_management_test_lock();
    let dir = tempfile::tempdir().expect("create tempdir");
    assert_fetch_all_preserves_upstream_for_skipped_remote(dir.path(), "a=b", "skipFetchAll");
}

#[test]
fn pull_refuses_to_retarget_a_deleted_upstream_at_another_branch() {
    let _guard = remote_management_test_lock();
    let dir = tempfile::tempdir().expect("create tempdir");
    let (remote_repo, work_repo) = init_work_repo_with_remote(dir.path(), "origin");

    // `wip` tracks `origin/pr-123`; `origin/wip` exists but is a different
    // branch the user never asked to merge.
    run_git(&work_repo, &["checkout", "-q", "-b", "wip"]);
    run_git(&work_repo, &["push", "-q", "origin", "wip:pr-123"]);
    fs::write(work_repo.join("other.txt"), "other\n").expect("write other file");
    run_git(&work_repo, &["add", "other.txt"]);
    run_git(
        &work_repo,
        &["-c", "commit.gpgsign=false", "commit", "-m", "other"],
    );
    run_git(&work_repo, &["push", "-q", "origin", "wip"]);
    run_git(&work_repo, &["reset", "-q", "--hard", "HEAD~1"]);
    run_git(&work_repo, &["config", "branch.wip.remote", "origin"]);
    run_git(
        &work_repo,
        &["config", "branch.wip.merge", "refs/heads/pr-123"],
    );
    run_git(&work_repo, &["fetch", "-q", "origin"]);
    run_git(&remote_repo, &["update-ref", "-d", "refs/heads/pr-123"]);

    let head_before = run_git_capture(&work_repo, &["rev-parse", "HEAD"])
        .trim()
        .to_string();

    let backend = GixBackend;
    let opened = backend.open(&work_repo).expect("open work repo");
    let err = opened
        .pull(PullMode::Default, PullFetchScope::UpstreamBranch)
        .expect_err("pull must not fall back to another remote branch");

    assert!(
        err.to_string().contains("refs/heads/pr-123"),
        "expected the deleted upstream to be named, got: {err}"
    );
    assert_eq!(
        run_git_capture(&work_repo, &["rev-parse", "HEAD"]).trim(),
        head_before,
        "a deleted upstream must never merge a different remote branch"
    );
    assert_eq!(
        run_git_capture(&work_repo, &["config", "--get", "branch.wip.merge"]).trim(),
        "refs/heads/pr-123",
        "the deleted upstream must retain its configuration"
    );
}

#[test]
fn pull_uses_one_explicit_source_and_disables_pruning() {
    let _guard = remote_management_test_lock();
    let dir = tempfile::tempdir().expect("create tempdir");
    let (_remote_repo, work_repo) = init_work_repo_with_remote(dir.path(), "origin");
    run_git(
        &work_repo,
        &["update-ref", "refs/remotes/origin/deleted", "HEAD"],
    );

    let backend = GixBackend;
    let opened = backend.open(&work_repo).expect("open work repo");
    let output = opened
        .pull(PullMode::Default, PullFetchScope::UpstreamBranch)
        .expect("pull without pruning");

    assert!(
        output.command.ends_with("-c color.ui=false -c color.diff=false -c fetch.pruneTags=false -c remote.origin.pruneTags=false pull --progress --ff --no-prune -- origin refs/heads/main"),
        "the output must show the actual command and explicit upstream: {}", output.command
    );
    assert!(
        ref_exists(&work_repo, "refs/remotes/origin/deleted"),
        "Pull must preserve stale remote-tracking branches"
    );
}

#[test]
fn pull_branch_fetches_and_merges_in_one_command() {
    let _guard = remote_management_test_lock();
    let dir = tempfile::tempdir().expect("create tempdir");
    let (remote_repo, work_repo) = init_work_repo_with_remote(dir.path(), "origin");

    run_git(&work_repo, &["checkout", "-q", "-b", "feature"]);
    fs::write(work_repo.join("feature.txt"), "feature\n").expect("write feature file");
    run_git(&work_repo, &["add", "feature.txt"]);
    run_git(
        &work_repo,
        &["-c", "commit.gpgsign=false", "commit", "-m", "feature"],
    );
    run_git(&work_repo, &["push", "-q", "origin", "feature"]);
    let remote_feature = run_git_capture(&remote_repo, &["rev-parse", "refs/heads/feature"])
        .trim()
        .to_string();
    run_git(&work_repo, &["checkout", "-q", "main"]);
    run_git(&work_repo, &["branch", "-q", "-D", "feature"]);

    let backend = GixBackend;
    let opened = backend.open(&work_repo).expect("open work repo");
    let output = opened
        .pull_branch_with_output("origin", "feature")
        .expect("pull the named remote branch");

    assert!(
        output.command.ends_with("-c color.ui=false -c color.diff=false -c fetch.pruneTags=false -c remote.origin.pruneTags=false pull --progress --no-rebase --ff --no-prune -- origin refs/heads/feature"),
        "{}", output.command
    );
    assert_eq!(
        run_git_capture(&work_repo, &["rev-parse", "HEAD"]).trim(),
        remote_feature
    );
}

#[test]
fn pull_keeps_tags_when_the_remote_name_cannot_be_a_config_key() {
    let _guard = remote_management_test_lock();
    let dir = tempfile::tempdir().expect("create tempdir");
    let (_remote_repo, work_repo) = init_work_repo_with_remote(dir.path(), "a=b");

    run_git(&work_repo, &["config", "remote.a=b.pruneTags", "true"]);
    run_git(&work_repo, &["update-ref", "refs/tags/local-only", "HEAD"]);
    run_git(
        &work_repo,
        &["update-ref", "refs/remotes/a=b/deleted", "HEAD"],
    );

    let backend = GixBackend;
    let opened = backend.open(&work_repo).expect("open work repo");
    opened
        .pull(PullMode::Default, PullFetchScope::UpstreamBranch)
        .expect("pull without pruning");

    assert!(
        ref_exists(&work_repo, "refs/tags/local-only"),
        "branch pruning must never delete a local tag"
    );
    assert!(
        ref_exists(&work_repo, "refs/remotes/a=b/deleted"),
        "Pull must leave stale remote-tracking branches for Fetch All"
    );
}

#[test]
fn delete_remote_branch_succeeds_when_the_upstream_cleanup_cannot_write_config() {
    let _guard = remote_management_test_lock();
    let dir = tempfile::tempdir().expect("create tempdir");
    let (_remote_repo, work_repo) = init_work_repo_with_remote(dir.path(), "origin");
    run_git(&work_repo, &["checkout", "-q", "-b", "feature"]);
    run_git(&work_repo, &["push", "-q", "-u", "origin", "feature"]);
    run_git(&work_repo, &["checkout", "-q", "main"]);

    // A held config lock - another Git process, say - makes
    // `git branch --unset-upstream` fail after the branch has already been
    // deleted on the remote.
    let config_lock = work_repo.join(".git").join("config.lock");
    fs::write(&config_lock, "").expect("hold the config lock");

    let backend = GixBackend;
    let opened = backend.open(&work_repo).expect("open work repo");
    let output = opened.delete_remote_branch_with_output("origin", "feature");

    fs::remove_file(&config_lock).expect("release the config lock");

    let output = output.expect("a completed remote deletion must not be reported as a failure");
    assert!(
        output.stderr.contains("Could not unlink"),
        "the failed cleanup belongs in the output, got: {:?}",
        output.stderr
    );
    assert!(
        !ref_exists(&work_repo, "refs/remotes/origin/feature"),
        "the remote branch deletion itself must still take effect"
    );
}

/// A git-annex special remote is a `[remote]` section with `annex-*` keys and
/// no URL. `git annex init` can auto-enable one without setting
/// `skipFetchAll`, and `git fetch --all` then fails on it ("'name' does not
/// appear to be a git repository"), taking every real remote down with it.
#[test]
fn fetch_all_skips_git_annex_special_remotes_without_a_url() {
    let _guard = remote_management_test_lock();
    let dir = tempfile::tempdir().expect("create tempdir");
    let (remote_repo, work_repo) = init_work_repo_with_remote(dir.path(), "origin");
    for (key, value) in [
        ("remote.computecanada-public.annex-httpalso", "true"),
        (
            "remote.computecanada-public.annex-uuid",
            "bedc0087-3c8e-4519-a212-17ff40f8b29b",
        ),
    ] {
        run_git(&work_repo, &["config", key, value]);
    }

    // A new commit on the real remote proves the fetch still reached it.
    let other = dir.path().join("other");
    run_git(
        dir.path(),
        &[
            "clone",
            "-q",
            git_remote_url(&remote_repo).as_str(),
            other.to_str().unwrap(),
        ],
    );
    configure_repo_with_user(&other);
    fs::write(other.join("new.txt"), "new\n").expect("write new file");
    run_git(&other, &["add", "new.txt"]);
    run_git(
        &other,
        &["-c", "commit.gpgsign=false", "commit", "-m", "new"],
    );
    run_git(&other, &["push", "-q", "origin", "main"]);
    let new_commit = run_git_capture(&other, &["rev-parse", "HEAD"])
        .trim()
        .to_string();

    let opened = GixBackend.open(&work_repo).expect("open work repo");
    for prune in [false, true] {
        let output = opened.fetch_all(prune).unwrap_or_else(|e| {
            panic!("fetch all (prune={prune}) must skip the special remote: {e}")
        });
        assert!(
            !output.command.contains("--all") && output.command.ends_with(" -- origin"),
            "{}",
            output.command
        );
    }
    assert_eq!(
        run_git_capture(&work_repo, &["rev-parse", "refs/remotes/origin/main"]).trim(),
        new_commit
    );
    assert_eq!(
        run_git_capture(
            &work_repo,
            &["config", "--get", "remote.computecanada-public.annex-uuid"]
        )
        .trim(),
        "bedc0087-3c8e-4519-a212-17ff40f8b29b",
        "the user's remote configuration is left untouched"
    );
}

#[test]
fn review_fetch_all_respects_order_of_skip_aliases_for_annex_special_remote() {
    let _guard = remote_management_test_lock();
    for keys in [
        ["skipDefaultUpdate", "skipFetchAll"],
        ["skipFetchAll", "skipDefaultUpdate"],
    ] {
        let dir = tempfile::tempdir().unwrap();
        let (_, work_repo) = init_work_repo_with_remote(dir.path(), "origin");
        run_git(
            &work_repo,
            &["config", "remote.backup.annex-uuid", "special-backup"],
        );
        run_git(
            &work_repo,
            &["config", &format!("remote.backup.{}", keys[0]), "true"],
        );
        run_git(
            &work_repo,
            &["config", &format!("remote.backup.{}", keys[1]), "false"],
        );
        assert!(
            !run_git_status(&work_repo, &["fetch", "--all"]).success(),
            "Git uses the last alias, so it attempts the URL-less remote"
        );
        let opened = GixBackend.open(&work_repo).unwrap();
        for prune in [false, true] {
            let output = opened.fetch_all(prune).expect("Fetch All must exclude the special remote even when the last skip setting is false");
            assert!(
                !output.command.contains("--all") && output.command.ends_with(" -- origin"),
                "{}",
                output.command
            );
        }
    }
}

#[test]
fn fetch_streams_progress_but_returns_output_without_meters() {
    use gitcomet_core::git_operation::{self, GitOperationContext, GitOperationEvent};
    use std::sync::Arc;

    let _guard = remote_management_test_lock();
    let dir = tempfile::tempdir().expect("create tempdir");
    let root = dir.path();
    let remote_repo = root.join("remote.git");
    let work_repo = root.join("work");
    let writer_repo = root.join("writer");
    fs::create_dir_all(&remote_repo).expect("create remote repo dir");
    fs::create_dir_all(&work_repo).expect("create work repo dir");
    run_git(&remote_repo, &["init", "--bare"]);
    init_repo_with_user(&work_repo);
    let remote_str = git_remote_url(&remote_repo);
    run_git(&work_repo, &["remote", "add", "origin", &remote_str]);
    fs::write(work_repo.join("file.txt"), "base\n").expect("write base file");
    run_git(&work_repo, &["add", "file.txt"]);
    run_git(
        &work_repo,
        &["-c", "commit.gpgsign=false", "commit", "-m", "base"],
    );
    run_git(&work_repo, &["push", "-u", "origin", "HEAD"]);

    run_git(root, &["clone", "--quiet", &remote_str, "writer"]);
    configure_repo_with_user(&writer_repo);
    for index in 0..3 {
        fs::write(
            writer_repo.join(format!("new-{index}.txt")),
            format!("{index}\n"),
        )
        .expect("write new file");
    }
    run_git(&writer_repo, &["add", "."]);
    run_git(
        &writer_repo,
        &["-c", "commit.gpgsign=false", "commit", "-m", "new"],
    );
    run_git(&writer_repo, &["push", "origin", "HEAD"]);

    let streamed = Arc::new(Mutex::new(String::new()));
    let sink = Arc::clone(&streamed);
    let context = GitOperationContext::new("fetch", move |_, event| {
        if let GitOperationEvent::Output { chunks } = event {
            let mut streamed = sink.lock().unwrap();
            for chunk in chunks {
                streamed.push_str(&chunk.text);
            }
        }
    });
    let opened = GixBackend.open(&work_repo).expect("open work repo");
    let output = {
        let _scope = git_operation::attach(&context);
        opened.fetch_all(false).expect("fetch all")
    };

    let streamed = streamed.lock().unwrap().clone();
    assert!(
        gitcomet_core::git_progress::latest_progress(&streamed).is_some(),
        "the live output carries git's meters: {streamed:?}"
    );
    assert!(!output.stderr.contains('\r'), "{:?}", output.stderr);
    assert!(!output.stderr.contains("objects:"), "{:?}", output.stderr);
    assert!(!output.stderr.contains("Total "), "{:?}", output.stderr);
    // `--porcelain` lists the updated refs on stdout, for the fetch summary.
    assert!(
        output.stdout.contains("refs/remotes/origin/"),
        "{:?}",
        output.stdout
    );
}

#[test]
fn fetch_all_reports_each_ref_it_changed_for_the_fetch_summary() {
    use gitcomet_core::fetch_summary::FetchSummary;

    let _guard = remote_management_test_lock();
    let dir = tempfile::tempdir().expect("create tempdir");
    let root = dir.path();
    let remote_repo = root.join("remote.git");
    let work_repo = root.join("work");
    let other_repo = root.join("other");
    fs::create_dir_all(&remote_repo).expect("create remote repo dir");
    fs::create_dir_all(&work_repo).expect("create work repo dir");
    run_git(&remote_repo, &["init", "--bare"]);
    init_repo_with_user(&work_repo);
    let remote_str = git_remote_url(&remote_repo);
    run_git(&work_repo, &["remote", "add", "origin", &remote_str]);
    let commit = |message: &str| {
        fs::write(work_repo.join("file.txt"), message).expect("write file");
        run_git(&work_repo, &["add", "file.txt"]);
        run_git(
            &work_repo,
            &["-c", "commit.gpgsign=false", "commit", "-m", message],
        );
    };
    commit("base");
    run_git(&work_repo, &["push", "-u", "origin", "HEAD"]);
    run_git(&work_repo, &["push", "origin", "HEAD:refs/heads/gone"]);
    run_git(root, &["clone", "-q", &remote_str, "other"]);

    commit("second");
    run_git(&work_repo, &["push", "origin", "HEAD"]);
    run_git(&work_repo, &["push", "origin", "HEAD:refs/heads/new"]);
    run_git(&work_repo, &["tag", "v1"]);
    run_git(&work_repo, &["push", "origin", "v1"]);
    run_git(&work_repo, &["push", "origin", "--delete", "gone"]);

    let opened = GixBackend.open(&other_repo).expect("open the other clone");
    let output = opened.fetch_all(true).expect("fetch all with pruning");
    let summary = FetchSummary::parse(&output.stdout);
    assert_eq!(
        (
            summary.updated,
            summary.new_branches,
            summary.pruned,
            summary.tags
        ),
        (1, 1, 1, 1),
        "{}",
        output.stdout
    );
    let again = opened.fetch_all(true).expect("fetch again");
    assert!(!FetchSummary::parse(&again.stdout).changed_anything());
}

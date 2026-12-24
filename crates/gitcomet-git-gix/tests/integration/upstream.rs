use crate::git_cli::{git_command, run_checked, stdout_text};
use gitcomet_core::domain::CommitId;
use gitcomet_core::services::{
    GitBackend, PullMode, SafePushAfterCommitContext, SafePushAfterCommitDecision,
};
use gitcomet_core::test_support::git_fixture::append_config;
use gitcomet_git_gix::GixBackend;
use std::fs;
use std::path::Path;
use std::process::Command;

fn is_bare_git_dir(repo: &Path) -> bool {
    let has_bare_layout =
        repo.join("HEAD").is_file() && repo.join("objects").is_dir() && repo.join("refs").is_dir();
    if !has_bare_layout {
        return false;
    }

    let Ok(config) = fs::read_to_string(repo.join("config")) else {
        return false;
    };

    config.lines().any(|line| {
        let Some((key, value)) = line.trim().split_once('=') else {
            return false;
        };
        key.trim() == "bare" && value.trim().eq_ignore_ascii_case("true")
    })
}

// Local bare remotes require file protocol; bare dirs are named explicitly.
fn git_command_for_repo(repo: &Path) -> Command {
    let mut cmd = git_command();
    cmd.env("GIT_ALLOW_PROTOCOL", "file");
    if is_bare_git_dir(repo) {
        cmd.arg("--git-dir").arg(repo);
    } else {
        cmd.arg("-C").arg(repo);
    }
    cmd
}

fn run_git(repo: &Path, args: &[&str]) {
    run_checked(&mut git_command_for_repo(repo), args);
}

fn run_git_capture(repo: &Path, args: &[&str]) -> String {
    stdout_text(run_checked(&mut git_command_for_repo(repo), args))
}

fn commit_id(repo: &Path, rev: &str) -> CommitId {
    CommitId(run_git_capture(repo, &["rev-parse", rev]).trim().into())
}

#[test]
fn push_without_upstream_sets_upstream() {
    let dir = tempfile::tempdir().unwrap();
    let root = dir.path();

    let remote_repo = root.join("remote.git");
    let work_repo = root.join("work");
    fs::create_dir_all(&remote_repo).unwrap();
    fs::create_dir_all(&work_repo).unwrap();

    run_git(&remote_repo, &["init", "--bare"]);

    run_git(&work_repo, &["init"]);
    append_config(
        &work_repo,
        &[
            ("user.email", "you@example.com"),
            ("user.name", "You"),
            ("commit.gpgsign", "false"),
        ],
    );
    run_git(
        &work_repo,
        &[
            "remote",
            "add",
            "origin",
            remote_repo.to_str().expect("remote path"),
        ],
    );

    fs::write(work_repo.join("file.txt"), "hi\n").unwrap();
    run_git(&work_repo, &["add", "file.txt"]);
    run_git(
        &work_repo,
        &["-c", "commit.gpgsign=false", "commit", "-m", "init"],
    );

    run_git(&work_repo, &["checkout", "-b", "ai_report_issue"]);

    let backend = GixBackend;
    let opened = backend.open(&work_repo).unwrap();
    opened.push_with_output().unwrap();

    let upstream = run_git_capture(
        &work_repo,
        &[
            "for-each-ref",
            "--format=%(upstream:short)",
            "refs/heads/ai_report_issue",
        ],
    )
    .trim()
    .to_string();
    assert_eq!(upstream, "origin/ai_report_issue");
}

#[test]
fn pull_without_upstream_sets_upstream() {
    let dir = tempfile::tempdir().unwrap();
    let root = dir.path();

    let remote_repo = root.join("remote.git");
    let work_repo = root.join("work");
    fs::create_dir_all(&remote_repo).unwrap();
    fs::create_dir_all(&work_repo).unwrap();

    run_git(&remote_repo, &["init", "--bare"]);

    run_git(&work_repo, &["init"]);
    append_config(
        &work_repo,
        &[
            ("user.email", "you@example.com"),
            ("user.name", "You"),
            ("commit.gpgsign", "false"),
        ],
    );
    run_git(
        &work_repo,
        &[
            "remote",
            "add",
            "origin",
            remote_repo.to_str().expect("remote path"),
        ],
    );

    fs::write(work_repo.join("file.txt"), "hi\n").unwrap();
    run_git(&work_repo, &["add", "file.txt"]);
    run_git(
        &work_repo,
        &["-c", "commit.gpgsign=false", "commit", "-m", "init"],
    );

    run_git(&work_repo, &["checkout", "-b", "ai_report_issue"]);
    fs::write(work_repo.join("file.txt"), "hi\nmore\n").unwrap();
    run_git(&work_repo, &["add", "file.txt"]);
    run_git(
        &work_repo,
        &["-c", "commit.gpgsign=false", "commit", "-m", "change"],
    );

    // Push the branch without setting upstream tracking (matches the reported scenario).
    run_git(
        &work_repo,
        &["push", "origin", "HEAD:refs/heads/ai_report_issue"],
    );

    let upstream_before = run_git_capture(
        &work_repo,
        &[
            "for-each-ref",
            "--format=%(upstream:short)",
            "refs/heads/ai_report_issue",
        ],
    );
    assert!(upstream_before.trim().is_empty());

    let backend = GixBackend;
    let opened = backend.open(&work_repo).unwrap();
    opened
        .pull(
            PullMode::Default,
            gitcomet_core::services::PullFetchScope::UpstreamBranch,
        )
        .unwrap();

    let upstream_after = run_git_capture(
        &work_repo,
        &[
            "for-each-ref",
            "--format=%(upstream:short)",
            "refs/heads/ai_report_issue",
        ],
    )
    .trim()
    .to_string();
    assert_eq!(upstream_after, "origin/ai_report_issue");
}

#[test]
fn safe_push_after_published_amend_blocks_and_offers_lease() {
    let dir = tempfile::tempdir().unwrap();
    let root = dir.path();

    let remote_repo = root.join("remote.git");
    let work_repo = root.join("work");
    fs::create_dir_all(&remote_repo).unwrap();
    fs::create_dir_all(&work_repo).unwrap();

    run_git(&remote_repo, &["init", "--bare"]);
    run_git(&work_repo, &["init"]);
    append_config(
        &work_repo,
        &[
            ("user.email", "you@example.com"),
            ("user.name", "You"),
            ("commit.gpgsign", "false"),
        ],
    );
    let branch = run_git_capture(&work_repo, &["branch", "--show-current"])
        .trim()
        .to_string();
    run_git(
        &work_repo,
        &[
            "remote",
            "add",
            "origin",
            remote_repo.to_str().expect("remote path"),
        ],
    );

    fs::write(work_repo.join("file.txt"), "base\n").unwrap();
    run_git(&work_repo, &["add", "file.txt"]);
    run_git(
        &work_repo,
        &["-c", "commit.gpgsign=false", "commit", "-m", "base"],
    );
    run_git(&work_repo, &["push", "-u", "origin", "HEAD"]);

    fs::write(work_repo.join("file.txt"), "published\n").unwrap();
    run_git(&work_repo, &["add", "file.txt"]);
    run_git(
        &work_repo,
        &["-c", "commit.gpgsign=false", "commit", "-m", "published"],
    );
    run_git(&work_repo, &["push", "origin", "HEAD"]);
    let pre_head = commit_id(&work_repo, "HEAD");

    fs::write(work_repo.join("file.txt"), "amended\n").unwrap();
    run_git(&work_repo, &["add", "file.txt"]);
    run_git(
        &work_repo,
        &[
            "-c",
            "commit.gpgsign=false",
            "commit",
            "--amend",
            "-m",
            "amended",
        ],
    );
    let post_head = commit_id(&work_repo, "HEAD");

    let backend = GixBackend;
    let opened = backend.open(&work_repo).unwrap();
    let decision = opened
        .safe_push_after_commit(&SafePushAfterCommitContext {
            guard: Default::default(),
            amend: true,
            local_branch: Some(branch.to_string()),
            pre_head: Some(pre_head.clone()),
            post_head: Some(post_head.clone()),
            hooks: gitcomet_core::services::GitHooks::Run,
        })
        .unwrap();

    let SafePushAfterCommitDecision::Blocked {
        summary: _,
        lease: Some(lease),
    } = decision
    else {
        panic!("published amend should produce a lease offer");
    };
    assert_eq!(lease.remote, "origin");
    assert_eq!(lease.branch, branch);
    assert_eq!(lease.expected, pre_head);
    assert_eq!(lease.local_branch, branch);
    assert_eq!(lease.local_head, post_head);

    let mut lease = lease;
    let listing = opened
        .list_remotes_with_push_destinations(&gitcomet_core::services::CancellationToken::new())
        .unwrap();
    lease.expected_destinations = Some(listing.push_destinations["origin"]);
    run_git(
        &work_repo,
        &["config", "remote.origin.pushurl", "other.git"],
    );
    let error = opened
        .push_force_with_lease_with_output(&lease)
        .unwrap_err();
    assert!(
        error.to_string().contains("destinations changed"),
        "{error}"
    );
    run_git(&work_repo, &["config", "--unset", "remote.origin.pushurl"]);

    run_git(&work_repo, &["checkout", "-b", "other"]);
    let stale_branch_error = opened
        .push_force_with_lease_with_output(&lease)
        .unwrap_err();
    assert!(format!("{stale_branch_error:?}").contains("stale force-push lease"));
    assert_eq!(
        commit_id(&remote_repo, &format!("refs/heads/{}", lease.branch)),
        lease.expected
    );

    run_git(&work_repo, &["checkout", &lease.local_branch]);
    fs::write(work_repo.join("file.txt"), "later\n").unwrap();
    run_git(&work_repo, &["add", "file.txt"]);
    run_git(
        &work_repo,
        &["-c", "commit.gpgsign=false", "commit", "-m", "later"],
    );
    let stale_head_error = opened
        .push_force_with_lease_with_output(&lease)
        .unwrap_err();
    assert!(format!("{stale_head_error:?}").contains("stale force-push lease"));
    assert_eq!(
        commit_id(&remote_repo, &format!("refs/heads/{}", lease.branch)),
        lease.expected
    );

    run_git(&work_repo, &["reset", "--hard", lease.local_head.as_ref()]);

    opened.push_force_with_lease_with_output(&lease).unwrap();
    assert_eq!(
        commit_id(&work_repo, &format!("origin/{}", lease.branch)),
        post_head
    );
}

#[test]
fn safe_push_after_commit_without_upstream_sets_upstream_for_new_branch() {
    let dir = tempfile::tempdir().unwrap();
    let root = dir.path();

    let remote_repo = root.join("remote.git");
    let work_repo = root.join("work");
    fs::create_dir_all(&remote_repo).unwrap();
    fs::create_dir_all(&work_repo).unwrap();

    run_git(&remote_repo, &["init", "--bare"]);
    run_git(&work_repo, &["init"]);
    append_config(
        &work_repo,
        &[
            ("user.email", "you@example.com"),
            ("user.name", "You"),
            ("commit.gpgsign", "false"),
        ],
    );
    run_git(
        &work_repo,
        &[
            "remote",
            "add",
            "origin",
            remote_repo.to_str().expect("remote path"),
        ],
    );

    fs::write(work_repo.join("file.txt"), "base\n").unwrap();
    run_git(&work_repo, &["add", "file.txt"]);
    run_git(
        &work_repo,
        &["-c", "commit.gpgsign=false", "commit", "-m", "base"],
    );
    run_git(&work_repo, &["checkout", "-b", "new-topic"]);
    fs::write(work_repo.join("file.txt"), "topic\n").unwrap();
    run_git(&work_repo, &["add", "file.txt"]);
    run_git(
        &work_repo,
        &["-c", "commit.gpgsign=false", "commit", "-m", "topic"],
    );
    let post_head = commit_id(&work_repo, "HEAD");

    let backend = GixBackend;
    let opened = backend.open(&work_repo).unwrap();
    let decision = opened
        .safe_push_after_commit(&SafePushAfterCommitContext {
            guard: Default::default(),
            amend: false,
            local_branch: Some("new-topic".to_string()),
            pre_head: None,
            post_head: Some(post_head.clone()),
            hooks: gitcomet_core::services::GitHooks::Run,
        })
        .unwrap();

    assert_eq!(
        decision,
        SafePushAfterCommitDecision::PushSetUpstream {
            target: gitcomet_core::services::SafePushAfterCommitTarget {
                guard: Default::default(),
                remote: "origin".to_string(),
                branch: "new-topic".to_string(),
                local_branch: "new-topic".to_string(),
                local_head: post_head,
            },
        }
    );
}

#[test]
fn push_after_commit_checked_push_rejects_stale_branch_and_head() {
    let dir = tempfile::tempdir().unwrap();
    let root = dir.path();

    let remote_repo = root.join("remote.git");
    let work_repo = root.join("work");
    fs::create_dir_all(&remote_repo).unwrap();
    fs::create_dir_all(&work_repo).unwrap();

    run_git(&remote_repo, &["init", "--bare"]);
    run_git(&work_repo, &["init"]);
    append_config(
        &work_repo,
        &[
            ("user.email", "you@example.com"),
            ("user.name", "You"),
            ("commit.gpgsign", "false"),
        ],
    );
    run_git(
        &work_repo,
        &[
            "remote",
            "add",
            "origin",
            remote_repo.to_str().expect("remote path"),
        ],
    );

    fs::write(work_repo.join("file.txt"), "base\n").unwrap();
    run_git(&work_repo, &["add", "file.txt"]);
    run_git(
        &work_repo,
        &["-c", "commit.gpgsign=false", "commit", "-m", "base"],
    );
    run_git(&work_repo, &["checkout", "-b", "safe-main"]);
    run_git(&work_repo, &["push", "-u", "origin", "HEAD"]);
    let remote_base = commit_id(&remote_repo, "refs/heads/safe-main");

    fs::write(work_repo.join("file.txt"), "safe\n").unwrap();
    run_git(&work_repo, &["add", "file.txt"]);
    run_git(
        &work_repo,
        &["-c", "commit.gpgsign=false", "commit", "-m", "safe"],
    );
    let post_head = commit_id(&work_repo, "HEAD");

    let backend = GixBackend;
    let opened = backend.open(&work_repo).unwrap();
    let decision = opened
        .safe_push_after_commit(&SafePushAfterCommitContext {
            guard: Default::default(),
            amend: false,
            local_branch: Some("safe-main".to_string()),
            pre_head: None,
            post_head: Some(post_head.clone()),
            hooks: gitcomet_core::services::GitHooks::Run,
        })
        .unwrap();
    let SafePushAfterCommitDecision::Push { target } = decision else {
        panic!("safe push should produce a checked push target");
    };

    run_git(&work_repo, &["checkout", "-b", "other"]);
    let stale_branch_error = opened.push_after_commit_with_output(&target).unwrap_err();
    assert!(format!("{stale_branch_error:?}").contains("stale push-after-commit target"));
    assert_eq!(commit_id(&remote_repo, "refs/heads/safe-main"), remote_base);

    run_git(&work_repo, &["checkout", &target.local_branch]);
    fs::write(work_repo.join("file.txt"), "later\n").unwrap();
    run_git(&work_repo, &["add", "file.txt"]);
    run_git(
        &work_repo,
        &["-c", "commit.gpgsign=false", "commit", "-m", "later"],
    );
    let stale_head_error = opened.push_after_commit_with_output(&target).unwrap_err();
    assert!(format!("{stale_head_error:?}").contains("stale push-after-commit target"));
    assert_eq!(commit_id(&remote_repo, "refs/heads/safe-main"), remote_base);

    run_git(&work_repo, &["reset", "--hard", target.local_head.as_ref()]);
    opened.push_after_commit_with_output(&target).unwrap();
    assert_eq!(commit_id(&remote_repo, "refs/heads/safe-main"), post_head);
}

#[test]
fn safe_push_after_commit_rejects_branch_change_before_decision() {
    let dir = tempfile::tempdir().unwrap();
    let root = dir.path();

    let remote_repo = root.join("remote.git");
    let work_repo = root.join("work");
    fs::create_dir_all(&remote_repo).unwrap();
    fs::create_dir_all(&work_repo).unwrap();

    run_git(&remote_repo, &["init", "--bare"]);
    run_git(&work_repo, &["init"]);
    append_config(
        &work_repo,
        &[
            ("user.email", "you@example.com"),
            ("user.name", "You"),
            ("commit.gpgsign", "false"),
        ],
    );
    run_git(
        &work_repo,
        &[
            "remote",
            "add",
            "origin",
            remote_repo.to_str().expect("remote path"),
        ],
    );

    fs::write(work_repo.join("file.txt"), "base\n").unwrap();
    run_git(&work_repo, &["add", "file.txt"]);
    run_git(
        &work_repo,
        &["-c", "commit.gpgsign=false", "commit", "-m", "base"],
    );
    run_git(&work_repo, &["checkout", "-b", "safe-main"]);
    run_git(&work_repo, &["push", "-u", "origin", "HEAD"]);
    let remote_base = commit_id(&remote_repo, "refs/heads/safe-main");

    fs::write(work_repo.join("file.txt"), "safe\n").unwrap();
    run_git(&work_repo, &["add", "file.txt"]);
    run_git(
        &work_repo,
        &["-c", "commit.gpgsign=false", "commit", "-m", "safe"],
    );
    let post_head = commit_id(&work_repo, "HEAD");

    run_git(&work_repo, &["checkout", "-b", "other"]);

    let backend = GixBackend;
    let opened = backend.open(&work_repo).unwrap();
    let decision = opened
        .safe_push_after_commit(&SafePushAfterCommitContext {
            guard: Default::default(),
            amend: false,
            local_branch: Some("safe-main".to_string()),
            pre_head: None,
            post_head: Some(post_head),
            hooks: gitcomet_core::services::GitHooks::Run,
        })
        .unwrap();

    let SafePushAfterCommitDecision::Blocked {
        summary,
        lease: None,
    } = decision
    else {
        panic!("branch changes before safe-push decision should block");
    };
    assert!(summary.contains("Current branch changed from safe-main to other"));
    assert_eq!(commit_id(&remote_repo, "refs/heads/safe-main"), remote_base);
}

#[test]
fn safe_push_after_amend_blocks_when_remote_advanced_without_conflicting_worktree() {
    let dir = tempfile::tempdir().unwrap();
    let root = dir.path();

    let remote_repo = root.join("remote.git");
    let work_repo = root.join("work");
    let peer_repo = root.join("peer");
    fs::create_dir_all(&remote_repo).unwrap();
    fs::create_dir_all(&work_repo).unwrap();

    run_git(&remote_repo, &["init", "--bare"]);
    run_git(&work_repo, &["init"]);
    append_config(
        &work_repo,
        &[
            ("user.email", "you@example.com"),
            ("user.name", "You"),
            ("commit.gpgsign", "false"),
        ],
    );
    run_git(
        &work_repo,
        &[
            "remote",
            "add",
            "origin",
            remote_repo.to_str().expect("remote path"),
        ],
    );

    fs::write(work_repo.join("file.txt"), "base\n").unwrap();
    run_git(&work_repo, &["add", "file.txt"]);
    run_git(
        &work_repo,
        &["-c", "commit.gpgsign=false", "commit", "-m", "base"],
    );
    let branch = run_git_capture(&work_repo, &["branch", "--show-current"])
        .trim()
        .to_string();
    run_git(&work_repo, &["push", "-u", "origin", "HEAD"]);

    fs::write(work_repo.join("file.txt"), "published\n").unwrap();
    run_git(&work_repo, &["add", "file.txt"]);
    run_git(
        &work_repo,
        &["-c", "commit.gpgsign=false", "commit", "-m", "published"],
    );
    run_git(&work_repo, &["push", "origin", "HEAD"]);
    let pre_head = commit_id(&work_repo, "HEAD");

    run_git(root, &["clone", remote_repo.to_str().unwrap(), "peer"]);
    run_git(&peer_repo, &["config", "user.email", "peer@example.com"]);
    run_git(&peer_repo, &["config", "user.name", "Peer"]);
    run_git(&peer_repo, &["config", "commit.gpgsign", "false"]);
    fs::write(peer_repo.join("file.txt"), "remote advanced\n").unwrap();
    run_git(&peer_repo, &["add", "file.txt"]);
    run_git(
        &peer_repo,
        &[
            "-c",
            "commit.gpgsign=false",
            "commit",
            "-m",
            "remote advanced",
        ],
    );
    run_git(&peer_repo, &["push", "origin", "HEAD"]);

    fs::write(work_repo.join("file.txt"), "local amended\n").unwrap();
    run_git(&work_repo, &["add", "file.txt"]);
    run_git(
        &work_repo,
        &[
            "-c",
            "commit.gpgsign=false",
            "commit",
            "--amend",
            "-m",
            "local amended",
        ],
    );
    let post_head = commit_id(&work_repo, "HEAD");

    let backend = GixBackend;
    let opened = backend.open(&work_repo).unwrap();
    let decision = opened
        .safe_push_after_commit(&SafePushAfterCommitContext {
            guard: Default::default(),
            amend: true,
            local_branch: Some(branch),
            pre_head: Some(pre_head),
            post_head: Some(post_head),
            hooks: gitcomet_core::services::GitHooks::Run,
        })
        .unwrap();

    let SafePushAfterCommitDecision::Blocked {
        summary,
        lease: None,
    } = decision
    else {
        panic!("remote-advanced amend should block without lease");
    };
    assert!(summary.contains("changed while committing"));
    assert!(!run_git_capture(&work_repo, &["status", "--short"]).contains("UU "));
}

#[test]
fn safe_push_after_commit_remote_advance_does_not_refresh_force_lease_tracking_ref() {
    let dir = tempfile::tempdir().unwrap();
    let root = dir.path();

    let remote_repo = root.join("remote.git");
    let work_repo = root.join("work");
    let peer_repo = root.join("peer");
    fs::create_dir_all(&remote_repo).unwrap();
    fs::create_dir_all(&work_repo).unwrap();

    run_git(&remote_repo, &["init", "--bare"]);
    run_git(&work_repo, &["init"]);
    append_config(
        &work_repo,
        &[
            ("user.email", "you@example.com"),
            ("user.name", "You"),
            ("commit.gpgsign", "false"),
        ],
    );
    run_git(
        &work_repo,
        &[
            "remote",
            "add",
            "origin",
            remote_repo.to_str().expect("remote path"),
        ],
    );

    fs::write(work_repo.join("file.txt"), "base\n").unwrap();
    run_git(&work_repo, &["add", "file.txt"]);
    run_git(
        &work_repo,
        &["-c", "commit.gpgsign=false", "commit", "-m", "base"],
    );
    let branch = run_git_capture(&work_repo, &["branch", "--show-current"])
        .trim()
        .to_string();
    run_git(&work_repo, &["push", "-u", "origin", "HEAD"]);
    let tracking_ref = format!("refs/remotes/origin/{branch}");
    let tracking_before = commit_id(&work_repo, &tracking_ref);

    run_git(root, &["clone", remote_repo.to_str().unwrap(), "peer"]);
    run_git(&peer_repo, &["config", "user.email", "peer@example.com"]);
    run_git(&peer_repo, &["config", "user.name", "Peer"]);
    run_git(&peer_repo, &["config", "commit.gpgsign", "false"]);
    fs::write(peer_repo.join("file.txt"), "remote advanced\n").unwrap();
    run_git(&peer_repo, &["add", "file.txt"]);
    run_git(
        &peer_repo,
        &[
            "-c",
            "commit.gpgsign=false",
            "commit",
            "-m",
            "remote advanced",
        ],
    );
    run_git(&peer_repo, &["push", "origin", "HEAD"]);
    let remote_advanced = commit_id(&remote_repo, &format!("refs/heads/{branch}"));

    fs::write(work_repo.join("file.txt"), "local commit\n").unwrap();
    run_git(&work_repo, &["add", "file.txt"]);
    run_git(
        &work_repo,
        &["-c", "commit.gpgsign=false", "commit", "-m", "local commit"],
    );
    let post_head = commit_id(&work_repo, "HEAD");

    let backend = GixBackend;
    let opened = backend.open(&work_repo).unwrap();
    let decision = opened
        .safe_push_after_commit(&SafePushAfterCommitContext {
            guard: Default::default(),
            amend: false,
            local_branch: Some(branch.clone()),
            pre_head: None,
            post_head: Some(post_head),
            hooks: gitcomet_core::services::GitHooks::Run,
        })
        .unwrap();

    let SafePushAfterCommitDecision::Blocked {
        summary,
        lease: None,
    } = decision
    else {
        panic!("remote-advanced commit should block without lease");
    };
    assert!(summary.contains("changed while committing"));
    assert_eq!(commit_id(&work_repo, &tracking_ref), tracking_before);
    assert_eq!(commit_id(&work_repo, "FETCH_HEAD"), remote_advanced);

    assert!(
        opened.push_force_with_output().is_err(),
        "generic force-with-lease should reject the stale tracking ref"
    );
    assert_eq!(
        commit_id(&remote_repo, &format!("refs/heads/{branch}")),
        remote_advanced
    );
}

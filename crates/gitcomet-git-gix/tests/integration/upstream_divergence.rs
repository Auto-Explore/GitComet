use crate::git_cli::run_git;
use gitcomet_core::domain::{BranchPublication, UpstreamDivergence};
use gitcomet_core::services::GitBackend;
use gitcomet_git_gix::GixBackend;
use std::fs;
use std::path::Path;

fn git_remote_url(path: &Path) -> String {
    if cfg!(windows) {
        // Ensure Windows drive-letter paths are never treated as scp-style host:path.
        let normalized = path.to_string_lossy().replace('\\', "/");
        format!("file:///{normalized}")
    } else {
        path.to_string_lossy().into_owned()
    }
}

#[test]
fn upstream_divergence_reports_ahead_and_behind_counts() {
    let dir = tempfile::tempdir().unwrap();
    let root = dir.path();

    let remote_repo = root.join("remote.git");
    let work_repo = root.join("work");
    let peer_repo = root.join("peer");
    fs::create_dir_all(&remote_repo).unwrap();
    fs::create_dir_all(&work_repo).unwrap();

    run_git(&remote_repo, &["init", "--bare", "-b", "main"]);

    run_git(&work_repo, &["init", "-b", "main"]);
    run_git(&work_repo, &["config", "user.email", "you@example.com"]);
    run_git(&work_repo, &["config", "user.name", "You"]);
    run_git(&work_repo, &["config", "commit.gpgsign", "false"]);
    let origin_url = git_remote_url(&remote_repo);
    run_git(
        &work_repo,
        &["remote", "add", "origin", origin_url.as_str()],
    );

    fs::write(work_repo.join("file.txt"), "base\n").unwrap();
    run_git(&work_repo, &["add", "file.txt"]);
    run_git(
        &work_repo,
        &["-c", "commit.gpgsign=false", "commit", "-m", "base"],
    );
    run_git(&work_repo, &["push", "-u", "origin", "main"]);

    fs::write(work_repo.join("file.txt"), "base\nlocal ahead\n").unwrap();
    run_git(&work_repo, &["add", "file.txt"]);
    run_git(
        &work_repo,
        &["-c", "commit.gpgsign=false", "commit", "-m", "local ahead"],
    );

    run_git(
        root,
        &[
            "clone",
            origin_url.as_str(),
            peer_repo.to_str().expect("peer path"),
        ],
    );
    run_git(&peer_repo, &["config", "user.email", "you@example.com"]);
    run_git(&peer_repo, &["config", "user.name", "You"]);
    run_git(&peer_repo, &["config", "commit.gpgsign", "false"]);
    fs::write(peer_repo.join("peer.txt"), "remote ahead\n").unwrap();
    run_git(&peer_repo, &["add", "peer.txt"]);
    run_git(
        &peer_repo,
        &["-c", "commit.gpgsign=false", "commit", "-m", "remote ahead"],
    );
    run_git(&peer_repo, &["push", "origin", "main"]);

    run_git(&work_repo, &["fetch", "origin"]);

    let backend = GixBackend;
    let opened = backend.open(&work_repo).expect("open repository");
    let divergence = opened
        .upstream_divergence(&gitcomet_core::services::CancellationToken::new())
        .expect("read divergence");

    assert_eq!(
        divergence,
        Some(UpstreamDivergence {
            ahead: 1,
            behind: 1
        })
    );
}

#[test]
fn upstream_divergence_returns_none_when_branch_has_no_upstream() {
    let dir = tempfile::tempdir().unwrap();
    let work_repo = dir.path().join("work");
    fs::create_dir_all(&work_repo).unwrap();

    run_git(&work_repo, &["init", "-b", "main"]);
    run_git(&work_repo, &["config", "user.email", "you@example.com"]);
    run_git(&work_repo, &["config", "user.name", "You"]);
    run_git(&work_repo, &["config", "commit.gpgsign", "false"]);
    fs::write(work_repo.join("file.txt"), "base\n").unwrap();
    run_git(&work_repo, &["add", "file.txt"]);
    run_git(
        &work_repo,
        &["-c", "commit.gpgsign=false", "commit", "-m", "base"],
    );

    let backend = GixBackend;
    let opened = backend.open(&work_repo).expect("open repository");
    let divergence = opened
        .upstream_divergence(&gitcomet_core::services::CancellationToken::new())
        .expect("read divergence");

    assert_eq!(divergence, None);
}

#[test]
fn upstream_divergence_reflects_new_upstream_without_reopen() {
    let dir = tempfile::tempdir().unwrap();
    let root = dir.path();

    let remote_repo = root.join("remote.git");
    let work_repo = root.join("work");
    fs::create_dir_all(&remote_repo).unwrap();
    fs::create_dir_all(&work_repo).unwrap();

    run_git(&remote_repo, &["init", "--bare", "-b", "main"]);

    run_git(&work_repo, &["init", "-b", "main"]);
    run_git(&work_repo, &["config", "user.email", "you@example.com"]);
    run_git(&work_repo, &["config", "user.name", "You"]);
    run_git(&work_repo, &["config", "commit.gpgsign", "false"]);
    let origin_url = git_remote_url(&remote_repo);
    run_git(
        &work_repo,
        &["remote", "add", "origin", origin_url.as_str()],
    );

    fs::write(work_repo.join("file.txt"), "base\n").unwrap();
    run_git(&work_repo, &["add", "file.txt"]);
    run_git(
        &work_repo,
        &["-c", "commit.gpgsign=false", "commit", "-m", "base"],
    );

    run_git(&work_repo, &["checkout", "-b", "feature"]);
    fs::write(work_repo.join("feature.txt"), "feature\n").unwrap();
    run_git(&work_repo, &["add", "feature.txt"]);
    run_git(
        &work_repo,
        &["-c", "commit.gpgsign=false", "commit", "-m", "feature"],
    );

    let backend = GixBackend;
    let opened = backend.open(&work_repo).expect("open repository");

    assert_eq!(
        opened
            .upstream_divergence(&gitcomet_core::services::CancellationToken::new())
            .expect("read divergence"),
        None
    );

    opened
        .push_set_upstream_with_output("origin", "feature")
        .expect("push branch and configure upstream");

    assert_eq!(
        opened
            .upstream_divergence(&gitcomet_core::services::CancellationToken::new())
            .expect("read divergence after push -u"),
        Some(UpstreamDivergence {
            ahead: 0,
            behind: 0,
        })
    );
}

#[test]
fn upstream_divergence_returns_none_on_detached_head() {
    let dir = tempfile::tempdir().unwrap();
    let root = dir.path();

    let remote_repo = root.join("remote.git");
    let work_repo = root.join("work");
    fs::create_dir_all(&remote_repo).unwrap();
    fs::create_dir_all(&work_repo).unwrap();

    run_git(&remote_repo, &["init", "--bare", "-b", "main"]);

    run_git(&work_repo, &["init", "-b", "main"]);
    run_git(&work_repo, &["config", "user.email", "you@example.com"]);
    run_git(&work_repo, &["config", "user.name", "You"]);
    run_git(&work_repo, &["config", "commit.gpgsign", "false"]);
    let origin_url = git_remote_url(&remote_repo);
    run_git(
        &work_repo,
        &["remote", "add", "origin", origin_url.as_str()],
    );

    fs::write(work_repo.join("file.txt"), "base\n").unwrap();
    run_git(&work_repo, &["add", "file.txt"]);
    run_git(
        &work_repo,
        &["-c", "commit.gpgsign=false", "commit", "-m", "base"],
    );
    run_git(&work_repo, &["push", "-u", "origin", "main"]);
    run_git(&work_repo, &["checkout", "--detach", "HEAD"]);

    let backend = GixBackend;
    let opened = backend.open(&work_repo).expect("open repository");
    let divergence = opened
        .upstream_divergence(&gitcomet_core::services::CancellationToken::new())
        .expect("read divergence");

    assert_eq!(divergence, None);
}

fn init_work_repo(path: &Path) {
    fs::create_dir_all(path).unwrap();
    run_git(path, &["init", "-b", "main"]);
    run_git(path, &["config", "user.email", "you@example.com"]);
    run_git(path, &["config", "user.name", "You"]);
    run_git(path, &["config", "commit.gpgsign", "false"]);
}

fn commit_file(repo: &Path, name: &str) {
    fs::write(repo.join(name), format!("{name}\n")).unwrap();
    run_git(repo, &["add", name]);
    run_git(repo, &["-c", "commit.gpgsign=false", "commit", "-m", name]);
}

fn branch_publications(repo: &Path) -> Vec<(String, BranchPublication)> {
    let opened = GixBackend.open(repo).expect("open repository");
    let mut branches: Vec<_> = opened
        .list_branches(&gitcomet_core::services::CancellationToken::new())
        .expect("list branches")
        .into_iter()
        .map(|branch| (branch.name, branch.publication))
        .collect();
    branches.sort_by(|a, b| a.0.cmp(&b.0));
    branches
}

fn add_origin(root: &Path, work_repo: &Path) {
    let remote_repo = root.join("remote.git");
    fs::create_dir_all(&remote_repo).unwrap();
    run_git(&remote_repo, &["init", "--bare", "-b", "main"]);
    let origin_url = git_remote_url(&remote_repo);
    run_git(work_repo, &["remote", "add", "origin", origin_url.as_str()]);
}

#[test]
fn branches_without_upstream_count_commits_on_no_remote() {
    let dir = tempfile::tempdir().unwrap();
    let work_repo = dir.path().join("work");
    init_work_repo(&work_repo);
    add_origin(dir.path(), &work_repo);
    commit_file(&work_repo, "base.txt");
    run_git(&work_repo, &["push", "-u", "origin", "main"]);
    commit_file(&work_repo, "ahead.txt");
    run_git(&work_repo, &["branch", "--no-track", "copy", "origin/main"]);
    run_git(&work_repo, &["switch", "-c", "feature"]);
    commit_file(&work_repo, "one.txt");
    commit_file(&work_repo, "two.txt");

    assert_eq!(
        branch_publications(&work_repo),
        [
            (
                "copy".to_owned(),
                BranchPublication::Unpushed { commits: 0 }
            ),
            // main's `ahead.txt` is under feature too, and on no remote.
            (
                "feature".to_owned(),
                BranchPublication::Unpushed { commits: 3 }
            ),
            // A live upstream counts through its divergence instead.
            ("main".to_owned(), BranchPublication::NotMeasured),
        ]
    );
}

#[test]
fn branches_without_tracking_config_still_count_commits_on_no_remote() {
    let dir = tempfile::tempdir().unwrap();
    let work_repo = dir.path().join("work");
    init_work_repo(&work_repo);
    add_origin(dir.path(), &work_repo);
    commit_file(&work_repo, "base.txt");
    // No `-u`: no branch section, so listing takes the loose-ref path.
    run_git(&work_repo, &["push", "origin", "main"]);
    commit_file(&work_repo, "local.txt");

    assert_eq!(
        branch_publications(&work_repo),
        [(
            "main".to_owned(),
            BranchPublication::Unpushed { commits: 1 }
        )]
    );
}

/// A remote that renamed its default branch leaves `origin/HEAD` pointing at
/// a ref a prune then removes. That ref names no commit, so it is skipped:
/// the other remote branches still decide what is unpushed.
#[test]
fn a_dangling_remote_head_does_not_stop_the_count() {
    let dir = tempfile::tempdir().unwrap();
    let work_repo = dir.path().join("work");
    init_work_repo(&work_repo);
    add_origin(dir.path(), &work_repo);
    commit_file(&work_repo, "base.txt");
    run_git(&work_repo, &["push", "origin", "main"]);
    commit_file(&work_repo, "local.txt");
    run_git(
        &work_repo,
        &[
            "symbolic-ref",
            "refs/remotes/origin/HEAD",
            "refs/remotes/origin/renamed-away",
        ],
    );

    assert_eq!(
        branch_publications(&work_repo),
        [(
            "main".to_owned(),
            BranchPublication::Unpushed { commits: 1 }
        )]
    );
}

#[test]
fn deleted_upstream_reads_as_gone_without_a_count() {
    let dir = tempfile::tempdir().unwrap();
    let work_repo = dir.path().join("work");
    init_work_repo(&work_repo);
    add_origin(dir.path(), &work_repo);
    commit_file(&work_repo, "base.txt");
    run_git(&work_repo, &["push", "-u", "origin", "main"]);
    run_git(&work_repo, &["switch", "-c", "merged"]);
    commit_file(&work_repo, "merged.txt");
    run_git(&work_repo, &["push", "-u", "origin", "merged"]);
    run_git(&work_repo, &["push", "origin", "--delete", "merged"]);

    assert_eq!(
        branch_publications(&work_repo),
        [
            ("main".to_owned(), BranchPublication::NotMeasured),
            ("merged".to_owned(), BranchPublication::UpstreamGone),
        ]
    );
}

#[test]
fn repository_without_remote_measures_nothing() {
    let dir = tempfile::tempdir().unwrap();
    let work_repo = dir.path().join("work");
    init_work_repo(&work_repo);
    commit_file(&work_repo, "base.txt");
    run_git(&work_repo, &["branch", "side"]);

    assert_eq!(
        branch_publications(&work_repo),
        [
            ("main".to_owned(), BranchPublication::NotMeasured),
            ("side".to_owned(), BranchPublication::NotMeasured),
        ]
    );
}

fn commit_at(repo: &Path, name: &str, unix_seconds: i64) {
    fs::write(repo.join(name), format!("{name}\n")).unwrap();
    run_git(repo, &["add", name]);
    let date = format!("{unix_seconds} +0000");
    let status = std::process::Command::new("git")
        .current_dir(repo)
        .env("GIT_COMMITTER_DATE", &date)
        .env("GIT_AUTHOR_DATE", &date)
        .args(["-c", "commit.gpgsign=false", "commit", "-q", "-m", name])
        .status()
        .expect("run git commit");
    assert!(status.success(), "git commit {name}");
}

/// Every listing path carries each branch tip's committer date: the loose-ref
/// path with no tracking config, and the tracking path once a branch has an
/// upstream.
#[test]
fn branches_carry_their_tip_commit_dates() {
    let dir = tempfile::tempdir().unwrap();
    let work_repo = dir.path().join("work");
    init_work_repo(&work_repo);
    commit_at(&work_repo, "base.txt", 1_700_000_000);
    run_git(&work_repo, &["switch", "-c", "topic"]);
    commit_at(&work_repo, "topic.txt", 1_700_086_400);

    let dates = |repo: &Path| {
        let mut dates: Vec<_> = GixBackend
            .open(repo)
            .expect("open repository")
            .list_branches(&gitcomet_core::services::CancellationToken::new())
            .expect("list branches")
            .into_iter()
            .map(|branch| (branch.name, branch.committed_at))
            .collect();
        dates.sort();
        dates
    };
    let expected = [
        ("main".to_owned(), Some(1_700_000_000)),
        ("topic".to_owned(), Some(1_700_086_400)),
    ];
    assert_eq!(dates(&work_repo), expected);

    // With a tracked branch, listing goes through `git for-each-ref` instead.
    add_origin(dir.path(), &work_repo);
    run_git(&work_repo, &["push", "-u", "origin", "main"]);
    assert_eq!(dates(&work_repo), expected);
}

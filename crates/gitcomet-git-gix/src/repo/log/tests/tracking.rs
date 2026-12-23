use super::*;
use gitcomet_core::domain::{HeadTracking, Upstream};
use gitcomet_core::history_perf::{Work, capture, count};
use gitcomet_core::services::{GitBackend, GitRepository};

fn tracking_fixture() -> (tempfile::TempDir, PathBuf, PathBuf) {
    let root = tempfile::tempdir().unwrap();
    let remote = root.path().join("remote");
    let local = root.path().join("local");
    fs::create_dir(&remote).unwrap();
    init_test_repo(&remote);
    git_success(&remote, &["checkout", "-b", "main"]);
    commit_file(&remote, "file", "first", "first");
    let output = git_command()
        .args(["clone", "-q"])
        .arg(&remote)
        .arg(&local)
        .output()
        .unwrap();
    assert!(output.status.success());
    (root, remote, local)
}

#[test]
fn head_tracking_pairs_current_branch_upstream_and_divergence() {
    let (_root, remote, local) = tracking_fixture();
    for value in ["second", "third", "fourth"] {
        commit_file(&remote, "file", value, value);
    }
    git_success(&local, &["fetch", "origin"]);
    let repo = open_repo(&local);
    assert_eq!(
        repo.head_tracking(&CancellationToken::new()).unwrap(),
        HeadTracking::Tracking {
            branch: "main".into(),
            upstream: Upstream {
                remote: "origin".into(),
                branch: "main".into(),
            },
            divergence: Some(UpstreamDivergence {
                ahead: 0,
                behind: 3,
            }),
        }
    );
    git_success(&local, &["checkout", "-b", "other"]);
    assert_eq!(
        repo.head_tracking(&CancellationToken::new()).unwrap(),
        HeadTracking::Untracked {
            branch: "other".into(),
        }
    );
    git_success(&local, &["checkout", "--detach"]);
    assert_eq!(
        repo.head_tracking(&CancellationToken::new()).unwrap(),
        HeadTracking::Detached
    );
}

#[test]
fn head_tracking_preserves_configured_upstream_when_tracking_target_is_missing() {
    let (_root, _remote, local) = tracking_fixture();
    git_success(&local, &["update-ref", "-d", "refs/remotes/origin/main"]);
    assert_eq!(
        open_repo(&local)
            .head_tracking(&CancellationToken::new())
            .unwrap(),
        HeadTracking::Tracking {
            branch: "main".into(),
            upstream: Upstream {
                remote: "origin".into(),
                branch: "main".into(),
            },
            divergence: None,
        }
    );
}

#[test]
fn head_tracking_checks_cancellation_before_reopening_a_broken_repository() {
    let (_root, _remote, local) = tracking_fixture();
    let repo = open_repo(&local);
    // Breaks the reopen but not the operation lease, which comes first.
    fs::remove_file(local.join(".git/HEAD")).unwrap();
    let cancellation = CancellationToken::new();
    cancellation.cancel();
    let error = repo.head_tracking(&cancellation).unwrap_err();
    assert!(matches!(error.kind(), ErrorKind::Cancelled), "{error:?}");
}

#[test]
fn head_tracking_preserves_configured_upstream_for_an_unborn_branch() {
    let (_root, _remote, local) = tracking_fixture();
    git_success(&local, &["checkout", "--orphan", "unborn"]);
    git_success(&local, &["config", "branch.unborn.remote", "origin"]);
    git_success(
        &local,
        &["config", "branch.unborn.merge", "refs/heads/main"],
    );
    assert_eq!(
        open_repo(&local)
            .head_tracking(&CancellationToken::new())
            .unwrap(),
        HeadTracking::Tracking {
            branch: "unborn".into(),
            upstream: Upstream {
                remote: "origin".into(),
                branch: "main".into()
            },
            divergence: None,
        }
    );
}

#[test]
fn head_tracking_reads_each_linked_worktrees_own_head() {
    let (root, remote, local) = tracking_fixture();
    commit_file(&remote, "file", "second", "second");
    git_success(&local, &["fetch", "origin"]);
    git_success(&local, &["branch", "--track", "linked", "origin/main"]);
    let linked = root.path().join("linked");
    git_success(
        &local,
        &["worktree", "add", linked.to_str().unwrap(), "linked"],
    );
    let token = CancellationToken::new();
    let common = gitcomet_core::path_utils::canonicalize_or_original(local.join(".git"));
    for (path, branch, behind) in [(&local, "main", 1), (&linked, "linked", 0)] {
        let expected = HeadTracking::Tracking {
            branch: branch.into(),
            upstream: Upstream {
                remote: "origin".into(),
                branch: "main".into(),
            },
            divergence: Some(UpstreamDivergence { ahead: 0, behind }),
        };
        assert_eq!(open_repo(path).head_tracking(&token).unwrap(), expected);
        let snapshot = crate::backend::GixBackend
            .repository_tab_tracking(path, &token)
            .unwrap();
        assert_eq!(snapshot.tracking, expected);
        assert_eq!(snapshot.location.common_dir.as_ref(), Some(&common));
        assert_eq!(snapshot.location.linked, path == &linked);
    }
}

#[test]
fn tab_tracking_reads_a_folder_by_path_and_counts_an_unchanged_pair_of_tips_once() {
    let (root, remote, local) = tracking_fixture();
    commit_file(&remote, "file", "second", "second");
    git_success(&local, &["fetch", "origin"]);
    git_success(&local, &["config", "user.name", "Tab Test"]);
    git_success(&local, &["config", "user.email", "tab@example.com"]);
    commit_file(&local, "local", "unpushed", "unpushed");
    let backend = crate::backend::GixBackend;
    let token = CancellationToken::new();
    let diverged = HeadTracking::Tracking {
        branch: "main".into(),
        upstream: Upstream {
            remote: "origin".into(),
            branch: "main".into(),
        },
        divergence: Some(UpstreamDivergence {
            ahead: 1,
            behind: 1,
        }),
    };

    let _capture = capture();
    for _ in 0..2 {
        let snapshot = backend.repository_tab_tracking(&local, &token).unwrap();
        assert_eq!(snapshot.tracking, diverged);
        assert_eq!(count(Work::DivergenceWalk), 2);
    }

    let gone = backend
        .repository_tab_tracking(&root.path().join("gone"), &token)
        .unwrap_err();
    assert!(
        matches!(gone.kind(), ErrorKind::Io(std::io::ErrorKind::NotFound)),
        "{gone:?}"
    );
    let not_a_repository = root.path().join("plain");
    fs::create_dir(&not_a_repository).unwrap();
    let plain = backend
        .repository_tab_tracking(&not_a_repository, &token)
        .unwrap_err();
    assert!(
        matches!(plain.kind(), ErrorKind::NotARepository),
        "{plain:?}"
    );
}

#[test]
fn tab_tracking_keeps_clones_with_different_replacements_separate() {
    let (root, remote, local) = tracking_fixture();
    commit_file(&remote, "file", "second", "second");
    commit_file(&remote, "file", "third", "third");
    git_success(&local, &["fetch", "origin"]);
    let other = root.path().join("other");
    git_success(root.path(), &["clone", "-q", "remote", "other"]);
    git_success(&other, &["reset", "--hard", "HEAD~2"]);
    git_success(&other, &["replace", "--graft", "origin/main~1"]);
    let backend = crate::backend::GixBackend;
    let token = CancellationToken::new();
    let read = |dir: &std::path::Path| {
        backend
            .repository_tab_tracking(dir, &token)
            .unwrap()
            .tracking
    };
    let normal = read(&local);
    let uncached = open_repo(&other).head_tracking(&token).unwrap();
    assert_ne!(
        normal, uncached,
        "a local replacement changes the reachable commits"
    );
    assert_eq!(read(&other), uncached);
    let _capture = capture();
    assert_eq!(read(&other), uncached);
    git_success(&other, &["replace", "-d", "origin/main~1"]);
    assert_eq!(read(&other), normal);
    assert_eq!(count(Work::DivergenceWalk), 0);
}

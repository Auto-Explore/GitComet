use super::*;
use gitcomet_core::domain::{CommitId, FileStatus, FileStatusKind};

fn status(path: &str, kind: FileStatusKind) -> FileStatus {
    FileStatus {
        path: PathBuf::from(path),
        kind,
        conflict: None,
        submodule: None,
    }
}

fn worktree() -> Worktree {
    Worktree {
        bare: false,
        path: PathBuf::from("/wt/side"),
        head: Some(CommitId("abc123".into())),
        branch: Some("side".into()),
        detached: false,
        last_activity: None,
        missing: false,
        locked: None,
    }
}

#[test]
fn a_summary_sums_staged_and_unstaged_into_the_three_buckets() {
    let repo_status = RepoStatus {
        staged: std::sync::Arc::new(vec![status("gone.txt", FileStatusKind::Deleted)]),
        unstaged: std::sync::Arc::new(vec![
            status("edited.txt", FileStatusKind::Modified),
            status("new.txt", FileStatusKind::Untracked),
        ]),
    };

    let summary = worktree_dirty_summary(worktree(), repo_status, true, Default::default());
    assert_eq!(
        (summary.added, summary.modified, summary.deleted),
        (1, 1, 1)
    );
    assert!(summary.is_dirty());
    // The rows list these files, so the scan has to hand them over rather
    // than reducing them to counts and dropping them.
    assert_eq!(summary.unstaged.len(), 2);
    assert_eq!(summary.staged.len(), 1);
    assert_eq!(summary.staged[0].path, PathBuf::from("gone.txt"));
}

/// The row is anchored by HEAD and labelled by branch, so the scan has to
/// carry both through; the repo's own worktree list is loaded lazily and
/// cannot be relied on.
#[test]
fn a_summary_carries_the_worktrees_identity() {
    let summary =
        worktree_dirty_summary(worktree(), RepoStatus::default(), true, Default::default());
    assert_eq!(summary.path, PathBuf::from("/wt/side"));
    assert_eq!(summary.head.as_ref().map(|id| id.as_ref()), Some("abc123"));
    assert_eq!(summary.branch.as_deref(), Some("side"));
    assert!(!summary.detached);
    assert!(!summary.is_dirty(), "a clean tree must not be reported");
}

/// The scan's own workdir arrives canonicalized while git reports the path it
/// recorded, so the two spell the same directory differently whenever the repo
/// root is reached through a symlink. Missing that match scans this tab's own
/// worktree and renders its changes twice.
#[cfg(unix)]
#[test]
fn a_symlinked_repo_root_is_still_recognised_as_our_own_worktree() {
    let dir = tempfile::tempdir().expect("temp dir");
    let real = dir.path().join("real");
    std::fs::create_dir(&real).expect("create real worktree dir");
    let linked = dir.path().join("linked");
    std::os::unix::fs::symlink(&real, &linked).expect("symlink");

    let own_workdir = canonicalize_or_original(linked.clone());
    assert_ne!(
        own_workdir, linked,
        "fixture must actually produce two spellings of one directory"
    );

    assert!(
        is_own_worktree(&linked, &own_workdir),
        "the path git reports must still match our canonicalized workdir"
    );
    assert!(
        is_own_worktree(&real, &own_workdir),
        "and so must the resolved one"
    );
    assert!(
        !is_own_worktree(&dir.path().join("other"), &own_workdir),
        "a genuinely different worktree is still scanned"
    );
}

#[test]
fn backend_cancellation_during_open_aborts_the_whole_scan_without_marking_unknown() {
    struct CancelledOpen;
    impl GitBackend for CancelledOpen {
        fn open(&self, _: &Path) -> gitcomet_core::services::Result<Arc<dyn GitRepository>> {
            Err(Error::new(ErrorKind::Cancelled))
        }
    }

    let mut scan = crate::model::WorktreeDirtyScan::default();
    let repository =
        crate::store::repository_runtime::RepositoryRuntime::new(RepoLifetime::allocate());
    let mut checkout = worktree();
    let temp = tempfile::tempdir().unwrap();
    checkout.path = temp.path().to_path_buf();
    let cancellation = CancellationToken::new();
    let result = scan_worktree_status(
        &mut scan,
        &checkout,
        None,
        &CancelledOpen,
        &repository.worktree_cache(),
        &cancellation,
    );
    assert!(
        !cancellation.is_cancelled(),
        "the backend stopped independently"
    );
    assert!(matches!(result, Err(error) if matches!(error.kind(), ErrorKind::Cancelled)));
    assert!(scan.unknown.is_empty());
    assert!(scan.dirty.is_empty());
}

#[test]
fn cancellation_is_distinct_from_unavailable_status_and_optional_line_counts() {
    let cancellation = CancellationToken::new();
    let stats: Result<gitcomet_core::domain::UncommittedLineStats, Error> =
        Err(Error::new(ErrorKind::Cancelled));
    assert!(
        matches!(scan_observation(stats, &cancellation), Err(e) if matches!(e.kind(), ErrorKind::Cancelled))
    );
    let unavailable: Result<RepoStatus, Error> = Err(Error::new(ErrorKind::NotARepository));
    assert!(
        scan_observation(unavailable, &cancellation)
            .unwrap()
            .is_none()
    );
    cancellation.cancel();
    assert!(
        matches!(scan_observation(Ok(RepoStatus::default()), &cancellation), Err(e) if matches!(e.kind(), ErrorKind::Cancelled))
    );
}

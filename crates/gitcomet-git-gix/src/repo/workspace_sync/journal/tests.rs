use super::*;
use crate::test_support::{git_stdout, git_success, init_test_repo, open_repo, write_file};
use gitcomet_core::workspace_sync::{BranchSyncResult, BranchSyncStatus};

fn interrupted(path: &Path, committed: bool) -> GixRepo {
    init_test_repo(path);
    git_success(path, &["symbolic-ref", "HEAD", "refs/heads/main"]);
    write_file(path, "file", "base");
    git_success(path, &["add", "file"]);
    git_success(path, &["commit", "-qm", "first"]);
    let old = CommitId(git_stdout(path, &["rev-parse", "HEAD"]).into());
    write_file(path, "file", "incoming");
    git_success(path, &["commit", "-qam", "second"]);
    let new = CommitId(git_stdout(path, &["rev-parse", "HEAD"]).into());
    git_success(path, &["reset", "--hard", old.as_ref()]);
    write_file(path, "unrelated", "staged");
    git_success(path, &["add", "unrelated"]);
    write_file(path, "unrelated", "unstaged");
    let handle = open_repo(path);
    let plan = handle
        .preview_branch_sync_impl(&CancellationToken::new())
        .unwrap()
        .branches
        .remove(0);
    let storage = Storage::open(&handle.common_dir_impl()).unwrap();
    let journal = Journal::prepare(&handle, &plan, &new).unwrap();
    storage.record(&journal).unwrap();
    journal.write_files(&handle, &old, &new).unwrap();
    if committed {
        git_success(
            path,
            &["update-ref", "refs/heads/main", new.as_ref(), old.as_ref()],
        );
    }
    handle
}

#[test]
fn explicit_recovery_reconciles_to_the_current_tip_and_preserves_local_work() {
    for committed in [false, true] {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path();
        let repo = interrupted(path, committed);
        let tip = git_stdout(path, &["rev-parse", "HEAD"]);
        let p = repo
            .preview_branch_sync_impl(&CancellationToken::new())
            .unwrap();
        let plan = &p.branches[0];
        assert!(
            matches!(plan.status,BranchSyncStatus::Recover{branch_advanced,..} if branch_advanced == committed)
        );
        assert_eq!(fs::read_to_string(path.join("file")).unwrap(), "incoming");
        assert_eq!(
            repo.apply_branch_sync_impl(&p.common_dir, plan).unwrap(),
            BranchSyncResult::Recovered
        );
        assert_eq!(git_stdout(path, &["rev-parse", "HEAD"]), tip);
        assert_eq!(
            fs::read_to_string(path.join("file")).unwrap(),
            if committed { "incoming" } else { "base" }
        );
        assert_eq!(git_stdout(path, &["show", ":unrelated"]), "staged");
        assert_eq!(
            fs::read_to_string(path.join("unrelated")).unwrap(),
            "unstaged"
        );
        Storage::open(&p.common_dir)
            .unwrap()
            .require_clear()
            .unwrap();
    }
}

#[test]
fn a_new_edit_or_index_after_recovery_preview_is_never_overwritten() {
    for staged in [false, true] {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path();
        let repo = interrupted(path, false);
        let p = repo
            .preview_branch_sync_impl(&CancellationToken::new())
            .unwrap();
        write_file(path, "file", "later edit");
        if staged {
            git_success(path, &["add", "file"]);
        }
        let result = repo
            .apply_branch_sync_impl(&p.common_dir, &p.branches[0])
            .unwrap();
        assert!(matches!(result, BranchSyncResult::RecoveryRequired(_)));
        assert_eq!(fs::read_to_string(path.join("file")).unwrap(), "later edit");
        assert!(
            Storage::open(&p.common_dir)
                .unwrap()
                .require_clear()
                .is_err()
        );
        let next = repo
            .preview_branch_sync_impl(&CancellationToken::new())
            .unwrap();
        assert!(matches!(
            &next.branches[0].status,
            BranchSyncStatus::ManualRecovery { .. }
        ));
        assert_eq!(fs::read_to_string(path.join("file")).unwrap(), "later edit");
        assert!(
            Storage::open(&p.common_dir)
                .unwrap()
                .require_clear()
                .is_err()
        );
    }
}

#[test]
fn a_changed_journal_never_directs_writes_outside_a_registered_checkout() {
    let dir = tempfile::tempdir().unwrap();
    let other = tempfile::tempdir().unwrap();
    let repo = interrupted(dir.path(), false);
    let p = repo
        .preview_branch_sync_impl(&CancellationToken::new())
        .unwrap();
    write_file(other.path(), "file", "do not change");
    {
        let storage = Storage::open(&p.common_dir).unwrap();
        let mut journal: Journal =
            serde_json::from_slice(&fs::read(&storage.path).unwrap()).unwrap();
        journal.files[0].path = other.path().into();
        fs::write(&storage.path, serde_json::to_vec(&journal).unwrap()).unwrap();
    }
    let result = repo
        .apply_branch_sync_impl(&p.common_dir, &p.branches[0])
        .unwrap();
    assert!(matches!(result, BranchSyncResult::RecoveryRequired(_)));
    assert_eq!(
        fs::read_to_string(other.path().join("file")).unwrap(),
        "do not change"
    );
    assert_eq!(
        fs::read_to_string(dir.path().join("file")).unwrap(),
        "incoming"
    );
}

#[test]
fn manual_resolution_retires_only_the_reviewed_record_after_a_commit_or_switch() {
    for switched in [false, true] {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path();
        let repo = interrupted(path, false);
        git_success(path, &["commit", "-qm", "resolved manually"]);
        if switched {
            git_success(path, &["switch", "-c", "elsewhere"]);
        }
        let head = git_stdout(path, &["rev-parse", "HEAD"]);
        let p = repo
            .preview_branch_sync_impl(&CancellationToken::new())
            .unwrap();
        let plan = &p.branches[0];
        assert!(matches!(
            plan.status,
            BranchSyncStatus::ManualRecovery { .. }
        ));
        assert_eq!(plan.worktrees.len(), 1);
        assert!(
            Storage::open(&p.common_dir)
                .unwrap()
                .require_clear()
                .is_err()
        );
        assert_eq!(
            repo.apply_branch_sync_impl(&p.common_dir, plan).unwrap(),
            BranchSyncResult::Acknowledged
        );
        assert_eq!(git_stdout(path, &["rev-parse", "HEAD"]), head);
        assert_eq!(
            fs::read_to_string(path.join("unrelated")).unwrap(),
            "unstaged"
        );
        assert_eq!(fs::read_to_string(path.join("file")).unwrap(), "incoming");
        Storage::open(&p.common_dir)
            .unwrap()
            .require_clear()
            .unwrap();
        assert_ne!(
            repo.apply_branch_sync_impl(&p.common_dir, plan).unwrap(),
            BranchSyncResult::Acknowledged
        );
    }
}

use super::*;

fn newest_stash(repo: &dyn gitcomet_core::services::GitRepository) -> CommitId {
    repo.stash_list(&CancellationToken::new()).unwrap()[0]
        .id
        .clone()
}

#[test]
fn stash_create_list_apply_and_drop_work() {
    test_git_env::ensure_initialized();
    let dir = tempfile::tempdir().unwrap();
    let repo = dir.path();

    run_git(repo, &["init"]);
    run_git(repo, &["config", "user.email", "you@example.com"]);
    run_git(repo, &["config", "user.name", "You"]);
    run_git(repo, &["config", "commit.gpgsign", "false"]);

    write(repo, "a.txt", "one\n");
    run_git(repo, &["add", "a.txt"]);
    run_git(
        repo,
        &["-c", "commit.gpgsign=false", "commit", "-m", "init"],
    );

    write(repo, "a.txt", "one\ntwo\n");

    let backend = GixBackend;
    let opened = backend.open(repo).unwrap();

    opened.stash_create("wip", false).unwrap();
    assert_eq!(fs::read_to_string(repo.join("a.txt")).unwrap(), "one\n");

    let stashes = opened
        .stash_list(&gitcomet_core::services::CancellationToken::new())
        .unwrap();
    assert!(!stashes.is_empty());
    assert_eq!(stashes[0].index, 0);
    assert!(stashes[0].message.contains("wip"));

    for invalid in ["--index", "stash@{0}", &stashes[0].id.as_ref()[..8]] {
        assert!(opened.stash_apply(&CommitId(invalid.into())).is_err());
    }
    opened.stash_apply(&stashes[0].id).unwrap();
    assert_eq!(
        fs::read_to_string(repo.join("a.txt")).unwrap(),
        "one\ntwo\n"
    );

    opened.stash_drop(0).unwrap();
    let stashes = opened
        .stash_list(&gitcomet_core::services::CancellationToken::new())
        .unwrap();
    assert!(stashes.is_empty());
}

/// `git stash branch` starts the branch where the stash was made, checks it
/// out with the stash applied, and drops the stash.
#[test]
fn stash_branch_checks_out_the_stash_base_with_the_stash_applied() {
    test_git_env::ensure_initialized();
    let dir = tempfile::tempdir().unwrap();
    let repo = dir.path();

    run_git(repo, &["init", "-b", "main"]);
    run_git(repo, &["config", "user.email", "you@example.com"]);
    run_git(repo, &["config", "user.name", "You"]);
    run_git(repo, &["config", "commit.gpgsign", "false"]);
    write(repo, "a.txt", "one\n");
    run_git(repo, &["add", "a.txt"]);
    run_git(repo, &["commit", "-m", "init"]);
    let base = run_git_output(repo, &["rev-parse", "HEAD"]);

    let opened = GixBackend.open(repo).unwrap();
    write(repo, "a.txt", "one\nstashed\n");
    opened.stash_create("wip", false).unwrap();
    // main moves on, so the branch has to start at the stash's base.
    write(repo, "b.txt", "later\n");
    run_git(repo, &["add", "b.txt"]);
    run_git(repo, &["commit", "-m", "later"]);

    let id = newest_stash(opened.as_ref());
    assert!(opened.stash_apply_on_new_branch("-bad", &id).is_err());
    assert!(
        opened
            .stash_apply_on_new_branch("restore", &CommitId("stash@{0}".into()))
            .is_err()
    );
    opened.stash_apply_on_new_branch("from-stash", &id).unwrap();

    assert_eq!(
        run_git_output(repo, &["rev-parse", "--abbrev-ref", "HEAD"]).trim(),
        "from-stash"
    );
    assert_eq!(run_git_output(repo, &["rev-parse", "HEAD"]), base);
    assert_eq!(
        fs::read_to_string(repo.join("a.txt")).unwrap(),
        "one\nstashed\n"
    );
    assert_eq!(newest_stash(opened.as_ref()), id);
}

#[test]
fn stash_apply_conflict_is_mergeable() {
    test_git_env::ensure_initialized();
    let dir = tempfile::tempdir().unwrap();
    let repo = dir.path();

    run_git(repo, &["init"]);
    run_git(repo, &["config", "user.email", "you@example.com"]);
    run_git(repo, &["config", "user.name", "You"]);
    run_git(repo, &["config", "commit.gpgsign", "false"]);

    write(repo, "a.txt", "base\nline\n");
    run_git(repo, &["add", "a.txt"]);
    run_git(
        repo,
        &["-c", "commit.gpgsign=false", "commit", "-m", "init"],
    );

    let backend = GixBackend;
    let opened = backend.open(repo).unwrap();

    write(repo, "a.txt", "base\nstash-change\n");
    opened.stash_create("wip", false).unwrap();

    write(repo, "a.txt", "base\nbranch-change\n");
    run_git(repo, &["add", "a.txt"]);
    run_git(
        repo,
        &[
            "-c",
            "commit.gpgsign=false",
            "commit",
            "-m",
            "branch-change",
        ],
    );

    let err = opened
        .stash_apply(&newest_stash(opened.as_ref()))
        .expect_err("stash apply conflict should report failure");
    assert_git_failure(&err, "git stash apply", GitFailureId::StashApplyConflict);
    assert!(
        err.to_string().contains("git stash apply failed"),
        "unexpected error: {err}"
    );

    let status = opened
        .status(&gitcomet_core::services::CancellationToken::new())
        .unwrap();
    let conflict_entry = status
        .unstaged
        .iter()
        .find(|entry| entry.path == Path::new("a.txt"))
        .expect("expected conflicted path after stash apply merge");
    assert_eq!(conflict_entry.kind, FileStatusKind::Conflicted);
    assert_eq!(
        conflict_entry.conflict,
        Some(FileConflictKind::BothModified)
    );

    let contents = fs::read_to_string(repo.join("a.txt")).unwrap();
    assert!(contents.contains("<<<<<<<"));
    assert!(contents.contains("======="));
    assert!(contents.contains(">>>>>>>"));
}

#[test]
fn stash_apply_still_errors_when_merge_does_not_start() {
    test_git_env::ensure_initialized();
    let dir = tempfile::tempdir().unwrap();
    let repo = dir.path();

    run_git(repo, &["init"]);
    run_git(repo, &["config", "user.email", "you@example.com"]);
    run_git(repo, &["config", "user.name", "You"]);
    run_git(repo, &["config", "commit.gpgsign", "false"]);

    write(repo, "a.txt", "base\nline\n");
    run_git(repo, &["add", "a.txt"]);
    run_git(
        repo,
        &["-c", "commit.gpgsign=false", "commit", "-m", "init"],
    );

    let backend = GixBackend;
    let opened = backend.open(repo).unwrap();

    write(repo, "a.txt", "base\nstash-change\n");
    opened.stash_create("wip", false).unwrap();

    write(repo, "a.txt", "base\nlocal-uncommitted-change\n");

    let err = opened
        .stash_apply(&newest_stash(opened.as_ref()))
        .expect_err("stash apply should fail when local edits would be overwritten");
    assert_git_failure(
        &err,
        "git stash apply",
        GitFailureId::WorktreeWouldBeOverwritten,
    );
    assert!(
        err.to_string().contains("overwritten by merge"),
        "unexpected error: {err}"
    );

    let status = opened
        .status(&gitcomet_core::services::CancellationToken::new())
        .unwrap();
    let entry = status
        .unstaged
        .iter()
        .find(|candidate| candidate.path == Path::new("a.txt"))
        .expect("expected modified file in unstaged status");
    assert_eq!(entry.kind, FileStatusKind::Modified);
    assert_eq!(entry.conflict, None);
}

#[test]
fn stash_apply_tracked_payload_overwriting_untracked_file_is_worktree_overwrite() {
    test_git_env::ensure_initialized();
    let dir = tempfile::tempdir().unwrap();
    let repo = dir.path();

    run_git(repo, &["init"]);
    run_git(repo, &["config", "user.email", "you@example.com"]);
    run_git(repo, &["config", "user.name", "You"]);
    run_git(repo, &["config", "commit.gpgsign", "false"]);

    write(repo, "a.txt", "base\n");
    run_git(repo, &["add", "a.txt"]);
    run_git(
        repo,
        &["-c", "commit.gpgsign=false", "commit", "-m", "init"],
    );

    let backend = GixBackend;
    let opened = backend.open(repo).unwrap();

    write(repo, "new.txt", "from stash\n");
    run_git(repo, &["add", "new.txt"]);
    opened.stash_create("wip", false).unwrap();

    write(repo, "new.txt", "local untracked\n");

    let err = opened
        .stash_apply(&newest_stash(opened.as_ref()))
        .expect_err(
            "stash apply should fail when tracked stash payload would overwrite an untracked file",
        );
    assert_git_failure(
        &err,
        "git stash apply",
        GitFailureId::WorktreeWouldBeOverwritten,
    );
    assert!(
        err.to_string().contains("overwritten by merge"),
        "unexpected error: {err}"
    );

    assert_eq!(
        fs::read_to_string(repo.join("new.txt")).unwrap(),
        "local untracked\n"
    );
    let status = opened
        .status(&gitcomet_core::services::CancellationToken::new())
        .unwrap();
    let entry = status
        .unstaged
        .iter()
        .find(|candidate| candidate.path == Path::new("new.txt"))
        .expect("expected blocked untracked file to remain in the worktree");
    assert_eq!(entry.kind, FileStatusKind::Untracked);
    assert_eq!(entry.conflict, None);
}

#[test]
fn stash_apply_staged_overlap_still_merges_into_conflict() {
    test_git_env::ensure_initialized();
    let dir = tempfile::tempdir().unwrap();
    let repo = dir.path();

    run_git(repo, &["init"]);
    run_git(repo, &["config", "user.email", "you@example.com"]);
    run_git(repo, &["config", "user.name", "You"]);
    run_git(repo, &["config", "commit.gpgsign", "false"]);

    write(repo, "a.txt", "base\nline\n");
    run_git(repo, &["add", "a.txt"]);
    run_git(
        repo,
        &["-c", "commit.gpgsign=false", "commit", "-m", "init"],
    );

    let backend = GixBackend;
    let opened = backend.open(repo).unwrap();

    write(repo, "a.txt", "base\nstash-change\n");
    opened.stash_create("wip", false).unwrap();

    write(repo, "a.txt", "base\nlocal-staged-change\n");
    run_git(repo, &["add", "a.txt"]);

    let err = opened
        .stash_apply(&newest_stash(opened.as_ref()))
        .expect_err("stash apply should report a conflict when only the index overlaps");
    assert_git_failure(&err, "git stash apply", GitFailureId::StashApplyConflict);

    let status = opened
        .status(&gitcomet_core::services::CancellationToken::new())
        .unwrap();
    let entry = status
        .unstaged
        .iter()
        .find(|candidate| candidate.path == Path::new("a.txt"))
        .expect("expected conflicted file after stash apply merge");
    assert_eq!(entry.kind, FileStatusKind::Conflicted);
    assert_eq!(entry.conflict, Some(FileConflictKind::BothModified));
}

/// When a stashed untracked file cannot be restored because the path now
/// exists, the leftover merge wrote conflict markers into the file at that
/// path, following a symlink at or above it: a tracked `notes -> ~/.bashrc`
/// or `dir -> ~/.ssh` from upstream got the stashed text merged into the file
/// it leads to.
#[cfg(unix)]
#[test]
fn stash_apply_never_merges_an_untracked_file_through_a_symlink() {
    for (link, untracked) in [("notes", "notes"), ("dir", "dir/notes")] {
        test_git_env::ensure_initialized();
        let dir = tempfile::tempdir().unwrap();
        let repo = dir.path().join("repo");
        let outside = dir.path().join("outside");
        fs::create_dir_all(&repo).unwrap();
        fs::create_dir_all(&outside).unwrap();
        fs::write(outside.join("notes"), "precious\n").unwrap();
        let link_target = if link == "dir" {
            outside.clone()
        } else {
            outside.join("notes")
        };
        let repo = repo.as_path();

        run_git(repo, &["init"]);
        run_git(repo, &["config", "user.email", "you@example.com"]);
        run_git(repo, &["config", "user.name", "You"]);
        run_git(repo, &["config", "commit.gpgsign", "false"]);
        write(repo, "a.txt", "base\n");
        run_git(repo, &["add", "a.txt"]);
        run_git(repo, &["commit", "-m", "init"]);

        let backend = GixBackend;
        let opened = backend.open(repo).unwrap();
        write(repo, untracked, "stashed secret\n");
        opened.stash_create("wip", true).unwrap();

        symlink(&link_target, repo.join(link)).unwrap();
        run_git(repo, &["add", link]);
        run_git(repo, &["commit", "-m", "upstream adds a symlink"]);

        let err = opened
            .stash_apply(&newest_stash(opened.as_ref()))
            .expect_err("the untracked file cannot be restored over the symlink");
        assert_git_failure(
            &err,
            "git stash apply",
            GitFailureId::UntrackedRestoreConflict,
        );
        assert_eq!(
            fs::read_to_string(outside.join("notes")).unwrap(),
            "precious\n",
            "{untracked}"
        );
        assert!(
            fs::symlink_metadata(repo.join(link))
                .unwrap()
                .file_type()
                .is_symlink(),
            "{untracked}"
        );
    }
}

#[test]
fn stash_apply_allows_merge_when_only_untracked_restore_fails() {
    test_git_env::ensure_initialized();
    let dir = tempfile::tempdir().unwrap();
    let repo = dir.path();

    run_git(repo, &["init"]);
    run_git(repo, &["config", "user.email", "you@example.com"]);
    run_git(repo, &["config", "user.name", "You"]);
    run_git(repo, &["config", "commit.gpgsign", "false"]);

    write(repo, "a.txt", "base\nline\n");
    run_git(repo, &["add", "a.txt"]);
    run_git(
        repo,
        &["-c", "commit.gpgsign=false", "commit", "-m", "init"],
    );

    let backend = GixBackend;
    let opened = backend.open(repo).unwrap();

    write(repo, "a.txt", "base\nstash-change\n");
    write(repo, "Cargo.toml.orig", "from stash\n");
    opened.stash_create("wip", true).unwrap();

    let captured = newest_stash(opened.as_ref());
    // Another client replaces slot zero. Both the apply and the conflict
    // markers must still use the captured stash and its untracked parent.
    write(repo, "a.txt", "intervening client\n");
    opened.stash_create("intervening", false).unwrap();

    // Existing untracked file blocks restoration of untracked payload from stash.
    write(repo, "Cargo.toml.orig", "local copy\n");

    let err = opened
        .stash_apply(&captured)
        .expect_err("stash apply should report untracked restore failure");
    assert_git_failure(
        &err,
        "git stash apply",
        GitFailureId::UntrackedRestoreConflict,
    );
    assert!(
        err.to_string()
            .contains("could not restore untracked files from stash")
            || err.to_string().contains("already exists, no checkout"),
        "unexpected error: {err}"
    );

    assert_eq!(
        fs::read_to_string(repo.join("a.txt")).unwrap(),
        "base\nstash-change\n"
    );
    let untracked_merged = fs::read_to_string(repo.join("Cargo.toml.orig")).unwrap();
    assert!(untracked_merged.contains("<<<<<<< Current file"));
    assert!(untracked_merged.contains("local copy"));
    assert!(untracked_merged.contains("======="));
    assert!(untracked_merged.contains("from stash"));
    assert!(untracked_merged.contains(">>>>>>> Stashed file"));

    let status = opened
        .status(&gitcomet_core::services::CancellationToken::new())
        .unwrap();
    let tracked = status
        .unstaged
        .iter()
        .find(|candidate| candidate.path == Path::new("a.txt"))
        .expect("expected tracked stash change to be present");
    assert_eq!(tracked.kind, FileStatusKind::Modified);
    assert_eq!(tracked.conflict, None);
    assert!(status.unstaged.iter().any(|candidate| {
        candidate.path == Path::new("Cargo.toml.orig")
            && candidate.kind == FileStatusKind::Untracked
    }));
}

#[test]
fn stash_apply_preserves_original_error_when_untracked_merge_markers_fail() {
    test_git_env::ensure_initialized();
    let dir = tempfile::tempdir().unwrap();
    let repo = dir.path();

    run_git(repo, &["init"]);
    run_git(repo, &["config", "user.email", "you@example.com"]);
    run_git(repo, &["config", "user.name", "You"]);
    run_git(repo, &["config", "commit.gpgsign", "false"]);

    write(repo, "a.txt", "base\nline\n");
    run_git(repo, &["add", "a.txt"]);
    run_git(
        repo,
        &["-c", "commit.gpgsign=false", "commit", "-m", "init"],
    );

    let backend = GixBackend;
    let opened = backend.open(repo).unwrap();

    write(repo, "Cargo.toml.orig", "from stash\n");
    opened.stash_create("wip", true).unwrap();

    let local_binary = b"\xff\xfe\x00\x80";
    write(repo, "Cargo.toml.orig", local_binary);

    let err = opened
        .stash_apply(&newest_stash(opened.as_ref()))
        .expect_err("stash apply should still report the original untracked restore failure");
    assert_git_failure(
        &err,
        "git stash apply",
        GitFailureId::UntrackedRestoreConflict,
    );
    assert!(
        !err.to_string().contains("cannot merge binary"),
        "unexpected recovery error replaced the original stash failure: {err}"
    );
    assert_eq!(
        fs::read(repo.join("Cargo.toml.orig")).unwrap(),
        local_binary,
    );
}

#[test]
fn stash_apply_allows_untracked_restore_failure_when_stash_has_tracked_payload() {
    test_git_env::ensure_initialized();
    let dir = tempfile::tempdir().unwrap();
    let repo = dir.path();

    run_git(repo, &["init"]);
    run_git(repo, &["config", "user.email", "you@example.com"]);
    run_git(repo, &["config", "user.name", "You"]);
    run_git(repo, &["config", "commit.gpgsign", "false"]);

    write(repo, "a.txt", "base\nline\n");
    run_git(repo, &["add", "a.txt"]);
    run_git(
        repo,
        &["-c", "commit.gpgsign=false", "commit", "-m", "init"],
    );

    let backend = GixBackend;
    let opened = backend.open(repo).unwrap();

    // Stash contains tracked and untracked payload.
    write(repo, "a.txt", "base\nstash-change\n");
    write(repo, "Cargo.toml.orig", "from stash\n");
    opened.stash_create("wip", true).unwrap();

    // Apply the same tracked change on the branch first, so stash apply has no
    // tracked-status delta even though stash had tracked payload.
    write(repo, "a.txt", "base\nstash-change\n");
    run_git(repo, &["add", "a.txt"]);
    run_git(
        repo,
        &[
            "-c",
            "commit.gpgsign=false",
            "commit",
            "-m",
            "same-tracked-change",
        ],
    );

    // Existing untracked file blocks restoration of stash untracked payload.
    write(repo, "Cargo.toml.orig", "local copy\n");

    let err = opened
        .stash_apply(&newest_stash(opened.as_ref()))
        .expect_err("stash apply should report untracked restore failure");
    assert_git_failure(
        &err,
        "git stash apply",
        GitFailureId::UntrackedRestoreConflict,
    );
    assert!(
        err.to_string()
            .contains("could not restore untracked files from stash")
            || err.to_string().contains("already exists, no checkout"),
        "unexpected error: {err}"
    );

    assert_eq!(
        fs::read_to_string(repo.join("a.txt")).unwrap(),
        "base\nstash-change\n"
    );
    let untracked_merged = fs::read_to_string(repo.join("Cargo.toml.orig")).unwrap();
    assert!(untracked_merged.contains("<<<<<<< Current file"));
    assert!(untracked_merged.contains("local copy"));
    assert!(untracked_merged.contains("======="));
    assert!(untracked_merged.contains("from stash"));
    assert!(untracked_merged.contains(">>>>>>> Stashed file"));

    let status = opened
        .status(&gitcomet_core::services::CancellationToken::new())
        .unwrap();
    assert!(
        status
            .unstaged
            .iter()
            .all(|entry| entry.path != Path::new("a.txt"))
    );
    assert!(status.unstaged.iter().any(|candidate| {
        candidate.path == Path::new("Cargo.toml.orig")
            && candidate.kind == FileStatusKind::Untracked
    }));
}

#[test]
fn stash_apply_merges_when_only_untracked_restore_fails_without_tracked_changes() {
    test_git_env::ensure_initialized();
    let dir = tempfile::tempdir().unwrap();
    let repo = dir.path();

    run_git(repo, &["init"]);
    run_git(repo, &["config", "user.email", "you@example.com"]);
    run_git(repo, &["config", "user.name", "You"]);
    run_git(repo, &["config", "commit.gpgsign", "false"]);

    write(repo, "a.txt", "base\nline\n");
    run_git(repo, &["add", "a.txt"]);
    run_git(
        repo,
        &["-c", "commit.gpgsign=false", "commit", "-m", "init"],
    );

    let backend = GixBackend;
    let opened = backend.open(repo).unwrap();

    write(repo, "Cargo.toml.orig", "from stash\n");
    opened.stash_create("wip", true).unwrap();

    write(repo, "Cargo.toml.orig", "local copy\n");

    let err = opened
        .stash_apply(&newest_stash(opened.as_ref()))
        .expect_err("stash apply should report untracked restore failure");
    assert_git_failure(
        &err,
        "git stash apply",
        GitFailureId::UntrackedRestoreConflict,
    );
    assert!(
        err.to_string()
            .contains("could not restore untracked files from stash")
            || err.to_string().contains("already exists, no checkout"),
        "unexpected error: {err}"
    );

    let contents = fs::read_to_string(repo.join("Cargo.toml.orig")).unwrap();
    assert!(contents.contains("<<<<<<< Current file"));
    assert!(contents.contains("local copy"));
    assert!(contents.contains("======="));
    assert!(contents.contains("from stash"));
    assert!(contents.contains(">>>>>>> Stashed file"));

    let status = opened
        .status(&gitcomet_core::services::CancellationToken::new())
        .unwrap();
    assert!(status.unstaged.iter().any(|entry| {
        entry.path == Path::new("Cargo.toml.orig") && entry.kind == FileStatusKind::Untracked
    }));
}

#[test]
fn stash_list_reports_reflog_indices_for_drop() {
    test_git_env::ensure_initialized();
    let dir = tempfile::tempdir().unwrap();
    let repo = dir.path();

    run_git(repo, &["init"]);
    run_git(repo, &["config", "user.email", "you@example.com"]);
    run_git(repo, &["config", "user.name", "You"]);
    run_git(repo, &["config", "commit.gpgsign", "false"]);

    write(repo, "a.txt", "one\n");
    run_git(repo, &["add", "a.txt"]);
    run_git(
        repo,
        &["-c", "commit.gpgsign=false", "commit", "-m", "init"],
    );

    write(repo, "a.txt", "one\ntwo\n");
    let backend = GixBackend;
    let opened = backend.open(repo).unwrap();
    opened.stash_create("wip-1", false).unwrap();

    write(repo, "a.txt", "one\nthree\n");
    opened.stash_create("wip-2", false).unwrap();

    let stashes = opened
        .stash_list(&gitcomet_core::services::CancellationToken::new())
        .unwrap();
    assert_eq!(stashes.len(), 2);
    assert_eq!(stashes[0].index, 0);
    assert_eq!(stashes[1].index, 1);

    // Drop the older stash by the index returned from `stash_list`.
    opened.stash_drop(stashes[1].index).unwrap();
    let stashes = opened
        .stash_list(&gitcomet_core::services::CancellationToken::new())
        .unwrap();
    assert_eq!(stashes.len(), 1);
    assert_eq!(stashes[0].index, 0);
    assert!(stashes[0].message.contains("wip-2"));
}

#[test]
fn checkout_commit_detaches_head_at_target() {
    test_git_env::ensure_initialized();
    let dir = tempfile::tempdir().unwrap();
    let repo = dir.path();

    run_git(repo, &["init"]);
    run_git(repo, &["config", "user.email", "you@example.com"]);
    run_git(repo, &["config", "user.name", "You"]);
    run_git(repo, &["config", "commit.gpgsign", "false"]);

    write(repo, "a.txt", "one\n");
    run_git(repo, &["add", "a.txt"]);
    run_git(
        repo,
        &["-c", "commit.gpgsign=false", "commit", "-m", "init"],
    );

    let sha = git_command()
        .arg("-C")
        .arg(repo)
        .args(["rev-parse", "HEAD"])
        .output()
        .expect("rev-parse HEAD");
    assert!(sha.status.success());
    let sha = String::from_utf8(sha.stdout).unwrap().trim().to_string();

    let backend = GixBackend;
    let opened = backend.open(repo).unwrap();
    opened
        .checkout_commit(&gitcomet_core::domain::CommitId(sha.clone().into()))
        .unwrap();

    let head_name = git_command()
        .arg("-C")
        .arg(repo)
        .args(["rev-parse", "--abbrev-ref", "HEAD"])
        .output()
        .expect("rev-parse --abbrev-ref");
    assert!(head_name.status.success());
    assert_eq!(String::from_utf8(head_name.stdout).unwrap().trim(), "HEAD");

    let head_sha = git_command()
        .arg("-C")
        .arg(repo)
        .args(["rev-parse", "HEAD"])
        .output()
        .expect("rev-parse head sha");
    assert!(head_sha.status.success());
    assert_eq!(String::from_utf8(head_sha.stdout).unwrap().trim(), sha);
}

#[test]
fn discard_worktree_changes_reverts_to_index_version() {
    test_git_env::ensure_initialized();
    let dir = tempfile::tempdir().unwrap();
    let repo = dir.path();

    run_git(repo, &["init"]);
    run_git(repo, &["config", "user.email", "you@example.com"]);
    run_git(repo, &["config", "user.name", "You"]);
    run_git(repo, &["config", "commit.gpgsign", "false"]);

    write(repo, "a.txt", "one\n");
    run_git(repo, &["add", "a.txt"]);
    run_git(
        repo,
        &["-c", "commit.gpgsign=false", "commit", "-m", "init"],
    );

    write(repo, "a.txt", "one\ntwo\n");
    run_git(repo, &["add", "a.txt"]);
    write(repo, "a.txt", "one\ntwo\nthree\n");

    let backend = GixBackend;
    let opened = backend.open(repo).unwrap();

    opened
        .discard_worktree_changes(&[Path::new("a.txt")])
        .unwrap();

    assert_eq!(
        fs::read_to_string(repo.join("a.txt")).unwrap(),
        "one\ntwo\n"
    );

    let status = opened
        .status(&gitcomet_core::services::CancellationToken::new())
        .unwrap();
    assert!(
        status
            .staged
            .iter()
            .any(|e| e.path == Path::new("a.txt") && e.kind == FileStatusKind::Modified)
    );
    assert!(!status.unstaged.iter().any(|e| e.path == Path::new("a.txt")));
}

#[test]
fn discard_worktree_changes_reverts_modified_file_to_head() {
    test_git_env::ensure_initialized();
    let dir = tempfile::tempdir().unwrap();
    let repo = dir.path();

    run_git(repo, &["init"]);
    run_git(repo, &["config", "user.email", "you@example.com"]);
    run_git(repo, &["config", "user.name", "You"]);
    run_git(repo, &["config", "commit.gpgsign", "false"]);

    write(repo, "a.txt", "one\n");
    run_git(repo, &["add", "a.txt"]);
    run_git(
        repo,
        &["-c", "commit.gpgsign=false", "commit", "-m", "init"],
    );

    write(repo, "a.txt", "one\ntwo\n");

    let backend = GixBackend;
    let opened = backend.open(repo).unwrap();

    opened
        .discard_worktree_changes(&[Path::new("a.txt")])
        .unwrap();

    assert_eq!(fs::read_to_string(repo.join("a.txt")).unwrap(), "one\n");
    let status = opened
        .status(&gitcomet_core::services::CancellationToken::new())
        .unwrap();
    assert!(status.staged.is_empty());
    assert!(status.unstaged.is_empty());
}

#[test]
fn discard_worktree_changes_removes_staged_new_file() {
    test_git_env::ensure_initialized();
    let dir = tempfile::tempdir().unwrap();
    let repo = dir.path();

    run_git(repo, &["init"]);
    run_git(repo, &["config", "user.email", "you@example.com"]);
    run_git(repo, &["config", "user.name", "You"]);
    run_git(repo, &["config", "commit.gpgsign", "false"]);

    write(repo, "a.txt", "one\n");
    run_git(repo, &["add", "a.txt"]);
    run_git(
        repo,
        &["-c", "commit.gpgsign=false", "commit", "-m", "init"],
    );

    write(repo, "new.txt", "new\n");
    run_git(repo, &["add", "new.txt"]);

    let backend = GixBackend;
    let opened = backend.open(repo).unwrap();

    opened
        .discard_worktree_changes(&[Path::new("new.txt")])
        .unwrap();

    assert!(!repo.join("new.txt").exists());
    let status = opened
        .status(&gitcomet_core::services::CancellationToken::new())
        .unwrap();
    assert!(!status.staged.iter().any(|e| e.path == Path::new("new.txt")));
    assert!(
        !status
            .unstaged
            .iter()
            .any(|e| e.path == Path::new("new.txt"))
    );
}

#[test]
fn discard_worktree_changes_removes_untracked_file() {
    test_git_env::ensure_initialized();
    let dir = tempfile::tempdir().unwrap();
    let repo = dir.path();

    run_git(repo, &["init"]);
    run_git(repo, &["config", "user.email", "you@example.com"]);
    run_git(repo, &["config", "user.name", "You"]);
    run_git(repo, &["config", "commit.gpgsign", "false"]);

    write(repo, "a.txt", "one\n");
    run_git(repo, &["add", "a.txt"]);
    run_git(
        repo,
        &["-c", "commit.gpgsign=false", "commit", "-m", "init"],
    );

    write(repo, "untracked.txt", "new\n");

    let backend = GixBackend;
    let opened = backend.open(repo).unwrap();

    opened
        .discard_worktree_changes(&[Path::new("untracked.txt")])
        .unwrap();

    assert!(!repo.join("untracked.txt").exists());
    let status = opened
        .status(&gitcomet_core::services::CancellationToken::new())
        .unwrap();
    assert!(
        !status
            .unstaged
            .iter()
            .any(|e| e.path == Path::new("untracked.txt"))
    );
}

#[test]
fn discard_worktree_changes_supports_mixed_selection() {
    test_git_env::ensure_initialized();
    let dir = tempfile::tempdir().unwrap();
    let repo = dir.path();

    run_git(repo, &["init"]);
    run_git(repo, &["config", "user.email", "you@example.com"]);
    run_git(repo, &["config", "user.name", "You"]);
    run_git(repo, &["config", "commit.gpgsign", "false"]);

    write(repo, "a.txt", "one\n");
    write(repo, "b.txt", "two\n");
    run_git(repo, &["add", "a.txt", "b.txt"]);
    run_git(
        repo,
        &["-c", "commit.gpgsign=false", "commit", "-m", "init"],
    );

    write(repo, "a.txt", "one!\n");
    fs::remove_file(repo.join("b.txt")).unwrap();
    write(repo, "c.txt", "three\n");

    let backend = GixBackend;
    let opened = backend.open(repo).unwrap();

    opened
        .discard_worktree_changes(&[Path::new("a.txt"), Path::new("b.txt"), Path::new("c.txt")])
        .unwrap();

    assert_eq!(fs::read_to_string(repo.join("a.txt")).unwrap(), "one\n");
    assert_eq!(fs::read_to_string(repo.join("b.txt")).unwrap(), "two\n");
    assert!(!repo.join("c.txt").exists());
    let status = opened
        .status(&gitcomet_core::services::CancellationToken::new())
        .unwrap();
    assert!(status.staged.is_empty());
    assert!(status.unstaged.is_empty());
}

/// Paths after `--` are still pathspecs, so without literal pathspecs a name
/// like `[a].txt` is a glob: discarding it also reverted `a.txt`, and
/// discarding the untracked `[b].txt` also deleted the untracked `b.txt`.
#[test]
fn discard_worktree_changes_reads_glob_characters_in_names_literally() {
    test_git_env::ensure_initialized();
    let dir = tempfile::tempdir().unwrap();
    let repo = dir.path();

    run_git(repo, &["init"]);
    run_git(repo, &["config", "user.email", "you@example.com"]);
    run_git(repo, &["config", "user.name", "You"]);
    run_git(repo, &["config", "commit.gpgsign", "false"]);

    write(repo, "a.txt", "one\n");
    write(repo, "[a].txt", "one\n");
    run_git(repo, &["add", "a.txt", "[a].txt"]);
    run_git(
        repo,
        &["-c", "commit.gpgsign=false", "commit", "-m", "init"],
    );

    write(repo, "a.txt", "sibling edit\n");
    write(repo, "[a].txt", "selected edit\n");
    write(repo, "b.txt", "untracked sibling\n");
    write(repo, "[b].txt", "untracked selected\n");

    let backend = GixBackend;
    let opened = backend.open(repo).unwrap();

    opened
        .discard_worktree_changes(&[Path::new("[a].txt"), Path::new("[b].txt")])
        .unwrap();

    assert_eq!(fs::read_to_string(repo.join("[a].txt")).unwrap(), "one\n");
    assert!(!repo.join("[b].txt").exists());
    assert_eq!(
        fs::read_to_string(repo.join("a.txt")).unwrap(),
        "sibling edit\n"
    );
    assert_eq!(
        fs::read_to_string(repo.join("b.txt")).unwrap(),
        "untracked sibling\n"
    );
}

/// Same glob reading as the discard case: the diff of `[a].txt` also showed
/// `a.txt`, staging `[a].txt` also staged `a.txt`, and unstaging it also
/// unstaged `a.txt`.
#[test]
fn stage_and_unstage_read_glob_characters_in_names_literally() {
    test_git_env::ensure_initialized();
    let dir = tempfile::tempdir().unwrap();
    let repo = dir.path();

    run_git(repo, &["init"]);
    run_git(repo, &["config", "user.email", "you@example.com"]);
    run_git(repo, &["config", "user.name", "You"]);
    run_git(repo, &["config", "commit.gpgsign", "false"]);

    write(repo, "a.txt", "one\n");
    write(repo, "[a].txt", "one\n");
    run_git(repo, &["add", "a.txt", "[a].txt"]);
    run_git(
        repo,
        &["-c", "commit.gpgsign=false", "commit", "-m", "init"],
    );

    write(repo, "a.txt", "sibling edit\n");
    write(repo, "[a].txt", "selected edit\n");

    let backend = GixBackend;
    let opened = backend.open(repo).unwrap();
    let staged_paths = || -> Vec<PathBuf> {
        let mut paths: Vec<PathBuf> = opened
            .status(&gitcomet_core::services::CancellationToken::new())
            .unwrap()
            .staged
            .iter()
            .map(|entry| entry.path.clone())
            .collect();
        paths.sort();
        paths
    };

    let diff = opened
        .diff_unified(&DiffTarget::working_tree(
            PathBuf::from("[a].txt"),
            DiffArea::Unstaged,
        ))
        .unwrap();
    assert!(
        diff.contains("+selected edit") && !diff.contains("sibling edit"),
        "the diff must show only [a].txt:\n{diff}"
    );

    opened.stage(&[Path::new("[a].txt")]).unwrap();
    assert_eq!(staged_paths(), vec![PathBuf::from("[a].txt")]);

    run_git(repo, &["add", "a.txt"]);
    opened.unstage(&[Path::new("[a].txt")]).unwrap();
    assert_eq!(staged_paths(), vec![PathBuf::from("a.txt")]);
}

/// A repository whose tracked file `foo` has been replaced by a directory
/// holding the untracked `foo/new.txt`.
fn init_file_replaced_by_directory(repo: &Path) {
    run_git(repo, &["init"]);
    run_git(repo, &["config", "user.email", "you@example.com"]);
    run_git(repo, &["config", "user.name", "You"]);
    run_git(repo, &["config", "commit.gpgsign", "false"]);

    write(repo, "foo", "tracked file\n");
    run_git(repo, &["add", "foo"]);
    run_git(
        repo,
        &["-c", "commit.gpgsign=false", "commit", "-m", "init"],
    );

    fs::remove_file(repo.join("foo")).unwrap();
    write(repo, "foo/new.txt", "untracked work\n");
}

/// `foo` is a pathspec for everything under the directory now at `foo`, so
/// staging the deleted file also added the directory's untracked files.
#[test]
fn staging_a_file_replaced_by_a_directory_stages_only_its_deletion() {
    test_git_env::ensure_initialized();
    let dir = tempfile::tempdir().unwrap();
    let repo = dir.path();
    init_file_replaced_by_directory(repo);

    let opened = GixBackend.open(repo).unwrap();
    opened.stage(&[Path::new("foo")]).unwrap();

    let status = opened
        .status(&gitcomet_core::services::CancellationToken::new())
        .unwrap();
    let staged: Vec<_> = status
        .staged
        .iter()
        .map(|entry| (entry.path.clone(), entry.kind))
        .collect();
    assert_eq!(staged, [(PathBuf::from("foo"), FileStatusKind::Deleted)]);
    let unstaged: Vec<_> = status
        .unstaged
        .iter()
        .map(|entry| (entry.path.clone(), entry.kind))
        .collect();
    assert_eq!(
        unstaged,
        [(PathBuf::from("foo/new.txt"), FileStatusKind::Untracked)]
    );
}

/// Staging reads the index before `git rm --cached` rewrites it. Filesystem
/// timestamps are coarse, so the rewrite can keep the index's modification
/// time, and gix reloads its shared index only when that time moves on.
#[test]
fn status_reads_an_index_rewritten_within_one_timestamp_tick() {
    test_git_env::ensure_initialized();
    let dir = tempfile::tempdir().unwrap();
    let repo = dir.path();
    init_file_replaced_by_directory(repo);
    let index = repo.join(".git/index");
    let before = fs::metadata(&index).unwrap().modified().unwrap();

    let opened = GixBackend.open(repo).unwrap();
    opened.stage(&[Path::new("foo")]).unwrap();
    fs::File::options()
        .write(true)
        .open(&index)
        .unwrap()
        .set_times(fs::FileTimes::new().set_modified(before))
        .unwrap();

    let status = opened
        .status(&gitcomet_core::services::CancellationToken::new())
        .unwrap();
    let staged: Vec<_> = status
        .staged
        .iter()
        .map(|entry| (entry.path.clone(), entry.kind))
        .collect();
    assert_eq!(staged, [(PathBuf::from("foo"), FileStatusKind::Deleted)]);
    let unstaged: Vec<_> = status
        .unstaged
        .iter()
        .map(|entry| (entry.path.clone(), entry.kind))
        .collect();
    assert_eq!(
        unstaged,
        [(PathBuf::from("foo/new.txt"), FileStatusKind::Untracked)]
    );
}

/// Restoring `foo` means removing the directory in its place, and a forced
/// checkout does that without asking: discarding the deleted file also
/// deleted every untracked and ignored file under the directory.
#[test]
fn discarding_a_file_replaced_by_a_directory_keeps_unselected_files() {
    test_git_env::ensure_initialized();
    let dir = tempfile::tempdir().unwrap();
    let repo = dir.path();
    init_file_replaced_by_directory(repo);
    write(repo, ".git/info/exclude", "*.log\n");
    write(repo, "foo/build.log", "ignored output\n");

    let opened = GixBackend.open(repo).unwrap();

    opened
        .discard_worktree_changes(&[Path::new("foo")])
        .expect_err("the directory holds files the selection does not discard");
    opened
        .discard_worktree_changes(&[Path::new("foo"), Path::new("foo/new.txt")])
        .expect_err("the directory holds an ignored file");
    assert_eq!(
        fs::read_to_string(repo.join("foo/new.txt")).unwrap(),
        "untracked work\n"
    );
    assert_eq!(
        fs::read_to_string(repo.join("foo/build.log")).unwrap(),
        "ignored output\n"
    );

    fs::remove_file(repo.join("foo/build.log")).unwrap();
    opened
        .discard_worktree_changes(&[Path::new("foo"), Path::new("foo/new.txt")])
        .unwrap();
    assert_eq!(
        fs::read_to_string(repo.join("foo")).unwrap(),
        "tracked file\n"
    );
}

/// The mirror case: restoring `dir/a.txt` means creating the directory `dir`,
/// and a forced checkout deleted the untracked file standing at `dir`.
#[test]
fn discarding_a_file_whose_directory_was_replaced_by_a_file_keeps_that_file() {
    test_git_env::ensure_initialized();
    let dir = tempfile::tempdir().unwrap();
    let repo = dir.path();

    run_git(repo, &["init"]);
    run_git(repo, &["config", "user.email", "you@example.com"]);
    run_git(repo, &["config", "user.name", "You"]);
    run_git(repo, &["config", "commit.gpgsign", "false"]);

    write(repo, "dir/a.txt", "tracked file\n");
    run_git(repo, &["add", "dir/a.txt"]);
    run_git(
        repo,
        &["-c", "commit.gpgsign=false", "commit", "-m", "init"],
    );

    fs::remove_dir_all(repo.join("dir")).unwrap();
    write(repo, "dir", "untracked work\n");

    let opened = GixBackend.open(repo).unwrap();

    opened
        .discard_worktree_changes(&[Path::new("dir/a.txt")])
        .expect_err("an untracked file stands where the directory goes");
    assert_eq!(
        fs::read_to_string(repo.join("dir")).unwrap(),
        "untracked work\n"
    );

    opened
        .discard_worktree_changes(&[Path::new("dir/a.txt"), Path::new("dir")])
        .unwrap();
    assert_eq!(
        fs::read_to_string(repo.join("dir/a.txt")).unwrap(),
        "tracked file\n"
    );
}

/// Taking a side for the conflicted `[a].txt` also took it for the
/// conflicted `a.txt`, resolving a file the user never chose.
#[test]
fn conflict_side_checkout_reads_glob_characters_in_names_literally() {
    test_git_env::ensure_initialized();
    let dir = tempfile::tempdir().unwrap();
    let repo = dir.path();

    run_git(repo, &["init", "-b", "main"]);
    run_git(repo, &["config", "user.email", "you@example.com"]);
    run_git(repo, &["config", "user.name", "You"]);
    run_git(repo, &["config", "commit.gpgsign", "false"]);

    write(repo, "a.txt", "base\n");
    write(repo, "[a].txt", "base\n");
    run_git(repo, &["add", "."]);
    run_git(repo, &["commit", "-m", "base"]);
    run_git(repo, &["checkout", "-b", "feature"]);
    write(repo, "a.txt", "theirs\n");
    write(repo, "[a].txt", "theirs\n");
    run_git(repo, &["commit", "-am", "theirs"]);
    run_git(repo, &["checkout", "main"]);
    write(repo, "a.txt", "ours\n");
    write(repo, "[a].txt", "ours\n");
    run_git(repo, &["commit", "-am", "ours"]);
    let _ = git_command()
        .current_dir(repo)
        .args(["merge", "feature"])
        .output();

    let backend = GixBackend;
    let opened = backend.open(repo).unwrap();
    opened
        .checkout_conflict_side(Path::new("[a].txt"), ConflictSide::Theirs)
        .unwrap();

    assert_eq!(
        fs::read_to_string(repo.join("[a].txt")).unwrap(),
        "theirs\n"
    );
    assert_eq!(
        run_git_output(repo, &["ls-files", "-u", "--", "a.txt"])
            .lines()
            .count(),
        3,
        "a.txt must still be conflicted"
    );
}

/// File history followed `[a].txt` as a glob, so it listed `a.txt`'s commits,
/// and "open at parent" resolved `[a].txt`'s previous version to `a.txt`.
#[test]
fn file_history_reads_glob_characters_in_names_literally() {
    test_git_env::ensure_initialized();
    let dir = tempfile::tempdir().unwrap();
    let repo = dir.path();

    run_git(repo, &["init"]);
    run_git(repo, &["config", "user.email", "you@example.com"]);
    run_git(repo, &["config", "user.name", "You"]);
    run_git(repo, &["config", "commit.gpgsign", "false"]);

    write(repo, "a.txt", "sibling\n");
    run_git(repo, &["add", "a.txt"]);
    run_git(repo, &["commit", "-m", "add a.txt"]);
    let before = run_git_output(repo, &["rev-parse", "HEAD"])
        .trim()
        .to_string();
    write(repo, "[a].txt", "bracketed name\n");
    run_git(repo, &["add", "[a].txt"]);
    run_git(repo, &["commit", "-m", "add [a].txt"]);
    write(repo, "a.txt", "sibling edit\n");
    run_git(repo, &["commit", "-am", "edit a.txt"]);

    let backend = GixBackend;
    let opened = backend.open(repo).unwrap();

    let history = opened
        .log_file_page(Path::new("[a].txt"), 10, None)
        .unwrap();
    let summaries: Vec<&str> = history
        .commits
        .iter()
        .map(|commit| commit.summary.as_ref())
        .collect();
    assert_eq!(summaries, vec!["add [a].txt"]);
    assert_eq!(
        opened
            .resolve_file_path_at_commit(Path::new("[a].txt"), &CommitId(before.into()))
            .unwrap(),
        None
    );
}

/// A repository on `main` with an identity to commit as.
fn init_on_main(repo: &Path) {
    run_git(repo, &["init", "-b", "main"]);
    append_config(
        repo,
        &[
            ("user.email", "you@example.com"),
            ("user.name", "You"),
            ("commit.gpgsign", "false"),
        ],
    );
}

/// The glob tests above each cover `[a].txt`; this runs the same operations,
/// and the reads beside them, over names with pathspec magic, a leading dash,
/// whitespace, quotes and a line break. Every name is in one repository with
/// `a.txt` and `b.txt`, so each is also what another could be misread as, and
/// each operation must address the one file.
#[test]
fn working_tree_operations_address_one_file_whatever_its_name() {
    use gitcomet_core::services::{CancellationToken, ComparisonOptions};
    test_git_env::ensure_initialized();
    let token = CancellationToken::new();
    let names = git_cli::unusual_file_names();
    let dir = tempfile::tempdir().unwrap();
    let repo = dir.path();
    init_on_main(repo);
    let siblings = ["a.txt", "b.txt"];
    for sibling in siblings {
        write(repo, sibling, "sibling\n");
    }
    run_git(repo, &["add", "."]);
    run_git(repo, &["commit", "-qm", "siblings"]);
    let head_id = || CommitId(run_git_output(repo, &["rev-parse", "HEAD"]).into());
    let without_names = head_id();
    // One commit adds every name and changes the siblings: a diff or a
    // history read as a pattern shows more than its file.
    for (index, name) in names.iter().enumerate() {
        write(repo, name, format!("file {index}\n"));
    }
    for sibling in siblings {
        write(repo, sibling, "sibling changed\n");
    }
    run_git(repo, &["add", "."]);
    run_git(repo, &["commit", "-qm", "names"]);
    let with_names = head_id();
    let edit = |name: &str, index: usize| {
        write(repo, name, format!("file {index}\nfile {index} edited\n"));
    };
    for (index, name) in names.iter().enumerate() {
        edit(name, index);
    }
    for sibling in siblings {
        write(repo, sibling, "sibling edited\n");
    }

    let opened = GixBackend.open(repo).unwrap();
    let listed = |staged: bool| -> Vec<PathBuf> {
        let status = opened.status(&token).unwrap();
        let entries = if staged {
            &status.staged
        } else {
            &status.unstaged
        };
        let mut paths: Vec<PathBuf> = entries.iter().map(|entry| entry.path.clone()).collect();
        paths.sort();
        paths
    };
    let mut every_file: Vec<PathBuf> = names.iter().chain(&siblings).map(PathBuf::from).collect();
    every_file.sort();
    assert_eq!(listed(false), every_file, "status");

    for (index, name) in names.iter().enumerate() {
        let path = Path::new(name);
        let diff = opened
            .diff_unified(&DiffTarget::working_tree(path.into(), DiffArea::Unstaged))
            .unwrap();
        assert!(
            diff.contains(&format!("+file {index} edited")) && diff.matches(" edited").count() == 1,
            "{name:?}: working tree diff {diff}"
        );
        let diff = opened
            .diff_unified(&DiffTarget::commit(with_names.clone(), path.into()))
            .unwrap();
        assert!(
            diff.contains(&format!("+file {index}\n"))
                && diff.matches("+file ").count() == 1
                && !diff.contains("sibling"),
            "{name:?}: commit diff {diff}"
        );

        opened.stage(&[path]).unwrap();
        assert_eq!(listed(true), [PathBuf::from(name)], "{name:?}: stage");
        run_git(repo, &["add", "--", "a.txt"]);
        opened.unstage(&[path]).unwrap();
        assert_eq!(listed(true), [PathBuf::from("a.txt")], "{name:?}: unstage");
        run_git(repo, &["reset", "-q"]);

        let history = opened.log_file_page(path, 10, None).unwrap();
        let summaries: Vec<&str> = history
            .commits
            .iter()
            .map(|commit| commit.summary.as_ref())
            .collect();
        assert_eq!(summaries, ["names"], "{name:?}: history");
        // The file is not in that commit, so this follows its history.
        assert_eq!(
            opened
                .resolve_file_path_at_commit(path, &without_names)
                .unwrap(),
            None,
            "{name:?}: path before the file existed"
        );
        // One committed line and one that is not, both this file's own.
        let blame = opened
            .blame_worktree_file(path, DiffArea::Unstaged)
            .unwrap();
        let lines: Vec<_> = blame
            .iter()
            .map(|line| (line.line.as_str(), &line.source_path))
            .collect();
        let (committed, edited) = (format!("file {index}"), format!("file {index} edited"));
        assert_eq!(
            lines,
            [(committed.as_str(), &None), (edited.as_str(), &None)],
            "{name:?}: blame"
        );

        opened.discard_worktree_changes(&[path]).unwrap();
        let mut still_edited = every_file.clone();
        still_edited.retain(|file| file != path);
        assert_eq!(listed(false), still_edited, "{name:?}: discard");
        edit(name, index);
    }

    // Untracked now, every one of them: a comparison lists each by its
    // name, and a discard removes the one file.
    run_git(repo, &["rm", "-rq", "--cached", "."]);
    run_git(repo, &["commit", "-qm", "untrack"]);
    let mut options = ComparisonOptions::direct();
    options.include_untracked = true;
    let compared = |from: &CommitId, kind: FileStatusKind| -> Vec<PathBuf> {
        let compared = opened.compare_files(from, None, &options, &token).unwrap();
        let mut paths: Vec<PathBuf> = compared
            .files
            .into_iter()
            .filter(|file| file.kind == kind)
            .map(|file| file.path)
            .collect();
        paths.sort();
        paths
    };
    assert_eq!(
        compared(&head_id(), FileStatusKind::Untracked),
        every_file,
        "untracked files in a comparison"
    );
    // Against a commit that has them, git diffs each with its own name in an
    // index the untracked files are added to by pathspec. A name that pathspec
    // misread would be left out of it, and list as deleted, not modified.
    assert_eq!(
        compared(&with_names, FileStatusKind::Modified),
        every_file,
        "untracked files against a commit that has them"
    );
    let mut remaining = every_file;
    for name in names {
        let path = Path::new(name);
        opened.discard_worktree_changes(&[path]).unwrap();
        remaining.retain(|file| file != path);
        assert!(!repo.join(name).exists(), "{name:?}: untracked discard");
        for file in &remaining {
            assert!(repo.join(file).exists(), "{name:?}: took {file:?} with it");
        }
    }
}

/// As above for conflicted files: every name and `a.txt` conflict at once,
/// and taking a side, the base or a deletion resolves the one file.
#[test]
fn conflict_operations_address_one_file_whatever_its_name() {
    #[derive(Clone, Copy, Debug)]
    enum Resolve {
        Theirs,
        Ours,
        Base,
        /// We deleted the files; the deletion is accepted.
        Deletion,
        /// We deleted the files; our side, which has no stage, is taken.
        OursOfDeletion,
    }
    use std::collections::BTreeMap;
    test_git_env::ensure_initialized();
    let names = git_cli::unusual_file_names();
    for resolve in [
        Resolve::Theirs,
        Resolve::Ours,
        Resolve::Base,
        Resolve::Deletion,
        Resolve::OursOfDeletion,
    ] {
        let deleted = matches!(resolve, Resolve::Deletion | Resolve::OursOfDeletion);
        let dir = tempfile::tempdir().unwrap();
        let repo = dir.path();
        init_on_main(repo);
        let files: Vec<&str> = names.iter().copied().chain(["a.txt"]).collect();
        let write_all = |side: &str| {
            for (index, file) in files.iter().enumerate() {
                write(repo, file, format!("{side} {index}\n"));
            }
        };
        write_all("base");
        run_git(repo, &["add", "."]);
        run_git(repo, &["commit", "-qm", "base"]);
        run_git(repo, &["checkout", "-qb", "feature"]);
        write_all("theirs");
        run_git(repo, &["commit", "-qam", "theirs"]);
        run_git(repo, &["checkout", "-q", "main"]);
        if deleted {
            run_git(repo, &["rm", "-rq", "."]);
        } else {
            write_all("ours");
        }
        run_git(repo, &["commit", "-qam", "ours"]);
        run_git_expect_failure(repo, &["merge", "feature"]);
        // Each file's index records, as `mode blob stage`, and working text.
        let state = || {
            let mut state = BTreeMap::new();
            for file in &files {
                let working = fs::read_to_string(repo.join(file)).ok();
                state.insert(*file, (Vec::new(), working));
            }
            for record in run_git_output(repo, &["ls-files", "-s", "-z"]).split_terminator('\0') {
                let (entry, path) = record.split_once('\t').unwrap();
                state.get_mut(path).unwrap().0.push(entry.to_string());
            }
            state
        };
        let mut expected = state();
        assert!(
            expected.values().all(|(entries, _)| entries.len() > 1),
            "{resolve:?}: every file conflicts"
        );

        let opened = GixBackend.open(repo).unwrap();
        for (index, name) in names.iter().enumerate() {
            let case = format!("{name:?}, {resolve:?}");
            let path = Path::new(name);
            let session = opened.conflict_session(path, None).unwrap().unwrap();
            assert_eq!(
                session.theirs.as_text(),
                Some(format!("theirs {index}\n").as_str()),
                "{case}: the session's file"
            );
            // The stage taken and the side it holds; a deletion takes none.
            let taken = match resolve {
                Resolve::Theirs => {
                    opened
                        .checkout_conflict_side(path, ConflictSide::Theirs)
                        .unwrap();
                    Some((" 3", "theirs"))
                }
                Resolve::Ours => {
                    opened
                        .checkout_conflict_side(path, ConflictSide::Ours)
                        .unwrap();
                    Some((" 2", "ours"))
                }
                Resolve::Base => {
                    opened.checkout_conflict_base(path).unwrap();
                    Some((" 1", "base"))
                }
                Resolve::Deletion => {
                    opened.accept_conflict_deletion(path).unwrap();
                    None
                }
                Resolve::OursOfDeletion => {
                    opened
                        .checkout_conflict_side(path, ConflictSide::Ours)
                        .unwrap();
                    None
                }
            };
            // The file is left with that stage alone, as stage 0, and its
            // content; every other file is as it was.
            let (entries, working) = expected.get_mut(name).unwrap();
            entries.retain(|entry| taken.is_some_and(|(stage, _)| entry.ends_with(stage)));
            for entry in entries {
                entry.replace_range(entry.len() - 1.., "0");
            }
            *working = taken.map(|(_, side)| format!("{side} {index}\n"));
            for (file, now) in state() {
                assert_eq!(now, expected[file], "{case}: {file:?}");
            }
        }
    }
}

#[test]
fn stage_hunk_applies_only_part_of_a_file_to_index() {
    test_git_env::ensure_initialized();
    let dir = tempfile::tempdir().unwrap();
    let repo = dir.path();

    run_git(repo, &["init"]);
    run_git(repo, &["config", "user.email", "you@example.com"]);
    run_git(repo, &["config", "user.name", "You"]);
    run_git(repo, &["config", "commit.gpgsign", "false"]);

    let mut base = String::new();
    for i in 1..=30 {
        base.push_str(&format!("L{i:02}\n"));
    }
    write(repo, "a.txt", &base);
    run_git(repo, &["add", "a.txt"]);
    run_git(
        repo,
        &["-c", "commit.gpgsign=false", "commit", "-m", "init"],
    );

    let modified = base
        .replace("L02\n", "L02-mod\n")
        .replace("L25\n", "L25-mod\n");
    write(repo, "a.txt", &modified);

    let backend = GixBackend;
    let opened = backend.open(repo).unwrap();

    let unstaged_before = opened
        .diff_unified(&DiffTarget::working_tree(
            PathBuf::from("a.txt"),
            DiffArea::Unstaged,
        ))
        .unwrap();
    let hunk_count_before = unstaged_before
        .lines()
        .filter(|l| l.starts_with("@@"))
        .count();
    assert_eq!(
        hunk_count_before, 2,
        "expected two hunks:\n{unstaged_before}"
    );

    let lines = unstaged_before.lines().collect::<Vec<_>>();
    let file_start = lines
        .iter()
        .position(|l| l.starts_with("diff --git "))
        .unwrap_or(0);
    let first_hunk = lines
        .iter()
        .position(|l| l.starts_with("@@"))
        .expect("first hunk header");
    let second_hunk = (first_hunk + 1..lines.len())
        .find(|&ix| lines.get(ix).is_some_and(|l| l.starts_with("@@")))
        .expect("second hunk header");

    let patch = lines[file_start..first_hunk]
        .iter()
        .chain(lines[first_hunk..second_hunk].iter())
        .cloned()
        .collect::<Vec<_>>()
        .join("\n")
        + "\n";
    opened
        .apply_unified_patch_to_index_with_output(patch.as_bytes(), false)
        .unwrap();

    let staged_after = opened
        .diff_unified(&DiffTarget::working_tree(
            PathBuf::from("a.txt"),
            DiffArea::Staged,
        ))
        .unwrap();
    assert_eq!(
        staged_after.lines().filter(|l| l.starts_with("@@")).count(),
        1,
        "expected one staged hunk:\n{staged_after}"
    );
    assert!(staged_after.contains("-L02"));
    assert!(staged_after.contains("+L02-mod"));
    assert!(!staged_after.contains("L25-mod"));

    let unstaged_after = opened
        .diff_unified(&DiffTarget::working_tree(
            PathBuf::from("a.txt"),
            DiffArea::Unstaged,
        ))
        .unwrap();
    assert_eq!(
        unstaged_after
            .lines()
            .filter(|l| l.starts_with("@@"))
            .count(),
        1,
        "expected one remaining unstaged hunk:\n{unstaged_after}"
    );
    assert!(!unstaged_after.contains("L02-mod"));
    assert!(unstaged_after.contains("-L25"));
    assert!(unstaged_after.contains("+L25-mod"));
}

#[test]
fn unstage_hunk_reverts_only_that_part_in_index() {
    test_git_env::ensure_initialized();
    let dir = tempfile::tempdir().unwrap();
    let repo = dir.path();

    run_git(repo, &["init"]);
    run_git(repo, &["config", "user.email", "you@example.com"]);
    run_git(repo, &["config", "user.name", "You"]);
    run_git(repo, &["config", "commit.gpgsign", "false"]);

    let mut base = String::new();
    for i in 1..=30 {
        base.push_str(&format!("L{i:02}\n"));
    }
    write(repo, "a.txt", &base);
    run_git(repo, &["add", "a.txt"]);
    run_git(
        repo,
        &["-c", "commit.gpgsign=false", "commit", "-m", "init"],
    );

    let modified = base
        .replace("L02\n", "L02-mod\n")
        .replace("L25\n", "L25-mod\n");
    write(repo, "a.txt", &modified);

    let backend = GixBackend;
    let opened = backend.open(repo).unwrap();

    let unstaged_before = opened
        .diff_unified(&DiffTarget::working_tree(
            PathBuf::from("a.txt"),
            DiffArea::Unstaged,
        ))
        .unwrap();
    assert_eq!(
        unstaged_before
            .lines()
            .filter(|l| l.starts_with("@@"))
            .count(),
        2,
        "expected two hunks:\n{unstaged_before}"
    );

    let lines = unstaged_before.lines().collect::<Vec<_>>();
    let file_start = lines
        .iter()
        .position(|l| l.starts_with("diff --git "))
        .unwrap_or(0);
    let first_hunk = lines
        .iter()
        .position(|l| l.starts_with("@@"))
        .expect("first hunk header");
    let second_hunk = (first_hunk + 1..lines.len())
        .find(|&ix| lines.get(ix).is_some_and(|l| l.starts_with("@@")))
        .expect("second hunk header");

    let patch = lines[file_start..first_hunk]
        .iter()
        .chain(lines[first_hunk..second_hunk].iter())
        .cloned()
        .collect::<Vec<_>>()
        .join("\n")
        + "\n";

    opened
        .apply_unified_patch_to_index_with_output(patch.as_bytes(), false)
        .unwrap();

    let staged_after_stage = opened
        .diff_unified(&DiffTarget::working_tree(
            PathBuf::from("a.txt"),
            DiffArea::Staged,
        ))
        .unwrap();
    assert_eq!(
        staged_after_stage
            .lines()
            .filter(|l| l.starts_with("@@"))
            .count(),
        1,
        "expected one staged hunk:\n{staged_after_stage}"
    );

    opened
        .apply_unified_patch_to_index_with_output(patch.as_bytes(), true)
        .unwrap();

    let staged_after_unstage = opened
        .diff_unified(&DiffTarget::working_tree(
            PathBuf::from("a.txt"),
            DiffArea::Staged,
        ))
        .unwrap();
    assert!(
        staged_after_unstage.trim().is_empty(),
        "expected staged diff to be empty:\n{staged_after_unstage}"
    );

    let unstaged_after_unstage = opened
        .diff_unified(&DiffTarget::working_tree(
            PathBuf::from("a.txt"),
            DiffArea::Unstaged,
        ))
        .unwrap();
    assert_eq!(
        unstaged_after_unstage
            .lines()
            .filter(|l| l.starts_with("@@"))
            .count(),
        2,
        "expected two unstaged hunks:\n{unstaged_after_unstage}"
    );
    assert!(unstaged_after_unstage.contains("+L02-mod"));
    assert!(unstaged_after_unstage.contains("+L25-mod"));
}

/// Unstaging must not disturb a merge in progress: a bare `git reset` collapses
/// unmerged index entries and clears MERGE_HEAD, which turns conflicted files
/// into ordinary modifications still full of conflict markers.
#[test]
fn unstage_all_leaves_conflicted_paths_and_the_merge_alone() {
    test_git_env::ensure_initialized();
    let dir = tempfile::tempdir().unwrap();
    let repo = dir.path();

    run_git(repo, &["init"]);
    run_git(repo, &["config", "user.email", "you@example.com"]);
    run_git(repo, &["config", "user.name", "You"]);
    run_git(repo, &["config", "commit.gpgsign", "false"]);

    write(repo, "c.txt", "base\n");
    write(repo, "other.txt", "other\n");
    run_git(repo, &["add", "."]);
    run_git(
        repo,
        &["-c", "commit.gpgsign=false", "commit", "-m", "base"],
    );
    let base_branch = run_git_output(repo, &["rev-parse", "--abbrev-ref", "HEAD"]);
    let base_branch = base_branch.trim().to_string();

    run_git(repo, &["checkout", "-b", "feature"]);
    write(repo, "c.txt", "theirs\n");
    run_git(
        repo,
        &["-c", "commit.gpgsign=false", "commit", "-am", "theirs"],
    );
    run_git(repo, &["checkout", &base_branch]);
    write(repo, "c.txt", "ours\n");
    run_git(
        repo,
        &["-c", "commit.gpgsign=false", "commit", "-am", "ours"],
    );

    // Conflict on c.txt, plus an unrelated staged change.
    let _ = git_command()
        .current_dir(repo)
        .args(["merge", "feature"])
        .output();
    write(repo, "other.txt", "other\nstaged\n");
    run_git(repo, &["add", "other.txt"]);

    let conflicted_before = run_git_output(repo, &["ls-files", "-u"]);
    assert!(
        conflicted_before.contains("c.txt"),
        "expected c.txt to be unmerged before unstaging:\n{conflicted_before}"
    );

    let backend = GixBackend;
    let opened = backend.open(repo).unwrap();
    opened.unstage(&[]).unwrap();

    let conflicted_after = run_git_output(repo, &["ls-files", "-u"]);
    assert!(
        conflicted_after.contains("c.txt"),
        "unstage-all must leave the conflict in the index:\n{conflicted_after}"
    );
    assert!(
        repo.join(".git").join("MERGE_HEAD").exists(),
        "unstage-all must not abort the merge"
    );

    let status = opened
        .status(&gitcomet_core::services::CancellationToken::new())
        .unwrap();
    assert!(
        status
            .unstaged
            .iter()
            .any(|entry| entry.path == Path::new("c.txt") && entry.conflict.is_some()),
        "c.txt must still be reported as conflicted: {:?}",
        status.unstaged
    );
    assert!(
        status.staged.is_empty(),
        "the unrelated staged change must still have been unstaged: {:?}",
        status.staged
    );
}

#[test]
fn unstaging_a_rename_by_its_destination_resets_only_that_rename() {
    test_git_env::ensure_initialized();
    let dir = tempfile::tempdir().unwrap();
    let repo = dir.path();
    init_on_main(repo);
    write(repo, "old.txt", "first\n");
    write(repo, "other.txt", "second\n");
    run_git(repo, &["add", "."]);
    run_git(repo, &["commit", "-qm", "base"]);
    run_git(repo, &["mv", "old.txt", "new.txt"]);
    run_git(repo, &["mv", "other.txt", "kept.txt"]);
    write(repo, "new.txt", "working copy\n");

    let opened = GixBackend.open(repo).unwrap();
    let status = opened.status(&CancellationToken::new()).unwrap();
    assert_eq!(status.staged.len(), 2);
    assert!(
        status
            .staged
            .iter()
            .all(|file| file.kind == FileStatusKind::Renamed)
    );
    opened.unstage(&[Path::new("new.txt")]).unwrap();

    let staged = run_git_output(repo, &["diff", "--cached", "--no-renames", "--name-only"]);
    assert_eq!(
        staged.lines().collect::<Vec<_>>(),
        ["kept.txt", "other.txt"]
    );
    assert_eq!(
        fs::read_to_string(repo.join("new.txt")).unwrap(),
        "working copy\n"
    );
    assert!(!repo.join("old.txt").exists());

    opened.unstage(&[Path::new("kept.txt")]).unwrap();
    assert!(run_git_output(repo, &["diff", "--cached", "--name-only"]).is_empty());
}

#[test]
fn unstaging_a_hunk_keeps_the_rename_and_other_edits_at_the_destination() {
    use gitcomet_core::partial_patch::build_unified_patch_for_hunk;

    test_git_env::ensure_initialized();
    let dir = tempfile::tempdir().unwrap();
    let repo = dir.path();
    init_on_main(repo);
    run_git(repo, &["config", "core.autocrlf", "false"]);
    let original = "first\none\ntwo\nthree\nfour\nfive\nsix\nseven\neight\nlast\n";
    let staged = original.replace("first", "FIRST").replace("last", "LAST");
    write(repo, "old.txt", original);
    run_git(repo, &["add", "."]);
    run_git(repo, &["commit", "-qm", "base"]);
    let path = "new name.txt";
    run_git(repo, &["mv", "old.txt", path]);
    write(repo, path, &staged);
    run_git(repo, &["add", path]);

    let opened = GixBackend.open(repo).unwrap();
    let target = DiffTarget::working_tree(path.into(), DiffArea::Staged);
    let diff = opened
        .diff_parsed(&target, None, &CancellationToken::new())
        .unwrap();
    let hunks: Vec<_> = diff
        .lines
        .iter()
        .enumerate()
        .filter_map(|(ix, line)| (line.kind == DiffLineKind::Hunk).then_some(ix))
        .collect();
    assert_eq!(hunks.len(), 2);
    let patch = build_unified_patch_for_hunk(&diff.lines, hunks[0]).unwrap();
    opened
        .apply_unified_patch_to_index_with_output(&patch, true)
        .unwrap();

    assert_eq!(run_git_output(repo, &["ls-files"]), path);
    assert_eq!(
        run_git_output(repo, &["show", ":new name.txt"]),
        original.replace("last", "LAST").trim_end()
    );
    assert_eq!(fs::read_to_string(repo.join(path)).unwrap(), staged);
}

#[test]
fn unstaging_a_rename_refuses_to_reset_over_an_unmerged_path() {
    test_git_env::ensure_initialized();
    for (old, conflict) in [("old", "old/other"), ("other/old", "other")] {
        let dir = tempfile::tempdir().unwrap();
        let repo = dir.path();
        init_on_main(repo);
        write(repo, old, "moved\n");
        run_git(repo, &["add", "."]);
        run_git(repo, &["commit", "-qm", "base"]);
        run_git(repo, &["mv", old, "new"]);
        let ours = hash_blob(repo, b"ours\n");
        let theirs = hash_blob(repo, b"theirs\n");
        set_unmerged_stages(repo, conflict, None, Some(&ours), Some(&theirs));
        let opened = GixBackend.open(repo).unwrap();
        let before = run_git_output(repo, &["ls-files", "--stage"]);
        assert_eq!(run_git_output(repo, &["ls-files", "-u"]).lines().count(), 2);
        for paths in [&[Path::new("new")][..], &[]] {
            let result = opened.unstage(paths);
            assert_eq!(run_git_output(repo, &["ls-files", "--stage"]), before);
            let error = result.unwrap_err();
            assert!(
                error.to_string().replace('\\', "/").contains(conflict),
                "{error}"
            );
        }
    }
}

#[test]
fn unstaging_a_rename_does_not_remove_another_staged_file_at_its_old_path() {
    test_git_env::ensure_initialized();
    for (old, other) in [("old", "old/other"), ("other/old", "other")] {
        let dir = tempfile::tempdir().unwrap();
        let repo = dir.path();
        init_on_main(repo);
        write(repo, old, "first\n");
        run_git(repo, &["add", "."]);
        run_git(repo, &["commit", "-qm", "base"]);
        run_git(repo, &["mv", old, "new"]);
        if repo.join(other).is_dir() {
            fs::remove_dir(repo.join(other)).unwrap();
        }
        write(repo, other, "staged\n");
        run_git(repo, &["add", other]);
        write(repo, other, "unstaged\n");

        let opened = GixBackend.open(repo).unwrap();
        let before = run_git_output(repo, &["ls-files", "--stage"]);
        let error = opened.unstage(&[Path::new("new")]).unwrap_err();
        assert!(error.to_string().contains(other), "{error}");
        assert_eq!(run_git_output(repo, &["ls-files", "--stage"]), before);

        opened
            .unstage(&[Path::new("new"), Path::new(other)])
            .unwrap();
        assert!(run_git_output(repo, &["diff", "--cached", "--name-only"]).is_empty());
    }
}

/// The conflict-safe unstage-all resets named paths rather than everything, so
/// it has to name *both* sides of a staged rename. The status list reports only
/// the destination, and resetting that alone leaves the source path staged as
/// deleted — half a rename in the index.
#[test]
fn unstage_all_during_a_merge_resets_both_sides_of_a_staged_rename() {
    test_git_env::ensure_initialized();
    let dir = tempfile::tempdir().unwrap();
    let repo = dir.path();

    run_git(repo, &["init"]);
    run_git(repo, &["config", "user.email", "you@example.com"]);
    run_git(repo, &["config", "user.name", "You"]);
    run_git(repo, &["config", "commit.gpgsign", "false"]);

    write(repo, "c.txt", "base\n");
    // Long enough that rename detection scores the move as a rename.
    write(
        repo,
        "old.txt",
        "alpha\nbravo\ncharlie\ndelta\necho\nfoxtrot\n",
    );
    run_git(repo, &["add", "."]);
    run_git(
        repo,
        &["-c", "commit.gpgsign=false", "commit", "-m", "base"],
    );
    let base_branch = run_git_output(repo, &["rev-parse", "--abbrev-ref", "HEAD"]);
    let base_branch = base_branch.trim().to_string();

    run_git(repo, &["checkout", "-b", "feature"]);
    write(repo, "c.txt", "theirs\n");
    run_git(
        repo,
        &["-c", "commit.gpgsign=false", "commit", "-am", "theirs"],
    );
    run_git(repo, &["checkout", &base_branch]);
    write(repo, "c.txt", "ours\n");
    run_git(
        repo,
        &["-c", "commit.gpgsign=false", "commit", "-am", "ours"],
    );

    // Conflict on c.txt, plus a staged rename that has nothing to do with it.
    let _ = git_command()
        .current_dir(repo)
        .args(["merge", "feature"])
        .output();
    run_git(repo, &["mv", "old.txt", "new.txt"]);

    let backend = GixBackend;
    let opened = backend.open(repo).unwrap();
    opened.unstage(&[]).unwrap();

    let staged = run_git_output(repo, &["diff", "--cached", "--name-only"]);
    assert!(
        !staged.lines().any(|line| line == "old.txt"),
        "unstage-all must not leave old.txt staged as deleted:\n{staged}"
    );
    assert!(
        !staged.lines().any(|line| line == "new.txt"),
        "unstage-all must unstage the rename destination too:\n{staged}"
    );

    // The rename itself stays on disk: unstaging only rewrites the index.
    assert!(
        repo.join("new.txt").exists() && !repo.join("old.txt").exists(),
        "unstage-all must not touch the worktree"
    );

    let conflicted_after = run_git_output(repo, &["ls-files", "-u"]);
    assert!(
        conflicted_after.contains("c.txt"),
        "unstage-all must leave the conflict in the index:\n{conflicted_after}"
    );
    assert!(
        repo.join(".git").join("MERGE_HEAD").exists(),
        "unstage-all must not abort the merge"
    );
}

/// A line-level unstage applies its patch in reverse, so the side it has to
/// match is the index. The patch therefore keeps the additions it is *not*
/// unstaging as context and drops the removals, which the index does not have.
/// Built the staging way instead, git rejects it with "patch does not apply".
#[test]
fn unstage_line_patch_must_describe_the_index_side() {
    test_git_env::ensure_initialized();
    let dir = tempfile::tempdir().unwrap();
    let repo = dir.path();

    run_git(repo, &["init"]);
    run_git(repo, &["config", "user.email", "you@example.com"]);
    run_git(repo, &["config", "user.name", "You"]);
    run_git(repo, &["config", "commit.gpgsign", "false"]);

    write(
        repo,
        "a.txt",
        "context one\nold one\nold two\ncontext two\n",
    );
    run_git(repo, &["add", "a.txt"]);
    run_git(
        repo,
        &["-c", "commit.gpgsign=false", "commit", "-m", "init"],
    );

    // Stage a two-line modification, then unstage only the first of them.
    write(
        repo,
        "a.txt",
        "context one\nnew one\nnew two\ncontext two\n",
    );
    run_git(repo, &["add", "a.txt"]);

    let backend = GixBackend;
    let opened = backend.open(repo).unwrap();

    let staging_shaped = concat!(
        "diff --git a/a.txt b/a.txt\n",
        "--- a/a.txt\n",
        "+++ b/a.txt\n",
        "@@ -1,4 +1,4 @@\n",
        " context one\n",
        " old one\n",
        " old two\n",
        "+new one\n",
        " context two\n",
    );
    assert!(
        opened
            .apply_unified_patch_to_index_with_output(staging_shaped.as_bytes(), true)
            .is_err(),
        "a patch describing the HEAD side cannot be reverse-applied to the index"
    );

    let unstage_shaped = concat!(
        "diff --git a/a.txt b/a.txt\n",
        "--- a/a.txt\n",
        "+++ b/a.txt\n",
        "@@ -1,4 +1,4 @@\n",
        " context one\n",
        "+new one\n",
        " new two\n",
        " context two\n",
    );
    opened
        .apply_unified_patch_to_index_with_output(unstage_shaped.as_bytes(), true)
        .expect("a patch describing the index side reverse-applies");

    let staged_after = opened
        .diff_unified(&DiffTarget::working_tree(
            PathBuf::from("a.txt"),
            DiffArea::Staged,
        ))
        .unwrap();
    assert!(
        staged_after.contains("+new two") && !staged_after.contains("+new one"),
        "only the unstaged line should have left the index:\n{staged_after}"
    );
}

/// A space in a path makes the `diff --git` line ambiguous, so git disambiguates
/// by repeating the name on the `---`/`+++` lines and terminating it with a TAB.
/// Both the diff we hand to the UI and the patch that comes back have to carry
/// that shape for a line-level stage to work at all.
#[test]
fn line_level_staging_round_trips_a_path_containing_spaces() {
    test_git_env::ensure_initialized();
    let dir = tempfile::tempdir().unwrap();
    let repo = dir.path();

    run_git(repo, &["init"]);
    run_git(repo, &["config", "user.email", "you@example.com"]);
    run_git(repo, &["config", "user.name", "You"]);
    run_git(repo, &["config", "commit.gpgsign", "false"]);

    let rel = "src/rules - Copy.rs";
    write(repo, rel, "context one\nold one\nold two\ncontext two\n");
    run_git(repo, &["add", rel]);
    run_git(
        repo,
        &["-c", "commit.gpgsign=false", "commit", "-m", "init"],
    );
    write(repo, rel, "context one\nnew one\nnew two\ncontext two\n");

    let backend = GixBackend;
    let opened = backend.open(repo).unwrap();

    let unstaged = opened
        .diff_unified(&DiffTarget::working_tree(
            PathBuf::from(rel),
            DiffArea::Unstaged,
        ))
        .unwrap();
    assert!(
        unstaged.contains(&format!("+++ b/{rel}\t")),
        "git must repeat the spaced name with a terminating TAB:\n{unstaged}"
    );

    // Stage only the first of the two changed lines, keeping the second's
    // addition out and demoting both removals to context.
    let one_line = format!(
        "diff --git a/{rel} b/{rel}\n\
         --- a/{rel}\t\n\
         +++ b/{rel}\t\n\
         @@ -1,4 +1,4 @@\n\
         \x20context one\n\
         -old one\n\
         \x20old two\n\
         +new one\n\
         \x20context two\n"
    );
    opened
        .apply_unified_patch_to_index_with_output(one_line.as_bytes(), false)
        .expect("a per-line patch for a spaced path must apply to the index");

    let staged_after = opened
        .diff_unified(&DiffTarget::working_tree(
            PathBuf::from(rel),
            DiffArea::Staged,
        ))
        .unwrap();
    assert!(
        staged_after.contains("+new one") && !staged_after.contains("+new two"),
        "only the staged line should have reached the index:\n{staged_after}"
    );
}

// ---------------------------------------------------------------------------
// End-to-end conflict resolution workflow tests
// ---------------------------------------------------------------------------

/// End-to-end test: create a merge conflict, load the conflict session,
/// resolve all regions manually, generate resolved text, write it to disk,
/// stage the file, and verify the conflict is fully resolved.
#[test]
fn resolve_conflict_write_and_stage_clears_conflict() {
    test_git_env::ensure_initialized();
    let dir = tempfile::tempdir().unwrap();
    let repo = dir.path();

    // Create a BothModified conflict: both sides change the same lines.
    let base_content = "header\nconflict-line\nfooter\n";
    let ours_content = "header\nours-version\nfooter\n";
    let theirs_content = "header\ntheirs-version\nfooter\n";

    run_git(repo, &["init"]);
    run_git(repo, &["config", "user.email", "you@example.com"]);
    run_git(repo, &["config", "user.name", "You"]);
    run_git(repo, &["config", "commit.gpgsign", "false"]);

    write(repo, "doc.txt", base_content);
    run_git(repo, &["add", "doc.txt"]);
    run_git(
        repo,
        &["-c", "commit.gpgsign=false", "commit", "-m", "base"],
    );

    run_git(repo, &["checkout", "-b", "feature"]);
    write(repo, "doc.txt", theirs_content);
    run_git(repo, &["add", "doc.txt"]);
    run_git(
        repo,
        &["-c", "commit.gpgsign=false", "commit", "-m", "theirs"],
    );

    run_git(repo, &["checkout", "-"]);
    write(repo, "doc.txt", ours_content);
    run_git(repo, &["add", "doc.txt"]);
    run_git(
        repo,
        &["-c", "commit.gpgsign=false", "commit", "-m", "ours"],
    );

    run_git_expect_failure(repo, &["merge", "feature"]);

    let backend = GixBackend;
    let opened = backend.open(repo).unwrap();

    // 1. Verify file is in conflict status
    let status = opened
        .status(&gitcomet_core::services::CancellationToken::new())
        .unwrap();
    let entry = status
        .unstaged
        .iter()
        .find(|e| e.path == Path::new("doc.txt"))
        .expect("expected conflict entry");
    assert_eq!(entry.kind, FileStatusKind::Conflicted);
    assert_eq!(entry.conflict, Some(FileConflictKind::BothModified));

    // 2. Load conflict session via backend API
    let session = opened
        .conflict_session(Path::new("doc.txt"), None)
        .unwrap()
        .expect("conflict session");
    assert_eq!(session.strategy, ConflictResolverStrategy::FullTextResolver);
    assert_eq!(session.conflict_kind, FileConflictKind::BothModified);
    let plan = session
        .merge_plan
        .as_ref()
        .expect("full-text Gix session should retain its stage merge plan");
    assert_eq!(session.region_plan_blocks.len(), session.regions.len());
    assert!(
        session
            .region_plan_blocks
            .iter()
            .all(|block_index| plan.blocks.get(*block_index).is_some()),
        "every displayed region should map to a valid plan block",
    );
    let marker_projection = gitcomet_core::merge::render_merge_plan(
        plan,
        &gitcomet_core::merge::MergeOptions {
            style: gitcomet_core::merge::ConflictStyle::Diff3,
            ..Default::default()
        },
    )
    .output;
    let worktree_content = fs::read_to_string(repo.join("doc.txt")).unwrap();
    assert_eq!(session.current_text(), Some(worktree_content.as_str()));
    assert_eq!(
        session.marker_projection_text(),
        Some(marker_projection.as_str())
    );
    assert!(
        marker_projection.contains("|||||||"),
        "stage-backed three-way geometry should include the ancestor section",
    );

    // 3. Verify worktree file contains conflict markers
    let validation = gitcomet_core::services::validate_conflict_resolution_text(&worktree_content);
    assert!(
        validation.has_conflict_markers,
        "worktree file should contain conflict markers"
    );

    // 4. Write manually resolved content (pick ours version)
    let resolved_content = "header\nours-version\nfooter\n";
    let resolved_validation =
        gitcomet_core::services::validate_conflict_resolution_text(resolved_content);
    assert!(
        !resolved_validation.has_conflict_markers,
        "resolved content should have no conflict markers"
    );

    // 5. Write resolved text to worktree and stage
    fs::write(repo.join("doc.txt"), resolved_content).unwrap();
    opened.stage(&[Path::new("doc.txt")]).unwrap();

    // 6. Verify conflict is resolved — no more conflict status
    let status_after = opened
        .status(&gitcomet_core::services::CancellationToken::new())
        .unwrap();
    assert!(
        !status_after
            .unstaged
            .iter()
            .any(|e| e.path == Path::new("doc.txt") && e.kind == FileStatusKind::Conflicted),
        "doc.txt should no longer be conflicted after staging resolved content"
    );
}

#[test]
fn resolve_both_added_conflict_write_and_stage_clears_conflict() {
    test_git_env::ensure_initialized();
    let dir = tempfile::tempdir().unwrap();
    let repo = dir.path();
    setup_both_added_text_conflict(repo, "new.txt", "ours added\n", "theirs added\n");

    let backend = GixBackend;
    let opened = backend.open(repo).unwrap();

    let before = opened
        .status(&gitcomet_core::services::CancellationToken::new())
        .unwrap();
    let conflict_entry = before
        .unstaged
        .iter()
        .find(|e| e.path == Path::new("new.txt"))
        .expect("expected both-added conflict path in unstaged status");
    assert_eq!(conflict_entry.kind, FileStatusKind::Conflicted);
    assert_eq!(conflict_entry.conflict, Some(FileConflictKind::BothAdded));

    let merged_before = fs::read_to_string(repo.join("new.txt")).unwrap();
    assert!(
        merged_before.contains("<<<<<<<"),
        "expected merge markers before resolution"
    );

    let session = opened
        .conflict_session(Path::new("new.txt"), None)
        .unwrap()
        .expect("conflict session for both-added path");
    assert_eq!(session.strategy, ConflictResolverStrategy::FullTextResolver);
    assert_eq!(session.conflict_kind, FileConflictKind::BothAdded);
    assert_eq!(session.total_regions(), 1);
    assert_eq!(session.unsolved_count(), 1);

    let resolved = "resolved both-added\n";
    write(repo, "new.txt", resolved);
    opened.stage(&[Path::new("new.txt")]).unwrap();

    let validation = gitcomet_core::services::validate_conflict_resolution_text(resolved);
    assert!(!validation.has_conflict_markers);
    assert_eq!(validation.marker_lines, 0);

    let after = opened
        .status(&gitcomet_core::services::CancellationToken::new())
        .unwrap();
    assert!(
        after
            .unstaged
            .iter()
            .all(|e| e.path != Path::new("new.txt")),
        "expected conflict path to be removed from unstaged after save+stage; status={after:?}"
    );
    assert!(
        after.staged.iter().any(|e| {
            e.path == Path::new("new.txt")
                && matches!(e.kind, FileStatusKind::Modified | FileStatusKind::Added)
        }),
        "expected resolved both-added file to be staged as modified/added; status={after:?}"
    );
    assert_eq!(fs::read_to_string(repo.join("new.txt")).unwrap(), resolved);
}

/// End-to-end test: the stage-backed merge plan materializes trivial changes
/// as automatic context and exposes only genuine conflicts as regions.
#[test]
fn autosolve_safe_resolves_trivial_conflict_regions_end_to_end() {
    test_git_env::ensure_initialized();

    let dir = tempfile::tempdir().unwrap();
    let repo = dir.path();

    run_git(repo, &["init"]);
    run_git(repo, &["config", "user.email", "you@example.com"]);
    run_git(repo, &["config", "user.name", "You"]);
    run_git(repo, &["config", "commit.gpgsign", "false"]);

    write(repo, "seed.txt", "seed\n");
    run_git(repo, &["add", "seed.txt"]);
    run_git(
        repo,
        &["-c", "commit.gpgsign=false", "commit", "-m", "seed"],
    );

    // Create a BothModified conflict using synthetic stages.
    // Write a worktree file with conflict markers containing three regions:
    //   Region 0: only ours changed (trivial → OnlyOursChanged)
    //   Region 1: both changed differently (genuine conflict)
    //   Region 2: both sides identical (trivial → IdenticalSides)
    let base_blob = hash_blob(repo, b"base-r0\nbase-r1\nbase-r2\n");
    let ours_blob = hash_blob(repo, b"ours-r0\nours-r1\nsame-r2\n");
    let theirs_blob = hash_blob(repo, b"base-r0\ntheirs-r1\nsame-r2\n");
    set_unmerged_stages(
        repo,
        "multi.txt",
        Some(&base_blob),
        Some(&ours_blob),
        Some(&theirs_blob),
    );

    // Write worktree file with three conflict marker blocks
    let merged_markers = concat!(
        "<<<<<<< HEAD\n",
        "ours-r0\n",
        "||||||| base\n",
        "base-r0\n",
        "=======\n",
        "base-r0\n",
        ">>>>>>> feature\n",
        "<<<<<<< HEAD\n",
        "ours-r1\n",
        "||||||| base\n",
        "base-r1\n",
        "=======\n",
        "theirs-r1\n",
        ">>>>>>> feature\n",
        "<<<<<<< HEAD\n",
        "same-r2\n",
        "||||||| base\n",
        "base-r2\n",
        "=======\n",
        "same-r2\n",
        ">>>>>>> feature\n",
    );
    write(repo, "multi.txt", merged_markers);

    let backend = GixBackend;
    let opened = backend.open(repo).unwrap();

    let mut session = opened
        .conflict_session(Path::new("multi.txt"), None)
        .unwrap()
        .expect("stage-backed conflict session");

    assert_eq!(session.strategy, ConflictResolverStrategy::FullTextResolver);
    assert!(session.merge_plan.is_some());
    assert_eq!(session.total_regions(), 1);
    assert_eq!(
        session.unsolved_count(),
        1,
        "only the genuine conflict should be exposed as a region",
    );
    assert_eq!(session.current_text(), Some(merged_markers));
    let projected = session.marker_projection_text().expect("marker projection");
    assert_eq!(projected.matches("<<<<<<<").count(), 1);
    assert!(projected.contains("ours-r0\n"));
    assert!(projected.contains("same-r2\n"));

    // The plan already resolved the trivial stage changes, so the legacy safe
    // pass has no additional marker region to process.
    let auto_resolved = session.auto_resolve_safe();
    assert_eq!(auto_resolved, 0);
    assert_eq!(session.unsolved_count(), 1);
    assert_eq!(session.next_unresolved_after(0), Some(0));
    assert_eq!(session.prev_unresolved_before(0), Some(0));
}

/// End-to-end test: conflict session for a modify/delete conflict
/// produces correct strategy and payloads, and the "keep" side can be
/// staged to resolve the conflict.
#[test]
fn conflict_session_modify_delete_keep_resolves_conflict() {
    test_git_env::ensure_initialized();
    let dir = tempfile::tempdir().unwrap();
    let repo = dir.path();

    run_git(repo, &["init"]);
    run_git(repo, &["config", "user.email", "you@example.com"]);
    run_git(repo, &["config", "user.name", "You"]);
    run_git(repo, &["config", "commit.gpgsign", "false"]);

    write(repo, "a.txt", "base content\n");
    run_git(repo, &["add", "a.txt"]);
    run_git(
        repo,
        &["-c", "commit.gpgsign=false", "commit", "-m", "base"],
    );

    // Feature branch modifies the file
    run_git(repo, &["checkout", "-b", "feature"]);
    write(repo, "a.txt", "modified by feature\n");
    run_git(repo, &["add", "a.txt"]);
    run_git(
        repo,
        &["-c", "commit.gpgsign=false", "commit", "-m", "modify"],
    );

    // Main branch deletes the file
    run_git(repo, &["checkout", "-"]);
    run_git(repo, &["rm", "a.txt"]);
    run_git(
        repo,
        &["-c", "commit.gpgsign=false", "commit", "-m", "delete"],
    );

    run_git_expect_failure(repo, &["merge", "feature"]);

    let backend = GixBackend;
    let opened = backend.open(repo).unwrap();

    // Verify conflict session for modify/delete
    let session = opened
        .conflict_session(Path::new("a.txt"), None)
        .unwrap()
        .expect("conflict session for modify/delete");
    assert_eq!(
        session.strategy,
        ConflictResolverStrategy::TwoWayKeepDelete,
        "modify/delete conflicts should use TwoWayKeepDelete strategy"
    );
    assert_eq!(session.conflict_kind, FileConflictKind::DeletedByUs);

    // Ours deleted (absent), theirs has content
    assert!(
        session.ours.is_absent(),
        "ours (delete side) should be absent"
    );
    assert!(
        session.theirs.as_text().is_some(),
        "theirs (modify side) should have text"
    );
    assert_eq!(
        session.unsolved_count(),
        1,
        "two-way non-marker conflict sessions should expose one unresolved decision region"
    );
    assert_eq!(session.regions[0].ours, "");
    assert_eq!(session.regions[0].theirs, "modified by feature\n");

    // Resolve by keeping theirs (the modified version)
    opened
        .checkout_conflict_side(Path::new("a.txt"), ConflictSide::Theirs)
        .unwrap();

    // Verify file is restored and no longer conflicted
    assert_eq!(
        fs::read_to_string(repo.join("a.txt")).unwrap(),
        "modified by feature\n"
    );
    let status = opened
        .status(&gitcomet_core::services::CancellationToken::new())
        .unwrap();
    assert!(
        !status
            .unstaged
            .iter()
            .any(|e| e.path == Path::new("a.txt") && e.kind == FileStatusKind::Conflicted),
        "a.txt should no longer be conflicted after keeping theirs"
    );
}

/// Validates the safety gate: `validate_conflict_resolution_text` correctly
/// detects remaining markers in partially-resolved text.
#[test]
fn validate_conflict_resolution_detects_partial_resolution() {
    test_git_env::ensure_initialized();
    use gitcomet_core::services::validate_conflict_resolution_text;

    // Fully resolved text — no markers
    let clean = "line1\nline2\nline3\n";
    assert!(!validate_conflict_resolution_text(clean).has_conflict_markers);

    // Partially resolved — one conflict block remains
    let partial = concat!(
        "resolved section\n",
        "<<<<<<< HEAD\n",
        "ours\n",
        "=======\n",
        "theirs\n",
        ">>>>>>> feature\n",
        "another resolved section\n",
    );
    let v = validate_conflict_resolution_text(partial);
    assert!(v.has_conflict_markers);
    assert_eq!(v.marker_lines, 3); // <<<<<<<, =======, >>>>>>>

    // diff3-style markers
    let diff3 = concat!(
        "<<<<<<< HEAD\n",
        "ours\n",
        "||||||| base\n",
        "base\n",
        "=======\n",
        "theirs\n",
        ">>>>>>> feature\n",
    );
    let v3 = validate_conflict_resolution_text(diff3);
    assert!(v3.has_conflict_markers);
    assert_eq!(v3.marker_lines, 4); // <<<<<<<, |||||||, =======, >>>>>>>
}

/// End-to-end test: BothDeleted text conflict session uses DecisionOnly
/// strategy, and restoring from base via `checkout_conflict_side(Base)`
/// resolves the conflict.
#[test]
fn conflict_session_both_deleted_restore_from_base_resolves_conflict() {
    test_git_env::ensure_initialized();
    let dir = tempfile::tempdir().unwrap();
    let repo = dir.path();

    run_git(repo, &["init"]);
    run_git(repo, &["config", "user.email", "you@example.com"]);
    run_git(repo, &["config", "user.name", "You"]);
    run_git(repo, &["config", "commit.gpgsign", "false"]);

    write(repo, "seed.txt", "seed\n");
    run_git(repo, &["add", "seed.txt"]);
    run_git(
        repo,
        &["-c", "commit.gpgsign=false", "commit", "-m", "seed"],
    );

    // BothDeleted: only base stage present, no ours or theirs
    let base_blob = hash_blob(repo, b"original content\n");
    set_unmerged_stages(repo, "removed.txt", Some(base_blob.as_str()), None, None);

    let backend = GixBackend;
    let opened = backend.open(repo).unwrap();

    // Verify conflict session
    let session = opened
        .conflict_session(Path::new("removed.txt"), None)
        .unwrap()
        .expect("conflict session for BothDeleted");
    assert_eq!(session.conflict_kind, FileConflictKind::BothDeleted);
    assert_eq!(session.strategy, ConflictResolverStrategy::DecisionOnly);
    assert!(
        matches!(session.base, ConflictPayload::Text(ref t) if t.as_ref() == "original content\n")
    );
    assert!(session.ours.is_absent());
    assert!(session.theirs.is_absent());
    assert!(matches!(
        session.current.as_ref(),
        Some(ConflictPayload::Absent)
    ));
    assert_eq!(session.unsolved_count(), 1);

    // Resolve by accepting deletion
    opened
        .accept_conflict_deletion(Path::new("removed.txt"))
        .unwrap();

    // Verify conflict is resolved
    let status = opened
        .status(&gitcomet_core::services::CancellationToken::new())
        .unwrap();
    assert!(
        !status
            .unstaged
            .iter()
            .any(|e| e.path == Path::new("removed.txt") && e.kind == FileStatusKind::Conflicted),
        "removed.txt should no longer be conflicted after accepting deletion"
    );
    assert!(
        !repo.join("removed.txt").exists(),
        "file should be deleted after accepting deletion"
    );
}

#[test]
fn both_deleted_decoded_base_keeps_original_stage_bytes() {
    test_git_env::ensure_initialized();
    for (encoding, bytes, text) in [
        ("windows-1252", b"caf\xe9\n".as_slice(), "café\n"),
        ("UTF-16LE", b"\xff\xfea\0\n\0".as_slice(), "a\n"),
        ("shift_jis", b"\x87\x90\n".as_slice(), "≒\n"),
    ] {
        let dir = tempfile::tempdir().unwrap();
        let repo = dir.path();
        init_conflict_fixture(repo);
        write(
            repo,
            ".gitattributes",
            format!("removed.txt encoding={encoding}\n"),
        );
        let blob = hash_blob(repo, bytes);
        set_unmerged_stages(repo, "removed.txt", Some(&blob), None, None);
        let opened = GixBackend.open(repo).unwrap();
        let session = opened
            .conflict_session(Path::new("removed.txt"), None)
            .unwrap()
            .unwrap();
        assert_eq!(session.conflict_kind, FileConflictKind::BothDeleted);
        assert_eq!(session.strategy, ConflictResolverStrategy::DecisionOnly);
        assert!(session.current_format.is_none());
        assert_eq!(session.base.as_text(), Some(text));
        assert_eq!(session.base_bytes(), Some(bytes));
        assert_eq!(session.base.into_stage_parts().0.as_deref(), Some(bytes));
    }
}

/// End-to-end test: AddedByUs conflict session uses TwoWayKeepDelete
/// strategy, and keeping the file via `checkout_conflict_side(Ours)`
/// resolves the conflict.
#[test]
fn conflict_session_added_by_us_keep_resolves_conflict() {
    test_git_env::ensure_initialized();
    let dir = tempfile::tempdir().unwrap();
    let repo = dir.path();

    run_git(repo, &["init"]);
    run_git(repo, &["config", "user.email", "you@example.com"]);
    run_git(repo, &["config", "user.name", "You"]);
    run_git(repo, &["config", "commit.gpgsign", "false"]);

    write(repo, "seed.txt", "seed\n");
    run_git(repo, &["add", "seed.txt"]);
    run_git(
        repo,
        &["-c", "commit.gpgsign=false", "commit", "-m", "seed"],
    );

    // AddedByUs: only ours stage present (no base, no theirs)
    let ours_blob = hash_blob(repo, b"added by us\n");
    set_unmerged_stages(repo, "new.txt", None, Some(ours_blob.as_str()), None);

    let backend = GixBackend;
    let opened = backend.open(repo).unwrap();

    // Verify status
    let status = opened
        .status(&gitcomet_core::services::CancellationToken::new())
        .unwrap();
    let entry = status
        .unstaged
        .iter()
        .find(|e| e.path == Path::new("new.txt"))
        .expect("expected AddedByUs conflict entry");
    assert_eq!(entry.kind, FileStatusKind::Conflicted);
    assert_eq!(entry.conflict, Some(FileConflictKind::AddedByUs));

    // Verify conflict session
    let session = opened
        .conflict_session(Path::new("new.txt"), None)
        .unwrap()
        .expect("conflict session for AddedByUs");
    assert_eq!(session.conflict_kind, FileConflictKind::AddedByUs);
    assert_eq!(session.strategy, ConflictResolverStrategy::TwoWayKeepDelete);
    assert!(session.base.is_absent());
    assert!(matches!(session.ours, ConflictPayload::Text(ref t) if t.as_ref() == "added by us\n"));
    assert!(session.theirs.is_absent());
    assert!(matches!(
        session.current.as_ref(),
        Some(ConflictPayload::Absent)
    ));
    assert_eq!(session.unsolved_count(), 1);

    // Resolve by keeping ours (the added file)
    opened
        .checkout_conflict_side(Path::new("new.txt"), ConflictSide::Ours)
        .unwrap();

    // Verify file exists and conflict is resolved
    assert_eq!(
        fs::read_to_string(repo.join("new.txt")).unwrap(),
        "added by us\n"
    );
    let status_after = opened
        .status(&gitcomet_core::services::CancellationToken::new())
        .unwrap();
    assert!(
        !status_after
            .unstaged
            .iter()
            .any(|e| e.path == Path::new("new.txt") && e.kind == FileStatusKind::Conflicted),
        "new.txt should no longer be conflicted after keeping ours"
    );
    assert!(
        status_after
            .staged
            .iter()
            .any(|e| e.path == Path::new("new.txt")),
        "new.txt should be staged after resolution"
    );
}

/// End-to-end test: AddedByThem conflict session uses TwoWayKeepDelete
/// strategy, and keeping the file via `checkout_conflict_side(Theirs)`
/// resolves the conflict.
#[test]
fn conflict_session_added_by_them_keep_resolves_conflict() {
    test_git_env::ensure_initialized();
    let dir = tempfile::tempdir().unwrap();
    let repo = dir.path();

    run_git(repo, &["init"]);
    run_git(repo, &["config", "user.email", "you@example.com"]);
    run_git(repo, &["config", "user.name", "You"]);
    run_git(repo, &["config", "commit.gpgsign", "false"]);

    write(repo, "seed.txt", "seed\n");
    run_git(repo, &["add", "seed.txt"]);
    run_git(
        repo,
        &["-c", "commit.gpgsign=false", "commit", "-m", "seed"],
    );

    // AddedByThem: only theirs stage present (no base, no ours)
    let theirs_blob = hash_blob(repo, b"added by them\n");
    set_unmerged_stages(
        repo,
        "their_new.txt",
        None,
        None,
        Some(theirs_blob.as_str()),
    );

    let backend = GixBackend;
    let opened = backend.open(repo).unwrap();

    // Verify status
    let status = opened
        .status(&gitcomet_core::services::CancellationToken::new())
        .unwrap();
    let entry = status
        .unstaged
        .iter()
        .find(|e| e.path == Path::new("their_new.txt"))
        .expect("expected AddedByThem conflict entry");
    assert_eq!(entry.kind, FileStatusKind::Conflicted);
    assert_eq!(entry.conflict, Some(FileConflictKind::AddedByThem));

    // Verify conflict session
    let session = opened
        .conflict_session(Path::new("their_new.txt"), None)
        .unwrap()
        .expect("conflict session for AddedByThem");
    assert_eq!(session.conflict_kind, FileConflictKind::AddedByThem);
    assert_eq!(session.strategy, ConflictResolverStrategy::TwoWayKeepDelete);
    assert!(session.base.is_absent());
    assert!(session.ours.is_absent());
    assert!(
        matches!(session.theirs, ConflictPayload::Text(ref t) if t.as_ref() == "added by them\n")
    );
    assert!(matches!(
        session.current.as_ref(),
        Some(ConflictPayload::Absent)
    ));
    assert_eq!(session.unsolved_count(), 1);

    // Resolve by keeping theirs (the added file)
    opened
        .checkout_conflict_side(Path::new("their_new.txt"), ConflictSide::Theirs)
        .unwrap();

    // Verify file exists and conflict is resolved
    assert_eq!(
        fs::read_to_string(repo.join("their_new.txt")).unwrap(),
        "added by them\n"
    );
    let status_after = opened
        .status(&gitcomet_core::services::CancellationToken::new())
        .unwrap();
    assert!(
        !status_after
            .unstaged
            .iter()
            .any(|e| e.path == Path::new("their_new.txt") && e.kind == FileStatusKind::Conflicted),
        "their_new.txt should no longer be conflicted after keeping theirs"
    );
    assert!(
        status_after
            .staged
            .iter()
            .any(|e| e.path == Path::new("their_new.txt")),
        "their_new.txt should be staged after resolution"
    );
}

/// End-to-end test: DeletedByThem conflict session uses TwoWayKeepDelete
/// strategy (base+ours present, theirs absent), and keeping ours
/// via `checkout_conflict_side(Ours)` resolves the conflict.
#[test]
fn conflict_session_deleted_by_them_keep_ours_resolves_conflict() {
    test_git_env::ensure_initialized();
    let dir = tempfile::tempdir().unwrap();
    let repo = dir.path();

    run_git(repo, &["init"]);
    run_git(repo, &["config", "user.email", "you@example.com"]);
    run_git(repo, &["config", "user.name", "You"]);
    run_git(repo, &["config", "commit.gpgsign", "false"]);

    write(repo, "a.txt", "base content\n");
    run_git(repo, &["add", "a.txt"]);
    run_git(
        repo,
        &["-c", "commit.gpgsign=false", "commit", "-m", "base"],
    );

    // Feature branch deletes the file
    run_git(repo, &["checkout", "-b", "feature"]);
    run_git(repo, &["rm", "a.txt"]);
    run_git(
        repo,
        &["-c", "commit.gpgsign=false", "commit", "-m", "delete"],
    );

    // Main branch modifies the file
    run_git(repo, &["checkout", "-"]);
    write(repo, "a.txt", "modified by us\n");
    run_git(repo, &["add", "a.txt"]);
    run_git(
        repo,
        &["-c", "commit.gpgsign=false", "commit", "-m", "modify"],
    );

    run_git_expect_failure(repo, &["merge", "feature"]);

    let backend = GixBackend;
    let opened = backend.open(repo).unwrap();

    // Verify status shows DeletedByThem
    let status = opened
        .status(&gitcomet_core::services::CancellationToken::new())
        .unwrap();
    let entry = status
        .unstaged
        .iter()
        .find(|e| e.path == Path::new("a.txt") && e.kind == FileStatusKind::Conflicted)
        .expect("expected DeletedByThem conflict entry");
    assert_eq!(entry.conflict, Some(FileConflictKind::DeletedByThem));

    // Verify conflict session
    let session = opened
        .conflict_session(Path::new("a.txt"), None)
        .unwrap()
        .expect("conflict session for DeletedByThem");
    assert_eq!(session.conflict_kind, FileConflictKind::DeletedByThem);
    assert_eq!(session.strategy, ConflictResolverStrategy::TwoWayKeepDelete);
    assert!(session.base.as_text().is_some());
    assert!(
        matches!(session.ours, ConflictPayload::Text(ref t) if t.as_ref() == "modified by us\n"),
        "ours (modified side) should have text"
    );
    assert!(
        session.theirs.is_absent(),
        "theirs (delete side) should be absent"
    );
    assert_eq!(session.unsolved_count(), 1);
    assert_eq!(session.regions[0].ours, "modified by us\n");
    assert_eq!(session.regions[0].theirs, "");

    // Resolve by keeping ours (the modified version)
    opened
        .checkout_conflict_side(Path::new("a.txt"), ConflictSide::Ours)
        .unwrap();

    // Verify file is kept and conflict is resolved
    assert_eq!(
        fs::read_to_string(repo.join("a.txt")).unwrap(),
        "modified by us\n"
    );
    let status_after = opened
        .status(&gitcomet_core::services::CancellationToken::new())
        .unwrap();
    assert!(
        !status_after
            .unstaged
            .iter()
            .any(|e| e.path == Path::new("a.txt") && e.kind == FileStatusKind::Conflicted),
        "a.txt should no longer be conflicted after keeping ours"
    );
}

/// The working directory is process-wide, so a test that moves it runs alone.
#[cfg(unix)]
const SUBDIRECTORY_CHILD: &str = "GITCOMET_STAGING_FROM_SUBDIRECTORY_TEST_CHILD";

/// A repository with `root.txt` and `sub/inner.txt` committed, and the process
/// moved into `sub` as an app started there would be.
#[cfg(unix)]
fn repository_entered_at_sub() -> tempfile::TempDir {
    test_git_env::ensure_initialized();
    let dir = tempfile::tempdir().unwrap();
    let repo = dir.path();
    run_git(repo, &["init", "-b", "main"]);
    run_git(repo, &["config", "user.email", "you@example.com"]);
    run_git(repo, &["config", "user.name", "You"]);
    write(repo, "root.txt", "one\n");
    write(repo, "sub/inner.txt", "one\n");
    run_git(repo, &["add", "."]);
    run_git(
        repo,
        &["-c", "commit.gpgsign=false", "commit", "-m", "init"],
    );
    std::env::set_current_dir(repo.join("sub")).unwrap();
    dir
}

/// gix scopes a pathspec-less staged diff to the directory the process started
/// in. An app launched from inside the repository it shows (`cargo run` in a
/// subdirectory) must still list everything staged.
#[cfg(unix)]
#[test]
fn staged_changes_outside_the_process_directory_are_listed() {
    if !gitcomet_core::test_support::child_test::in_child(
        SUBDIRECTORY_CHILD,
        module_path!(),
        "staged_changes_outside_the_process_directory_are_listed",
        |_| {},
    ) {
        return;
    }
    let dir = repository_entered_at_sub();
    let repo = dir.path();
    write(repo, "root.txt", "one\ntwo\n");
    write(repo, "sub/inner.txt", "one\ntwo\n");
    run_git(repo, &["add", "."]);

    let opened = GixBackend.open(repo).unwrap();
    let cancellation = gitcomet_core::services::CancellationToken::new();
    let staged_paths = |entries: &[gitcomet_core::domain::FileStatus]| {
        let mut paths: Vec<PathBuf> = entries.iter().map(|entry| entry.path.clone()).collect();
        paths.sort();
        paths
    };
    let expected = [PathBuf::from("root.txt"), PathBuf::from("sub/inner.txt")];

    assert_eq!(
        staged_paths(&opened.status(&cancellation).unwrap().staged),
        expected
    );
    assert_eq!(
        staged_paths(&opened.staged_status(&cancellation).unwrap()),
        expected
    );
    let mut counted: Vec<PathBuf> = opened
        .uncommitted_line_stats(&cancellation)
        .unwrap()
        .staged
        .into_keys()
        .collect();
    counted.sort();
    assert_eq!(counted, expected);
}

/// During a merge, unstaging everything resets the staged paths one by one;
/// those outside the process's directory must be among them.
#[cfg(unix)]
#[test]
fn unstaging_everything_during_a_merge_reaches_outside_the_process_directory() {
    if !gitcomet_core::test_support::child_test::in_child(
        SUBDIRECTORY_CHILD,
        module_path!(),
        "unstaging_everything_during_a_merge_reaches_outside_the_process_directory",
        |_| {},
    ) {
        return;
    }
    let dir = repository_entered_at_sub();
    let repo = dir.path();
    run_git(repo, &["checkout", "-b", "other"]);
    write(repo, "root.txt", "one\ntwo\n");
    write(repo, "sub/inner.txt", "one\ntwo\n");
    run_git(repo, &["add", "."]);
    run_git(
        repo,
        &["-c", "commit.gpgsign=false", "commit", "-m", "other"],
    );
    run_git(repo, &["checkout", "main"]);
    run_git(repo, &["merge", "--no-commit", "--no-ff", "other"]);
    assert_eq!(
        run_git_output(repo, &["diff", "--cached", "--name-only"]),
        "root.txt\nsub/inner.txt"
    );

    GixBackend.open(repo).unwrap().unstage(&[]).unwrap();

    assert_eq!(
        run_git_output(repo, &["diff", "--cached", "--name-only"]),
        ""
    );
    assert!(repo.join(".git/MERGE_HEAD").exists(), "the merge goes on");
}

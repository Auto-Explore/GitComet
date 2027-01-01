use super::{
    CancellationToken, GitBackend, GixBackend, Path, fs, init_conflict_fixture, run_git,
    run_git_output, test_git_env, write,
};
use gitcomet_core::domain::{CommitId, DiffPreviewTextSide, DiffTarget, FileStatusKind};
use gitcomet_core::services::GitRepository;
use gitcomet_core::stash::{StashDiff, StashLines, StashOutcome, StashRequest, StashSelection};
use std::sync::Arc;

fn fixture() -> tempfile::TempDir {
    test_git_env::ensure_initialized();
    let dir = tempfile::tempdir().unwrap();
    let repo = dir.path();
    init_conflict_fixture(repo);
    write(repo, "file", "a\nb\nc\nd\n");
    write(repo, "other", "x\n");
    write(repo, ".gitignore", "ignored\n");
    run_git(repo, &["add", "."]);
    run_git(repo, &["commit", "-m", "initial"]);
    dir
}

fn request(repo: &dyn GitRepository, paths: &[&str]) -> StashRequest {
    StashRequest {
        message: "my changes".into(),
        snapshot: Arc::new(repo.stash_snapshot(&CancellationToken::new()).unwrap()),
        selected: paths
            .iter()
            .map(|p| ((*p).into(), StashSelection::Whole))
            .collect(),
    }
}

fn partial(repo: &dyn GitRepository, request: &mut StashRequest, path: &str, lines: StashLines) {
    let path = Path::new(path);
    let diff = StashDiff::load(
        repo,
        path,
        &request.snapshot.files[path],
        &CancellationToken::new(),
    )
    .unwrap();
    request.selected.insert(
        path.to_owned(),
        StashSelection::Partial {
            diff: Arc::new(diff),
            lines,
        },
    );
}

#[test]
fn all_files_clean_up_and_apply_with_the_original_index_and_binary_bytes() {
    let dir = fixture();
    let repo = dir.path();
    write(repo, "file", "staged\n");
    write(repo, "bin", b"\0\x01\xff");
    fs::remove_file(repo.join("other")).unwrap();
    run_git(repo, &["add", "-A"]);
    write(repo, "file", "worktree\n");
    write(repo, "new/sub", b"\0\x02\xff");
    let opened = GixBackend.open(repo).unwrap();
    let selection = request(opened.as_ref(), &["file", "other", "bin", "new/sub"]);
    assert_eq!(
        opened.stash_create_selected(&selection).unwrap(),
        StashOutcome::Created
    );
    assert_eq!(run_git_output(repo, &["status", "--porcelain"]), "");
    assert_eq!(fs::read_to_string(repo.join("other")).unwrap(), "x\n");
    assert_eq!(
        fs::read_to_string(repo.join("file")).unwrap(),
        "a\nb\nc\nd\n"
    );
    let stashes = opened.stash_list(&CancellationToken::new()).unwrap();
    assert_eq!(stashes.len(), 1);
    assert!(stashes[0].message.ends_with(": my changes"));
    run_git(repo, &["stash", "apply", "--index"]);
    assert_eq!(run_git_output(repo, &["show", ":file"]), "staged");
    assert_eq!(fs::read_to_string(repo.join("file")).unwrap(), "worktree\n");
    assert_eq!(fs::read(repo.join("bin")).unwrap(), b"\0\x01\xff");
    assert_eq!(fs::read(repo.join("new/sub")).unwrap(), b"\0\x02\xff");
    assert!(!repo.join("other").exists());
}

#[test]
fn stashing_staged_changes_preserves_the_file_monitor_cache() {
    let dir = fixture();
    let repo = dir.path();
    gitcomet_core::test_support::git_fixture::configure_file_monitor_marker(repo);
    write(repo, "file", "staged\n");
    write(repo, "other", "keep staged\n");
    run_git(repo, &["add", "file", "other"]);
    let has_monitor = || {
        gix::open_opts(repo, gix::open::Options::isolated())
            .unwrap()
            .open_index()
            .unwrap()
            .fs_monitor()
            .is_some()
    };
    assert!(has_monitor(), "fixture did not record the monitor cache");
    let opened = GixBackend.open(repo).unwrap();
    let selection = request(opened.as_ref(), &["file"]);
    assert_eq!(
        opened.stash_create_selected(&selection).unwrap(),
        StashOutcome::Created
    );
    assert!(has_monitor(), "selective stash dropped the monitor cache");
    assert_eq!(run_git_output(repo, &["show", ":other"]), "keep staged");
    assert_eq!(run_git_output(repo, &["show", "stash^2:file"]), "staged");
}

#[test]
fn selecting_only_unstaged_edits_preserves_the_index_byte_for_byte() {
    let dir = fixture();
    let repo = dir.path();
    write(repo, "file", "index\n");
    write(repo, "other", "unrelated staged change\n");
    run_git(repo, &["add", "file", "other"]);
    write(repo, "file", "index\nfirst\nsecond\n");
    write(repo, "name with spaces", "untracked\n");
    let opened = GixBackend.open(repo).unwrap();
    let mut selection = request(opened.as_ref(), &["name with spaces"]);
    let mut lines = StashLines::default();
    lines.unstaged.new.insert(3);
    partial(opened.as_ref(), &mut selection, "file", lines);
    let index = fs::read(repo.join(".git/index")).unwrap();
    assert_eq!(
        opened.stash_create_selected(&selection).unwrap(),
        StashOutcome::Created
    );
    assert_eq!(fs::read(repo.join(".git/index")).unwrap(), index);
    assert_eq!(fs::read(repo.join("file")).unwrap(), b"index\nfirst\n");
    assert!(!repo.join("name with spaces").exists());
    assert_eq!(
        run_git_output(repo, &["show", "stash:file"]),
        "a\nb\nc\nd\nsecond"
    );
    assert_eq!(
        run_git_output(repo, &["show", "stash^2:file"]),
        "a\nb\nc\nd"
    );
    assert_eq!(
        run_git_output(repo, &["show", "stash^3:name with spaces"]),
        "untracked"
    );
    assert_eq!(run_git_output(repo, &["show", "stash:other"]), "x");
}

#[test]
fn only_untracked_files_are_restorable_through_the_existing_stash_action() {
    let dir = fixture();
    let repo = dir.path();
    write(repo, "file", "staged\n");
    run_git(repo, &["add", "file"]);
    write(repo, "file", "unstaged\n");
    write(repo, "new", "contents\n");
    write(repo, "keep", "keep\n");
    let opened = GixBackend.open(repo).unwrap();
    let selection = request(opened.as_ref(), &["new"]);
    assert_eq!(
        opened.stash_create_selected(&selection).unwrap(),
        StashOutcome::Created
    );
    assert_eq!(
        run_git_output(repo, &["diff", "--name-only", "HEAD", "stash"]),
        ""
    );
    assert_eq!(
        run_git_output(repo, &["diff", "--name-only", "HEAD", "stash^2"]),
        ""
    );
    assert!(!repo.join("new").exists());
    let token = CancellationToken::new();
    let id = opened.stash_list(&token).unwrap()[0].id.clone();
    let details = opened.commit_details(&id).unwrap();
    assert_eq!(details.id, id);
    assert_eq!(details.files.len(), 1);
    let file = &details.files[0];
    assert_eq!(file.path, Path::new("new"));
    assert_eq!(file.kind, FileStatusKind::Added);
    assert_eq!(file.line_stats.additions, Some(1));
    assert!(file.old_id.is_none());
    assert!(file.new_id.is_some());
    let target = DiffTarget::commit_change(id, file);
    assert!(opened.diff_unified(&target).unwrap().contains("+contents"));
    let patch = opened.diff_parsed(&target, None, &token).unwrap();
    assert_eq!(patch.target, target);
    assert!(!patch.lines.is_empty());
    let text = opened
        .diff_file_text(&target, None, &token)
        .unwrap()
        .unwrap();
    super::assert_file_diff_text_sources(&text, None, Some("contents\n"));
    let preview = opened
        .diff_preview_text_file(&target, DiffPreviewTextSide::New, &token)
        .unwrap()
        .unwrap();
    assert_eq!(fs::read(preview.path.as_path()).unwrap(), b"contents\n");
    opened.stash_apply(&details.id).unwrap();
    assert_eq!(run_git_output(repo, &["show", ":file"]), "staged");
    assert_eq!(fs::read(repo.join("file")).unwrap(), b"unstaged\n");
    assert_eq!(fs::read(repo.join("new")).unwrap(), b"contents\n");
    assert_eq!(fs::read(repo.join("keep")).unwrap(), b"keep\n");
}

#[test]
fn native_stash_details_include_tracked_and_untracked_files_from_the_selected_stash() {
    let dir = fixture();
    let repo = dir.path();
    write(repo, "file", "changed\n");
    write(repo, "dir/a new file", "original\n");
    run_git(repo, &["stash", "push", "-u", "-m", "mixed"]);
    write(repo, "dir/a new file", "later\n");
    run_git(repo, &["stash", "push", "-u", "-m", "later"]);
    let opened = GixBackend.open(repo).unwrap();
    let token = CancellationToken::new();
    let id = opened.stash_list(&token).unwrap()[1].id.clone();
    let details = opened.commit_details(&id).unwrap();
    assert_eq!(details.files.len(), 2);
    for (path, old, new) in [
        ("file", Some("a\nb\nc\nd\n"), "changed\n"),
        ("dir/a new file", None, "original\n"),
    ] {
        let target = DiffTarget::commit(id.clone(), path.into());
        let text = opened
            .diff_file_text(&target, None, &token)
            .unwrap()
            .unwrap();
        super::assert_file_diff_text_sources(&text, old, Some(new));
    }
}

#[test]
fn a_three_parent_merge_is_still_compared_with_only_its_first_parent() {
    let dir = fixture();
    let repo = dir.path();
    let parent = |name| run_git_output(repo, &["commit-tree", "HEAD^{tree}", "-m", name]);
    let merged = run_git_output(
        repo,
        &[
            "commit-tree",
            "HEAD^{tree}",
            "-p",
            "HEAD",
            "-p",
            &parent("two"),
            "-p",
            &parent("three"),
            "-m",
            "merge",
        ],
    );
    let opened = GixBackend.open(repo).unwrap();
    let id = CommitId(merged.into());
    assert!(opened.commit_details(&id).unwrap().files.is_empty());
    let target = DiffTarget::commit(id, "file".into());
    let text = opened
        .diff_file_text(&target, None, &CancellationToken::new())
        .unwrap()
        .unwrap();
    super::assert_file_diff_text_sources(&text, Some("a\nb\nc\nd\n"), Some("a\nb\nc\nd\n"));
}

#[test]
fn partial_stash_keeps_exact_crlf_bytes_and_no_final_newline() {
    let dir = fixture();
    let repo = dir.path();
    write(repo, "file", b"a\r\nb\r\ntail");
    run_git(repo, &["commit", "-am", "line endings"]);
    write(repo, "file", b"A\r\nB\r\ntail");
    let opened = GixBackend.open(repo).unwrap();
    let mut selection = request(opened.as_ref(), &[]);
    let mut lines = StashLines::default();
    lines.unstaged.old.insert(2);
    lines.unstaged.new.insert(2);
    partial(opened.as_ref(), &mut selection, "file", lines);
    assert_eq!(
        opened.stash_create_selected(&selection).unwrap(),
        StashOutcome::Created
    );
    assert_eq!(fs::read(repo.join("file")).unwrap(), b"A\r\nb\r\ntail");
    let output = super::git_command()
        .current_dir(repo)
        .args(["show", "stash:file"])
        .output()
        .unwrap();
    assert_eq!(output.stdout, b"a\r\nB\r\ntail");
}

#[test]
fn ignored_replacement_of_staged_deletion_is_never_overwritten() {
    let dir = fixture();
    let repo = dir.path();
    run_git(repo, &["rm", "file"]);
    write(repo, ".gitignore", "ignored\nfile\n");
    write(repo, "file", "private replacement\n");
    let opened = GixBackend.open(repo).unwrap();
    let selection = request(opened.as_ref(), &["file"]);
    assert!(opened.stash_create_selected(&selection).is_err());
    assert_eq!(run_git_output(repo, &["stash", "list"]), "");
    assert_eq!(run_git_output(repo, &["ls-files", "file"]), "");
    assert_eq!(
        fs::read(repo.join("file")).unwrap(),
        b"private replacement\n"
    );
}

#[cfg(unix)]
#[test]
fn whole_symlinks_stash_the_target_path_and_leave_the_target_contents_alone() {
    use std::os::unix::fs::symlink;
    let dir = fixture();
    let repo = dir.path();
    symlink("file", repo.join("link")).unwrap();
    run_git(repo, &["add", "link"]);
    run_git(repo, &["commit", "-m", "link"]);
    fs::remove_file(repo.join("link")).unwrap();
    symlink("other", repo.join("link")).unwrap();
    symlink("missing", repo.join("dangling")).unwrap();
    write(repo, "other", "keep this edit\n");
    let opened = GixBackend.open(repo).unwrap();
    let selection = request(opened.as_ref(), &["link", "dangling"]);
    assert!(!selection.snapshot.files[Path::new("link")].supports_lines());
    assert_eq!(
        opened.stash_create_selected(&selection).unwrap(),
        StashOutcome::Created
    );
    assert_eq!(fs::read_link(repo.join("link")).unwrap(), Path::new("file"));
    assert!(fs::symlink_metadata(repo.join("dangling")).is_err());
    assert_eq!(run_git_output(repo, &["show", "stash:link"]), "other");
    assert_eq!(
        run_git_output(repo, &["show", "stash^3:dangling"]),
        "missing"
    );
    assert_eq!(fs::read(repo.join("other")).unwrap(), b"keep this edit\n");
}

#[test]
fn splits_a_staged_addition_and_unstaged_deletion() {
    let dir = fixture();
    let repo = dir.path();
    write(repo, "added", "left\nright");
    run_git(repo, &["add", "added"]);
    fs::remove_file(repo.join("file")).unwrap();
    let opened = GixBackend.open(repo).unwrap();
    let mut selection = request(opened.as_ref(), &[]);
    let mut lines = StashLines::default();
    lines.staged.new.insert(1);
    partial(opened.as_ref(), &mut selection, "added", lines);
    let mut lines = StashLines::default();
    lines.unstaged.old.insert(2);
    partial(opened.as_ref(), &mut selection, "file", lines);
    assert_eq!(
        opened.stash_create_selected(&selection).unwrap(),
        StashOutcome::Created
    );
    assert_eq!(run_git_output(repo, &["show", "stash^2:added"]), "left");
    assert_eq!(run_git_output(repo, &["show", "stash:file"]), "a\nc\nd");
    assert_eq!(run_git_output(repo, &["show", ":added"]), "right");
    assert_eq!(fs::read_to_string(repo.join("added")).unwrap(), "right");
    assert_eq!(fs::read_to_string(repo.join("file")).unwrap(), "b\n");
}

#[test]
fn rejects_overlapping_changes_and_external_index_writers_before_storing() {
    let dir = fixture();
    let repo = dir.path();
    write(repo, "file", "edit\nb\nc\nd\n");
    run_git(repo, &["add", "file"]);
    write(repo, "file", "again\nb\nc\nd\n");
    let opened = GixBackend.open(repo).unwrap();
    let mut selection = request(opened.as_ref(), &[]);
    let mut lines = StashLines::default();
    lines.staged.new.insert(1);
    partial(opened.as_ref(), &mut selection, "file", lines);
    let error = opened.stash_create_selected(&selection).unwrap_err();
    assert!(error.to_string().contains("index line 1"), "{error}");
    let whole = request(opened.as_ref(), &["file"]);
    write(repo, ".git/index.lock", "other writer");
    assert!(opened.stash_create_selected(&whole).is_err());
    assert_eq!(
        fs::read_to_string(repo.join(".git/index.lock")).unwrap(),
        "other writer"
    );
    assert_eq!(run_git_output(repo, &["stash", "list"]), "");
    assert_eq!(run_git_output(repo, &["show", ":file"]), "edit\nb\nc\nd");
    assert_eq!(
        fs::read_to_string(repo.join("file")).unwrap(),
        "again\nb\nc\nd\n"
    );
}

#[cfg(unix)]
#[test]
fn edits_after_storage_survive_and_the_user_gets_the_saved_stash_id() {
    let dir = fixture();
    let repo = dir.path();
    write(repo, "file", "to save\n");
    let opened = GixBackend.open(repo).unwrap();
    let selection = request(opened.as_ref(), &["file"]);
    let hook = repo.join(".git/hooks/reference-transaction");
    gitcomet_core::test_support::script::write_executable(
        &hook,
        "#!/bin/sh\nif [ \"$1\" = committed ] && grep -q 'refs/stash$'; then echo newer > file; fi\n",
    );
    let result = opened.stash_create_selected(&selection).unwrap();
    let StashOutcome::CleanupIncomplete { stash, detail } = result else {
        panic!("{result:?}")
    };
    assert!(detail.contains("file"));
    assert_eq!(
        run_git_output(repo, &["rev-parse", "stash"]),
        stash.as_ref()
    );
    assert_eq!(run_git_output(repo, &["show", "stash:file"]), "to save");
    assert_eq!(fs::read_to_string(repo.join("file")).unwrap(), "newer\n");
}

#[test]
fn selected_lines_and_untracked_round_trip_without_unrelated_index_entries() {
    let dir = fixture();
    let repo = dir.path();
    write(repo, "file", "A\nB\nc\nd\n");
    write(repo, "other", "keep staged\n");
    run_git(repo, &["add", "file", "other"]);
    write(repo, "file", "A\nB\nC\nD\n");
    write(repo, "other", "keep unstaged\n");
    write(repo, "[x]", "include me\n");
    write(repo, "x", "keep untracked\n");
    write(repo, "ignored", "ignored\n");
    let opened = GixBackend.open(repo).unwrap();
    let mut selection = request(opened.as_ref(), &["[x]"]);
    let mut lines = StashLines::default();
    lines.staged.old.insert(1);
    lines.staged.new.insert(1);
    lines.unstaged.old.insert(4);
    lines.unstaged.new.insert(4);
    partial(opened.as_ref(), &mut selection, "file", lines);
    assert_eq!(
        opened.stash_create_selected(&selection).unwrap(),
        StashOutcome::Created
    );

    let show = |spec: &str| run_git_output(repo, &["show", spec]);
    assert_eq!(show("stash^2:file"), "A\nb\nc\nd");
    assert_eq!(show("stash:file"), "A\nb\nc\nD");
    assert_eq!(show("stash:other"), "x");
    assert_eq!(show("stash^2:other"), "x");
    assert_eq!(
        run_git_output(repo, &["ls-tree", "--name-only", "stash^3"]),
        "[x]"
    );
    assert_eq!(show("stash^3:[x]"), "include me");
    assert_eq!(show(":file"), "a\nB\nc\nd");
    assert_eq!(show(":other"), "keep staged");
    assert_eq!(
        fs::read_to_string(repo.join("file")).unwrap(),
        "a\nB\nC\nd\n"
    );
    assert_eq!(
        fs::read_to_string(repo.join("other")).unwrap(),
        "keep unstaged\n"
    );
    assert!(!repo.join("[x]").exists());
    assert_eq!(
        fs::read_to_string(repo.join("x")).unwrap(),
        "keep untracked\n"
    );
    assert_eq!(
        fs::read_to_string(repo.join("ignored")).unwrap(),
        "ignored\n"
    );

    let clean = repo.join("clean");
    run_git(repo, &["worktree", "add", "--detach", "clean", "HEAD"]);
    run_git(&clean, &["stash", "apply", "--index"]);
    assert_eq!(run_git_output(&clean, &["show", ":file"]), "A\nb\nc\nd");
    assert_eq!(
        fs::read_to_string(clean.join("file")).unwrap(),
        "A\nb\nc\nD\n"
    );
    assert_eq!(
        fs::read_to_string(clean.join("[x]")).unwrap(),
        "include me\n"
    );
}

#[test]
fn empty_or_stale_requests_never_publish_or_remove_edits() {
    let dir = fixture();
    let repo = dir.path();
    write(repo, "file", "staged\n");
    run_git(repo, &["add", "file"]);
    write(repo, "new", "one\n");
    let opened = GixBackend.open(repo).unwrap();
    let empty = request(opened.as_ref(), &[]);
    let selection = request(opened.as_ref(), &["file", "new"]);
    write(repo, "new", "two\n");
    for rejected in [empty, selection] {
        assert!(opened.stash_create_selected(&rejected).is_err());
        assert_eq!(run_git_output(repo, &["stash", "list"]), "");
        assert_eq!(run_git_output(repo, &["show", ":file"]), "staged");
        assert_eq!(fs::read_to_string(repo.join("new")).unwrap(), "two\n");
    }
}

#[test]
fn whole_rename_includes_source_and_destination_and_leaves_other_paths_alone() {
    let dir = fixture();
    let repo = dir.path();
    run_git(repo, &["mv", "file", "renamed"]);
    write(repo, "renamed", "edited\n");
    write(repo, "other", "unrelated\n");
    run_git(repo, &["add", "other"]);
    let opened = GixBackend.open(repo).unwrap();
    let selection = request(opened.as_ref(), &["renamed"]);
    assert_eq!(
        opened.stash_create_selected(&selection).unwrap(),
        StashOutcome::Created
    );
    assert_eq!(run_git_output(repo, &["show", "stash:renamed"]), "edited");
    assert_eq!(
        run_git_output(repo, &["show", "stash^2:renamed"]),
        "a\nb\nc\nd"
    );
    assert_eq!(
        run_git_output(repo, &["ls-tree", "--name-only", "stash", "file"]),
        ""
    );
    assert_eq!(run_git_output(repo, &["show", ":file"]), "a\nb\nc\nd");
    assert_eq!(
        fs::read_to_string(repo.join("file")).unwrap(),
        "a\nb\nc\nd\n"
    );
    assert!(!repo.join("renamed").exists());
    assert_eq!(run_git_output(repo, &["show", ":other"]), "unrelated");
}

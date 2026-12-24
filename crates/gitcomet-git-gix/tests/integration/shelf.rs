use crate::git_cli::{git_stdout, run_git};
use gitcomet_core::domain::CommitId;
use gitcomet_core::services::{CancellationToken, GitBackend, GitRepository};
use gitcomet_core::shelf::{ShelfEntry, ShelfFileStatus, ShelfId, ShelfRequest};
use gitcomet_core::test_support::git_fixture::append_config;
use gitcomet_git_gix::GixBackend;
use std::fs;
use std::path::{Path, PathBuf};
use std::sync::Arc;

fn init_repo(repo: &Path) {
    fs::create_dir_all(repo).expect("create repo directory");
    run_git(repo, &["init", "-b", "main"]);
    append_config(
        repo,
        &[
            ("user.email", "you@example.com"),
            ("user.name", "You"),
            ("core.autocrlf", "false"),
            ("commit.gpgsign", "false"),
        ],
    );
}

fn commit_all(repo: &Path, message: &str) {
    run_git(repo, &["add", "-A"]);
    run_git(repo, &["commit", "-q", "-m", message]);
}

fn open(repo: &Path) -> Arc<dyn GitRepository> {
    GixBackend.open(repo).expect("open repository")
}

fn head(repo: &Path) -> CommitId {
    CommitId(git_stdout(repo, &["rev-parse", "HEAD"]).into())
}

fn lines(count: usize) -> String {
    (1..=count).map(|n| format!("line {n}\n")).collect()
}

fn request(repo: &Path, name: &str, paths: &[&str], keep_local: bool) -> ShelfRequest {
    ShelfRequest {
        name: name.into(),
        paths: paths.iter().map(PathBuf::from).collect(),
        keep_local,
        expected_head: head(repo),
    }
}

fn shelve(repo: &Path, paths: &[&str], keep_local: bool) -> ShelfEntry {
    open(repo)
        .shelf_create(
            &request(repo, "parked", paths, keep_local),
            &CancellationToken::new(),
        )
        .expect("shelve")
}

fn status(repo: &Path) -> String {
    git_stdout(repo, &["status", "--porcelain", "--untracked-files=all"])
}

fn read(repo: &Path, name: &str) -> String {
    fs::read_to_string(repo.join(name)).expect("read file")
}

/// A repository with a committed history and every kind of change.
fn fixture() -> (tempfile::TempDir, PathBuf) {
    let dir = tempfile::tempdir().expect("tempdir");
    let repo = dir.path().join("repo");
    init_repo(&repo);
    fs::write(repo.join("both.txt"), lines(5)).unwrap();
    fs::write(repo.join("gone.txt"), "delete me\n").unwrap();
    fs::write(repo.join("old.txt"), "moving\n").unwrap();
    fs::write(repo.join("logo.bin"), [0u8, 1, 2, 3, 255, 0, 7]).unwrap();
    commit_all(&repo, "base");

    // Staged and unstaged edits to one file.
    fs::write(repo.join("both.txt"), lines(5).replace("line 1", "staged")).unwrap();
    run_git(&repo, &["add", "both.txt"]);
    fs::write(
        repo.join("both.txt"),
        lines(5)
            .replace("line 1", "staged")
            .replace("line 5", "unstaged"),
    )
    .unwrap();
    fs::write(repo.join("new.txt"), "added\n").unwrap();
    run_git(&repo, &["add", "new.txt"]);
    fs::remove_file(repo.join("gone.txt")).unwrap();
    run_git(&repo, &["mv", "old.txt", "renamed.txt"]);
    fs::write(repo.join("notes.txt"), "untracked\n").unwrap();
    fs::write(repo.join("logo.bin"), [9u8, 0, 8, 0, 7]).unwrap();
    (dir, repo)
}

const ALL: [&str; 6] = [
    "both.txt",
    "new.txt",
    "gone.txt",
    "renamed.txt",
    "notes.txt",
    "logo.bin",
];

#[test]
fn shelving_saves_every_kind_of_change_and_restores_it() {
    let (_dir, repo) = fixture();
    let entry = shelve(&repo, &ALL, false);

    let kinds: Vec<_> = entry
        .files
        .iter()
        .map(|file| (file.path.to_string_lossy().into_owned(), file.status))
        .collect();
    assert_eq!(
        kinds,
        [
            ("both.txt".to_owned(), ShelfFileStatus::Modified),
            ("new.txt".to_owned(), ShelfFileStatus::Added),
            ("gone.txt".to_owned(), ShelfFileStatus::Deleted),
            ("renamed.txt".to_owned(), ShelfFileStatus::Renamed),
            ("notes.txt".to_owned(), ShelfFileStatus::Untracked),
            ("logo.bin".to_owned(), ShelfFileStatus::Modified),
        ]
    );
    assert_eq!(
        entry.files[3].old_path.as_deref(),
        Some(Path::new("old.txt"))
    );
    assert_eq!(entry.branch.as_deref(), Some("main"));
    assert_eq!(status(&repo), "", "shelved changes leave the folder");
    assert_eq!(git_stdout(&repo, &["stash", "list"]), "");
    assert!(
        git_stdout(&repo, &["for-each-ref", "refs/stash"]).is_empty(),
        "the shelf never touches refs/stash"
    );

    let listed = open(&repo)
        .shelf_list(&CancellationToken::new())
        .expect("list");
    assert_eq!(listed, std::slice::from_ref(&entry));
    let patch = open(&repo)
        .shelf_file_patch(&entry.id, Path::new("both.txt"))
        .expect("patch");
    assert!(
        patch.contains("+staged") && patch.contains("+unstaged"),
        "{patch}"
    );

    let outcome = open(&repo)
        .shelf_restore(&entry.id, None, false)
        .expect("restore");
    assert!(outcome.conflicted.is_empty());
    assert!(!outcome.entry_kept);
    assert_eq!(
        read(&repo, "both.txt"),
        lines(5)
            .replace("line 1", "staged")
            .replace("line 5", "unstaged")
    );
    assert_eq!(read(&repo, "new.txt"), "added\n");
    assert!(!repo.join("gone.txt").exists());
    assert!(!repo.join("old.txt").exists());
    assert_eq!(read(&repo, "renamed.txt"), "moving\n");
    assert_eq!(read(&repo, "notes.txt"), "untracked\n");
    assert_eq!(fs::read(repo.join("logo.bin")).unwrap(), [9u8, 0, 8, 0, 7]);
    assert!(
        open(&repo)
            .shelf_list(&CancellationToken::new())
            .unwrap()
            .is_empty(),
        "a full restore removes the entry"
    );
}

#[test]
fn keeping_local_changes_leaves_the_folder_alone() {
    let (_dir, repo) = fixture();
    let before = status(&repo);
    let entry = shelve(&repo, &["both.txt", "notes.txt"], true);
    assert_eq!(status(&repo), before);
    assert_eq!(entry.files.len(), 2);
}

#[test]
fn a_shelf_restores_onto_a_moved_branch() {
    let dir = tempfile::tempdir().unwrap();
    let repo = dir.path().join("repo");
    init_repo(&repo);
    fs::write(repo.join("a.txt"), lines(20)).unwrap();
    commit_all(&repo, "base");
    fs::write(repo.join("a.txt"), lines(20).replace("line 2\n", "mine\n")).unwrap();
    let entry = shelve(&repo, &["a.txt"], false);

    fs::write(
        repo.join("a.txt"),
        lines(20).replace("line 19\n", "theirs\n"),
    )
    .unwrap();
    commit_all(&repo, "moved on");
    let outcome = open(&repo).shelf_restore(&entry.id, None, false).unwrap();
    assert!(outcome.conflicted.is_empty());
    assert_eq!(
        read(&repo, "a.txt"),
        lines(20)
            .replace("line 2\n", "mine\n")
            .replace("line 19\n", "theirs\n")
    );
}

#[test]
fn a_conflicting_restore_keeps_the_entry_and_names_the_file() {
    let dir = tempfile::tempdir().unwrap();
    let repo = dir.path().join("repo");
    init_repo(&repo);
    fs::write(repo.join("a.txt"), lines(3)).unwrap();
    commit_all(&repo, "base");
    fs::write(repo.join("a.txt"), lines(3).replace("line 2", "mine")).unwrap();
    let entry = shelve(&repo, &["a.txt"], false);

    fs::write(repo.join("a.txt"), lines(3).replace("line 2", "theirs")).unwrap();
    commit_all(&repo, "conflicting");
    let outcome = open(&repo).shelf_restore(&entry.id, None, false).unwrap();
    assert_eq!(outcome.conflicted, [PathBuf::from("a.txt")]);
    assert!(outcome.entry_kept);
    assert!(read(&repo, "a.txt").contains("<<<<<<<"));
    assert_eq!(
        open(&repo).shelf_list(&CancellationToken::new()).unwrap(),
        [entry]
    );
}

#[test]
fn a_partial_restore_keeps_the_entry() {
    let (_dir, repo) = fixture();
    let entry = shelve(&repo, &["both.txt", "notes.txt"], false);
    let outcome = open(&repo)
        .shelf_restore(&entry.id, Some(&[PathBuf::from("notes.txt")]), false)
        .unwrap();
    assert!(outcome.entry_kept);
    assert_eq!(read(&repo, "notes.txt"), "untracked\n");
    assert_eq!(read(&repo, "both.txt"), lines(5));

    // Keep entry leaves even a full restore on the shelf.
    fs::remove_file(repo.join("notes.txt")).unwrap();
    let outcome = open(&repo).shelf_restore(&entry.id, None, true).unwrap();
    assert!(outcome.entry_kept);

    open(&repo).shelf_delete(&entry.id).unwrap();
    assert!(
        open(&repo)
            .shelf_list(&CancellationToken::new())
            .unwrap()
            .is_empty()
    );
}

#[test]
fn damaged_and_hostile_entries_are_skipped() {
    let (_dir, repo) = fixture();
    let entry = shelve(&repo, &["notes.txt"], true);
    let shelf = repo
        .join(".git")
        .join(gitcomet_core::shelf::directory_name());
    let hostile = shelf.join("shelf-1-1");
    fs::create_dir_all(&hostile).unwrap();
    fs::write(
        hostile.join("meta.txt"),
        format!("shelf-1-1\n1\nmain\n{}\nevil\n", head(&repo).0),
    )
    .unwrap();
    fs::write(hostile.join("files.txt"), "M\0file-0.patch\0../outside\0\0").unwrap();
    fs::create_dir_all(shelf.join("not-a-shelf")).unwrap();
    fs::create_dir_all(shelf.join("shelf-2-2")).unwrap();

    let listed = open(&repo).shelf_list(&CancellationToken::new()).unwrap();
    assert_eq!(listed, [entry]);
    assert!(ShelfId::parse("../x").is_none());
}

#[test]
fn shelving_refuses_what_it_cannot_save_safely() {
    let dir = tempfile::tempdir().unwrap();
    let repo = dir.path().join("repo");
    init_repo(&repo);
    fs::write(repo.join("a.txt"), "one\n").unwrap();
    let unborn = open(&repo).shelf_create(
        &ShelfRequest {
            name: "x".into(),
            paths: vec![PathBuf::from("a.txt")],
            keep_local: false,
            expected_head: CommitId("0".repeat(40).into()),
        },
        &CancellationToken::new(),
    );
    assert!(
        unborn.unwrap_err().to_string().contains("first commit"),
        "nothing to diff against before the first commit"
    );

    fs::write(repo.join(".gitattributes"), "*.big filter=lfs\n").unwrap();
    commit_all(&repo, "base");
    let stale = ShelfRequest {
        expected_head: CommitId("1".repeat(40).into()),
        ..request(&repo, "x", &["a.txt"], false)
    };
    fs::write(repo.join("a.txt"), "two\n").unwrap();
    let moved = open(&repo).shelf_create(&stale, &CancellationToken::new());
    assert!(moved.unwrap_err().to_string().contains("HEAD moved"));

    fs::write(repo.join("model.big"), "pointer\n").unwrap();
    let filtered = open(&repo).shelf_create(
        &request(&repo, "x", &["model.big"], false),
        &CancellationToken::new(),
    );
    assert!(filtered.unwrap_err().to_string().contains("filter"));
    assert!(repo.join("model.big").exists(), "a refusal touches nothing");
    assert_eq!(read(&repo, "a.txt"), "two\n");
}

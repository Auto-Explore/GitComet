use super::{commit_all, init, open};
use crate::git_cli::{git_stdout, run_git};
use gitcomet_core::domain::{DiffArea, DiffTarget, FileStatusKind};
use gitcomet_core::services::{CancellationToken, GitRepository, Result};
use std::fs;
use std::path::Path;

fn compare(
    repo: &dyn GitRepository,
    target: &DiffTarget,
    kind: FileStatusKind,
) -> Result<(Vec<u8>, Vec<u8>)> {
    let dir = tempfile::tempdir()?;
    let files = repo.write_external_diff(target, kind, dir.path(), &CancellationToken::new())?;
    Ok((fs::read(files.old)?, fs::read(files.new)?))
}

#[test]
fn an_unavailable_working_file_is_distinct_from_a_deletion() {
    let dir = tempfile::tempdir().unwrap();
    let root = dir.path();
    init(root);
    fs::write(root.join("file"), b"index").unwrap();
    run_git(root, &["add", "file"]);
    fs::remove_file(root.join("file")).unwrap();
    let repo = open(root);
    let target = DiffTarget::working_tree("file".into(), DiffArea::Unstaged);
    assert!(compare(&*repo, &target, FileStatusKind::Modified).is_err());
    fs::write(root.join("file"), b"replacement").unwrap();
    let (old, new) = compare(&*repo, &target, FileStatusKind::Deleted).unwrap();
    assert_eq!(old, b"index");
    assert!(new.is_empty());
}

#[test]
fn a_target_from_another_checkout_is_rejected() {
    let dir = tempfile::tempdir().unwrap();
    let root = dir.path();
    init(root);
    fs::write(root.join("file"), b"only here").unwrap();
    let target =
        DiffTarget::working_tree("file".into(), DiffArea::Unstaged).in_worktree(root.join("other"));
    assert!(compare(&*open(root), &target, FileStatusKind::Untracked).is_err());
}

#[cfg(unix)]
#[test]
fn deleted_paths_never_read_through_a_replaced_parent() {
    let dir = tempfile::tempdir().unwrap();
    let root = dir.path().join("repo");
    init(&root);
    fs::create_dir(root.join("doc")).unwrap();
    fs::write(root.join("doc/file"), "tracked").unwrap();
    let base = commit_all(&root, "tracked file");
    fs::remove_dir_all(root.join("doc")).unwrap();
    fs::write(dir.path().join("file"), "outside").unwrap();
    std::os::unix::fs::symlink("..", root.join("doc")).unwrap();
    let repo = open(&root);
    for target in [
        DiffTarget::working_tree("doc/file".into(), DiffArea::Unstaged),
        DiffTarget::commit_range(base, None, Some("doc/file".into())),
    ] {
        let (old, new) = compare(&*repo, &target, FileStatusKind::Deleted).unwrap();
        assert_eq!(old, b"tracked");
        assert!(new.is_empty());
        assert!(compare(&*repo, &target, FileStatusKind::Modified).is_err());
    }
    let link = DiffTarget::working_tree("doc".into(), DiffArea::Unstaged);
    let (old, new) = compare(&*repo, &link, FileStatusKind::Untracked).unwrap();
    assert!(old.is_empty());
    assert_eq!(new, b"..");
}

#[test]
fn a_missing_blob_does_not_make_a_modification_an_addition_or_deletion() {
    for missing in ["HEAD^:file", "HEAD:file"] {
        let dir = tempfile::tempdir().unwrap();
        let root = dir.path();
        init(root);
        fs::write(root.join("file"), "old").unwrap();
        commit_all(root, "first");
        fs::write(root.join("file"), "new").unwrap();
        let target = DiffTarget::commit(commit_all(root, "edit"), "file".into());
        let id = git_stdout(root, &["rev-parse", missing]);
        fs::remove_file(root.join(".git/objects").join(&id[..2]).join(&id[2..])).unwrap();
        let error = compare(&*open(root), &target, FileStatusKind::Modified).unwrap_err();
        assert!(error.to_string().contains("unavailable"), "{error}");
    }
}

#[test]
fn stored_sides_use_checkout_line_endings() {
    let dir = tempfile::tempdir().unwrap();
    let root = dir.path();
    init(root);
    run_git(root, &["config", "core.autocrlf", "true"]);
    fs::write(root.join("file.txt"), "common\r\nbefore\r\n").unwrap();
    commit_all(root, "first");
    fs::write(root.join("file.txt"), "common\r\nafter\r\n").unwrap();
    let target = DiffTarget::working_tree("file.txt".into(), DiffArea::Unstaged);
    let (old, new) = compare(&*open(root), &target, FileStatusKind::Modified).unwrap();
    assert_eq!(old, b"common\r\nbefore\r\n");
    assert_eq!(new, b"common\r\nafter\r\n");
}

#[cfg(unix)]
#[test]
fn stored_sides_use_smudge_without_textconv_or_a_raw_fallback() {
    let dir = tempfile::tempdir().unwrap();
    let root = dir.path();
    init(root);
    fs::write(
        root.join(".gitattributes"),
        "*.dat filter=wrap diff=summary\n",
    )
    .unwrap();
    run_git(
        root,
        &["config", "filter.wrap.clean", "sed 's/^plain/stored/'"],
    );
    run_git(
        root,
        &["config", "filter.wrap.smudge", "sed 's/^stored/plain/'"],
    );
    run_git(root, &["config", "diff.summary.textconv", "wc -c"]);
    fs::write(root.join("x.dat"), "plain one\n").unwrap();
    commit_all(root, "first");
    fs::write(root.join("x.dat"), "plain two\n").unwrap();
    let repo = open(root);
    let target = DiffTarget::working_tree("x.dat".into(), DiffArea::Unstaged);
    let (old, new) = compare(&*repo, &target, FileStatusKind::Modified).unwrap();
    assert_eq!(old, b"plain one\n");
    assert_eq!(new, b"plain two\n");
    run_git(root, &["config", "filter.wrap.smudge", "false"]);
    assert!(compare(&*repo, &target, FileStatusKind::Modified).is_err());
}

#[test]
fn staged_rename_can_replace_a_file_with_a_directory_or_the_reverse() {
    let dir = tempfile::tempdir().unwrap();
    let root = dir.path();
    init(root);
    fs::write(root.join("doc"), "tracked").unwrap();
    for (old, new) in [("doc", "doc/index.txt"), ("doc/index.txt", "doc")] {
        commit_all(root, "before rename");
        fs::rename(root.join(old), root.join("moving")).unwrap();
        if new == "doc" {
            fs::remove_dir(root.join("doc")).unwrap();
        } else {
            fs::create_dir(root.join("doc")).unwrap();
        }
        fs::rename(root.join("moving"), root.join(new)).unwrap();
        run_git(root, &["add", "-A"]);
        let repo = open(root);
        let status = repo.status(&CancellationToken::new()).unwrap();
        let entry = status
            .staged
            .iter()
            .find(|row| row.path == Path::new(new))
            .unwrap();
        assert_eq!(entry.kind, FileStatusKind::Renamed);
        let target = DiffTarget::working_tree(entry.path.clone(), DiffArea::Staged);
        let (before, after) = compare(&*repo, &target, entry.kind).unwrap();
        assert_eq!(before, b"tracked");
        assert_eq!(after, b"tracked");
    }
}

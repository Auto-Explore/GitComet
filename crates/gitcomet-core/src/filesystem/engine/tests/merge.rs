use super::super::{SavePolicy, rename_exclusive};
use super::{
    Arc, DiskVersion, Filesystem, Operation, Path, Request, Write, canonical_path, fs, io, success,
};
use crate::filesystem::MergeOutput;

fn resolve(
    service: &mut Filesystem,
    root: &Path,
    expected: Option<DiskVersion>,
    output: MergeOutput,
) -> crate::filesystem::OperationResult {
    let path = root.join("nested/a.txt");
    service.execute_checked(
        Request::new(Operation::ResolveConflict {
            path: path.clone(),
            worktree: root.to_owned(),
            expected,
            output,
        }),
        |paths| {
            assert_eq!(paths, &[path]);
            Ok(())
        },
        |_| {},
    )
}

fn write() -> MergeOutput {
    MergeOutput::Write(Arc::from(&b"\xef\xbb\xbfresolved\r\n"[..]))
}

#[test]
fn loaded_version_uses_the_supplied_bytes_and_rejects_non_files() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("merged");
    assert_eq!(
        crate::filesystem::read_worktree_file_if_present(dir.path(), Path::new("merged")).unwrap(),
        None
    );
    fs::write(&path, b"before").unwrap();
    let bytes = crate::filesystem::read_worktree_file_if_present(dir.path(), Path::new("merged"))
        .unwrap()
        .unwrap();
    let expected = DiskVersion::read(&path).unwrap();
    fs::write(&path, b"after!").unwrap();
    assert_eq!(
        DiskVersion::from_loaded_bytes(&path, &bytes).unwrap(),
        expected
    );
    assert_ne!(DiskVersion::read(&path).unwrap(), expected);
    fs::create_dir(dir.path().join("folder")).unwrap();
    assert!(
        crate::filesystem::read_worktree_file_if_present(dir.path(), Path::new("folder")).is_err()
    );
    assert!(DiskVersion::from_loaded_bytes(dir.path(), b"").is_err());
}

#[test]
fn merge_creates_missing_parents_but_never_overwrites_a_new_or_changed_file() {
    let directory = tempfile::tempdir().unwrap();
    let root = canonical_path(directory.path()).unwrap();
    let path = root.join("nested/a.txt");
    let sibling = root.join("a.txt");
    fs::write(&sibling, b"other conflict").unwrap();
    let mut service = Filesystem::default();
    let result = resolve(&mut service, &root, None, write());
    success(&result);
    assert_eq!(fs::read(&path).unwrap(), b"\xef\xbb\xbfresolved\r\n");
    #[cfg(unix)]
    assert_eq!(
        fs::metadata(&path).unwrap().permissions(),
        fs::metadata(&sibling).unwrap().permissions()
    );
    let version = DiskVersion::read(&path).unwrap();
    assert_eq!(result.saved_version.as_ref(), Some(&version));
    fs::write(&path, b"newer contents").unwrap();
    for baseline in [None, Some(version)] {
        for output in [write(), MergeOutput::Delete] {
            assert!(!resolve(&mut service, &root, baseline.clone(), output).succeeded());
            assert_eq!(fs::read(&path).unwrap(), b"newer contents");
        }
    }
    let version = DiskVersion::read(&path).unwrap();
    success(&resolve(
        &mut service,
        &root,
        Some(version),
        MergeOutput::Delete,
    ));
    assert!(!path.exists());
    success(&resolve(&mut service, &root, None, MergeOutput::Delete));
    assert_eq!(fs::read(&sibling).unwrap(), b"other conflict");
}

#[test]
fn accepting_deletion_succeeds_if_another_process_already_removed_the_conflict() {
    let directory = tempfile::tempdir().unwrap();
    let root = canonical_path(directory.path()).unwrap();
    let path = root.join("nested/a.txt");
    fs::create_dir(root.join("nested")).unwrap();
    fs::write(&path, "original").unwrap();
    let version = DiskVersion::read(&path).unwrap();
    fs::remove_file(&path).unwrap();
    let mut service = Filesystem::default();
    let result = resolve(&mut service, &root, Some(version), MergeOutput::Delete);
    success(&result);
    assert!(result.changes.is_empty());
    assert!(!path.exists());
}

#[test]
fn merge_replaces_one_directory_entry_and_preserves_its_permissions() {
    let directory = tempfile::tempdir().unwrap();
    let root = canonical_path(directory.path()).unwrap();
    let path = root.join("nested/a.txt");
    fs::create_dir(root.join("nested")).unwrap();
    fs::write(&path, b"before").unwrap();
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        fs::set_permissions(&path, fs::Permissions::from_mode(0o751)).unwrap();
    }
    let permissions = fs::metadata(&path).unwrap().permissions();
    fs::hard_link(&path, root.join("a.txt")).unwrap();
    let version = DiskVersion::read(&path).unwrap();
    let mut service = Filesystem::default();
    success(&resolve(&mut service, &root, Some(version), write()));
    assert_eq!(fs::metadata(&path).unwrap().permissions(), permissions);
    assert_eq!(fs::read(&path).unwrap(), b"\xef\xbb\xbfresolved\r\n");
    assert_eq!(fs::read(root.join("a.txt")).unwrap(), b"before");
}

#[cfg(unix)]
#[test]
fn merge_rejects_a_worktree_redirected_through_an_ancestor() {
    let temp = tempfile::tempdir().unwrap();
    let parent = canonical_path(temp.path()).unwrap();
    let root = parent.join("projects/repo");
    let replacement = parent.join("replacement/repo");
    fs::create_dir_all(&root).unwrap();
    fs::create_dir_all(&replacement).unwrap();
    fs::rename(parent.join("projects"), parent.join("retired")).unwrap();
    std::os::unix::fs::symlink("replacement", parent.join("projects")).unwrap();
    let result = Filesystem::default().execute_checked(
        Request::new(Operation::ResolveConflict {
            path: root.join("merged"),
            worktree: root,
            output: write(),
            expected: None,
        }),
        |_| Ok(()),
        |_| {},
    );
    assert!(!result.succeeded());
    assert!(!replacement.join("merged").exists());
}

#[cfg(unix)]
#[test]
fn merge_refuses_a_replaced_parent_even_if_the_file_identity_matches() {
    let directory = tempfile::tempdir().unwrap();
    let root = canonical_path(directory.path()).unwrap();
    let path = root.join("nested/a.txt");
    fs::create_dir(root.join("other")).unwrap();
    let outside = root.join("other/a.txt");
    fs::write(&outside, b"preserve").unwrap();
    std::os::unix::fs::symlink("other", root.join("nested")).unwrap();
    let version = DiskVersion::read(&path).unwrap();
    let mut service = Filesystem::default();
    for output in [write(), MergeOutput::Delete] {
        assert!(!resolve(&mut service, &root, Some(version.clone()), output).succeeded());
        assert_eq!(fs::read(&outside).unwrap(), b"preserve");
    }
}

#[test]
fn a_partial_staging_write_or_failed_install_preserves_the_original() {
    let directory = tempfile::tempdir().unwrap();
    let path = directory.path().join("file");
    let original = vec![b'x'; 8192];
    fs::write(&path, &original).unwrap();
    let version = DiskVersion::read(&path).unwrap();
    for partial in [true, false] {
        let mut service = Filesystem::default();
        let error = service
            .save_file_with(
                &path,
                None,
                Some(&version),
                SavePolicy::Merge,
                |file| {
                    file.write_all(&[b'y'; 4096])?;
                    if partial {
                        return Err(io::Error::other("partial write"));
                    }
                    Ok(())
                },
                |_, _| Err(io::Error::other("installation failed")),
            )
            .unwrap_err();
        assert_eq!(
            error.to_string(),
            if partial {
                "partial write"
            } else {
                "installation failed"
            }
        );
        assert_eq!(fs::read(&path).unwrap(), original);
        assert_eq!(DiskVersion::read(&path).unwrap(), version);
        assert_eq!(service.revision(), 0);
    }
}

/// Another program creates the file after it was read as missing: before the
/// save starts, or after the save has checked that it is still missing.
#[test]
fn saving_a_missing_file_keeps_one_that_was_created_meanwhile() {
    for during_the_save in [false, true] {
        let directory = tempfile::tempdir().unwrap();
        let root = canonical_path(directory.path()).unwrap();
        let path = root.join(".gitattributes");
        let mut service = Filesystem::default();
        if !during_the_save {
            fs::write(&path, b"theirs").unwrap();
        }
        service
            .save_file_with(
                &path,
                Some(&root),
                None,
                SavePolicy::editor(false),
                |file| {
                    file.write_all(b"mine")?;
                    fs::write(&path, b"theirs")
                },
                rename_exclusive,
            )
            .unwrap_err();
        assert_eq!(fs::read(&path).unwrap(), b"theirs");
        assert_eq!(
            fs::read_dir(&root).unwrap().count(),
            1,
            "nothing of the refused save stays behind"
        );
        assert_eq!(service.revision(), 0);
    }
}

#[test]
fn a_failed_restore_preserves_both_files_and_names_the_recovery_directory() {
    let directory = tempfile::tempdir().unwrap();
    let backups = canonical_path(directory.path()).unwrap().join("backups");
    fs::create_dir(&backups).unwrap();
    let path = directory.path().join("file");
    fs::write(&path, b"original").unwrap();
    let version = DiskVersion::read(&path).unwrap();
    let mut service = Filesystem::with_storage_candidates(vec![backups.clone()]);
    let error = service
        .save_file_with(
            &path,
            None,
            Some(&version),
            SavePolicy::Merge,
            |file| file.write_all(b"mine"),
            |_, target| {
                fs::write(target, b"external")?;
                Err(io::Error::other("installation failed"))
            },
        )
        .unwrap_err()
        .to_string();
    assert_eq!(fs::read(&path).unwrap(), b"external");
    let recovery = error
        .split_once("retained at ")
        .unwrap()
        .1
        .split_once(" (restore:")
        .unwrap()
        .0;
    let recovery = Path::new(recovery);
    assert!(recovery.starts_with(&backups), "{recovery:?}");
    assert_eq!(fs::read(recovery.join("item")).unwrap(), b"original");
    assert!(recovery.join("recovery.log").is_file());
}

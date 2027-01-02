use super::*;
use crate::test_support::{git_success, init_test_repo, open_repo};

#[test]
fn revision_entries_share_path_lookup_and_only_blob_metadata_requires_a_header() {
    use crate::test_support::{git_stdout, open_gix};
    let temp = tempfile::tempdir().unwrap();
    let root = temp.path();
    init_test_repo(root);
    std::fs::create_dir(root.join("dir")).unwrap();
    let path = Path::new("dir/file");
    let bytes = b"example\n";
    std::fs::write(root.join(path), bytes).unwrap();
    git_success(root, &["add", "."]);
    git_success(root, &["commit", "-m", "example"]);
    let repo = open_gix(root);
    let resolve =
        |revision, path: &Path| gix_revision_path_blob_object_id_optional(&repo, revision, path);
    let metadata =
        |revision, path: &Path| gix_revision_path_blob_entry_optional(&repo, revision, path);
    for (revision, path) in [("missing-branch", path), ("HEAD", Path::new("missing"))] {
        assert!(resolve(revision, path).unwrap().is_none());
        assert!(metadata(revision, path).unwrap().is_none());
    }
    let dir = Path::new("dir");
    let tree = resolve("HEAD", dir).unwrap().unwrap();
    assert!(metadata("HEAD", dir).unwrap().is_none());
    let id = resolve("HEAD", path).unwrap().unwrap();
    let entry = metadata("HEAD", path).unwrap().unwrap();
    assert_eq!(
        id.to_string(),
        git_stdout(root, &["rev-parse", "HEAD:dir/file"])
    );
    assert_eq!(
        entry.tree_id.to_string(),
        git_stdout(root, &["rev-parse", "HEAD^{tree}"])
    );
    assert_eq!(entry.object_id, id);
    assert_eq!(entry.header.size(), bytes.len() as u64);
    assert!(entry.mode.is_blob());
    assert!(id.to_string().starts_with(&entry.short_id));
    let remove_loose_object = |id: gix::ObjectId| {
        let hex = id.to_string();
        let file = root.join(".git/objects").join(&hex[..2]).join(&hex[2..]);
        std::fs::remove_file(file).unwrap();
    };
    remove_loose_object(id);
    assert_eq!(resolve("HEAD", path).unwrap(), Some(id));
    assert!(metadata("HEAD", path).unwrap().is_none());
    remove_loose_object(tree);
    let fresh = open_gix(root);
    assert!(gix_revision_path_blob_object_id_optional(&fresh, "HEAD", path).is_err());
    assert!(gix_revision_path_blob_entry_optional(&fresh, "HEAD", path).is_err());
}

#[test]
fn staged_rename_uses_the_original_path_in_patch_text_image_and_blame_views() {
    use gitcomet_core::domain::FileStatusKind;
    use gitcomet_core::services::GitRepository;
    let temp = tempfile::tempdir().unwrap();
    let root = temp.path();
    init_test_repo(root);
    let original = "a\nb\nc\nd\ne\nf\ng\nh\ni\nj\n";
    let pixel = b"\x89PNG\r\n\x1a\n\0test";
    std::fs::write(root.join("old.txt"), original).unwrap();
    std::fs::write(root.join("old.png"), pixel).unwrap();
    git_success(root, &["add", "."]);
    git_success(root, &["commit", "-m", "originals"]);
    git_success(root, &["mv", "old.txt", "new.txt"]);
    git_success(root, &["mv", "old.png", "new.png"]);
    std::fs::write(root.join("new.txt"), format!("{original}k\n")).unwrap();
    git_success(root, &["add", "new.txt"]);
    let token = CancellationToken::new();
    let repo = open_repo(root);
    let status = repo.status(&token).unwrap();
    assert_eq!(status.staged.len(), 2);
    assert!(
        status
            .staged
            .iter()
            .all(|entry| entry.kind == FileStatusKind::Renamed)
    );
    let target = DiffTarget::working_tree("new.txt".into(), DiffArea::Staged);
    let patch = repo.diff_unified(&target).unwrap();
    assert!(patch.contains("rename from old.txt"), "{patch}");
    assert!(patch.contains("+k\n") && !patch.contains("+a\n"), "{patch}");
    let file = repo.diff_file_text(&target, None, &token).unwrap().unwrap();
    assert!(file.old_source.is_some() && file.new_source.is_some());
    let image = repo
        .diff_file_image(
            &DiffTarget::working_tree("new.png".into(), DiffArea::Staged),
            &token,
        )
        .unwrap()
        .unwrap();
    assert_eq!(image.old.as_deref(), Some(pixel.as_slice()));
    assert_eq!(image.old, image.new);

    std::fs::write(root.join("new.txt"), format!("{original}k\nl\n")).unwrap();
    for (area, count) in [(DiffArea::Staged, 11), (DiffArea::Unstaged, 12)] {
        let blame = repo
            .blame_worktree_file(Path::new("new.txt"), area)
            .unwrap();
        assert_eq!(blame.len(), count);
        for line in &blame[..10] {
            assert_eq!(line.summary.as_ref(), "originals");
            assert_eq!(line.source_path.as_deref(), Some(Path::new("old.txt")));
        }
        for line in &blame[10..] {
            assert!(gitcomet_core::domain::is_uncommitted_commit_id(
                &line.commit_id
            ));
            assert_eq!(line.prior_commit.as_ref(), Some(&blame[0].commit_id));
            assert_eq!(line.source_path.as_deref(), Some(Path::new("old.txt")));
        }
    }

    git_success(root, &["reset", "--quiet", "HEAD", "--", "old.txt"]);
    let addition = repo.diff_unified(&target).unwrap();
    assert!(addition.contains("new file mode"), "{addition}");
    assert!(
        repo.diff_file_text(&target, None, &token)
            .unwrap()
            .unwrap()
            .old_source
            .is_none()
    );
}

#[test]
fn staged_rename_excludes_neighbouring_renames_when_files_become_directories() {
    use gitcomet_core::services::GitRepository;
    let temp = tempfile::tempdir().unwrap();
    let root = temp.path();
    init_test_repo(root);
    std::fs::write(root.join("file name"), "a\nb\nc\nd\n").unwrap();
    std::fs::create_dir(root.join("destination")).unwrap();
    std::fs::write(root.join("destination/sibling"), "unrelated\n").unwrap();
    git_success(root, &["add", "."]);
    git_success(root, &["commit", "-m", "originals"]);
    std::fs::remove_file(root.join("destination/sibling")).unwrap();
    std::fs::remove_dir(root.join("destination")).unwrap();
    std::fs::remove_file(root.join("file name")).unwrap();
    std::fs::create_dir(root.join("file name")).unwrap();
    std::fs::write(root.join("file name/sibling"), "unrelated\n").unwrap();
    std::fs::write(root.join("destination"), "a\nb\nc\nd\ne\n").unwrap();
    git_success(root, &["add", "-A"]);
    let repo = open_repo(root);
    let token = CancellationToken::new();
    for path in ["destination", "file name/sibling"] {
        let target = DiffTarget::working_tree(path.into(), DiffArea::Staged);
        let patch = repo.diff_unified(&target).unwrap();
        assert_eq!(patch.matches("diff --git ").count(), 1, "{patch}");
        assert!(patch.contains(&format!("rename to {path}\n")), "{patch}");
        let parsed = repo.diff_parsed(&target, None, &token).unwrap();
        assert_eq!(parsed, Diff::from_unified(target, &patch));
    }
}

#[test]
fn unstaged_patches_match_individual_git_diffs_in_request_order() {
    use gitcomet_core::services::GitRepository;
    let temp = tempfile::tempdir().unwrap();
    let root = temp.path();
    init_test_repo(root);
    for name in ["a.txt", "a[1].txt", "δ test", "binary", "gone", "unchanged"] {
        std::fs::write(root.join(name), "one\ntwo\nthree\n").unwrap();
    }
    git_success(root, &["add", "."]);
    git_success(root, &["commit", "-m", "initial"]);
    std::fs::remove_file(root.join("gone")).unwrap();
    std::fs::write(root.join("a.txt"), "diff --git a/gone b/gone\ntwo\nthree\n").unwrap();
    std::fs::write(root.join("a[1].txt"), "one\ntwo\nnew").unwrap();
    std::fs::write(root.join("δ test"), "one\ntwo\nnew\n").unwrap();
    std::fs::write(root.join("binary"), b"\0\x01").unwrap();
    std::fs::write(root.join("untracked"), "new").unwrap();
    let paths = [
        "gone",
        "a[1].txt",
        "unchanged",
        "binary",
        "δ test",
        "untracked",
        "a.txt",
    ]
    .map(Path::new);
    let repo = open_repo(root);
    let token = CancellationToken::new();
    let index = root.join(".git/index");
    let before = std::fs::read(&index).unwrap();
    let batch = repo.unstaged_patches(&paths, &token).expect("one Git call");
    let individual = paths
        .iter()
        .map(|path| {
            repo.diff_parsed(
                &DiffTarget::working_tree(path.to_path_buf(), DiffArea::Unstaged),
                None,
                &token,
            )
            .unwrap()
        })
        .collect::<Vec<_>>();
    assert_eq!(batch, individual);
    assert_eq!(std::fs::read(index).unwrap(), before);
    assert!(
        repo.unstaged_patches(&[paths[1], paths[1]], &token)
            .is_none()
    );
    std::fs::create_dir(root.join("nested")).unwrap();
    std::fs::write(
        root.join("nested/.gitattributes"),
        "*.txt encoding=windows-1252\n",
    )
    .unwrap();
    let encoded = Path::new("nested/data.txt");
    assert!(
        repo.unstaged_patches(&[paths[1], encoded], &token)
            .is_none()
    );
    assert!(repo.unstaged_patches(&paths, &token).is_some());
    token.cancel();
    assert!(repo.unstaged_patches(&paths, &token).is_none());
}

#[test]
fn chunked_reads_retry_interruptions_and_remain_cancellable() {
    struct InterruptedReader {
        interruptions: usize,
        cancellation: Option<CancellationToken>,
        bytes: &'static [u8],
    }
    impl Read for InterruptedReader {
        fn read(&mut self, buffer: &mut [u8]) -> std::io::Result<usize> {
            if self.interruptions > 0 {
                self.interruptions -= 1;
                if let Some(token) = &self.cancellation {
                    token.cancel();
                }
                return Err(std::io::ErrorKind::Interrupted.into());
            }
            self.bytes.read(buffer)
        }
    }
    let mut reader = InterruptedReader {
        interruptions: 3,
        cancellation: None,
        bytes: b"complete contents",
    };
    let mut output = Vec::new();
    copy_and_hash(
        &mut reader,
        &mut output,
        &mut FxHasher::default(),
        &CancellationToken::new(),
    )
    .unwrap();
    assert_eq!(output, b"complete contents");

    let token = CancellationToken::new();
    let mut reader = InterruptedReader {
        interruptions: 3,
        cancellation: Some(token.clone()),
        bytes: b"never read",
    };
    let error = read_chunk_cancellable(&mut reader, &mut [0; 32], &token).unwrap_err();
    assert!(matches!(error.kind(), ErrorKind::Cancelled));
    assert_eq!(
        reader.interruptions, 2,
        "cancellation is checked between retries"
    );
}

#[cfg(windows)]
#[test]
fn windows_memo_checks_allow_in_place_saves_and_replacements() {
    let tmp = tempfile::tempdir().unwrap();
    let path = tmp.path().join("identity.txt");
    std::fs::write(&path, b"before").unwrap();
    let _clock = super::super::RacyClockSkew::set(std::time::Duration::from_secs(30));
    // Kept alive across the edits: a lookup holding a handle would block them.
    let _stamp = DiskFileStamp::read_for_verification_memo(&path);
    let mut writer = std::fs::OpenOptions::new()
        .write(true)
        .open(&path)
        .expect("memo lookup must allow in-place editor saves");
    writer.write_all(b"edited").unwrap();
    drop(writer);
    let replacement = tmp.path().join("replacement.txt");
    std::fs::write(&replacement, b"replacement").unwrap();
    std::fs::rename(&replacement, &path).expect("memo lookup must allow atomic saves");
    std::fs::remove_file(&path).expect("memo lookup must allow deletion");
}

#[cfg(windows)]
#[test]
fn windows_preview_verification_rechecks_same_length_edit_with_open_writer() {
    let tmp = tempfile::tempdir().unwrap();
    init_test_repo(tmp.path());
    let blob_id = stage_blob(tmp.path(), "asset.bin", b"real blob bytes");
    let repo = open_repo(tmp.path());
    let cache = repo
        .cached_preview_blob_file_path(blob_id, Path::new("asset.bin"))
        .unwrap()
        .unwrap();
    let _clock = super::super::RacyClockSkew::set(std::time::Duration::from_secs(30));
    let handle = repo.repo();
    let token = CancellationToken::new();
    assert!(repo.cached_preview_blob_matches(&handle, &cache, blob_id, &token));
    assert!(
        repo.preview_blob_verified.lock().unwrap().is_empty(),
        "Windows must verify preview contents even outside the timestamp race window"
    );
    let modified = std::fs::metadata(&cache).unwrap().modified().unwrap();
    let mut writer = std::fs::OpenOptions::new()
        .write(true)
        .open(&cache)
        .unwrap();
    assert!(repo.cached_preview_blob_matches(&handle, &cache, blob_id, &token));
    writer.write_all(b"fake blob bytes").unwrap();
    writer.set_modified(modified).unwrap();
    // Keep the writer open: Windows can defer metadata updates until close.
    assert!(!repo.cached_preview_blob_matches(&handle, &cache, blob_id, &token));
}

#[cfg(unix)]
#[test]
fn blob_copy_rejects_partial_output_with_exit_code_one() {
    let mut command = Command::new("sh");
    command.args(["-c", "printf partial; exit 1"]);
    let error = copy_git_stdout_to_temp_file(command, "git cat-file", &CancellationToken::new())
        .expect_err("a failed cat-file must not produce a cache candidate");
    assert!(
        !matches!(error.kind(), ErrorKind::Cancelled),
        "unexpected error kind: {error:?}"
    );
}

#[test]
fn cancelled_copy_stops_between_chunks_without_publishing_partial_content() {
    struct CancelReader(CancellationToken, usize);
    impl Read for CancelReader {
        fn read(&mut self, bytes: &mut [u8]) -> std::io::Result<usize> {
            self.1 += 1;
            bytes.fill(b'x');
            self.0.cancel();
            Ok(bytes.len())
        }
    }
    let token = CancellationToken::new();
    let mut reader = CancelReader(token.clone(), 0);
    let mut output = Vec::new();
    let error =
        copy_and_hash(&mut reader, &mut output, &mut FxHasher::default(), &token).unwrap_err();
    assert!(matches!(error.kind(), ErrorKind::Cancelled));
    assert_eq!(reader.1, 1);
    assert!(output.is_empty());
}

#[test]
fn cancelled_preview_blob_write_stops_between_chunks() {
    struct CancelWriter(CancellationToken, usize);
    impl Write for CancelWriter {
        fn write(&mut self, bytes: &[u8]) -> std::io::Result<usize> {
            self.1 += bytes.len();
            self.0.cancel();
            Ok(bytes.len())
        }

        fn flush(&mut self) -> std::io::Result<()> {
            Ok(())
        }
    }

    let token = CancellationToken::new();
    let mut writer = CancelWriter(token.clone(), 0);
    let bytes = vec![b'x'; 128 * 1024];
    let error = write_buffer_cancellable(&mut writer, &bytes, &token).unwrap_err();
    assert!(matches!(error.kind(), ErrorKind::Cancelled));
    assert!(writer.1 > 0 && writer.1 < bytes.len());
}

use gitcomet_core::domain::{CommitId, DiffArea, DiffTarget};
use gitcomet_core::error::ErrorKind;

#[test]
fn attributes_reuse_the_index_snapshot_but_read_the_worktree_and_replacement_index() {
    use gitcomet_core::text_format::LineEnding;
    use std::sync::Arc;
    let temp = tempfile::tempdir().unwrap();
    let root = temp.path();
    init_test_repo(root);
    crate::test_support::write_file(root, "dir/.gitattributes", "*.txt eol=lf\n");
    crate::test_support::write_file(root, "dir/sample.txt", "hello\n");
    crate::test_support::write_file(root, "dir/other.gitattributes", "ignored\n");
    git_success(root, &["add", "dir"]);
    let handle = open_repo(root);
    let repo = handle.repo();
    let projected = || {
        handle
            .attribute_index
            .entries(&repo.index().unwrap(), None)
            .unwrap()
    };
    let first = projected();
    assert_eq!(first.entries().len(), 1);
    let path = Path::new("dir/sample.txt");
    let ending = || handle.text_attributes_impl(path).unwrap().eol;
    assert_eq!(ending(), Some(LineEnding::Lf));
    crate::test_support::write_file(root, "dir/.gitattributes", "*.txt eol=crlf\n");
    assert_eq!(ending(), Some(LineEnding::CrLf));
    assert!(Arc::ptr_eq(&first, &projected()));
    std::fs::remove_file(root.join("dir/.gitattributes")).unwrap();
    assert_eq!(ending(), Some(LineEnding::Lf));
    git_success(root, &["rm", "--cached", "dir/.gitattributes"]);
    assert!(projected().entries().is_empty());
    assert_eq!(ending(), None);
}

#[test]
fn attributes_fingerprint_keeps_lfs_and_drops_other_filter_drivers() {
    let temp = tempfile::tempdir().unwrap();
    let root = temp.path();
    init_test_repo(root);
    std::fs::write(
        root.join(".gitattributes"),
        "*.bin filter=lfs\n*.raw filter=other\n*.txt text\n",
    )
    .unwrap();
    git_success(root, &["config", "filter.lfs.clean", "one"]);
    let cache = Default::default();
    let repo = open_repo(root).repo();
    let lfs = worktree_attributes_fingerprint(&cache, &repo, Path::new("a.bin"));
    assert!(lfs.is_some(), "lfs output is a pure function of the bytes");
    assert!(worktree_attributes_fingerprint(&cache, &repo, Path::new("a.raw")).is_none());
    assert!(worktree_attributes_fingerprint(&cache, &repo, Path::new("a.txt")).is_some());
    assert_ne!(
        lfs,
        worktree_attributes_fingerprint(&cache, &repo, Path::new("a.txt"))
    );

    git_success(root, &["config", "filter.lfs.clean", "two"]);
    let repo = open_repo(root).repo();
    assert_ne!(
        worktree_attributes_fingerprint(&cache, &repo, Path::new("a.bin")),
        lfs,
        "a changed driver command must invalidate the memo"
    );
}

#[test]
fn unified_diff_previews_disable_external_diff_and_textconv() {
    let temp = tempfile::tempdir().unwrap();
    init_test_repo(temp.path());
    let repo = open_repo(temp.path());
    let commit = CommitId("0123456789012345678901234567890123456789".into());
    let path = PathBuf::from("file.txt");
    let targets = [
        DiffTarget::working_tree(path.clone(), DiffArea::Unstaged),
        DiffTarget::working_tree(path.clone(), DiffArea::Staged),
        DiffTarget::commit(commit.clone(), path.clone()),
        DiffTarget::commit_range(commit.clone(), None, Some(path.clone())),
        DiffTarget::commit_range(commit.clone(), Some(commit), Some(path)),
    ];
    for target in targets {
        let command = repo.build_unified_diff_command(&target);
        for flag in ["--no-ext-diff", "--no-textconv", "--submodule=short"] {
            assert!(
                command.get_args().any(|arg| arg == flag),
                "{target:?} preview omitted {flag}"
            );
        }
    }
}

#[test]
fn unified_submodule_preview_shows_the_pointer_update() {
    let temp = tempfile::tempdir().unwrap();
    let root = temp.path();
    init_test_repo(root);
    let child = root.join("module");
    std::fs::create_dir(&child).unwrap();
    init_test_repo(&child);
    crate::test_support::write_file(&child, "note.txt", "first\n");
    git_success(&child, &["add", "note.txt"]);
    git_success(&child, &["commit", "-qm", "first"]);
    git_success(root, &["add", "module"]);
    git_success(root, &["commit", "-qm", "submodule"]);
    crate::test_support::write_file(&child, "note.txt", "second\n");
    git_success(&child, &["add", "note.txt"]);
    git_success(&child, &["commit", "-qm", "second"]);
    git_success(root, &["config", "diff.submodule", "diff"]);

    let target = DiffTarget::working_tree(PathBuf::from("module"), DiffArea::Unstaged);
    let patch = open_repo(root).diff_unified_impl(&target).unwrap();
    assert!(patch.contains("-Subproject commit "), "{patch}");
    assert!(patch.contains("+Subproject commit "), "{patch}");
}

#[test]
fn worktree_diff_does_not_write_index() {
    let temp = tempfile::tempdir().unwrap();
    let root = temp.path();
    init_test_repo(root);
    let file = root.join("file.txt");
    std::fs::write(&file, "unchanged content\n").unwrap();
    git_success(root, &["add", "file.txt"]);
    git_success(root, &["commit", "-m", "Initial"]);
    git_success(root, &["config", "diff.autoRefreshIndex", "true"]);
    let index = root.join(".git/index");
    let before = std::fs::read(&index).unwrap();
    std::fs::OpenOptions::new()
        .write(true)
        .open(&file)
        .unwrap()
        .set_times(
            std::fs::FileTimes::new()
                .set_modified(std::time::SystemTime::now() - std::time::Duration::from_secs(120)),
        )
        .unwrap();
    let output = open_repo(root)
        .build_unified_diff_command(&DiffTarget::working_tree(
            "file.txt".into(),
            DiffArea::Unstaged,
        ))
        .output()
        .unwrap();
    assert!(output.status.success());
    assert!(output.stdout.is_empty());
    assert_eq!(
        std::fs::read(index).unwrap(),
        before,
        "read-only diff refreshed index stat metadata"
    );
}

/// A copied file's old side is its source, which `--find-renames` never
/// pairs: the patch printed the whole file as added while the text view
/// showed the edit against the source.
#[test]
fn commit_diff_pairs_a_copied_file_with_its_source() {
    let temp = tempfile::tempdir().unwrap();
    let root = temp.path();
    init_test_repo(root);
    let body: String = (1..=40).map(|n| format!("line {n}\n")).collect();
    std::fs::write(root.join("a.rs"), &body).unwrap();
    git_success(root, &["add", "a.rs"]);
    git_success(root, &["commit", "-m", "seed"]);
    std::fs::write(
        root.join("b.rs"),
        body.replace("line 20\n", "line twenty\n"),
    )
    .unwrap();
    git_success(root, &["add", "b.rs"]);
    git_success(root, &["commit", "-m", "copy"]);

    let repo = open_repo(root);
    let head = super::super::history::gix_head_id_or_none(&repo.repo())
        .unwrap()
        .unwrap();
    let target = DiffTarget::commit(CommitId(head.to_string().into()), "b.rs".into())
        .with_old_path(Some("a.rs".into()));
    let patch = repo.diff_unified_impl(&target).unwrap();
    assert!(patch.contains("copy from a.rs\n"), "{patch}");
    assert!(patch.contains("-line 20\n+line twenty\n"), "{patch}");
    assert!(!patch.contains("new file mode"), "{patch}");

    std::fs::write(
        root.join("a.rs"),
        body.replace("line 1\n", "source changed\n"),
    )
    .unwrap();
    std::fs::write(root.join("third copy.rs"), &body).unwrap();
    git_success(root, &["add", "a.rs", "third copy.rs"]);
    git_success(root, &["commit", "-m", "copy alongside another edit"]);
    let target = DiffTarget::commit(CommitId("HEAD".into()), "third copy.rs".into())
        .with_old_path(Some("a.rs".into()));
    let patch = repo.diff_unified_impl(&target).unwrap();
    assert!(patch.contains("copy to third copy.rs\n"), "{patch}");
    assert!(!patch.contains("source changed"), "{patch}");
}

#[test]
fn read_worktree_image_file_bytes_rejects_oversized_file_before_reading() {
    let tmp = tempfile::tempdir().expect("tempdir");
    let path = tmp.path().join("large.png");
    let file = std::fs::File::create(&path).expect("create sparse image");
    file.set_len(MAX_IMAGE_DIFF_SIDE_BYTES + 1)
        .expect("make sparse image oversized");

    let err = read_worktree_image_file_bytes_optional(tmp.path(), Path::new("large.png"))
        .expect_err("oversized image should fail");

    let ErrorKind::Backend(message) = err.kind() else {
        panic!("expected backend size-limit error, got {err:?}");
    };
    assert!(message.contains("image diff side"));
    assert!(message.contains("byte limit"));
}

#[cfg(unix)]
#[test]
fn worktree_diff_does_not_read_through_a_linked_directory() {
    let tmp = tempfile::tempdir().unwrap();
    let root = tmp.path();
    std::fs::create_dir(root.join("docs")).unwrap();
    std::fs::write(root.join("docs/example.png"), b"ordinary fixture bytes").unwrap();
    std::os::unix::fs::symlink("docs", root.join("alias")).unwrap();

    assert!(worktree_entry_optional(root, Path::new("docs/example.png")).is_some());
    assert!(worktree_entry_optional(root, Path::new("alias/example.png")).is_none());
    assert!(matches!(
        read_worktree_image_file_bytes_optional(root, Path::new("docs/example.png")),
        Ok(Some(bytes)) if bytes == b"ordinary fixture bytes"
    ));
    assert!(!matches!(
        read_worktree_image_file_bytes_optional(root, Path::new("alias/example.png")),
        Ok(Some(_))
    ));
}

#[cfg(unix)]
#[test]
fn a_file_whose_folder_became_a_link_diffs_as_deleted() {
    let tmp = tempfile::tempdir().unwrap();
    let root = tmp.path();
    init_test_repo(root);
    let path = Path::new("docs/note.txt");
    std::fs::create_dir(root.join("docs")).unwrap();
    stage_blob(root, "docs/note.txt", b"committed\n");
    git_success(root, &["commit", "-m", "note"]);
    stage_blob(root, "docs/note.txt", b"staged\n");
    let outside = tempfile::tempdir().unwrap();
    std::fs::write(outside.path().join("note.txt"), b"outside\n").unwrap();
    std::fs::remove_dir_all(root.join("docs")).unwrap();
    std::os::unix::fs::symlink(outside.path(), root.join("docs")).unwrap();

    let repo = open_repo(root);
    let sides = |area| {
        let target = DiffTarget::working_tree(path.into(), area);
        let text = repo.diff_file_text_impl(&target).unwrap().unwrap();
        [text.old_source, text.new_source]
            .map(|side| side.map(|side| std::fs::read_to_string(side.path).unwrap()))
    };
    assert_eq!(sides(DiffArea::Unstaged), [Some("staged\n".into()), None]);
    assert_eq!(
        sides(DiffArea::Staged),
        [Some("committed\n".into()), Some("staged\n".into())]
    );
    let new_side = repo
        .diff_preview_text_file_impl_cancellable(
            &DiffTarget::working_tree(path.into(), DiffArea::Unstaged),
            DiffPreviewTextSide::New,
            &CancellationToken::new(),
        )
        .unwrap();
    assert!(new_side.is_none());
}

#[test]
fn prefetch_checks_both_blob_sizes_before_extracting_either_side_and_skips_pointers() {
    let temp = tempfile::tempdir().unwrap();
    let root = temp.path();
    init_test_repo(root);
    std::fs::write(root.join("old.rs"), "oversized".repeat(100)).unwrap();
    git_success(root, &["add", "."]);
    git_success(root, &["commit", "-m", "old"]);
    std::fs::rename(root.join("old.rs"), root.join("new.rs")).unwrap();
    std::fs::write(root.join("new.rs"), "fn small() {}\n").unwrap();
    std::fs::write(
        root.join("asset"),
        format!(
            "version https://git-lfs.github.com/spec/v1\noid sha256:{}\nsize 100000000\n",
            "a".repeat(64)
        ),
    )
    .unwrap();
    git_success(root, &["add", "-A"]);
    git_success(root, &["commit", "-m", "new"]);
    let repo = open_repo(root);
    let target = |path: &str| DiffTarget::commit(CommitId("HEAD".into()), path.into());
    let renamed = target("new.rs").with_old_path(Some("old.rs".into()));
    let cancel = CancellationToken::new();
    assert!(
        repo.prefetch_file_text_impl(&renamed, 200, &cancel)
            .unwrap()
            .is_none()
    );
    for (rev, path) in [("HEAD^", "old.rs"), ("HEAD", "new.rs")] {
        let id = gix_revision_path_blob_object_id_optional(&repo.repo(), rev, Path::new(path))
            .unwrap()
            .unwrap();
        assert!(
            !preview_blob_cache_path(root, Path::new(path), &id)
                .unwrap()
                .exists()
        );
    }
    assert!(
        repo.prefetch_file_text_impl(&target("asset"), 200, &cancel)
            .unwrap()
            .is_none()
    );
    let text = repo
        .prefetch_file_text_impl(&renamed, 1000, &cancel)
        .unwrap()
        .unwrap();
    assert_eq!(
        text,
        repo.diff_file_text_decoded_impl(&renamed, None, &cancel)
            .unwrap()
            .unwrap()
    );
}

#[test]
fn read_worktree_image_file_bytes_allows_file_at_size_limit() {
    let tmp = tempfile::tempdir().expect("tempdir");
    let bytes = vec![7; MAX_IMAGE_DIFF_SIDE_BYTES as usize];
    std::fs::write(tmp.path().join("limit.png"), &bytes).expect("write image at limit");

    let loaded = read_worktree_image_file_bytes_optional(tmp.path(), Path::new("limit.png"))
        .expect("load image at limit")
        .expect("image at limit");

    assert_eq!(loaded, bytes);
}

#[test]
fn worktree_source_identity_changes_with_normalized_content_hash() {
    let workdir = Path::new("/tmp/repo");
    let path = Path::new("src/lib.rs");

    let first = worktree_source_identity(workdir, path, 0x11);
    let second = worktree_source_identity(workdir, path, 0x22);

    assert_ne!(first, second);
}

#[cfg(windows)]
#[test]
fn windows_worktree_verification_repairs_cache_and_observes_open_writer() {
    let tmp = tempfile::tempdir().unwrap();
    init_test_repo(tmp.path());
    let path = Path::new("memo.txt");
    stage_blob(tmp.path(), "memo.txt", b"correct content\n");
    let repo = open_repo(tmp.path());
    let _clock = super::super::RacyClockSkew::set(std::time::Duration::from_secs(30));
    let source = repo
        .cached_git_normalized_worktree_file_source(&repo.repo(), path)
        .unwrap()
        .unwrap();
    repo.cached_git_normalized_worktree_file_source(&repo.repo(), path)
        .unwrap();
    // Windows lets nobody write to a preview while a diff holds it.
    let saved = source.path.clone();
    drop(source);
    let modified = std::fs::metadata(&saved).unwrap().modified().unwrap();
    std::fs::write(&saved, b"altered content\n").unwrap();
    std::fs::File::options()
        .write(true)
        .open(&saved)
        .unwrap()
        .set_times(std::fs::FileTimes::new().set_modified(modified))
        .unwrap();
    let reloaded = repo
        .cached_git_normalized_worktree_file_source(&repo.repo(), path)
        .unwrap()
        .unwrap();
    assert_eq!(std::fs::read(reloaded.path).unwrap(), b"correct content\n");
    let worktree_path = tmp.path().join(path);
    let modified = std::fs::metadata(&worktree_path)
        .unwrap()
        .modified()
        .unwrap();
    let mut writer = std::fs::OpenOptions::new()
        .write(true)
        .open(&worktree_path)
        .unwrap();
    writer.write_all(b"changed content\n").unwrap();
    writer.set_modified(modified).unwrap();
    let changed = repo
        .cached_git_normalized_worktree_file_source(&repo.repo(), path)
        .unwrap()
        .unwrap();
    assert_eq!(std::fs::read(changed.path).unwrap(), b"changed content\n");
}

fn stage_blob(workdir: &Path, relative: &str, content: &[u8]) -> gix::ObjectId {
    std::fs::write(workdir.join(relative), content).expect("write file");
    git_success(workdir, &["add", relative]);
    gix::objs::compute_hash(
        gix::open(workdir).unwrap().object_hash(),
        gix::objs::Kind::Blob,
        content,
    )
    .expect("blob id")
}

#[cfg(unix)]
#[test]
fn disk_backed_preview_uses_a_private_cache_directory() {
    use std::os::unix::fs::PermissionsExt as _;

    let tmp = tempfile::tempdir().unwrap();
    init_test_repo(tmp.path());
    let blob_id = stage_blob(tmp.path(), "note.txt", b"cached note");
    let repo = open_repo(tmp.path());

    let path = repo
        .cached_preview_blob_file_path(blob_id, Path::new("note.txt"))
        .unwrap()
        .unwrap();
    let parent = path.parent().unwrap();
    assert_ne!(parent, std::env::temp_dir());
    assert_eq!(
        std::fs::symlink_metadata(parent)
            .unwrap()
            .permissions()
            .mode()
            & 0o777,
        0o700
    );
    assert_eq!(std::fs::read(&path).unwrap(), b"cached note");
    assert_eq!(
        repo.cached_preview_blob_file_path(blob_id, Path::new("note.txt"))
            .unwrap(),
        Some(path)
    );
}

#[test]
fn preview_blob_cache_ignores_pre_planted_file_with_other_content() {
    let tmp = tempfile::tempdir().expect("tempdir");
    init_test_repo(tmp.path());
    let logical_path = Path::new("image.bin");
    let blob_id = stage_blob(tmp.path(), "image.bin", b"real blob bytes");
    let repo = open_repo(tmp.path());

    // The application can detect a cached blob changed by another local tool.
    let cache_path = preview_blob_cache_path(&repo.spec.workdir, logical_path, &blob_id).unwrap();
    std::fs::write(&cache_path, b"planted by someone else").expect("plant cache file");

    let served = repo
        .cached_preview_blob_file_path(blob_id, logical_path)
        .expect("materialize blob")
        .expect("blob exists");

    assert_eq!(served, cache_path);
    assert_eq!(
        std::fs::read(&served).expect("read served file"),
        b"real blob bytes"
    );
}

#[test]
fn preview_blob_is_materialized_without_a_git_process() {
    let tmp = tempfile::tempdir().expect("tempdir");
    init_test_repo(tmp.path());
    let bytes = b"blob bytes\n";
    let blob_id = stage_blob(tmp.path(), "notes.txt", bytes);
    let repo = open_repo(tmp.path());
    let commands = read_preview_blob(&repo, blob_id, bytes);
    assert!(commands.is_empty(), "ran {commands:?}");
}

#[test]
fn preview_blob_follows_chained_replacements_like_the_git_patch() {
    use gitcomet_core::services::GitRepository;
    let tmp = tempfile::tempdir().unwrap();
    let root = tmp.path();
    init_test_repo(root);
    stage_blob(root, "notes.txt", b"before\n");
    git_success(root, &["commit", "-qm", "before"]);
    let original = stage_blob(root, "notes.txt", b"original\n");
    git_success(root, &["commit", "-qm", "after"]);
    let middle = stage_blob(root, "middle.txt", b"intermediate\n");
    let last = stage_blob(root, "final.txt", b"final\n");
    git_success(
        root,
        &["replace", &original.to_string(), &middle.to_string()],
    );
    git_success(root, &["replace", &middle.to_string(), &last.to_string()]);

    let repo = open_repo(root);
    let target = DiffTarget::commit(CommitId("HEAD".into()), "notes.txt".into());
    assert!(repo.diff_unified(&target).unwrap().contains("+final\n"));
    let file = repo
        .diff_file_text(&target, None, &CancellationToken::new())
        .unwrap()
        .unwrap();
    let new = file.new_source.unwrap();
    assert_eq!(std::fs::read(&new.path).unwrap(), b"final\n");
    assert_eq!(new.identity.as_ref(), format!("blob:{last}"));
    std::fs::remove_file(new.path).unwrap();
    std::fs::remove_file(file.old_source.unwrap().path).unwrap();
}

#[test]
fn preview_blob_tracks_replacement_changes_even_on_cache_hits() {
    let tmp = tempfile::tempdir().unwrap();
    let root = tmp.path();
    init_test_repo(root);
    let original = stage_blob(root, "notes.txt", b"original\n");
    let first = stage_blob(root, "first.txt", b"first\n");
    let second = stage_blob(root, "second.txt", b"second\n");
    let repo = open_repo(root);
    let read = |repo: &GixRepo| {
        repo.cached_preview_blob_file_path(original, Path::new("notes.txt"))
            .unwrap()
            .unwrap()
    };
    let initial = read(&repo);
    git_success(
        root,
        &["replace", &original.to_string(), &first.to_string()],
    );
    let replaced = read(&repo);
    assert_eq!(std::fs::read(&replaced).unwrap(), b"first\n");
    let reopened = open_repo(root);
    git_success(
        root,
        &["replace", "-f", &original.to_string(), &second.to_string()],
    );
    let updated = read(&reopened);
    assert_eq!(std::fs::read(&updated).unwrap(), b"second\n");
    assert_eq!(std::fs::read(&replaced).unwrap(), b"first\n");
    git_success(root, &["config", "core.useReplaceRefs", "false"]);
    assert_eq!(read(&reopened), initial);
    git_success(root, &["config", "core.useReplaceRefs", "true"]);
    assert_eq!(read(&reopened), updated);
    git_success(
        root,
        &["config", "gitoxide.objects.replaceRefBase", "refs/unused/"],
    );
    assert_eq!(read(&reopened), updated);
    git_success(root, &["replace", "-d", &original.to_string()]);
    assert_eq!(read(&reopened), initial);
    assert_eq!(std::fs::read(&initial).unwrap(), b"original\n");
    for path in [initial, replaced, updated] {
        std::fs::remove_file(path).unwrap();
    }
}

#[test]
fn preview_blob_prefetch_and_patch_follow_a_replacement_added_after_open() {
    use gitcomet_core::services::GitRepository;
    let tmp = tempfile::tempdir().unwrap();
    let root = tmp.path();
    init_test_repo(root);
    let original = stage_blob(root, "notes.txt", b"tiny\n");
    git_success(root, &["commit", "-qm", "add"]);
    let larger = stage_blob(root, "larger.txt", b"larger than the prefetch limit\n");
    let repo = open_repo(root);
    git_success(
        root,
        &["replace", &original.to_string(), &larger.to_string()],
    );
    let target = DiffTarget::commit(CommitId("HEAD".into()), "notes.txt".into());
    let token = CancellationToken::new();
    assert!(
        repo.prefetch_file_text_impl(&target, 10, &token)
            .unwrap()
            .is_none()
    );
    assert!(
        !preview_blob_cache_path(root, Path::new("notes.txt"), &larger)
            .unwrap()
            .exists()
    );
    let patch = repo.diff_unified(&target).unwrap();
    assert!(patch.contains("+larger than the prefetch limit\n"));
    let diff = repo.diff_parsed(&target, None, &token).unwrap();
    assert_eq!(diff, Diff::from_unified(target, &patch));
}

#[test]
fn preview_blob_streams_packed_deltas_below_the_size_limit() {
    let tmp = tempfile::tempdir().unwrap();
    let root = tmp.path();
    init_test_repo(root);
    let text: String = (0..8192).map(|i| format!("{i:07}\n")).collect();
    let first = stage_blob(root, "notes.txt", text.as_bytes());
    git_success(root, &["commit", "-qm", "base"]);
    let next = format!("{text}another line\n");
    let second = stage_blob(root, "notes.txt", next.as_bytes());
    git_success(root, &["commit", "-qm", "edit"]);
    git_success(root, &["repack", "-adf"]);

    let repo = open_repo(root);
    let mut deltas = 0;
    for (id, expected) in [(first, text), (second, next)] {
        let header = repo.repo().try_find_header(id).unwrap().unwrap();
        let is_delta = header.num_deltas().expect("packed blob") > 0;
        deltas += usize::from(is_delta);
        let commands = read_preview_blob(&repo, id, expected.as_bytes());
        if is_delta {
            assert_eq!(commands, ["git cat-file"]);
        } else {
            assert!(commands.is_empty());
        }
    }
    assert_eq!(deltas, 1, "the fixture must exercise a delta and its base");
}

#[test]
fn preview_blob_streams_when_gix_refuses_the_allocation() {
    use gitcomet_core::services::GitRepository;
    let tmp = tempfile::tempdir().unwrap();
    init_test_repo(tmp.path());
    let bytes = vec![b'x'; 4097];
    let id = stage_blob(tmp.path(), "notes.txt", &bytes);
    git_success(tmp.path(), &["commit", "-qm", "add"]);
    git_success(tmp.path(), &["config", "gitoxide.objects.allocLimit", "4k"]);
    let repo = open_repo(tmp.path());
    assert_eq!(read_preview_blob(&repo, id, &bytes), ["git cat-file"]);
    let target = DiffTarget::commit(CommitId("HEAD".into()), "notes.txt".into());
    let patch = repo.diff_unified(&target).unwrap();
    let diff = repo
        .diff_parsed(&target, None, &CancellationToken::new())
        .unwrap();
    assert_eq!(diff, Diff::from_unified(target, &patch));
}

#[test]
fn preview_blob_over_the_in_process_limit_streams_from_git() {
    let tmp = tempfile::tempdir().expect("tempdir");
    init_test_repo(tmp.path());
    let content = vec![b'x'; IN_PROCESS_BLOB_READ_MAX_BYTES as usize + 1];
    let at_limit = &content[..content.len() - 1];
    let smaller_id = stage_blob(tmp.path(), "notes.txt", at_limit);
    let blob_id = stage_blob(tmp.path(), "notes.txt", &content);
    let repo = open_repo(tmp.path());
    assert!(read_preview_blob(&repo, smaller_id, at_limit).is_empty());
    assert_eq!(
        read_preview_blob(&repo, blob_id, &content),
        ["git cat-file"]
    );
}

fn read_preview_blob(repo: &GixRepo, blob_id: gix::ObjectId, expected: &[u8]) -> Vec<String> {
    let (served, commands) = crate::command_trace::capture(|| {
        repo.cached_preview_blob_file_path(blob_id, Path::new("notes.txt"))
            .expect("materialize blob")
            .expect("blob exists")
    });

    let served_bytes = std::fs::read(&served).expect("read served file");
    std::fs::remove_file(&served).expect("remove test cache file");
    assert!(served_bytes == expected);
    commands.into_iter().map(|command| command.label).collect()
}

/// `cargo test -p gitcomet-git-gix --lib timing_preview_blob -- --ignored
/// --nocapture`: first materialization of the blobs a commit's file diffs read.
#[test]
#[ignore = "timing probe"]
fn timing_preview_blob_materialization() {
    for (label, bytes_per_blob) in [("4KiB", 4usize << 10), ("256KiB", 256 << 10)] {
        let tmp = tempfile::tempdir().expect("tempdir");
        init_test_repo(tmp.path());
        let blobs: Vec<_> = (0..100)
            .map(|ix| {
                let name = format!("{label}-{ix}.txt");
                let mut content = format!("blob {ix}\n").into_bytes();
                while content.len() < bytes_per_blob {
                    let line = format!("line at {} of blob {ix}\n", content.len());
                    content.extend_from_slice(line.as_bytes());
                }
                let id = stage_blob(tmp.path(), &name, &content);
                (name, id)
            })
            .collect();
        let repo = open_repo(tmp.path());
        let start = std::time::Instant::now();
        let (served, commands) = crate::command_trace::capture(|| {
            blobs
                .iter()
                .map(|(name, id)| {
                    repo.cached_preview_blob_file_path(*id, Path::new(name))
                        .expect("materialize blob")
                        .expect("blob exists")
                })
                .collect::<Vec<_>>()
        });
        let elapsed = start.elapsed();
        for path in served {
            std::fs::remove_file(path).expect("remove test cache file");
        }
        println!(
            "timing preview_blob {label} per_blob {:?} git_processes {}",
            elapsed / blobs.len() as u32,
            commands.len()
        );
    }
}

// Injecting a real memo stamp requires Unix; Windows always rehashes.
#[cfg(unix)]
#[test]
fn preview_blob_verification_memo_rechecks_matching_racy_stamp() {
    let tmp = tempfile::tempdir().expect("tempdir");
    init_test_repo(tmp.path());
    let logical_path = Path::new("image.bin");
    let blob_id = stage_blob(tmp.path(), "image.bin", b"real blob bytes");
    let repo = open_repo(tmp.path());
    let cache_path = preview_blob_cache_path(&repo.spec.workdir, logical_path, &blob_id).unwrap();
    std::fs::write(&cache_path, b"fake blob bytes").expect("tamper");
    // Keep the stamp racy regardless of how long the test is descheduled.
    std::fs::File::options()
        .write(true)
        .open(&cache_path)
        .expect("open cache")
        .set_modified(std::time::SystemTime::now() + std::time::Duration::from_secs(3600))
        .expect("set future mtime");

    // Model a same-tick rewrite: the metadata still matches the memo, but
    // the content no longer matches the previously verified blob. Inject
    // the matching stamp so this also reproduces on fine-grained filesystems.
    repo.preview_blob_verified.lock().expect("memo").insert(
        cache_path.clone(),
        VerifiedPreviewBlob {
            file: DiskFileStamp::read(&cache_path).expect("stamp"),
            blob_id,
        },
    );

    let served = repo
        .cached_preview_blob_file_path(blob_id, logical_path)
        .expect("re-verify")
        .expect("blob exists");
    assert_eq!(
        std::fs::read(served).expect("read served"),
        b"real blob bytes"
    );
}

#[cfg(any(unix, windows))]
#[test]
fn preview_blob_verification_memo_does_not_record_racy_hash_verification() {
    let tmp = tempfile::tempdir().expect("tempdir");
    init_test_repo(tmp.path());
    let logical_path = Path::new("image.bin");
    let blob_id = stage_blob(tmp.path(), "image.bin", b"real blob bytes");
    let repo = open_repo(tmp.path());
    let cache_path = preview_blob_cache_path(&repo.spec.workdir, logical_path, &blob_id).unwrap();
    std::fs::write(&cache_path, b"real blob bytes").expect("write cache");
    std::fs::File::options()
        .write(true)
        .open(&cache_path)
        .expect("open cache")
        .set_modified(std::time::SystemTime::now() + std::time::Duration::from_secs(3600))
        .expect("set future mtime");

    let served = repo
        .cached_preview_blob_file_path(blob_id, logical_path)
        .expect("verify")
        .expect("blob exists");
    assert_eq!(served, cache_path);
    assert!(
        repo.preview_blob_verified.lock().expect("memo").is_empty(),
        "verification inside the race window must not become trusted as time passes"
    );
}

/// The stamp taken for the memo lookup is the one hashing must preserve, so
/// a verified miss stats the cache file once before hashing and once after.
#[test]
fn preview_blob_verification_stats_cache_file_once_before_hashing() {
    let tmp = tempfile::tempdir().expect("tempdir");
    init_test_repo(tmp.path());
    let blob_id = stage_blob(tmp.path(), "image.bin", b"real blob bytes");
    let repo = open_repo(tmp.path());
    let cache = repo
        .cached_preview_blob_file_path(blob_id, Path::new("image.bin"))
        .expect("materialize blob")
        .expect("blob exists");
    repo.preview_blob_verified.lock().expect("memo").clear();
    let _clock = super::super::RacyClockSkew::set(std::time::Duration::from_secs(30));
    let handle = repo.repo();
    let token = CancellationToken::new();

    let stats = super::super::disk_file_stats_for_test();
    assert!(repo.cached_preview_blob_matches(&handle, &cache, blob_id, &token));
    assert_eq!(
        super::super::disk_file_stats_for_test() - stats,
        2,
        "a verified miss stats before and after hashing"
    );
    // Unix records the verified stamp; the next check is a memo hit.
    #[cfg(unix)]
    {
        let stats = super::super::disk_file_stats_for_test();
        assert!(repo.cached_preview_blob_matches(&handle, &cache, blob_id, &token));
        assert_eq!(
            super::super::disk_file_stats_for_test() - stats,
            1,
            "a memo hit stats once"
        );
    }
}

#[cfg(unix)]
#[test]
fn preview_blob_cache_replaces_symlink_at_cache_path() {
    let tmp = tempfile::tempdir().expect("tempdir");
    init_test_repo(tmp.path());
    let logical_path = Path::new("image.bin");
    let blob_id = stage_blob(tmp.path(), "image.bin", b"real blob bytes");
    let repo = open_repo(tmp.path());

    let elsewhere = tempfile::tempdir().expect("symlink target dir");
    let target = elsewhere.path().join("target");
    std::fs::write(&target, b"real blob bytes").expect("write symlink target");
    let cache_path = preview_blob_cache_path(&repo.spec.workdir, logical_path, &blob_id).unwrap();
    let _ = std::fs::remove_file(&cache_path);
    std::os::unix::fs::symlink(&target, &cache_path).expect("plant symlink");

    let served = repo
        .cached_preview_blob_file_path(blob_id, logical_path)
        .expect("materialize blob")
        .expect("blob exists");

    let metadata = std::fs::symlink_metadata(&served).expect("served metadata");
    assert!(
        metadata.file_type().is_file(),
        "a symlink at the cache path must be replaced by a regular file, even when its target matches"
    );
    assert_eq!(
        std::fs::read(&served).expect("read served file"),
        b"real blob bytes"
    );
}

#[test]
fn preview_blob_cache_keeps_verified_existing_file() {
    let tmp = tempfile::tempdir().expect("tempdir");
    init_test_repo(tmp.path());
    let logical_path = Path::new("image.bin");
    let blob_id = stage_blob(tmp.path(), "image.bin", b"real blob bytes");
    let repo = open_repo(tmp.path());

    let first = repo
        .cached_preview_blob_file_path(blob_id, logical_path)
        .expect("materialize blob")
        .expect("blob exists");
    let mut permissions = std::fs::metadata(&first)
        .expect("first cache metadata")
        .permissions();
    permissions.set_readonly(true);
    std::fs::set_permissions(&first, permissions).expect("make cache read-only");

    let second = repo
        .cached_preview_blob_file_path(blob_id, logical_path)
        .expect("reuse cached blob")
        .expect("blob exists");

    assert_eq!(first, second);
    let metadata = std::fs::metadata(&second).expect("second cache metadata");
    assert!(
        metadata.permissions().readonly(),
        "a verified cache file must be reused, not rewritten"
    );

    #[cfg(windows)]
    {
        let mut permissions = metadata.permissions();
        // Windows-only cleanup; this never changes Unix permission bits.
        #[allow(clippy::permissions_set_readonly_false)]
        permissions.set_readonly(false);
        std::fs::set_permissions(&second, permissions).expect("restore writable cache for cleanup");
    }
}

#[cfg(unix)]
#[test]
fn persist_worktree_git_cache_file_replaces_symlink_even_with_identical_content() {
    let tmp = tempfile::tempdir().expect("tempdir");
    let cache_path = tmp.path().join("gitcomet-diff-worktree-symlink.txt");
    let target = tmp.path().join("target.txt");
    let content = b"identical normalized content";
    std::fs::write(&target, content).expect("write symlink target");
    std::os::unix::fs::symlink(&target, &cache_path).expect("plant symlink");

    let mut duplicate = tempfile::NamedTempFile::new_in(tmp.path()).expect("temp file");
    duplicate.write_all(content).expect("write cache candidate");
    duplicate.flush().expect("flush cache candidate");

    let _held = persist_worktree_git_cache_file(duplicate, &cache_path)
        .expect("replace symlinked cache file");

    let metadata = std::fs::symlink_metadata(&cache_path).expect("cache metadata");
    assert!(metadata.file_type().is_file());
    assert_eq!(std::fs::read(&cache_path).expect("read cache"), content);
    assert_eq!(
        std::fs::read(&target).expect("read former target"),
        content,
        "the symlink target must be left alone"
    );
}

#[test]
fn persist_worktree_git_cache_file_replaces_existing_cache_file() {
    let tmp = tempfile::tempdir().expect("tempdir");
    let cache_path = tmp.path().join("gitcomet-diff-worktree-test.txt");
    std::fs::write(&cache_path, b"old normalized content").expect("write stale cache");

    let mut replacement = tempfile::NamedTempFile::new_in(tmp.path()).expect("temp file");
    replacement
        .write_all(b"new normalized content")
        .expect("write replacement cache");
    replacement.flush().expect("flush replacement cache");

    let _held = persist_worktree_git_cache_file(replacement, &cache_path)
        .expect("replace stale normalized cache file");

    assert_eq!(
        std::fs::read(&cache_path).expect("read replaced cache"),
        b"new normalized content"
    );
}

#[test]
fn persist_worktree_git_cache_file_preserves_identical_existing_file() {
    let tmp = tempfile::tempdir().expect("tempdir");
    let cache_path = tmp.path().join("gitcomet-diff-worktree-identical.txt");
    let content = b"unchanged normalized content";
    std::fs::write(&cache_path, content).expect("write existing cache");
    let mut permissions = std::fs::metadata(&cache_path)
        .expect("existing cache metadata")
        .permissions();
    permissions.set_readonly(true);
    std::fs::set_permissions(&cache_path, permissions).expect("make existing cache read-only");
    let identity_before = FileDiffTextSource::new(cache_path.clone()).identity;

    let mut duplicate = tempfile::NamedTempFile::new_in(tmp.path()).expect("temp file");
    duplicate
        .write_all(content)
        .expect("write identical cache candidate");
    duplicate.flush().expect("flush identical cache candidate");

    let _held = persist_worktree_git_cache_file(duplicate, &cache_path)
        .expect("keep identical normalized cache file");

    let metadata = std::fs::metadata(&cache_path).expect("preserved cache metadata");
    assert!(
        metadata.permissions().readonly(),
        "an identical refresh must retain the existing cache file, not replace it"
    );
    assert_eq!(
        FileDiffTextSource::new(cache_path.clone()).identity,
        identity_before,
        "an identical refresh must preserve the source freshness identity"
    );
    assert_eq!(std::fs::read(&cache_path).expect("read cache"), content);

    #[cfg(windows)]
    {
        let mut permissions = metadata.permissions();
        // Windows-only cleanup; this never changes Unix permission bits.
        #[allow(clippy::permissions_set_readonly_false)]
        permissions.set_readonly(false);
        std::fs::set_permissions(&cache_path, permissions)
            .expect("restore writable cache for cleanup");
    }
}

#[test]
fn repeated_worktree_source_load_preserves_content_addressed_cache_file() {
    let tmp = tempfile::tempdir().expect("tempdir");
    init_test_repo(tmp.path());
    let logical_path = Path::new("src/lib.rs");
    std::fs::create_dir_all(tmp.path().join("src")).expect("create source directory");
    std::fs::write(tmp.path().join(logical_path), b"fn unchanged() {}\n")
        .expect("write worktree source");
    let repo = open_repo(tmp.path());
    let thread_local_repo = repo.repo();

    let first = repo
        .cached_git_normalized_worktree_file_source(&thread_local_repo, logical_path)
        .expect("load first normalized source")
        .expect("worktree source");
    let mut permissions = std::fs::metadata(&first.path)
        .expect("first cache metadata")
        .permissions();
    permissions.set_readonly(true);
    std::fs::set_permissions(&first.path, permissions).expect("make cache read-only");
    let freshness_before = FileDiffTextSource::new(first.path.clone()).identity;

    let second = repo
        .cached_git_normalized_worktree_file_source(&thread_local_repo, logical_path)
        .expect("reload identical normalized source")
        .expect("reloaded worktree source");

    assert_eq!(
        second, first,
        "normalized content identity should be stable"
    );
    let metadata = std::fs::metadata(&second.path).expect("reloaded cache metadata");
    assert!(
        metadata.permissions().readonly(),
        "a no-op source reload must retain the existing cache file"
    );
    assert_eq!(
        FileDiffTextSource::new(second.path.clone()).identity,
        freshness_before,
        "a no-op source reload must preserve the UI freshness identity"
    );

    #[cfg(windows)]
    {
        let mut permissions = metadata.permissions();
        // Windows-only cleanup; this never changes Unix permission bits.
        #[allow(clippy::permissions_set_readonly_false)]
        permissions.set_readonly(false);
        std::fs::set_permissions(&second.path, permissions)
            .expect("restore writable cache for cleanup");
    }
    std::fs::remove_file(&second.path).expect("remove content-addressed test cache");
}

#[test]
fn diff_file_text_for_staged_gitlink_returns_empty_sources() {
    let tmp = tempfile::tempdir().expect("tempdir");
    init_test_repo(tmp.path());
    git_success(
        tmp.path(),
        &[
            "update-index",
            "--add",
            "--cacheinfo",
            &format!(
                "160000,{},vendor/sub",
                "1".repeat(gix::open(tmp.path()).unwrap().object_hash().len_in_hex())
            ),
        ],
    );

    let repo = open_repo(tmp.path());
    let diff = repo
        .diff_file_text_impl(&DiffTarget::working_tree(
            "vendor/sub".into(),
            DiffArea::Staged,
        ))
        .expect("gitlink text diff should not error")
        .expect("file diff text object");

    assert_eq!(diff.path, Path::new("vendor/sub"));
    assert!(diff.old_source.is_none());
    assert!(diff.new_source.is_none());
}

/// An unmerged staged side is ours (stage 2) when present; theirs (stage 3)
/// is only the fallback and must not be read or cached.
#[test]
fn unmerged_staged_side_prefers_stage_two_without_reading_stage_three() {
    use std::io::Write as _;
    let tmp = tempfile::tempdir().unwrap();
    let dir = tmp.path();
    init_test_repo(dir);
    std::fs::write(dir.join("a.txt"), "base\n").unwrap();
    git_success(dir, &["add", "a.txt"]);
    git_success(dir, &["commit", "-q", "-m", "base"]);
    let blob = |contents: &str| {
        std::fs::write(dir.join("side.txt"), contents).unwrap();
        let id = crate::test_support::git_stdout(dir, &["hash-object", "-w", "side.txt"]);
        std::fs::remove_file(dir.join("side.txt")).unwrap();
        id
    };
    let base = crate::test_support::git_stdout(dir, &["rev-parse", "HEAD:a.txt"]);
    let ours = blob("ours\n");
    let theirs = blob("theirs\n");
    let mut update = crate::test_support::git_command()
        .arg("-C")
        .arg(dir)
        .args(["update-index", "--index-info"])
        .stdin(std::process::Stdio::piped())
        .spawn()
        .unwrap();
    write!(
        update.stdin.take().unwrap(),
        "0 {zero} 0\ta.txt\n100644 {base} 1\ta.txt\n100644 {ours} 2\ta.txt\n100644 {theirs} 3\ta.txt\n",
        zero = "0".repeat(base.len()),
    )
    .unwrap();
    assert!(update.wait().unwrap().success());

    let repo = open_repo(dir);
    let target = DiffTarget::working_tree(PathBuf::from("a.txt"), DiffArea::Staged);
    let diff = repo
        .diff_file_text_impl(&target)
        .unwrap()
        .expect("a text diff");

    let cached = |id: &str| {
        preview_blob_cache_path(
            dir,
            Path::new("a.txt"),
            &gix::ObjectId::from_hex(id.as_bytes()).unwrap(),
        )
        .unwrap()
    };
    assert_eq!(
        diff.new_source.map(|source| source.path),
        Some(cached(&ours))
    );
    assert!(!cached(&theirs).exists(), "stage 3 was read and cached");
}

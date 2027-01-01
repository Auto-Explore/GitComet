//! Git LFS and git-annex detection against real repositories. LFS fixtures
//! use the real `git-lfs` filter (installed on every CI lane); annex fixtures
//! are built by hand so they need no git-annex binary.

use crate::git_cli::{
    git_cmd, git_command, git_stdout, git_stdout_raw, installed_git_version, run_git,
};
#[cfg(unix)]
use crate::test_git_env;

use gitcomet_core::domain::{DiffArea, DiffTarget, FileStatus, FileStatusKind, RepoStatus};
use gitcomet_core::large_files::{
    LargeFileContent, LargeFilePointer, LargeFileSide, LargeFileWorktree,
};
use gitcomet_core::path_utils::canonicalize_or_original;
use gitcomet_core::process::GitVersion;
use gitcomet_core::services::{CancellationToken, ComparisonOptions, GitBackend};
use gitcomet_git_gix::GixBackend;
use std::fs;
use std::path::{Path, PathBuf};

#[path = "large_files_bare.rs"]
mod bare;

const ANNEX_KEY: &str =
    "SHA256E-s5--2cf24dba5fb0a30e26e83b2ac5b9e29e1b161e5c1fa7425e73043362938b9824.bin";

fn git_lfs_available() -> bool {
    let available = git_command()
        .args(["lfs", "version"])
        .output()
        .is_ok_and(|output| output.status.success());
    if !available {
        assert!(
            std::env::var("GITCOMET_REQUIRE_GIT_LFS").as_deref() != Ok("1"),
            "git-lfs is required for this test run",
        );
        eprintln!("skipping: git-lfs is not installed");
    }
    available
}

fn init_repo(repo: &Path) {
    fs::create_dir_all(repo).unwrap();
    run_git(repo, &["init", "-q"]);
    gitcomet_core::test_support::git_fixture::append_config(
        repo,
        &[
            ("user.name", "Test"),
            ("user.email", "test@example.com"),
            ("commit.gpgsign", "false"),
            ("core.autocrlf", "false"),
        ],
    );
}

/// A repository whose `*.bin` files go through the real LFS filter.
fn init_lfs_repo(repo: &Path) {
    init_repo(repo);
    configure_lfs_filters(repo);
    fs::write(
        repo.join(".gitattributes"),
        "*.bin filter=lfs diff=lfs merge=lfs -text\n*.psd filter=lfs diff=lfs merge=lfs -text lockable\n",
    )
    .unwrap();
    fs::write(repo.join("a.bin"), b"large file contents\n").unwrap();
    fs::write(repo.join("notes.txt"), b"plain\n").unwrap();
    run_git(repo, &["add", "."]);
    run_git(repo, &["commit", "-qm", "init"]);
}

fn status(
    repo: &Path,
) -> (
    RepoStatus,
    std::sync::Arc<dyn gitcomet_core::services::GitRepository>,
) {
    let opened = GixBackend.open(repo).unwrap();
    let status = opened
        .status(&gitcomet_core::services::CancellationToken::new())
        .unwrap();
    (status, opened)
}

#[test]
fn lfs_status_and_text_diff_do_not_start_the_file_monitor() {
    if !git_lfs_available() {
        return;
    }
    let dir = tempfile::tempdir().unwrap();
    let repo = dir.path();
    init_lfs_repo(repo);
    let marker = gitcomet_core::test_support::git_fixture::configure_file_monitor_marker(repo);
    // With no .lfsconfig on disk, git-lfs looks for it in the index.
    // Force a clean conversion without changing the file's contents.
    let file = repo.join("a.bin");
    let mtime = std::time::UNIX_EPOCH + std::time::Duration::from_secs(1_000_000_000);
    fs::set_times(&file, fs::FileTimes::new().set_modified(mtime)).unwrap();
    let opened = GixBackend.open(repo).unwrap();
    let cancel = CancellationToken::new();
    assert!(opened.worktree_status(&cancel).unwrap().is_empty());
    assert!(!marker.exists(), "LFS status started the monitor");
    fs::write(file, "edited file contents\n").unwrap();
    let status = opened.status(&cancel).unwrap();
    assert_eq!(status.unstaged.len(), 1);
    assert_eq!(status.unstaged[0].path, Path::new("a.bin"));
    assert!(
        !marker.exists(),
        "LFS status after an edit started the monitor"
    );
    let target = DiffTarget::working_tree("a.bin".into(), DiffArea::Unstaged);
    assert!(
        opened
            .diff_file_text(&target, None, &cancel)
            .unwrap()
            .is_some()
    );
    assert!(!marker.exists(), "LFS text diff started the monitor");
    run_git(repo, &["status", "--porcelain"]);
    assert!(marker.exists(), "Git itself did not run the monitor");
}

#[test]
fn bare_lfs_support_reads_committed_attributes_without_an_index_or_checkout() {
    let dir = tempfile::tempdir().unwrap();
    let source = dir.path().join("source");
    let bare = dir.path().join("bare");
    init_repo(&source);
    fs::create_dir(source.join("assets")).unwrap();
    fs::write(source.join(".gitattributes"), "*.bin filter=lfs\n").unwrap();
    fs::write(
        source.join("assets/.gitattributes"),
        "*.psd filter=lfs lockable\n",
    )
    .unwrap();
    fs::write(source.join("a.bin"), "version https://git-lfs.github.com/spec/v1\noid sha256:2cf24dba5fb0a30e26e83b2ac5b9e29e1b161e5c1fa7425e73043362938b9824\nsize 5\n").unwrap();
    run_git(&source, &["add", "."]);
    run_git(&source, &["commit", "-qm", "LFS pointers"]);
    run_git(&source, &["clone", "--bare", ".", bare.to_str().unwrap()]);
    fs::write(
        bare.join(".gitattributes"),
        "administrative-only filter=lfs\n",
    )
    .unwrap();

    let repo = GixBackend.open(&bare).unwrap();
    let cancel = CancellationToken::new();
    let support = repo.large_file_support(&cancel).unwrap();
    assert!(support.lfs.in_use());
    assert!(support.lfs.has_lockable_patterns);
    let patterns = support
        .lfs
        .tracked_patterns
        .iter()
        .map(|pattern| (pattern.source.as_path(), pattern.pattern.as_str()))
        .collect::<Vec<_>>();
    assert_eq!(
        patterns,
        [
            (Path::new(".gitattributes"), "*.bin"),
            (Path::new("assets/.gitattributes"), "*.psd"),
        ]
    );
    let target = DiffTarget::commit(repo.head_commit_id().unwrap().unwrap(), "a.bin".into());
    let diff = repo
        .diff_file_text(&target, None, &cancel)
        .unwrap()
        .unwrap();
    assert!(matches!(
        diff.new_large.unwrap().pointer,
        LargeFilePointer::Lfs(_)
    ));
    assert!(!bare.join("index").exists());
    assert!(!bare.join("a.bin").exists());
}

fn row(path: &str, kind: FileStatusKind) -> FileStatus {
    FileStatus {
        path: PathBuf::from(path),
        kind,
        conflict: None,
        submodule: None,
    }
}

#[test]
fn lfs_repository_reports_filter_patterns_and_store() {
    if !git_lfs_available() {
        return;
    }
    let dir = tempfile::tempdir().unwrap();
    let repo = dir.path().join("repo");
    init_lfs_repo(&repo);

    let (_, opened) = status(&repo);
    let support = opened
        .large_file_support(&CancellationToken::new())
        .unwrap();
    assert!(support.lfs.filter_configured);
    assert!(
        support.lfs.has_local_store,
        "committing through clean fills the store"
    );
    let patterns = support
        .lfs
        .tracked_patterns
        .iter()
        .map(|p| p.pattern.as_str())
        .collect::<Vec<_>>();
    assert_eq!(patterns, ["*.bin", "*.psd"]);
    assert!(support.lfs.has_lockable_patterns);
    assert!(support.is_active() && !support.annex.in_use());
}

#[test]
fn lfs_lock_capability_detects_separate_attribute_rules() {
    for (attributes, overrides, lockable) in [
        ("*.bin filter=lfs\n*.bin lockable\n", "", true),
        ("*.bin lockable\n*.bin filter=lfs\n", "", true),
        ("*.bin filter=lfs\na.bin lockable\n", "", true),
        ("*.bin filter=lfs\n", "a.bin lockable\n", true),
        ("*.bin filter=lfs\n*.bin -lockable\n", "", false),
        ("*.bin filter=lfs\n*.bin !lockable\n", "", false),
        ("*.bin filter=lfs lockable -lockable\n", "", false),
    ] {
        let dir = tempfile::tempdir().unwrap();
        let repo = dir.path();
        init_repo(repo);
        fs::write(repo.join(".gitattributes"), attributes).unwrap();
        fs::write(repo.join(".git/info/attributes"), overrides).unwrap();
        fs::write(
            repo.join("a.bin"),
            format!(
                "version https://git-lfs.github.com/spec/v1\noid sha256:{}\nsize 12\n",
                "1".repeat(64)
            ),
        )
        .unwrap();
        run_git(repo, &["add", "."]);

        let (status, opened) = status(repo);
        let support = opened
            .large_file_support(&CancellationToken::new())
            .unwrap();
        let files = opened
            .uncommitted_large_files_for_status(&status, &CancellationToken::new())
            .unwrap();
        assert_eq!(files.staged[Path::new("a.bin")].lockable, lockable);
        assert_eq!(
            support.lfs.has_lockable_patterns, lockable,
            "{attributes:?}, {overrides:?}"
        );
        assert_eq!(support.lfs.tracked_patterns.len(), 1);
        assert_eq!(support.lfs.tracked_patterns[0].pattern, "*.bin");
    }
}

#[test]
fn plain_repository_is_not_active() {
    let dir = tempfile::tempdir().unwrap();
    let repo = dir.path().join("repo");
    init_repo(&repo);
    fs::write(repo.join("a.txt"), "a\n").unwrap();
    run_git(&repo, &["add", "."]);
    run_git(&repo, &["commit", "-qm", "init"]);
    let (_, opened) = status(&repo);
    let support = opened
        .large_file_support(&CancellationToken::new())
        .unwrap();
    assert!(!support.is_active(), "{support:?}");
}

#[test]
fn pointer_shaped_text_outside_lfs_stays_a_plain_text_diff() {
    use gitcomet_core::domain::{CommitId, DiffPreviewTextSide};
    let dir = tempfile::tempdir().unwrap();
    let repo = dir.path();
    init_repo(repo);
    let pointer = format!(
        "version https://git-lfs.github.com/spec/v1\noid sha256:{}\nsize 12\n",
        "1".repeat(64)
    );
    fs::write(repo.join("example.png"), &pointer).unwrap();
    run_git(repo, &["add", "."]);
    run_git(repo, &["commit", "-qm", "pointer example"]);
    let opened = GixBackend.open(repo).unwrap();
    let target = DiffTarget::commit(
        CommitId(git_stdout(repo, &["rev-parse", "HEAD"]).into()),
        "example.png".into(),
    );
    let text = opened
        .diff_file_text(
            &target,
            None,
            &gitcomet_core::services::CancellationToken::new(),
        )
        .unwrap()
        .unwrap();
    assert!(
        text.new_large.is_none(),
        "ordinary text must remain diffable"
    );
    assert_eq!(
        source_text(text.new_source.as_ref()).as_deref(),
        Some(pointer.as_str())
    );
    let preview = opened
        .diff_preview_text_file(
            &target,
            DiffPreviewTextSide::New,
            &gitcomet_core::services::CancellationToken::new(),
        )
        .unwrap()
        .unwrap();
    assert!(preview.large_file.is_none());
    let image = opened
        .diff_file_image(&target, &gitcomet_core::services::CancellationToken::new())
        .unwrap()
        .unwrap();
    assert!(image.new_large.is_none());
    assert_eq!(image.new.as_deref(), Some(pointer.as_bytes()));
}

#[test]
fn lfs_rows_report_pointer_worktree_and_presence() {
    if !git_lfs_available() {
        return;
    }
    let dir = tempfile::tempdir().unwrap();
    let repo = dir.path().join("repo");
    init_lfs_repo(&repo);
    fs::write(repo.join("a.bin"), b"new large contents\n").unwrap();
    fs::write(repo.join("b.psd"), b"layered image\n").unwrap();
    run_git(&repo, &["add", "b.psd"]);

    let (status, opened) = status(&repo);
    let files = opened
        .uncommitted_large_files_for_status(&status, &CancellationToken::new())
        .unwrap();

    let staged = &files.staged[Path::new("b.psd")];
    let LargeFilePointer::Lfs(pointer) = &staged.pointer else {
        panic!("expected an LFS pointer, got {staged:?}");
    };
    assert_eq!(pointer.size, 14);
    assert_eq!(staged.in_local_store, Some(true));
    assert_eq!(staged.worktree, None, "staged rows describe the index");
    assert!(staged.lockable);

    let unstaged = &files.unstaged[Path::new("a.bin")];
    assert_eq!(unstaged.worktree, Some(LargeFileWorktree::Content));
    assert_eq!(
        unstaged.pointer.size(),
        Some(20),
        "the committed pointer's size"
    );
    assert!(!unstaged.lockable);
    assert!(!files.unstaged.contains_key(Path::new("notes.txt")));
}

#[test]
fn lfs_status_follows_pointer_and_content_swaps_without_an_index_refresh() {
    if !git_lfs_available() {
        return;
    }
    let version = installed_git_version().expect("probe Git before the first status scan");
    let dir = tempfile::tempdir().unwrap();
    let repo = dir.path();
    init_repo(repo);
    configure_lfs_filters(repo);
    fs::write(repo.join(".gitattributes"), "*.bin filter=lfs -text\n").unwrap();
    let path = repo.join("a.bin");
    let content = [23u8; 4096];
    fs::write(&path, content).unwrap();
    run_git(repo, &["add", "."]);
    run_git(repo, &["commit", "-qm", "LFS payload"]);
    let opened = GixBackend.open(repo).unwrap();
    let token = CancellationToken::new();
    let pointer = git_stdout_raw(repo, &["cat-file", "blob", "HEAD:a.bin"]);
    assert_ne!(pointer.len(), content.len());

    // Both representations clean to the indexed pointer. Leave the old
    // size in the index, as an external tool replacing just the file does.
    // Before 2.98 Git reports these swaps as modified based on size alone.
    let (porcelain, expected) = if version >= GitVersion::STATUS_CONVERTS_RESIZED {
        ("", vec![])
    } else {
        (" M a.bin\0", vec![row("a.bin", FileStatusKind::Modified)])
    };
    for bytes in [pointer.as_bytes(), &content] {
        let index = fs::read(repo.join(".git/index")).unwrap();
        fs::write(&path, bytes).unwrap();
        assert_eq!(
            git_stdout_raw(
                repo,
                &["--no-optional-locks", "status", "--porcelain", "-z"]
            ),
            porcelain
        );
        let status = opened.status(&token).unwrap();
        assert!(status.staged.is_empty());
        assert_eq!(*status.unstaged, expected);
        assert_eq!(opened.worktree_status(&token).unwrap(), expected);
        assert_eq!(fs::read(repo.join(".git/index")).unwrap(), index);
        run_git(repo, &["add", "a.bin"]);
    }
    // A new payload too large to be a pointer and the wrong size for the
    // indexed content cannot be clean. Do not copy it into the LFS store.
    let objects = repo.join(".git/lfs/objects");
    fs::rename(&objects, repo.join(".git/lfs/old-objects")).unwrap();
    fs::create_dir(&objects).unwrap();
    fs::write(&path, [42u8; 8192]).unwrap();
    assert_eq!(
        opened.worktree_status(&token).unwrap(),
        vec![row("a.bin", FileStatusKind::Modified)]
    );
    assert_eq!(fs::read_dir(objects).unwrap().count(), 0);
}

/// A skip-smudge checkout leaves pointer text in the worktree and nothing in
/// the store: the row must say the content is missing here.
#[test]
fn lfs_pointer_only_worktree_reports_missing_content() {
    if !git_lfs_available() {
        return;
    }
    let dir = tempfile::tempdir().unwrap();
    let repo = dir.path().join("repo");
    init_lfs_repo(&repo);
    let pointer = git_stdout_raw(&repo, &["cat-file", "blob", "HEAD:a.bin"]);
    fs::remove_dir_all(repo.join(".git/lfs/objects")).unwrap();
    // Pointer text in the worktree; touch so status compares content.
    fs::write(repo.join("a.bin"), &pointer).unwrap();

    let opened = GixBackend.open(&repo).unwrap();
    let status = RepoStatus {
        staged: Default::default(),
        unstaged: vec![row("a.bin", FileStatusKind::Modified)].into(),
    };
    let files = opened
        .uncommitted_large_files_for_status(&status, &CancellationToken::new())
        .unwrap();
    let state = &files.unstaged[Path::new("a.bin")];
    assert_eq!(state.worktree, Some(LargeFileWorktree::Pointer));
    assert_eq!(state.in_local_store, Some(false));
    assert!(state.content_missing());
}

#[cfg(unix)]
#[test]
fn annex_locked_and_unlocked_rows_are_recognised() {
    use std::os::unix::fs::symlink;

    let dir = tempfile::tempdir().unwrap();
    let repo = dir.path().join("repo");
    init_repo(&repo);
    let object_dir = repo.join(format!(
        ".git/annex/objects/{ANNEX_KEY_MIXED_DIR}/{ANNEX_KEY}"
    ));
    fs::create_dir_all(&object_dir).unwrap();
    fs::write(object_dir.join(ANNEX_KEY), b"hello").unwrap();
    let link_target = format!(".git/annex/objects/{ANNEX_KEY_MIXED_DIR}/{ANNEX_KEY}/{ANNEX_KEY}");
    symlink(&link_target, repo.join("present.bin")).unwrap();
    let missing_target = link_target.replace(ANNEX_KEY, &ANNEX_KEY.replace("2cf", "0cf"));
    symlink(&missing_target, repo.join("absent.bin")).unwrap();
    fs::write(
        repo.join("unlocked.bin"),
        format!("/annex/objects/{ANNEX_KEY}\n"),
    )
    .unwrap();
    fs::write(repo.join("README"), "annex fixture\n").unwrap();
    run_git(&repo, &["add", "README"]);
    run_git(&repo, &["commit", "-qm", "init"]);
    run_git(&repo, &["branch", "git-annex"]);
    run_git(&repo, &["add", "."]);
    run_git(
        &repo,
        &[
            "config",
            "annex.uuid",
            "0d8f0d6e-3b77-4a0e-9b1a-7b0e1f2d3c4b",
        ],
    );

    let opened = GixBackend.open(&repo).unwrap();
    let support = opened
        .large_file_support(&CancellationToken::new())
        .unwrap();
    assert!(support.annex.has_annex_dir && support.annex.has_annex_branch);
    assert!(support.annex.initialized() && support.is_active());

    let status = opened
        .status(&gitcomet_core::services::CancellationToken::new())
        .unwrap();
    let files = opened
        .uncommitted_large_files_for_status(&status, &CancellationToken::new())
        .unwrap();
    let state = |name: &str| files.staged[Path::new(name)].clone();
    let present = state("present.bin");
    let LargeFilePointer::Annex(key) = &present.pointer else {
        panic!("expected an annex key, got {present:?}");
    };
    assert_eq!((&*key.raw, key.size), (ANNEX_KEY, Some(5)));
    assert_eq!(present.in_local_store, Some(true));
    assert_eq!(state("absent.bin").in_local_store, Some(false));
    assert_eq!(
        state("unlocked.bin").in_local_store,
        Some(true),
        "found where git-annex keeps it, without running git-annex"
    );
}

/// With `core.symlinks=false` (Windows, crippled filesystems) git checks a
/// locked annexed file out as a plain file holding its link text. That file
/// is the pointer, not the content.
#[test]
fn annex_link_text_in_a_plain_worktree_file_is_a_pointer() {
    let dir = tempfile::tempdir().unwrap();
    let repo = dir.path().join("repo");
    init_repo(&repo);
    run_git(&repo, &["config", "core.symlinks", "false"]);
    run_git(
        &repo,
        &[
            "config",
            "annex.uuid",
            "0d8f0d6e-3b77-4a0e-9b1a-7b0e1f2d3c4b",
        ],
    );
    let link_target = format!(".git/annex/objects/{ANNEX_KEY_MIXED_DIR}/{ANNEX_KEY}/{ANNEX_KEY}");
    fs::write(repo.join("locked.bin"), &link_target).unwrap();
    let blob = git_stdout(&repo, &["hash-object", "-w", "locked.bin"]);
    run_git(
        &repo,
        &[
            "update-index",
            "--add",
            "--cacheinfo",
            &format!("120000,{},locked.bin", blob.as_str()),
        ],
    );

    let opened = GixBackend.open(&repo).unwrap();
    let status = RepoStatus {
        staged: Default::default(),
        unstaged: vec![row("locked.bin", FileStatusKind::Modified)].into(),
    };
    let files = opened
        .uncommitted_large_files_for_status(&status, &CancellationToken::new())
        .unwrap();
    let state = &files.unstaged[Path::new("locked.bin")];
    assert!(
        matches!(state.pointer, LargeFilePointer::Annex(_)),
        "{state:?}"
    );
    assert_eq!(state.worktree, Some(LargeFileWorktree::Pointer));
    assert!(state.content_missing());
}

fn source_text(source: Option<&gitcomet_core::domain::FileDiffTextSource>) -> Option<String> {
    source.map(|source| fs::read_to_string(&source.path).expect("readable diff source"))
}

fn unstaged(path: &str) -> DiffTarget {
    DiffTarget::working_tree(PathBuf::from(path), DiffArea::Unstaged)
}

#[test]
fn conflicted_large_file_text_diff_resolves_both_index_stages() {
    use std::io::Write;
    for annex in [false, true] {
        let dir = tempfile::tempdir().unwrap();
        let repo = dir.path().join("repo");
        init_repo(&repo);
        if annex {
            run_git(&repo, &["config", "annex.uuid", "test-annex"]);
        } else {
            fs::write(repo.join(".gitattributes"), "*.bin filter=lfs\n").unwrap();
        }
        let mut index_info = String::new();
        let mut objects = Vec::new();
        for (stage, key, content) in [(2, ANNEX_KEY, "hello"), (3, OTHER_ANNEX_KEY, "abc")] {
            let key = gitcomet_core::annex::parse_key(key).unwrap();
            let oid = key.raw.split("--").nth(1).unwrap().trim_end_matches(".bin");
            let (pointer, object) = if annex {
                (
                    format!("/annex/objects/{}\n", key.raw),
                    repo.join(".git/annex/objects")
                        .join(gitcomet_core::annex::object_paths(&key.raw, 2)[0].clone()),
                )
            } else {
                (
                    format!(
                        "version https://git-lfs.github.com/spec/v1\noid sha256:{oid}\nsize {}\n",
                        content.len()
                    ),
                    repo.join(format!(
                        ".git/lfs/objects/{}/{}/{oid}",
                        &oid[..2],
                        &oid[2..4]
                    )),
                )
            };
            fs::create_dir_all(object.parent().unwrap()).unwrap();
            fs::write(&object, content).unwrap();
            objects.push(object);
            fs::write(repo.join("a.bin"), pointer).unwrap();
            let id = git_stdout(&repo, &["hash-object", "-w", "--no-filters", "a.bin"]);
            index_info.push_str(&format!("100644 {} {stage}\ta.bin\n", id.as_str()));
        }
        let mut child = git_cmd(&repo)
            .args(["update-index", "--index-info"])
            .stdin(std::process::Stdio::piped())
            .spawn()
            .unwrap();
        child
            .stdin
            .take()
            .unwrap()
            .write_all(index_info.as_bytes())
            .unwrap();
        assert!(child.wait().unwrap().success());
        fs::write(repo.join("a.bin"), "unrelated worktree resolution").unwrap();
        let opened = GixBackend.open(&repo).unwrap();
        let diff = opened
            .diff_file_text(
                &unstaged("a.bin"),
                None,
                &gitcomet_core::services::CancellationToken::new(),
            )
            .unwrap()
            .unwrap();
        assert_eq!(
            source_text(diff.old_source.as_ref()).as_deref(),
            Some("hello")
        );
        assert_eq!(
            source_text(diff.new_source.as_ref()).as_deref(),
            Some("abc")
        );
        assert_eq!(diff.old_large.unwrap().content, LargeFileContent::Available);
        assert_eq!(diff.new_large.unwrap().content, LargeFileContent::Available);
        fs::remove_file(&objects[1]).unwrap();
        let diff = opened
            .diff_file_text(
                &unstaged("a.bin"),
                None,
                &gitcomet_core::services::CancellationToken::new(),
            )
            .unwrap()
            .unwrap();
        assert_eq!(
            diff.new_large.unwrap().content,
            LargeFileContent::MissingLocally
        );
    }
}

#[cfg(unix)]
#[test]
fn annex_worktree_diffs_never_run_the_clean_filter() {
    let dir = tempfile::tempdir().unwrap();
    let repo = dir.path().join("repo");
    init_repo(&repo);
    run_git(&repo, &["config", "annex.uuid", "test-annex"]);
    fs::write(repo.join("a.bin"), format!("/annex/objects/{ANNEX_KEY}\n")).unwrap();
    run_git(&repo, &["add", "."]);
    run_git(&repo, &["commit", "-qm", "pointer"]);
    fs::write(repo.join(".gitattributes"), "*.bin filter=annex\n").unwrap();
    // Filters get no GIT_WORK_TREE, so the marker path is absolute. The filter
    // succeeds: the marker, not an error, is what catches a regression.
    let marker = dir.path().join("filter-invoked");
    let filter = format!("touch '{}'; cat", marker.display());
    run_git(&repo, &["config", "filter.annex.clean", &filter]);
    fs::write(repo.join("a.bin"), "edited content\n").unwrap();
    let opened = GixBackend.open(&repo).unwrap();
    for _ in 0..2 {
        let diff = opened
            .diff_file_text(
                &unstaged("a.bin"),
                None,
                &gitcomet_core::services::CancellationToken::new(),
            )
            .unwrap()
            .unwrap();
        assert_eq!(
            source_text(diff.new_source.as_ref()).as_deref(),
            Some("edited content\n")
        );
    }
    assert!(!marker.exists(), "the annex filter ran");
    let bytes = 4 * 1024 * 1024 * 1024;
    fs::File::create(repo.join("a.bin"))
        .unwrap()
        .set_len(bytes)
        .unwrap();
    let diff = opened
        .diff_file_text(
            &unstaged("a.bin"),
            None,
            &gitcomet_core::services::CancellationToken::new(),
        )
        .unwrap()
        .unwrap();
    assert_eq!(
        diff.new_large.unwrap().content,
        LargeFileContent::TooLarge { bytes }
    );
    assert!(
        fs::metadata(&diff.new_source.unwrap().path).unwrap().len() < 1024,
        "large content stays behind its pointer without copying or hashing it"
    );
}

/// An unlocked file edited after `git annex add` no longer holds the indexed
/// key's content. Reusing that key must stop at the first edit, or the edited
/// side is described by the old key and a huge edit compares equal.
#[test]
fn edited_unlocked_annex_file_is_not_described_by_the_index_key() {
    let dir = tempfile::tempdir().unwrap();
    let repo = dir.path().join("repo");
    init_repo(&repo);
    run_git(&repo, &["config", "annex.uuid", "test-annex"]);
    fs::write(repo.join(".gitattributes"), "*.bin filter=annex\n").unwrap();
    // What `git annex add` leaves for an unlocked file: the pointer in the
    // index, stamped with the worktree content's stat.
    fs::write(repo.join("a.bin"), "hello").unwrap();
    // Older than the index, so the recorded stat is not racy.
    fs::File::options()
        .write(true)
        .open(repo.join("a.bin"))
        .unwrap()
        .set_modified(std::time::SystemTime::UNIX_EPOCH + std::time::Duration::from_secs(1 << 30))
        .unwrap();
    let clean =
        format!("filter.annex.clean=cat >/dev/null; printf '/annex/objects/{ANNEX_KEY}\\n'");
    run_git(&repo, &["-c", &clean, "add", "."]);
    run_git(&repo, &["-c", &clean, "commit", "-qm", "unlocked"]);
    let opened = GixBackend.open(&repo).unwrap();
    let pointer = |side: Option<LargeFileSide>| side.map(|side| side.pointer);
    let annexed = gitcomet_core::annex::parse_key(ANNEX_KEY).map(LargeFilePointer::Annex);

    let diff = opened
        .diff_file_text(
            &unstaged("a.bin"),
            None,
            &gitcomet_core::services::CancellationToken::new(),
        )
        .unwrap()
        .unwrap();
    assert_eq!(
        pointer(diff.new_large),
        annexed,
        "unchanged content keeps its key"
    );
    assert_eq!(
        source_text(diff.new_source.as_ref()).as_deref(),
        Some("hello")
    );

    fs::write(repo.join("a.bin"), "edited content\n").unwrap();
    let diff = opened
        .diff_file_text(
            &unstaged("a.bin"),
            None,
            &gitcomet_core::services::CancellationToken::new(),
        )
        .unwrap()
        .unwrap();
    assert_eq!(
        pointer(diff.new_large),
        None,
        "an edit has no key until it is added"
    );
    assert_eq!(
        source_text(diff.new_source.as_ref()).as_deref(),
        Some("edited content\n")
    );

    let bytes = 4 * 1024 * 1024 * 1024;
    fs::File::create(repo.join("a.bin"))
        .unwrap()
        .set_len(bytes)
        .unwrap();
    let diff = opened
        .diff_file_text(
            &unstaged("a.bin"),
            None,
            &gitcomet_core::services::CancellationToken::new(),
        )
        .unwrap()
        .unwrap();
    let (old, new) = (diff.old_source.unwrap(), diff.new_source.unwrap());
    assert_ne!(
        old.identity, new.identity,
        "a huge edit must not equal the index"
    );
    assert!(
        fs::metadata(&new.path).unwrap().len() < 1024,
        "never copied"
    );
    assert_eq!(
        diff.new_large.unwrap().content,
        LargeFileContent::TooLarge { bytes }
    );
}

/// With content in the store and the worktree, the diff shows the real text
/// on both sides instead of two pointers.
#[test]
fn lfs_text_diff_reads_real_content_when_present() {
    if !git_lfs_available() {
        return;
    }
    let dir = tempfile::tempdir().unwrap();
    let repo = dir.path().join("repo");
    init_lfs_repo(&repo);
    fs::write(repo.join("a.bin"), b"new large contents\n").unwrap();

    let opened = GixBackend.open(&repo).unwrap();
    let diff = opened
        .diff_file_text(
            &unstaged("a.bin"),
            None,
            &gitcomet_core::services::CancellationToken::new(),
        )
        .unwrap()
        .unwrap();
    let (old, new) = (
        diff.old_large.clone().unwrap(),
        diff.new_large.clone().unwrap(),
    );
    assert_eq!(
        (old.content, new.content),
        (LargeFileContent::Available, LargeFileContent::Available)
    );
    assert_eq!(
        source_text(diff.old_source.as_ref()).as_deref(),
        Some("large file contents\n")
    );
    assert_eq!(
        source_text(diff.new_source.as_ref()).as_deref(),
        Some("new large contents\n")
    );
    assert!(gitcomet_core::large_files::large_file_sides_show_content(
        Some(&old),
        Some(&new)
    ));

    let plain = opened
        .diff_file_text(
            &unstaged("notes.txt"),
            None,
            &gitcomet_core::services::CancellationToken::new(),
        )
        .unwrap()
        .unwrap();
    assert!(plain.old_large.is_none() && plain.new_large.is_none());
}

/// A pointer-only checkout with an empty store: both sides are pointers and
/// the card, not a pointer diff, must explain the file.
#[test]
fn lfs_text_diff_reports_missing_content() {
    if !git_lfs_available() {
        return;
    }
    let dir = tempfile::tempdir().unwrap();
    let repo = dir.path().join("repo");
    init_lfs_repo(&repo);
    let pointer = git_stdout_raw(&repo, &["cat-file", "blob", "HEAD:a.bin"]);
    fs::remove_dir_all(repo.join(".git/lfs/objects")).unwrap();
    fs::write(repo.join("a.bin"), pointer.replace("size 20", "size 21")).unwrap();

    let opened = GixBackend.open(&repo).unwrap();
    let diff = opened
        .diff_file_text(
            &unstaged("a.bin"),
            None,
            &gitcomet_core::services::CancellationToken::new(),
        )
        .unwrap()
        .unwrap();
    let old = diff.old_large.clone().expect("old side is a pointer");
    let new = diff.new_large.clone().expect("new side is a pointer");
    assert_eq!(old.content, LargeFileContent::MissingLocally);
    assert_eq!(new.content, LargeFileContent::MissingLocally);
    assert_eq!(
        (old.pointer.size(), new.pointer.size()),
        (Some(20), Some(21))
    );
    assert!(!gitcomet_core::large_files::large_file_sides_show_content(
        Some(&old),
        Some(&new)
    ));
}

#[test]
fn external_diff_resolves_crlf_lfs_pointers_and_reports_missing_content() {
    let dir = tempfile::tempdir().unwrap();
    let root = dir.path();
    init_repo(root);
    run_git(root, &["config", "core.autocrlf", "true"]);
    fs::write(root.join(".gitattributes"), "*.bin filter=lfs\n").unwrap();
    let oid = "2cf24dba5fb0a30e26e83b2ac5b9e29e1b161e5c1fa7425e73043362938b9824";
    let pointer = format!("version https://git-lfs.github.com/spec/v1\noid sha256:{oid}\nsize 5\n");
    fs::write(root.join("a.bin"), &pointer).unwrap();
    run_git(root, &["add", "."]);
    run_git(root, &["commit", "-qm", "pointer"]);
    fs::write(root.join("a.bin"), pointer.replace('\n', "\r\n")).unwrap();
    let object = root.join(".git/lfs/objects/2c/f2").join(oid);
    fs::create_dir_all(object.parent().unwrap()).unwrap();
    fs::write(&object, b"hello").unwrap();
    let repo = GixBackend.open(root).unwrap();
    let compare = |directory: &Path| {
        repo.write_external_diff(
            &unstaged("a.bin"),
            FileStatusKind::Modified,
            directory,
            &CancellationToken::new(),
        )
    };
    let snapshots = tempfile::tempdir().unwrap();
    let files = compare(snapshots.path()).unwrap();
    assert_eq!(fs::read(files.old).unwrap(), b"hello");
    assert_eq!(fs::read(files.new).unwrap(), b"hello");
    fs::remove_file(object).unwrap();
    let snapshots = tempfile::tempdir().unwrap();
    let error = compare(snapshots.path()).unwrap_err();
    assert!(error.to_string().contains("unavailable"), "{error}");
}

#[test]
fn external_diff_uses_local_lfs_content_above_the_text_preview_limit() {
    if !git_lfs_available() {
        return;
    }
    let repo = tempfile::tempdir().unwrap();
    let root = repo.path();
    init_lfs_repo(root);
    let payload = vec![0x5a; 17 * 1024 * 1024];
    fs::write(root.join("a.bin"), &payload).unwrap();
    run_git(root, &["add", "a.bin"]);
    let pointer = git_stdout_raw(root, &["cat-file", "blob", ":a.bin"]);
    let staged = gitcomet_core::lfs::parse_pointer(pointer.as_bytes()).expect("staged LFS pointer");
    assert_eq!(staged.size, payload.len() as u64, "staged payload size");
    let assert_content = |path: &Path| {
        let actual = fs::read(path).unwrap();
        if actual != payload {
            // Distinguish an incorrect fixture object from a pointer left in
            // the snapshot, without printing a 17 MiB assertion diff.
            let object = root
                .join(".git/lfs")
                .join(gitcomet_core::lfs::object_relative_path(&staged.oid));
            let stored = fs::read(object).map(|data| data == payload);
            panic!(
                "wrong content in {path:?}, expected {} bytes, got {}, raw pointer = {}, local object matches payload = {stored:?}",
                payload.len(),
                actual.len(),
                actual == pointer.as_bytes(),
            );
        }
    };
    fs::write(root.join("a.bin"), b"new payload").unwrap();
    let opened = GixBackend.open(root).unwrap();
    let compare = |directory: &Path| {
        opened.write_external_diff(
            &unstaged("a.bin"),
            FileStatusKind::Modified,
            directory,
            &CancellationToken::new(),
        )
    };
    let snapshots = tempfile::tempdir().unwrap();
    let files = compare(snapshots.path()).unwrap();
    assert_content(&files.old);
    assert_eq!(fs::read(files.new).unwrap(), b"new payload");

    fs::write(root.join("a.bin"), &pointer).unwrap();
    let snapshots = tempfile::tempdir().unwrap();
    let files = compare(snapshots.path()).unwrap();
    assert_content(&files.old);
    assert_content(&files.new);

    fs::remove_dir_all(root.join(".git/lfs/objects")).unwrap();
    let snapshots = tempfile::tempdir().unwrap();
    let error = compare(snapshots.path()).unwrap_err();
    assert!(error.to_string().contains("unavailable"), "{error}");
}

#[test]
fn lfs_image_diff_decodes_both_sides_from_the_store() {
    if !git_lfs_available() {
        return;
    }
    let dir = tempfile::tempdir().unwrap();
    let repo = dir.path().join("repo");
    init_lfs_repo(&repo);
    fs::write(
        repo.join(".gitattributes"),
        "*.png filter=lfs diff=lfs merge=lfs -text\n",
    )
    .unwrap();
    let before = b"\x89PNG\r\n\x1a\nbefore".to_vec();
    let after = b"\x89PNG\r\n\x1a\nafter".to_vec();
    fs::write(repo.join("pic.png"), &before).unwrap();
    run_git(&repo, &["add", "."]);
    run_git(&repo, &["commit", "-qm", "image"]);
    fs::write(repo.join("pic.png"), &after).unwrap();
    run_git(&repo, &["add", "pic.png"]);

    let opened = GixBackend.open(&repo).unwrap();
    let image = opened
        .diff_file_image(
            &DiffTarget::working_tree(PathBuf::from("pic.png"), DiffArea::Staged),
            &gitcomet_core::services::CancellationToken::new(),
        )
        .unwrap()
        .unwrap();
    assert_eq!(
        image.old.as_deref(),
        Some(before.as_slice()),
        "HEAD side from the store"
    );
    assert_eq!(
        image.new.as_deref(),
        Some(after.as_slice()),
        "index side from the store"
    );
}

#[test]
fn commit_file_rows_carry_large_file_state() {
    if !git_lfs_available() {
        return;
    }
    let dir = tempfile::tempdir().unwrap();
    let repo = dir.path().join("repo");
    init_lfs_repo(&repo);
    let head = git_stdout(&repo, &["rev-parse", "HEAD"]);

    let opened = GixBackend.open(&repo).unwrap();
    let details = opened
        .commit_details(&gitcomet_core::domain::CommitId(head.into()))
        .unwrap();
    let file = |name: &str| {
        details
            .files
            .iter()
            .find(|file| file.path == Path::new(name))
            .unwrap_or_else(|| panic!("{name} in {:?}", details.files))
    };
    let lfs = file("a.bin")
        .large_file
        .clone()
        .expect("a.bin is an LFS pointer");
    assert_eq!(lfs.pointer.size(), Some(20));
    assert_eq!(lfs.in_local_store, Some(true));
    assert!(file("notes.txt").large_file.is_none());
    assert!(file(".gitattributes").large_file.is_none());
}

fn file_url(path: &Path) -> String {
    // git-lfs rejects `file://C:\...`; drive paths need `file:///C:/...`.
    let path = path.to_string_lossy().replace('\\', "/");
    if path.starts_with('/') {
        format!("file://{path}")
    } else {
        format!("file:///{path}")
    }
}

fn run_lfs(repo: &Path, command: gitcomet_core::large_files::LargeFileCommand) -> String {
    let opened = GixBackend.open(repo).unwrap();
    let output = opened
        .run_large_file_command(&command)
        .unwrap_or_else(|e| panic!("{command:?}: {e}"));
    format!("{}{}", output.stdout, output.stderr)
}

/// `git config diff.lfs.textconv cat` is the recipe Git LFS documents for
/// text diffs. The payload view already covers it, pruned objects included.
#[test]
fn lfs_textconv_recipe_keeps_the_large_file_view() {
    if !git_lfs_available() {
        return;
    }
    let dir = tempfile::tempdir().unwrap();
    let repo = dir.path().join("repo");
    init_lfs_repo(&repo);
    run_git(&repo, &["config", "diff.lfs.textconv", "cat"]);
    fs::write(repo.join("a.bin"), b"edited contents\n").unwrap();
    let cancel = CancellationToken::new();

    let diff = GixBackend
        .open(&repo)
        .unwrap()
        .diff_file_text(&unstaged("a.bin"), None, &cancel)
        .unwrap()
        .unwrap();
    assert_eq!(
        source_text(diff.old_source.as_ref()).as_deref(),
        Some("large file contents\n")
    );
    assert_eq!(diff.old_large.unwrap().content, LargeFileContent::Available);

    fs::remove_dir_all(repo.join(".git/lfs/objects")).unwrap();
    let diff = GixBackend
        .open(&repo)
        .unwrap()
        .diff_file_text(&unstaged("a.bin"), None, &cancel)
        .expect("a pruned payload is not downloaded to show a diff")
        .unwrap();
    assert_eq!(
        diff.old_large.unwrap().content,
        LargeFileContent::MissingLocally
    );
}

fn configure_lfs_filters(repo: &Path) {
    for (key, value) in [
        ("filter.lfs.process", "git-lfs filter-process"),
        ("filter.lfs.clean", "git-lfs clean -- %f"),
        ("filter.lfs.smudge", "git-lfs smudge -- %f"),
        ("filter.lfs.required", "true"),
    ] {
        run_git(repo, &["config", key, value]);
    }
}

#[test]
fn bare_conversion_materializes_local_lfs_content_through_required_process_filter() {
    if !git_lfs_available() {
        return;
    }
    let directory = tempfile::tempdir().unwrap();
    let source = directory.path().join("source");
    let root = directory.path().join("bare.git");
    init_lfs_repo(&source);
    run_git(
        directory.path(),
        &[
            "clone",
            "--bare",
            source.to_str().unwrap(),
            root.to_str().unwrap(),
        ],
    );
    configure_lfs_filters(&root);
    run_git(&root, &["lfs", "fetch", "--all", "origin"]);
    run_git(&root, &["config", "filter.lfs.smudge", "exit 7"]);
    let repo = GixBackend.open(&root).unwrap();
    let preview = repo.preview_disable_bare_mode().unwrap();
    repo.disable_bare_mode(&preview).unwrap();
    assert_eq!(
        fs::read(root.join("a.bin")).unwrap(),
        b"large file contents\n"
    );
    assert_eq!(git_stdout_raw(&root, &["status", "--porcelain=v1"]), "");
    assert_eq!(
        git_stdout(&root, &["config", "--get-all", "core.bare"]),
        "false"
    );
}

/// End to end over a `file://` remote (git-lfs's standalone adapter): push
/// every object, clone without content, then download one path by name.
#[test]
fn lfs_push_all_then_pull_downloads_only_the_named_path() {
    if !git_lfs_available() {
        return;
    }
    let dir = tempfile::tempdir().unwrap();
    let repo = dir.path().join("repo");
    let remote = dir.path().join("remote.git");
    init_lfs_repo(&repo);
    fs::write(repo.join("b.bin"), b"second large file\n").unwrap();
    run_git(&repo, &["add", "b.bin"]);
    run_git(&repo, &["commit", "-qm", "second"]);
    run_git(
        dir.path(),
        &["init", "-q", "--bare", remote.to_str().unwrap()],
    );
    run_git(&repo, &["remote", "add", "origin", &file_url(&remote)]);
    run_git(&repo, &["push", "-q", "origin", "HEAD:refs/heads/main"]);
    run_lfs(
        &repo,
        gitcomet_core::large_files::LargeFileCommand::LfsPushAll {
            remote: "origin".into(),
        },
    );

    let clone = dir.path().join("clone");
    run_git(
        dir.path(),
        &[
            "clone",
            "-q",
            "--branch",
            "main",
            &file_url(&remote),
            clone.to_str().unwrap(),
        ],
    );
    configure_lfs_filters(&clone);
    let pointer = |name: &str| fs::read_to_string(clone.join(name)).unwrap();
    assert!(
        pointer("a.bin").starts_with("version https://git-lfs"),
        "cloned without smudge"
    );

    run_lfs(
        &clone,
        gitcomet_core::large_files::LargeFileCommand::LfsPull {
            paths: vec![PathBuf::from("a.bin")],
        },
    );
    assert_eq!(pointer("a.bin"), "large file contents\n");
    assert!(
        pointer("b.bin").starts_with("version https://git-lfs"),
        "only the named path is downloaded"
    );
    let status = git_stdout_raw(&clone, &["status", "--porcelain"]);
    assert!(
        status.trim().is_empty(),
        "checkout leaves a clean tree: {status}"
    );
}

#[test]
fn lfs_track_writes_attributes_and_converts_existing_files() {
    if !git_lfs_available() {
        return;
    }
    let dir = tempfile::tempdir().unwrap();
    let repo = dir.path().join("repo");
    init_lfs_repo(&repo);
    fs::write(repo.join("scene.blend"), b"binary scene\n").unwrap();
    run_git(&repo, &["add", "scene.blend"]);
    run_git(&repo, &["commit", "-qm", "scene in git"]);

    run_lfs(
        &repo,
        gitcomet_core::large_files::LargeFileCommand::LfsTrack {
            patterns: vec!["*.blend".into()],
            filename: false,
            lockable: true,
            renormalize: vec![PathBuf::from("scene.blend")],
        },
    );
    let attributes = fs::read_to_string(repo.join(".gitattributes")).unwrap();
    assert!(
        attributes.contains("*.blend filter=lfs diff=lfs merge=lfs -text lockable"),
        "{attributes}"
    );
    let staged = git_stdout_raw(&repo, &["cat-file", "blob", ":scene.blend"]);
    assert!(
        staged.starts_with("version https://git-lfs"),
        "renormalized: {staged}"
    );
    let staged_names = git_stdout_raw(&repo, &["diff", "--cached", "--name-only"]);
    assert!(staged_names.contains(".gitattributes"), "{staged_names}");
}

#[test]
fn lfs_install_local_configures_filters_and_hooks() {
    if !git_lfs_available() {
        return;
    }
    let dir = tempfile::tempdir().unwrap();
    let repo = dir.path().join("repo");
    init_repo(&repo);
    run_lfs(
        &repo,
        gitcomet_core::large_files::LargeFileCommand::LfsInstall,
    );
    assert_eq!(
        git_stdout(&repo, &["config", "--local", "filter.lfs.process"]),
        "git-lfs filter-process"
    );
    assert!(repo.join(".git/hooks/pre-push").is_file());
    let opened = GixBackend.open(&repo).unwrap();
    assert!(
        opened
            .large_file_support(&CancellationToken::new())
            .unwrap()
            .lfs
            .filter_configured
    );
}

#[test]
fn lfs_first_tracking_stages_new_attributes_with_the_pointer() {
    if !git_lfs_available() {
        return;
    }
    let dir = tempfile::tempdir().unwrap();
    let repo = dir.path();
    init_repo(repo);
    configure_lfs_filters(repo);
    fs::write(
        repo.join("scene.blend"),
        b"scene previously stored in Git\n",
    )
    .unwrap();
    run_git(repo, &["add", "."]);
    run_git(repo, &["commit", "-qm", "ordinary file"]);
    run_lfs(
        repo,
        gitcomet_core::large_files::LargeFileCommand::LfsTrack {
            patterns: vec!["*.blend".into()],
            filename: false,
            lockable: false,
            renormalize: vec!["scene.blend".into()],
        },
    );
    let names = git_stdout_raw(repo, &["diff", "--cached", "--name-only"]);
    assert!(
        names.lines().any(|name| name == ".gitattributes"),
        "attributes must accompany the pointer: {names}"
    );
    assert!(git_stdout_raw(repo, &["show", ":scene.blend"]).starts_with("version https://git-lfs"));
}

#[test]
fn lfs_tracking_a_literal_filename_does_not_track_a_glob_match() {
    if !git_lfs_available() {
        return;
    }
    let dir = tempfile::tempdir().unwrap();
    let repo = dir.path();
    init_lfs_repo(repo);
    let selected = "project [1].blend";
    let other = "project 1.blend";
    for name in [selected, other] {
        fs::write(repo.join(name), "ordinary file\n").unwrap();
    }
    run_git(repo, &["add", "."]);
    run_git(repo, &["commit", "-qm", "unmanaged files"]);
    fs::write(repo.join(other), "unstaged changes must stay unstaged\n").unwrap();
    run_lfs(
        repo,
        gitcomet_core::large_files::LargeFileCommand::LfsTrack {
            patterns: vec![format!("/{selected}")],
            filename: true,
            lockable: false,
            renormalize: vec![selected.into()],
        },
    );
    let attributes = git_stdout_raw(repo, &["check-attr", "filter", "--", selected, other]);
    assert!(
        attributes.contains("project [1].blend: filter: lfs"),
        "{attributes}"
    );
    assert!(
        attributes.contains("project 1.blend: filter: unspecified"),
        "{attributes}"
    );
    assert!(
        git_stdout_raw(repo, &["show", &format!(":{selected}")])
            .starts_with("version https://git-lfs")
    );
    assert_eq!(
        git_stdout_raw(repo, &["show", &format!(":{other}")]),
        "ordinary file\n"
    );
}

/// Three revisions ensure a historical download cannot pass by fetching HEAD.
fn seed_lfs_history(root: &Path) -> (PathBuf, String) {
    // The backend canonicalizes its workdir (macOS /private/var, Windows long
    // names), so absolute paths the tests pass must be canonical too.
    let root = &canonicalize_or_original(root.to_path_buf());
    let repo = root.join("source");
    init_lfs_repo(&repo);
    fs::write(repo.join("a.bin"), "middle version\n").unwrap();
    run_git(&repo, &["add", "a.bin"]);
    run_git(&repo, &["commit", "-qm", "middle"]);
    let middle = git_stdout(&repo, &["rev-parse", "HEAD"]);
    fs::write(repo.join("a.bin"), "current version\n").unwrap();
    run_git(&repo, &["add", "a.bin"]);
    run_git(&repo, &["commit", "-qm", "current"]);
    let remote = root.join("remote.git");
    run_git(root, &["init", "-q", "--bare", remote.to_str().unwrap()]);
    run_git(&repo, &["remote", "add", "origin", &file_url(&remote)]);
    run_git(&repo, &["push", "-q", "origin", "HEAD:refs/heads/main"]);
    run_lfs(
        &repo,
        gitcomet_core::large_files::LargeFileCommand::LfsPushAll {
            remote: "origin".into(),
        },
    );
    (remote, middle)
}

fn clone_lfs_remote(root: &Path, remote: &Path) -> PathBuf {
    let root = &canonicalize_or_original(root.to_path_buf());
    let clone = root.join("clone");
    run_git(
        root,
        &[
            "clone",
            "-q",
            "--branch",
            "main",
            &file_url(remote),
            clone.to_str().unwrap(),
        ],
    );
    configure_lfs_filters(&clone);
    clone
}

fn clone_lfs_history(root: &Path) -> (PathBuf, String) {
    let (remote, middle) = seed_lfs_history(root);
    let clone = clone_lfs_remote(root, &remote);
    (clone, middle)
}

/// "Fetch LFS objects for all refs" stores every version the history names
/// and leaves the checkout alone.
#[test]
fn lfs_fetch_all_stores_every_version_without_checkout() {
    if !git_lfs_available() {
        return;
    }
    let dir = tempfile::tempdir().unwrap();
    let (repo, middle) = clone_lfs_history(dir.path());
    let checkout = fs::read(repo.join("a.bin")).unwrap();
    run_lfs(
        &repo,
        gitcomet_core::large_files::LargeFileCommand::LfsFetchAll,
    );
    for rev in ["HEAD", middle.as_str(), "HEAD~2"] {
        let pointer = git_stdout_raw(&repo, &["show", &format!("{rev}:a.bin")]);
        let oid = pointer
            .lines()
            .find_map(|line| line.strip_prefix("oid sha256:"))
            .unwrap_or_else(|| panic!("{rev}:a.bin is not a pointer: {pointer}"));
        let object = repo
            .join(".git/lfs/objects")
            .join(&oid[..2])
            .join(&oid[2..4])
            .join(oid);
        assert!(object.is_file(), "{rev}'s version was not fetched");
    }
    assert_eq!(fs::read(repo.join("a.bin")).unwrap(), checkout);
}

#[test]
fn lfs_explicit_download_overrides_fetch_exclusions() {
    if !git_lfs_available() {
        return;
    }
    let dir = tempfile::tempdir().unwrap();
    let (repo, _) = clone_lfs_history(dir.path());
    run_git(&repo, &["config", "lfs.fetchexclude", "*.bin"]);
    run_lfs(
        &repo,
        gitcomet_core::large_files::LargeFileCommand::LfsPull {
            paths: vec!["a.bin".into()],
        },
    );
    assert_eq!(
        fs::read_to_string(repo.join("a.bin")).unwrap(),
        "current version\n"
    );
    assert_eq!(
        git_stdout(&repo, &["config", "lfs.fetchexclude"]),
        "*.bin",
        "the override must not change user configuration"
    );
}

#[test]
fn lfs_positional_fetch_preserves_default_remote_selection() {
    use gitcomet_core::large_files::LargeFileCommand;
    if !git_lfs_available() {
        return;
    }
    // Share only the immutable remote; every scenario gets its own config,
    // index, worktree and LFS object store.
    let seed = tempfile::tempdir().unwrap();
    let (remote, middle) = seed_lfs_history(seed.path());
    for selection in ["single", "lfsdefault", "branch"] {
        let dir = tempfile::tempdir().unwrap();
        let repo = clone_lfs_remote(dir.path(), &remote);
        run_git(&repo, &["remote", "rename", "origin", "upstream"]);
        run_git(&repo, &["config", "--unset", "branch.main.remote"]);
        if selection != "single" {
            run_git(
                &repo,
                &[
                    "remote",
                    "add",
                    "decoy",
                    &file_url(&dir.path().join("absent.git")),
                ],
            );
            run_git(
                &repo,
                &[
                    "config",
                    "remote.lfsdefault",
                    if selection == "branch" {
                        "decoy"
                    } else {
                        "upstream"
                    },
                ],
            );
        }
        if selection == "branch" {
            run_git(&repo, &["config", "branch.main.remote", "upstream"]);
        }
        let opened = GixBackend.open(&repo).unwrap();
        let target = DiffTarget::commit(
            gitcomet_core::domain::CommitId(middle.as_str().into()),
            "a.bin".into(),
        );
        opened
            .run_large_file_command(&LargeFileCommand::LfsFetchForDiff {
                target: target.clone(),
            })
            .unwrap();
        let diff = opened
            .diff_file_text(
                &target,
                None,
                &gitcomet_core::services::CancellationToken::new(),
            )
            .unwrap()
            .unwrap();
        assert_eq!(
            source_text(diff.new_source.as_ref()).as_deref(),
            Some("middle version\n"),
            "{selection}"
        );
    }
}

#[test]
fn lfs_diff_download_fetches_both_historical_sides_without_checkout() {
    if !git_lfs_available() {
        return;
    }
    let dir = tempfile::tempdir().unwrap();
    let (repo, middle) = clone_lfs_history(dir.path());
    run_git(&repo, &["config", "lfs.fetchexclude", "*.bin"]);
    let before = fs::read(repo.join("a.bin")).unwrap();
    let target = DiffTarget::commit(
        gitcomet_core::domain::CommitId(middle.into()),
        "a.bin".into(),
    );
    let opened = GixBackend.open(&repo).unwrap();
    let diff = opened
        .diff_file_text(
            &target,
            None,
            &gitcomet_core::services::CancellationToken::new(),
        )
        .unwrap()
        .unwrap();
    assert_eq!(
        diff.old_large.unwrap().content,
        LargeFileContent::MissingLocally
    );
    assert_eq!(
        diff.new_large.unwrap().content,
        LargeFileContent::MissingLocally
    );
    run_lfs(
        &repo,
        gitcomet_core::large_files::LargeFileCommand::LfsFetchForDiff {
            target: target.clone(),
        },
    );
    let diff = opened
        .diff_file_text(
            &target,
            None,
            &gitcomet_core::services::CancellationToken::new(),
        )
        .unwrap()
        .unwrap();
    assert_eq!(
        source_text(diff.old_source.as_ref()).as_deref(),
        Some("large file contents\n")
    );
    assert_eq!(
        source_text(diff.new_source.as_ref()).as_deref(),
        Some("middle version\n")
    );
    assert_eq!(
        fs::read(repo.join("a.bin")).unwrap(),
        before,
        "history downloads must not check out the current file"
    );
}

#[test]
fn lfs_added_and_deleted_previews_show_payloads() {
    if !git_lfs_available() {
        return;
    }
    use gitcomet_core::domain::DiffPreviewTextSide;
    let dir = tempfile::tempdir().unwrap();
    let repo = dir.path();
    init_lfs_repo(repo);
    fs::write(repo.join("new.bin"), "new content\n").unwrap();
    run_git(repo, &["add", "new.bin"]);
    run_git(repo, &["rm", "a.bin"]);
    let opened = GixBackend.open(repo).unwrap();
    for (path, side, expected) in [
        ("new.bin", DiffPreviewTextSide::New, "new content\n"),
        ("a.bin", DiffPreviewTextSide::Old, "large file contents\n"),
    ] {
        let target = DiffTarget::working_tree(path.into(), DiffArea::Staged);
        let preview = opened
            .diff_preview_text_file(
                &target,
                side,
                &gitcomet_core::services::CancellationToken::new(),
            )
            .unwrap()
            .unwrap();
        assert_eq!(
            preview.large_file.as_ref().unwrap().content,
            LargeFileContent::Available
        );
        assert_eq!(
            fs::read_to_string(preview.path).unwrap(),
            expected,
            "{path}"
        );
    }
}

#[test]
fn lfs_missing_images_do_not_send_pointer_text_to_the_decoder() {
    if !git_lfs_available() {
        return;
    }
    let dir = tempfile::tempdir().unwrap();
    let repo = dir.path();
    init_lfs_repo(repo);
    fs::write(
        repo.join(".gitattributes"),
        "*.png filter=lfs diff=lfs merge=lfs -text\n",
    )
    .unwrap();
    fs::write(repo.join("pic.png"), b"\x89PNG\r\n\x1a\nimage").unwrap();
    run_git(repo, &["add", "."]);
    run_git(repo, &["commit", "-qm", "image"]);
    fs::remove_dir_all(repo.join(".git/lfs/objects")).unwrap();
    let target = DiffTarget::commit(
        gitcomet_core::domain::CommitId(git_stdout(repo, &["rev-parse", "HEAD"]).into()),
        "pic.png".into(),
    );
    let opened = GixBackend.open(repo).unwrap();
    let image = opened
        .diff_file_image(&target, &gitcomet_core::services::CancellationToken::new())
        .unwrap()
        .unwrap();
    assert_eq!(
        image.new_large.as_ref().unwrap().content,
        LargeFileContent::MissingLocally
    );
    assert!(
        image.new.is_none(),
        "missing image bytes must be described by the card instead of decoded as an image"
    );
}

#[test]
fn lfs_diff_download_handles_root_commits_and_revision_ranges() {
    if !git_lfs_available() {
        return;
    }
    let dir = tempfile::tempdir().unwrap();
    let (repo, _) = clone_lfs_history(dir.path());
    let root = gitcomet_core::domain::CommitId(git_stdout(&repo, &["rev-parse", "HEAD~2"]).into());
    let head = gitcomet_core::domain::CommitId(git_stdout(&repo, &["rev-parse", "HEAD"]).into());
    let before = fs::read(repo.join("a.bin")).unwrap();
    let opened = GixBackend.open(&repo).unwrap();
    let root_target = DiffTarget::commit(root.clone(), "a.bin".into());
    run_lfs(
        &repo,
        gitcomet_core::large_files::LargeFileCommand::LfsFetchForDiff {
            target: root_target.clone(),
        },
    );
    let preview = opened
        .diff_preview_text_file(
            &root_target,
            gitcomet_core::domain::DiffPreviewTextSide::New,
            &gitcomet_core::services::CancellationToken::new(),
        )
        .unwrap()
        .unwrap();
    assert_eq!(
        fs::read_to_string(preview.path).unwrap(),
        "large file contents\n"
    );
    let range = DiffTarget::commit_range(root, Some(head), Some("a.bin".into()));
    run_lfs(
        &repo,
        gitcomet_core::large_files::LargeFileCommand::LfsFetchForDiff {
            target: range.clone(),
        },
    );
    let diff = opened
        .diff_file_text(
            &range,
            None,
            &gitcomet_core::services::CancellationToken::new(),
        )
        .unwrap()
        .unwrap();
    assert_eq!(
        source_text(diff.old_source.as_ref()).as_deref(),
        Some("large file contents\n")
    );
    assert_eq!(
        source_text(diff.new_source.as_ref()).as_deref(),
        Some("current version\n")
    );
    assert_eq!(fs::read(repo.join("a.bin")).unwrap(), before);
}

#[test]
fn lfs_images_use_the_image_size_limit_instead_of_the_text_limit() {
    if !git_lfs_available() {
        return;
    }
    let dir = tempfile::tempdir().unwrap();
    let repo = dir.path();
    init_lfs_repo(repo);
    fs::write(
        repo.join(".gitattributes"),
        "*.png filter=lfs diff=lfs merge=lfs -text\n",
    )
    .unwrap();
    let mut bytes = vec![0; 17 * 1024 * 1024];
    bytes[..8].copy_from_slice(b"\x89PNG\r\n\x1a\n");
    fs::write(repo.join("large.png"), &bytes).unwrap();
    run_git(repo, &["add", "."]);
    let opened = GixBackend.open(repo).unwrap();
    let target = DiffTarget::working_tree("large.png".into(), DiffArea::Staged);
    let text = opened
        .diff_file_text(
            &target,
            None,
            &gitcomet_core::services::CancellationToken::new(),
        )
        .unwrap()
        .unwrap();
    assert!(matches!(
        text.new_large.unwrap().content,
        LargeFileContent::TooLarge { .. }
    ));
    let image = opened
        .diff_file_image(&target, &gitcomet_core::services::CancellationToken::new())
        .unwrap()
        .unwrap();
    assert_eq!(
        image.new_large.unwrap().content,
        LargeFileContent::Available
    );
    assert_eq!(image.new.unwrap(), bytes);
}

#[test]
fn lfs_named_checkout_treats_glob_characters_literally() {
    if !git_lfs_available() {
        return;
    }
    for (selected, other) in [
        ("a[1].bin", "a1.bin"),
        // Windows cannot name files with trailing blanks or backslashes.
        #[cfg(unix)]
        ("clip.bin ", "clip.bin"),
        #[cfg(unix)]
        ("clip.bin\t", "clip.bin"),
        #[cfg(unix)]
        ("clip.bin\\", "clip.bin"),
    ] {
        let dir = tempfile::tempdir().unwrap();
        let repo = dir.path().join("repo");
        init_lfs_repo(&repo);
        fs::write(repo.join(".gitattributes"), "*.bin* filter=lfs\n").unwrap();
        for name in [selected, other] {
            fs::write(repo.join(name), format!("{name} content\n")).unwrap();
        }
        run_git(&repo, &["add", "."]);
        run_git(&repo, &["commit", "-qm", "named files"]);
        let remote = dir.path().join("remote.git");
        run_git(
            dir.path(),
            &["init", "-q", "--bare", remote.to_str().unwrap()],
        );
        run_git(&repo, &["remote", "add", "origin", &file_url(&remote)]);
        run_git(&repo, &["push", "-q", "-u", "origin", "HEAD:main"]);
        run_lfs(
            &repo,
            gitcomet_core::large_files::LargeFileCommand::LfsPushAll {
                remote: "origin".into(),
            },
        );
        for name in [selected, other] {
            fs::write(
                repo.join(name),
                git_stdout_raw(&repo, &["show", &format!("HEAD:{name}")]),
            )
            .unwrap();
        }
        run_lfs(
            &repo,
            gitcomet_core::large_files::LargeFileCommand::LfsPull {
                paths: vec![selected.into()],
            },
        );
        assert_eq!(
            fs::read_to_string(repo.join(selected)).unwrap(),
            format!("{selected} content\n")
        );
        assert!(
            fs::read_to_string(repo.join(other))
                .unwrap()
                .starts_with("version https://git-lfs"),
            "only the named file may be checked out"
        );
    }
}

/// Where `git annex contentlocation` puts `ANNEX_KEY` in a non-bare repo
/// (`hashdirmixed`, two levels) and in bare or crippled ones (`hashdirlower`).
const ANNEX_KEY_MIXED_DIR: &str = "V7/pK";
const ANNEX_KEY_LOWER_DIR: &str = "c79/e4f";
const OTHER_ANNEX_KEY: &str =
    "SHA256E-s3--ba7816bf8f01cfea414140de5dae2223b00361a396177a9cb410ff61f20015ad.bin";

/// Unlocked annex content lives at a path git-annex derives from the key, so
/// presence is read from the store: status never runs git-annex for it, and
/// the answer is the same where git-annex is not installed.
#[test]
fn unlocked_annex_presence_is_read_from_the_object_store() {
    let dir = tempfile::tempdir().unwrap();
    let repo = dir.path().join("repo");
    init_repo(&repo);
    let object = |hash_dir: &str, key: &str| {
        let dir = repo.join(format!(".git/annex/objects/{hash_dir}/{key}"));
        fs::create_dir_all(&dir).unwrap();
        fs::write(dir.join(key), b"hello").unwrap();
    };
    object(ANNEX_KEY_MIXED_DIR, ANNEX_KEY);
    let pointer = |key: &str| format!("/annex/objects/{key}\n");
    fs::write(repo.join("present.bin"), pointer(ANNEX_KEY)).unwrap();
    fs::write(repo.join("absent.bin"), pointer(OTHER_ANNEX_KEY)).unwrap();
    run_git(&repo, &["add", "."]);

    let (status, opened) = status(&repo);
    let files = opened
        .uncommitted_large_files_for_status(&status, &CancellationToken::new())
        .unwrap();
    let presence = |name: &str| files.staged[Path::new(name)].in_local_store;
    assert_eq!(presence("present.bin"), Some(true));
    assert_eq!(presence("absent.bin"), Some(false));

    // Bare and crippled-filesystem repos use the lower-case layout.
    fs::remove_dir_all(repo.join(".git/annex/objects")).unwrap();
    object(ANNEX_KEY_LOWER_DIR, ANNEX_KEY);
    let files = opened
        .uncommitted_large_files_for_status(&status, &CancellationToken::new())
        .unwrap();
    assert_eq!(
        files.staged[Path::new("present.bin")].in_local_store,
        Some(true)
    );
}

/// `git reset --soft` (or a merge) leaves an index pointer HEAD does not
/// have. Downloading content for a staged diff must fetch that side too.
#[test]
fn lfs_diff_download_fetches_the_index_side_of_a_staged_diff() {
    if !git_lfs_available() {
        return;
    }
    let dir = tempfile::tempdir().unwrap();
    let (repo, _) = clone_lfs_history(dir.path());
    run_git(&repo, &["config", "lfs.fetchexclude", "*.bin"]);
    run_git(&repo, &["reset", "-q", "--soft", "HEAD~1"]);
    // A staged diff must not try to fetch an unrelated worktree object that
    // the remote does not have.
    let worktree = format!(
        "version https://git-lfs.github.com/spec/v1\noid sha256:{}\nsize 12\n",
        "0".repeat(64)
    );
    fs::write(repo.join("a.bin"), &worktree).unwrap();
    let target = DiffTarget::working_tree(PathBuf::from("a.bin"), DiffArea::Staged);
    let opened = GixBackend.open(&repo).unwrap();
    let diff = opened
        .diff_file_text(
            &target,
            None,
            &gitcomet_core::services::CancellationToken::new(),
        )
        .unwrap()
        .unwrap();
    assert_eq!(
        diff.new_large.unwrap().content,
        LargeFileContent::MissingLocally
    );
    run_lfs(
        &repo,
        gitcomet_core::large_files::LargeFileCommand::LfsFetchForDiff {
            target: target.clone(),
        },
    );
    let diff = opened
        .diff_file_text(
            &target,
            None,
            &gitcomet_core::services::CancellationToken::new(),
        )
        .unwrap()
        .unwrap();
    assert_eq!(
        source_text(diff.old_source.as_ref()).as_deref(),
        Some("middle version\n"),
        "HEAD side"
    );
    assert_eq!(
        source_text(diff.new_source.as_ref()).as_deref(),
        Some("current version\n"),
        "index side"
    );
    assert_eq!(fs::read_to_string(repo.join("a.bin")).unwrap(), worktree);
}

#[test]
fn lfs_diff_download_fetches_a_worktree_pointer_absent_from_head_and_index() {
    use gitcomet_core::domain::CommitId;
    use gitcomet_core::large_files::LargeFileCommand;
    if !git_lfs_available() {
        return;
    }
    let seed = tempfile::tempdir().unwrap();
    let (remote, middle) = seed_lfs_history(seed.path());
    for (path, range) in [
        ("a.bin", false),
        ("nested/a [1].bin", false),
        #[cfg(unix)]
        ("clip ", false),
        #[cfg(unix)]
        ("clip\t", false),
        #[cfg(unix)]
        ("clip\\", false),
        ("a.bin", true),
    ] {
        let dir = tempfile::tempdir().unwrap();
        let repo = clone_lfs_remote(dir.path(), &remote);
        let pointer = git_stdout_raw(&repo, &["show", "HEAD~2:a.bin"]);
        run_git(&repo, &["config", "lfs.fetchexclude", "*.bin"]);
        run_git(&repo, &["reset", "-q", "--soft", "HEAD~1"]);
        if path != "a.bin" {
            fs::create_dir(repo.join("nested")).unwrap();
            run_git(&repo, &["mv", "a.bin", path]);
        }
        fs::write(repo.join(path), &pointer).unwrap();
        let index_before = git_stdout_raw(&repo, &["ls-files", "--stage"]);
        let target = if range {
            DiffTarget::commit_range(CommitId(middle.as_str().into()), None, Some(path.into()))
        } else {
            DiffTarget::working_tree(
                if path == "a.bin" {
                    path.into()
                } else {
                    repo.join(path)
                },
                DiffArea::Unstaged,
            )
        };
        let opened = GixBackend.open(&repo).unwrap();
        let diff = opened
            .diff_file_text(
                &target,
                None,
                &gitcomet_core::services::CancellationToken::new(),
            )
            .unwrap()
            .unwrap();
        assert_eq!(
            diff.old_large.unwrap().content,
            LargeFileContent::MissingLocally
        );
        assert_eq!(
            diff.new_large.unwrap().content,
            LargeFileContent::MissingLocally
        );

        opened
            .run_large_file_command(&LargeFileCommand::LfsFetchForDiff {
                target: target.clone(),
            })
            .unwrap();

        let diff = opened
            .diff_file_text(
                &target,
                None,
                &gitcomet_core::services::CancellationToken::new(),
            )
            .unwrap()
            .unwrap();
        assert_eq!(diff.old_large.unwrap().content, LargeFileContent::Available);
        assert_eq!(diff.new_large.unwrap().content, LargeFileContent::Available);
        assert_eq!(
            source_text(diff.old_source.as_ref()).as_deref(),
            Some(if range {
                "middle version\n"
            } else {
                "current version\n"
            })
        );
        assert_eq!(
            source_text(diff.new_source.as_ref()).as_deref(),
            Some("large file contents\n")
        );
        assert_eq!(
            git_stdout_raw(&repo, &["ls-files", "--stage"]),
            index_before
        );
        assert_eq!(fs::read_to_string(repo.join(path)).unwrap(), pointer);
    }
}

#[cfg(unix)]
#[test]
fn lfs_diff_download_does_not_follow_worktree_symlinks() {
    if !git_lfs_available() {
        return;
    }
    let dir = tempfile::tempdir().unwrap();
    let (repo, _) = clone_lfs_history(dir.path());
    // The diff displays the link text. Its target's missing LFS object is
    // unrelated and cannot be fetched from the remote.
    fs::write(
        repo.join("other.txt"),
        format!(
            "version https://git-lfs.github.com/spec/v1\noid sha256:{}\nsize 12\n",
            "0".repeat(64)
        ),
    )
    .unwrap();
    fs::remove_file(repo.join("a.bin")).unwrap();
    std::os::unix::fs::symlink("other.txt", repo.join("a.bin")).unwrap();
    let target = unstaged("a.bin");
    run_lfs(
        &repo,
        gitcomet_core::large_files::LargeFileCommand::LfsFetchForDiff {
            target: target.clone(),
        },
    );
    let diff = GixBackend
        .open(&repo)
        .unwrap()
        .diff_file_text(
            &target,
            None,
            &gitcomet_core::services::CancellationToken::new(),
        )
        .unwrap()
        .unwrap();
    assert_eq!(
        source_text(diff.old_source.as_ref()).as_deref(),
        Some("current version\n")
    );
    assert_eq!(
        source_text(diff.new_source.as_ref()).as_deref(),
        Some("other.txt")
    );
    assert!(diff.new_large.is_none());
    assert_eq!(
        fs::read_link(repo.join("a.bin")).unwrap(),
        Path::new("other.txt")
    );
}

/// The worktree side of an unstaged image diff can be a locked annex file: a
/// symlink whose target is the content. It resolves like the index side does
/// instead of reading as a deleted file.
#[cfg(unix)]
#[test]
fn annex_locked_worktree_image_resolves_through_its_symlink() {
    use std::os::unix::fs::symlink;
    let dir = tempfile::tempdir().unwrap();
    let repo = dir.path().join("repo");
    init_repo(&repo);
    let before = b"\x89PNG\r\n\x1a\nbefore".to_vec();
    let after = b"\x89PNG\r\n\x1a\nafter!".to_vec();
    let key = |bytes: &[u8], tag: char| {
        format!(
            "SHA256E-s{}--{}.png",
            bytes.len(),
            tag.to_string().repeat(64)
        )
    };
    let (old_key, new_key) = (key(&before, 'a'), key(&after, 'b'));
    let link = |key: &str, bytes: &[u8]| {
        let relative =
            Path::new(".git/annex/objects").join(&gitcomet_core::annex::object_paths(key, 2)[0]);
        let object = repo.join(&relative);
        fs::create_dir_all(object.parent().unwrap()).unwrap();
        fs::write(object, bytes).unwrap();
        let path = repo.join("pic.png");
        let _ = fs::remove_file(&path);
        symlink(relative, &path).unwrap();
    };
    link(&old_key, &before);
    run_git(&repo, &["add", "pic.png"]);
    run_git(&repo, &["commit", "-qm", "image"]);
    link(&new_key, &after);

    let opened = GixBackend.open(&repo).unwrap();
    let image = opened
        .diff_file_image(
            &unstaged("pic.png"),
            &gitcomet_core::services::CancellationToken::new(),
        )
        .unwrap()
        .unwrap();
    assert_eq!(image.old.as_deref(), Some(before.as_slice()), "index side");
    assert_eq!(
        image.new.as_deref(),
        Some(after.as_slice()),
        "worktree side"
    );
    assert!(image.new_large.is_some());
}

/// The lock list loads on its own when a repository has lockable patterns.
/// Like other background probes it must not take the credentials staged for
/// the command the user is retrying.
#[test]
fn lfs_lock_listing_does_not_consume_credentials_staged_for_a_command() {
    use gitcomet_core::auth::{
        GitAuthKind, ScopedStagedGitAuth, StagedGitAuth, take_staged_git_auth,
    };
    if !git_lfs_available() {
        return;
    }
    let dir = tempfile::tempdir().unwrap();
    let repo = dir.path().join("repo");
    init_lfs_repo(&repo);
    let remote = dir.path().join("remote.git");
    run_git(
        dir.path(),
        &["init", "-q", "--bare", remote.to_str().unwrap()],
    );
    run_git(&repo, &["remote", "add", "origin", &file_url(&remote)]);
    let opened = GixBackend.open(&repo).unwrap();
    let _auth = ScopedStagedGitAuth::stage(StagedGitAuth {
        challenge: None,
        kind: GitAuthKind::UsernamePassword,
        username: Some("alice".into()),
        secret: "test-token".into(),
    });
    let _ = opened.lfs_locks(&CancellationToken::new());
    let pending = take_staged_git_auth()
        .expect("the lock listing must leave the retried command's credentials staged");
    assert_eq!(pending.username.as_deref(), Some("alice"));
}

/// The lock list loads in the background when a repository opens. Stored
/// credentials may answer it, but a helper must not open a sign-in dialog.
#[cfg(unix)]
#[test]
fn lfs_lock_listing_asks_credential_helpers_not_to_prompt() {
    if !git_lfs_available() {
        return;
    }
    let dir = tempfile::tempdir().unwrap();
    let repo = dir.path().join("repo");
    init_lfs_repo(&repo);
    // `access=basic` makes git-lfs ask for credentials before connecting,
    // so no server is needed (port 9 refuses the connection).
    let url = "http://127.0.0.1:9/repo.git/info/lfs";
    run_git(&repo, &["config", "lfs.url", url]);
    run_git(&repo, &["config", &format!("lfs.{url}.access"), "basic"]);
    let marker = dir.path().join("helper-calls");
    run_git(
        &repo,
        &[
            "config",
            "credential.helper",
            &format!(
                "!f() {{ echo \"interactive=$(git config --get credential.interactive) gcm=$GCM_INTERACTIVE\" >> '{}'; }}; f",
                marker.display()
            ),
        ],
    );
    let _ = GixBackend
        .open(&repo)
        .unwrap()
        .lfs_locks(&CancellationToken::new());
    let calls = fs::read_to_string(&marker).expect("git-lfs asks the helper for credentials");
    assert!(
        calls
            .lines()
            .all(|line| line == "interactive=false gcm=Never"),
        "{calls}"
    );
}

/// Commit rows read every small blob to test for a pointer, which was most
/// of the cost of opening a large commit. Repositories that use neither tool
/// skip that; one that tracks LFS files in `.gitattributes` does not, even
/// without git-lfs installed or anything downloaded.
#[test]
fn commit_rows_look_for_pointers_only_where_lfs_or_annex_is_used() {
    let dir = tempfile::tempdir().unwrap();
    let repo = dir.path().join("repo");
    init_repo(&repo);
    let pointer = "version https://git-lfs.github.com/spec/v1\n\
                   oid sha256:4d7a214614ab2935c943f9e0ff69d22eadbb8f32b1258daaa5e2ca24d17e2393\n\
                   size 12345\n";
    fs::write(repo.join("a.bin"), pointer).unwrap();
    run_git(&repo, &["add", "a.bin"]);
    run_git(&repo, &["commit", "-qm", "pointer-shaped text"]);
    let row = |repo: &Path| {
        let head = git_stdout(repo, &["rev-parse", "HEAD"]);
        let details = GixBackend
            .open(repo)
            .unwrap()
            .commit_details(&gitcomet_core::domain::CommitId(head.into()))
            .unwrap();
        details.files[0].large_file.clone()
    };
    assert!(row(&repo).is_none(), "plain repository: no blob is read");

    fs::write(
        repo.join(".gitattributes"),
        "*.bin filter=lfs diff=lfs merge=lfs -text\n",
    )
    .unwrap();
    assert!(
        row(&repo).is_some_and(|state| state.pointer.is_lfs()),
        "tracked in .gitattributes"
    );
}

/// Timing probe: commit details for one large commit in a plain repository,
/// where no row can be an LFS or annex pointer. Run with
/// `cargo test --test large_files_integration -- --ignored --nocapture timing_`.
#[test]
#[ignore]
fn timing_commit_details_of_a_large_plain_commit() {
    let dir = tempfile::tempdir().unwrap();
    let repo = dir.path().join("repo");
    init_repo(&repo);
    let files = 20_000;
    for i in 0..files {
        let sub = repo.join(format!("src/m{}", i % 100));
        fs::create_dir_all(&sub).unwrap();
        fs::write(
            sub.join(format!("f{i}.rs")),
            format!("// module {i}\npub fn f{i}() -> usize {{ {i} }}\n").repeat(1 + i % 40),
        )
        .unwrap();
    }
    run_git(&repo, &["add", "."]);
    run_git(&repo, &["commit", "-qm", "large"]);
    run_git(&repo, &["gc", "-q"]);
    let head = gitcomet_core::domain::CommitId(git_stdout(&repo, &["rev-parse", "HEAD"]).into());
    let opened = GixBackend.open(&repo).unwrap();
    let mut samples = Vec::new();
    for _ in 0..5 {
        let started = std::time::Instant::now();
        let details = opened.commit_details(&head).unwrap();
        samples.push(started.elapsed());
        assert_eq!(details.files.len(), files);
    }
    samples.sort();
    println!(
        "timing commit_details files={files} min={:?} median={:?}",
        samples[0], samples[2]
    );
}

#[test]
fn support_refresh_reads_external_config_and_attribute_changes() {
    let dir = tempfile::tempdir().unwrap();
    let repo = dir.path();
    init_repo(repo);
    let opened = GixBackend.open(repo).unwrap();
    assert!(
        !opened
            .large_file_support(&CancellationToken::new())
            .unwrap()
            .lfs
            .in_use()
    );
    run_git(repo, &["config", "filter.lfs.clean", "git-lfs clean -- %f"]);
    run_git(repo, &["config", "lfs.storage", "custom-lfs"]);
    fs::write(repo.join(".gitattributes"), "*.bin filter=lfs -text\n").unwrap();
    let support = opened
        .large_file_support(&CancellationToken::new())
        .unwrap();
    assert!(support.lfs.filter_configured);
    assert!(support.lfs.storage_dir.ends_with("custom-lfs"));
    assert_eq!(support.lfs.tracked_patterns.len(), 1);
    assert_eq!(support.lfs.tracked_patterns[0].pattern, "*.bin");
    fs::write(
        repo.join(".gitattributes"),
        "*.psd filter=lfs -text lockable\n",
    )
    .unwrap();
    let support = opened
        .large_file_support(&CancellationToken::new())
        .unwrap();
    assert_eq!(support.lfs.tracked_patterns[0].pattern, "*.psd");
    assert!(support.lfs.has_lockable_patterns);
}

#[test]
fn support_refresh_updates_worktree_filter_configuration() {
    if !git_lfs_available() {
        return;
    }
    let dir = tempfile::tempdir().unwrap();
    let repo = dir.path();
    init_repo(repo);
    // Override any global LFS installation with a pass-through filter until
    // the repository is open, so user configuration cannot mask stale reads.
    for (key, value) in [
        ("filter.lfs.process", ""),
        ("filter.lfs.clean", "cat"),
        ("filter.lfs.smudge", "cat"),
        ("filter.lfs.required", "false"),
    ] {
        run_git(repo, &["config", key, value]);
    }
    fs::write(repo.join(".gitattributes"), "*.bin filter=lfs\n").unwrap();
    fs::write(
        repo.join("a.bin"),
        format!(
            "version https://git-lfs.github.com/spec/v1\noid sha256:{}\nsize 12\n",
            "1".repeat(64)
        ),
    )
    .unwrap();
    run_git(repo, &["add", "."]);
    run_git(
        repo,
        &["commit", "-qm", "pointer before enabling LFS filters"],
    );
    let opened = GixBackend.open(repo).unwrap();
    opened
        .large_file_support(&CancellationToken::new())
        .unwrap();
    configure_lfs_filters(repo);
    fs::write(repo.join("a.bin"), "new content\n").unwrap();
    opened
        .large_file_support(&CancellationToken::new())
        .unwrap();
    let diff = opened
        .diff_file_text(
            &unstaged("a.bin"),
            None,
            &gitcomet_core::services::CancellationToken::new(),
        )
        .unwrap()
        .unwrap();
    assert!(
        diff.new_large.is_some(),
        "the new filter config must clean the worktree content to its LFS pointer"
    );
    assert_eq!(
        source_text(diff.new_source.as_ref()).as_deref(),
        Some("new content\n")
    );

    run_git(repo, &["add", "a.bin"]);
    run_git(repo, &["commit", "-qm", "content tracked with LFS"]);
    // Invalidate the cached stat without changing the content, forcing status
    // to compare through the newly installed clean filter.
    fs::write(repo.join("a.bin"), "new content\n").unwrap();
    opened
        .large_file_support(&CancellationToken::new())
        .unwrap();
    assert!(git_stdout_raw(repo, &["--no-optional-locks", "status", "--porcelain"]).is_empty());
    let fresh_status = GixBackend
        .open(repo)
        .unwrap()
        .status(&gitcomet_core::services::CancellationToken::new())
        .unwrap();
    assert!(fresh_status.staged.is_empty() && fresh_status.unstaged.is_empty());
    assert_eq!(
        opened
            .status(&gitcomet_core::services::CancellationToken::new())
            .unwrap(),
        fresh_status,
        "status on the existing handle must also use the refreshed LFS filters"
    );
}

#[test]
fn annex_remote_tracking_detection_handles_loose_and_packed_refs() {
    let dir = tempfile::tempdir().unwrap();
    let repo = dir.path();
    init_repo(repo);
    run_git(repo, &["commit", "--allow-empty", "-qm", "initial"]);
    let opened = GixBackend.open(repo).unwrap();
    assert!(
        !opened
            .large_file_support(&CancellationToken::new())
            .unwrap()
            .annex
            .in_use()
    );
    run_git(
        repo,
        &["update-ref", "refs/remotes/origin/git-annex", "HEAD"],
    );
    for packed in [false, true] {
        if packed {
            run_git(repo, &["pack-refs", "--all", "--prune"]);
        }
        let support = opened
            .large_file_support(&CancellationToken::new())
            .unwrap();
        assert!(support.annex.has_annex_branch, "packed={packed}");
        assert!(support.annex.in_use());
        assert!(!support.annex.initialized());
    }
}

#[test]
fn annex_remote_tracking_detection_matches_the_complete_branch_name() {
    for (remotes, reference, annex) in [
        (
            vec!["origin"],
            "refs/remotes/origin/feature/git-annex",
            false,
        ),
        (
            vec!["team", "team/alice"],
            "refs/remotes/team/alice/git-annex",
            true,
        ),
        (
            vec!["team", "team/alice"],
            "refs/remotes/team/alice/feature/git-annex",
            false,
        ),
        (vec!["team"], "refs/remotes/team/alice/git-annex", false),
        (vec![], "refs/remotes/origin/feature/git-annex", false),
        (vec![], "refs/heads/feature/git-annex", false),
        (vec![], "refs/heads/git-annex", true),
    ] {
        let dir = tempfile::tempdir().unwrap();
        let repo = dir.path();
        init_repo(repo);
        run_git(repo, &["commit", "--allow-empty", "-qm", "initial"]);
        for remote in remotes {
            // Configure overlapping namespaces directly: `remote add` rejects
            // them even though existing config can contain both names.
            run_git(
                repo,
                &[
                    "config",
                    &format!("remote.{remote}.url"),
                    "https://example.invalid/repo.git",
                ],
            );
            run_git(
                repo,
                &[
                    "config",
                    &format!("remote.{remote}.fetch"),
                    &format!("+refs/heads/*:refs/remotes/{remote}/*"),
                ],
            );
        }
        let opened = GixBackend.open(repo).unwrap();
        run_git(repo, &["update-ref", reference, "HEAD"]);
        for packed in [false, true] {
            if packed {
                run_git(repo, &["pack-refs", "--all", "--prune"]);
            }
            let support = opened
                .large_file_support(&CancellationToken::new())
                .unwrap();
            assert_eq!(
                support.annex.has_annex_branch, annex,
                "{reference}, packed={packed}"
            );
            assert_eq!(support.is_active(), annex, "{reference}, packed={packed}");
        }
    }
}

#[test]
fn lfs_status_download_fetches_staged_content_and_preserves_staged_blobs() {
    if !git_lfs_available() {
        return;
    }
    let dir = tempfile::tempdir().unwrap();
    let (repo, _) = clone_lfs_history(dir.path());
    run_git(&repo, &["config", "lfs.fetchexclude", "*.bin"]);
    run_git(&repo, &["reset", "-q", "--soft", "HEAD~1"]);
    let index_before = git_stdout_raw(&repo, &["ls-files", "--stage"]);
    let pointer = fs::read(repo.join("a.bin")).unwrap();
    assert!(gitcomet_core::lfs::parse_pointer(&pointer).is_some());
    run_lfs(
        &repo,
        gitcomet_core::large_files::LargeFileCommand::LfsPull {
            paths: vec![repo.join("a.bin")],
        },
    );
    assert_eq!(
        fs::read_to_string(repo.join("a.bin")).unwrap(),
        "current version\n"
    );
    assert_eq!(
        git_stdout_raw(&repo, &["ls-files", "--stage"]),
        index_before
    );
}

#[test]
fn lfs_worktree_range_download_fetches_the_displayed_index_pointer() {
    if !git_lfs_available() {
        return;
    }
    let dir = tempfile::tempdir().unwrap();
    let (repo, middle) = clone_lfs_history(dir.path());
    run_git(&repo, &["reset", "-q", "--soft", "HEAD~1"]);
    let before = git_stdout_raw(&repo, &["ls-files", "--stage"]);
    let pointer = fs::read(repo.join("a.bin")).unwrap();
    let target = DiffTarget::commit_range(
        gitcomet_core::domain::CommitId(middle.into()),
        None,
        Some("a.bin".into()),
    );
    let opened = GixBackend.open(&repo).unwrap();
    assert_eq!(
        opened
            .diff_file_text(
                &target,
                None,
                &gitcomet_core::services::CancellationToken::new()
            )
            .unwrap()
            .unwrap()
            .new_large
            .unwrap()
            .content,
        LargeFileContent::MissingLocally
    );
    opened
        .run_large_file_command(
            &gitcomet_core::large_files::LargeFileCommand::LfsFetchForDiff {
                target: target.clone(),
            },
        )
        .unwrap();
    let diff = opened
        .diff_file_text(
            &target,
            None,
            &gitcomet_core::services::CancellationToken::new(),
        )
        .unwrap()
        .unwrap();
    assert_eq!(
        source_text(diff.old_source.as_ref()).as_deref(),
        Some("middle version\n")
    );
    assert_eq!(
        source_text(diff.new_source.as_ref()).as_deref(),
        Some("current version\n")
    );
    assert_eq!(git_stdout_raw(&repo, &["ls-files", "--stage"]), before);
    assert_eq!(fs::read(repo.join("a.bin")).unwrap(), pointer);
}

#[test]
fn storage_changes_refresh_rows_and_all_diff_resolvers_on_the_same_handle() {
    use gitcomet_core::domain::{CommitId, DiffPreviewTextSide};
    if !git_lfs_available() {
        return;
    }
    let dir = tempfile::tempdir().unwrap();
    // Compared with the backend's canonical storage path.
    let root = canonicalize_or_original(dir.path().to_path_buf());
    let repo = root.join("repo");
    init_lfs_repo(&repo);
    fs::write(
        repo.join(".gitattributes"),
        "*.bin filter=lfs\n*.png filter=lfs\n",
    )
    .unwrap();
    let image_bytes = b"\x89PNG\r\n\x1a\nimage";
    fs::write(repo.join("pic.png"), image_bytes).unwrap();
    fs::write(repo.join("a.bin"), "new content\n").unwrap();
    run_git(&repo, &["add", "."]);
    run_git(&repo, &["commit", "-qm", "new content and image"]);
    let head = CommitId(git_stdout(&repo, &["rev-parse", "HEAD"]).into());
    let parent = CommitId(git_stdout(&repo, &["rev-parse", "HEAD^"]).into());
    let opened = GixBackend.open(&repo).unwrap();
    let text_target = DiffTarget::commit(head.clone(), "a.bin".into());
    let image_target = DiffTarget::commit(head.clone(), "pic.png".into());
    let status = RepoStatus {
        staged: vec![row("a.bin", FileStatusKind::Modified)].into(),
        unstaged: Default::default(),
    };
    let cancellation = CancellationToken::new();
    let mut previous = repo.join(".git/lfs");
    for configured in [PathBuf::from("moved-lfs"), root.join("external-lfs")] {
        run_git(
            &repo,
            &["config", "lfs.storage", configured.to_str().unwrap()],
        );
        let storage = if configured.is_absolute() {
            configured
        } else {
            repo.join(".git").join(configured)
        };
        let support = opened.large_file_support(&cancellation).unwrap();
        assert_eq!(support.lfs.storage_dir, storage);
        assert!(!support.lfs.has_local_store);
        let missing = opened
            .uncommitted_large_files_for_status(&status, &cancellation)
            .unwrap();
        assert_eq!(
            missing.staged[Path::new("a.bin")].in_local_store,
            Some(false)
        );
        assert_eq!(
            opened
                .diff_file_text(
                    &text_target,
                    None,
                    &gitcomet_core::services::CancellationToken::new()
                )
                .unwrap()
                .unwrap()
                .new_large
                .unwrap()
                .content,
            LargeFileContent::MissingLocally
        );
        fs::rename(&previous, &storage).unwrap();
        let present = opened
            .uncommitted_large_files_for_status(&status, &cancellation)
            .unwrap();
        assert_eq!(
            present.staged[Path::new("a.bin")].in_local_store,
            Some(true)
        );
        let diff = opened
            .diff_file_text(
                &text_target,
                None,
                &gitcomet_core::services::CancellationToken::new(),
            )
            .unwrap()
            .unwrap();
        assert_eq!(
            source_text(diff.new_source.as_ref()).as_deref(),
            Some("new content\n")
        );
        let preview = opened
            .diff_preview_text_file(
                &text_target,
                DiffPreviewTextSide::New,
                &gitcomet_core::services::CancellationToken::new(),
            )
            .unwrap()
            .unwrap();
        assert_eq!(fs::read_to_string(preview.path).unwrap(), "new content\n");
        let image = opened
            .diff_file_image(
                &image_target,
                &gitcomet_core::services::CancellationToken::new(),
            )
            .unwrap()
            .unwrap();
        assert_eq!(image.new.as_deref(), Some(image_bytes.as_slice()));
        for rows in [
            opened.commit_details(&head).unwrap().files,
            opened
                .compare_files(
                    &parent,
                    Some(&head),
                    &ComparisonOptions::direct(),
                    &CancellationToken::new(),
                )
                .unwrap()
                .files,
        ] {
            let state = rows
                .iter()
                .find(|row| row.path == Path::new("a.bin"))
                .unwrap()
                .large_file
                .as_ref()
                .unwrap();
            assert_eq!(state.in_local_store, Some(true));
        }
        previous = storage;
    }
}

#[test]
fn committed_pointer_scans_detect_nested_attributes_without_a_local_store() {
    use gitcomet_core::domain::CommitId;
    let dir = tempfile::tempdir().unwrap();
    let repo = dir.path();
    init_repo(repo);
    run_git(repo, &["commit", "--allow-empty", "-qm", "empty"]);
    let parent = CommitId(git_stdout(repo, &["rev-parse", "HEAD"]).into());
    fs::create_dir(repo.join("nested")).unwrap();
    fs::write(repo.join("nested/.gitattributes"), "*.bin filter=lfs\n").unwrap();
    fs::write(repo.join("nested/a.bin"), "version https://git-lfs.github.com/spec/v1\noid sha256:1111111111111111111111111111111111111111111111111111111111111111\nsize 12\n").unwrap();
    run_git(repo, &["add", "."]);
    run_git(repo, &["commit", "-qm", "nested LFS pointer"]);
    let head = CommitId(git_stdout(repo, &["rev-parse", "HEAD"]).into());
    let opened = GixBackend.open(repo).unwrap();
    assert!(!repo.join(".git/lfs").exists());
    for rows in [
        opened.commit_details(&head).unwrap().files,
        opened
            .compare_files(
                &parent,
                Some(&head),
                &ComparisonOptions::direct(),
                &CancellationToken::new(),
            )
            .unwrap()
            .files,
    ] {
        let state = rows
            .iter()
            .find(|row| row.path == Path::new("nested/a.bin"))
            .unwrap()
            .large_file
            .as_ref()
            .expect("nested LFS pattern enables classification");
        assert!(state.pointer.is_lfs());
        assert_eq!(state.in_local_store, Some(false));
    }
}

#[cfg(unix)]
fn with_lfs_shim(name: &str, script: &str, test: impl FnOnce(&Path)) {
    const CHILD: &str = "GITCOMET_LFS_TEST_ROOT";
    let Some(root) = std::env::var_os(CHILD) else {
        let root = tempfile::tempdir().unwrap();
        let bin = root.path().join("bin");
        fs::create_dir(&bin).unwrap();
        gitcomet_core::test_support::script::write_executable(&bin.join("git-lfs"), script);
        let mut paths = vec![bin];
        paths.extend(std::env::split_paths(&std::env::var_os("PATH").unwrap()));
        let mut child = std::process::Command::new(std::env::current_exe().unwrap());
        test_git_env::apply(&mut child);
        child
            .env(CHILD, root.path())
            .env("PATH", std::env::join_paths(paths).unwrap())
            .env("GITCOMET_GIT_COMMAND_TIMEOUT_SECS", "1");
        gitcomet_core::test_support::child_test::run(&mut child, module_path!(), name);
        return;
    };
    let repo = PathBuf::from(root).join("repo");
    init_repo(&repo);
    test(&repo);
}

#[cfg(unix)]
fn silent_lfs_commands() -> [gitcomet_core::large_files::LargeFileCommand; 3] {
    use gitcomet_core::large_files::LargeFileCommand;
    [
        LargeFileCommand::LfsFsck,
        LargeFileCommand::LfsPrune,
        LargeFileCommand::LfsTrack {
            patterns: vec!["*.slow".into()],
            filename: false,
            lockable: false,
            renormalize: vec!["file.slow".into()],
        },
    ]
}

#[cfg(unix)]
#[test]
fn lfs_fetch_batches_share_credentials_only_within_one_operation() {
    use gitcomet_core::auth::{GitAuthKind, ScopedStagedGitAuth, StagedGitAuth};
    use gitcomet_core::large_files::LargeFileCommand;
    const SCRIPT: &str = r#"#!/bin/sh
case "$1" in
  fetch)
    secret=$("$GIT_ASKPASS" "Password:")
    [ "$secret" = "lfs-test-secret" ] || { echo 'Authentication failed' >&2; exit 1; }
    echo fetch >> "$GITCOMET_LFS_TEST_ROOT/fetched"
    ;;
esac
"#;
    with_lfs_shim(
        "lfs_fetch_batches_share_credentials_only_within_one_operation",
        SCRIPT,
        |repo| {
            let paths: Vec<PathBuf> = (0..130).map(|i| format!("file-{i}.bin").into()).collect();
            for path in &paths {
                fs::write(repo.join(path), "payload\n").unwrap();
            }
            run_git(repo, &["add", "."]);
            run_git(repo, &["commit", "-qm", "files"]);
            let opened = GixBackend.open(repo).unwrap();
            let command = LargeFileCommand::LfsPull { paths };
            {
                let _auth = ScopedStagedGitAuth::stage(StagedGitAuth {
                    challenge: None,
                    kind: GitAuthKind::UsernamePassword,
                    username: Some("test".into()),
                    secret: "lfs-test-secret".into(),
                });
                opened.run_large_file_command(&command).unwrap();
            }
            let root = PathBuf::from(std::env::var_os("GITCOMET_LFS_TEST_ROOT").unwrap());
            assert_eq!(
                fs::read_to_string(root.join("fetched")).unwrap(),
                "fetch\nfetch\n"
            );
            assert!(
                opened.run_large_file_command(&command).is_err(),
                "credentials must expire after the operation"
            );
        },
    );
}

#[cfg(unix)]
fn prepare_slow_clean_filter(repo: &Path, clean: &str) {
    fs::write(repo.join("file.slow"), "content\n").unwrap();
    run_git(repo, &["add", "file.slow"]);
    run_git(repo, &["config", "filter.slow.clean", clean]);
    fs::write(repo.join(".gitattributes"), "*.slow filter=slow\n").unwrap();
}

#[cfg(unix)]
fn assert_silent_lfs_command_outlives_deadline(
    name: &str,
    command: gitcomet_core::large_files::LargeFileCommand,
) {
    with_lfs_shim(
        name,
        "#!/bin/sh\ncase \"$1\" in fsck|prune) sleep 2 ;; track) ;; *) exit 91 ;; esac\n",
        |repo| {
            prepare_slow_clean_filter(repo, "sleep 2; cat");
            let opened = GixBackend.open(repo).unwrap();
            opened.run_large_file_command(&command).unwrap();
        },
    );
}

// Each case has an isolated subprocess environment. Let libtest schedule these
// independent waits together instead of spending their combined duration in
// one test; the one-second deadline and two-second silence stay unchanged.
#[cfg(unix)]
#[test]
fn lfs_silent_fsck_outlives_the_silence_deadline() {
    assert_silent_lfs_command_outlives_deadline(
        "lfs_silent_fsck_outlives_the_silence_deadline",
        gitcomet_core::large_files::LargeFileCommand::LfsFsck,
    );
}

#[cfg(unix)]
#[test]
fn lfs_silent_prune_outlives_the_silence_deadline() {
    assert_silent_lfs_command_outlives_deadline(
        "lfs_silent_prune_outlives_the_silence_deadline",
        gitcomet_core::large_files::LargeFileCommand::LfsPrune,
    );
}

#[cfg(unix)]
#[test]
fn lfs_silent_track_outlives_the_silence_deadline() {
    assert_silent_lfs_command_outlives_deadline(
        "lfs_silent_track_outlives_the_silence_deadline",
        gitcomet_core::large_files::LargeFileCommand::LfsTrack {
            patterns: vec!["*.slow".into()],
            filename: false,
            lockable: false,
            renormalize: vec!["file.slow".into()],
        },
    );
}

#[cfg(unix)]
#[test]
fn lfs_silent_commands_announce_activity_and_can_be_cancelled() {
    use gitcomet_core::git_operation::{self, GitOperationContext, GitOperationEvent};
    use std::sync::mpsc;
    use std::time::{Duration, Instant};
    with_lfs_shim(
        "lfs_silent_commands_announce_activity_and_can_be_cancelled",
        "#!/bin/sh\ncase \"$1\" in fsck|prune) printf started > started; exec sleep 30 ;; track) ;; *) exit 91 ;; esac\n",
        |repo| {
            prepare_slow_clean_filter(repo, "printf started > started; exec sleep 30");
            let opened = GixBackend.open(repo).unwrap();
            for command in silent_lfs_commands() {
                let (tx, rx) = mpsc::channel();
                let context = GitOperationContext::new("LFS test", move |_, event| {
                    let _ = tx.send(event);
                });
                let operation = context.clone();
                let opened = opened.clone();
                let worker = std::thread::spawn(move || {
                    let _scope = git_operation::attach(&operation);
                    opened.run_large_file_command(&command)
                });
                let first = rx.recv_timeout(Duration::from_secs(30));
                // Cancel even if the assertion will fail, so a regression
                // cannot leave a silent worker blocking the test suite.
                let deadline = Instant::now() + Duration::from_secs(30);
                while !repo.join("started").exists() && Instant::now() < deadline {
                    std::thread::sleep(Duration::from_millis(5));
                }
                assert!(git_operation::cancel(context.id()));
                let cancelled_at = Instant::now();
                let result = worker.join().unwrap();
                assert_eq!(first, Ok(GitOperationEvent::CommandStarted));
                assert!(matches!(
                    result.unwrap_err().kind(),
                    gitcomet_core::error::ErrorKind::Cancelled
                ));
                assert!(cancelled_at.elapsed() < Duration::from_secs(20));
                assert!(
                    repo.join("started").exists(),
                    "must cancel a running subprocess"
                );
                assert!(
                    !rx.try_iter()
                        .any(|event| event == GitOperationEvent::CommandStarted),
                    "announce the operation only once"
                );
                fs::remove_file(repo.join("started")).unwrap();
            }
        },
    );
}

/// A binary committed raw while `.gitattributes` already routes it through
/// LFS (git-lfs: "should have been a pointer"). GitComet reports it as git
/// does, never shows pointer text as its content, and staging it converts it.
#[test]
fn raw_file_committed_under_an_lfs_rule_matches_git_and_stages_as_a_pointer() {
    if !git_lfs_available() {
        return;
    }
    let dir = tempfile::tempdir().unwrap();
    let repo = dir.path().join("repo");
    init_repo(&repo);
    let content = vec![0x5au8; 4096];
    fs::write(
        repo.join(".gitattributes"),
        "*.bin filter=lfs diff=lfs merge=lfs -text\n",
    )
    .unwrap();
    fs::write(repo.join("raw.bin"), &content).unwrap();
    run_git(&repo, &["add", "."]);
    run_git(&repo, &["commit", "-qm", "raw under an lfs rule"]);
    configure_lfs_filters(&repo);
    fs::remove_file(repo.join("raw.bin")).unwrap();
    run_git(&repo, &["checkout", "--", "raw.bin"]);

    // Checkout refreshes the index's file stats. Invalidate them without changing
    // content so both Git and the backend run the LFS clean filter, independent
    // of whether the checkout timestamps happen to be racily clean.
    fs::File::options()
        .write(true)
        .open(repo.join("raw.bin"))
        .unwrap()
        .set_modified(std::time::SystemTime::UNIX_EPOCH + std::time::Duration::from_secs(1 << 30))
        .unwrap();

    let (rows, opened) = status(&repo);
    assert_eq!(
        git_stdout_raw(&repo, &["status", "--porcelain"]),
        " M raw.bin\n"
    );
    assert_eq!(
        rows.unstaged.as_ref(),
        &[row("raw.bin", FileStatusKind::Modified)]
    );
    let head = git_stdout(&repo, &["rev-parse", "HEAD"]);
    let details = opened
        .commit_details(&gitcomet_core::domain::CommitId(head.into()))
        .unwrap();
    assert!(
        details.files.iter().all(|file| file.large_file.is_none()),
        "a raw blob is not a pointer: {:?}",
        details.files
    );
    let diff = opened
        .diff_file_text(
            &unstaged("raw.bin"),
            None,
            &gitcomet_core::services::CancellationToken::new(),
        )
        .unwrap()
        .expect("the modified row has a diff");
    for side in [diff.old_source.as_ref(), diff.new_source.as_ref()] {
        let path = &side.expect("both sides exist").path;
        assert_eq!(fs::read(path).unwrap(), content, "never pointer text");
    }

    opened.stage(&[Path::new("raw.bin")]).unwrap();
    assert!(git_stdout_raw(&repo, &["show", ":raw.bin"]).starts_with("version https://git-lfs"));
    let (rows, opened) = status(&repo);
    let files = opened
        .uncommitted_large_files_for_status(&rows, &CancellationToken::new())
        .unwrap();
    assert!(files.staged[Path::new("raw.bin")].pointer.is_lfs());
}

/// A minimal Git LFS locking API (`/locks`, `/locks/verify`,
/// `/locks/:id/unlock`) on 127.0.0.1. Every request acts as user `tester`;
/// `seed` adds locks held by other users.
struct LockServer {
    url: String,
    locks: std::sync::Arc<std::sync::Mutex<Vec<(String, String, String)>>>,
}

impl LockServer {
    fn start(seed: &[(&str, &str)]) -> Self {
        use std::io::{Read, Write};
        let listener = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
        let url = format!(
            "http://{}/repo.git/info/lfs",
            listener.local_addr().unwrap()
        );
        let locks = std::sync::Arc::new(std::sync::Mutex::new(
            seed.iter()
                .enumerate()
                .map(|(ix, (path, owner))| {
                    (format!("seed{ix}"), path.to_string(), owner.to_string())
                })
                .collect::<Vec<_>>(),
        ));
        let shared = locks.clone();
        std::thread::spawn(move || {
            let mut next_id = 0;
            for stream in listener.incoming() {
                let Ok(mut stream) = stream else { continue };
                let mut request = Vec::new();
                let mut buf = [0u8; 4096];
                let header_end = loop {
                    let n = stream.read(&mut buf).unwrap_or(0);
                    if n == 0 {
                        break None;
                    }
                    request.extend_from_slice(&buf[..n]);
                    if let Some(at) = request.windows(4).position(|w| w == b"\r\n\r\n") {
                        break Some(at + 4);
                    }
                };
                let Some(header_end) = header_end else {
                    continue;
                };
                let head = String::from_utf8_lossy(&request[..header_end]).to_string();
                let length = head
                    .lines()
                    .find_map(|line| {
                        let (name, value) = line.split_once(':')?;
                        name.eq_ignore_ascii_case("content-length")
                            .then(|| value.trim().parse::<usize>().ok())?
                    })
                    .unwrap_or(0);
                while request.len() < header_end + length {
                    let n = stream.read(&mut buf).unwrap_or(0);
                    if n == 0 {
                        break;
                    }
                    request.extend_from_slice(&buf[..n]);
                }
                let body: serde_json::Value =
                    serde_json::from_slice(&request[header_end..]).unwrap_or_default();
                let mut parts = head.split_whitespace();
                let (method, target) = (parts.next().unwrap_or(""), parts.next().unwrap_or(""));
                let (route, query) = target.split_once('?').unwrap_or((target, ""));
                let route = route.split("/info/lfs").nth(1).unwrap_or("");
                let json = |(id, path, owner): &(String, String, String)| serde_json::json!({"id": id, "path": path, "locked_at": "2026-10-01T00:00:00Z", "owner": {"name": owner}});
                let mut locks = shared.lock().unwrap();
                let (status, reply) = match (method, route) {
                    ("POST", "/locks") => {
                        let path = body["path"].as_str().unwrap_or_default().to_string();
                        match locks.iter().find(|lock| lock.1 == path) {
                            Some(lock) => (
                                409,
                                serde_json::json!({"lock": json(lock), "message": "already created lock"}),
                            ),
                            None => {
                                next_id += 1;
                                let lock = (next_id.to_string(), path, "tester".to_string());
                                let reply = serde_json::json!({"lock": json(&lock)});
                                locks.push(lock);
                                (201, reply)
                            }
                        }
                    }
                    ("GET", "/locks") => {
                        let wanted = query
                            .split('&')
                            .find_map(|pair| pair.strip_prefix("path="))
                            .map(|path| {
                                path.replace("%2F", "/")
                                    .replace("+", " ")
                                    .replace("%20", " ")
                            });
                        let listed: Vec<_> = locks
                            .iter()
                            .filter(|lock| wanted.as_ref().is_none_or(|path| &lock.1 == path))
                            .map(json)
                            .collect();
                        (200, serde_json::json!({"locks": listed, "next_cursor": ""}))
                    }
                    ("POST", "/locks/verify") => {
                        let (ours, theirs): (Vec<_>, Vec<_>) =
                            locks.iter().partition(|lock| lock.2 == "tester");
                        let ours: Vec<_> = ours.into_iter().map(json).collect();
                        let theirs: Vec<_> = theirs.into_iter().map(json).collect();
                        (
                            200,
                            serde_json::json!({"ours": ours, "theirs": theirs, "next_cursor": ""}),
                        )
                    }
                    ("POST", route)
                        if route.starts_with("/locks/") && route.ends_with("/unlock") =>
                    {
                        let id = &route["/locks/".len()..route.len() - "/unlock".len()];
                        let force = body["force"].as_bool().unwrap_or(false);
                        match locks.iter().position(|lock| lock.0 == id) {
                            None => (404, serde_json::json!({"message": "no such lock"})),
                            Some(ix) if locks[ix].2 != "tester" && !force => (
                                403,
                                serde_json::json!({"message": format!("lock is owned by {}", locks[ix].2)}),
                            ),
                            Some(ix) => (200, serde_json::json!({"lock": json(&locks.remove(ix))})),
                        }
                    }
                    _ => (404, serde_json::json!({"message": "not found"})),
                };
                drop(locks);
                let reply = reply.to_string();
                let _ = write!(
                    stream,
                    "HTTP/1.1 {status} X\r\nContent-Type: application/vnd.git-lfs+json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{reply}",
                    reply.len()
                );
            }
        });
        Self { url, locks }
    }

    fn held(&self) -> Vec<(String, String)> {
        let mut held: Vec<_> = self
            .locks
            .lock()
            .unwrap()
            .iter()
            .map(|(_, path, owner)| (path.clone(), owner.clone()))
            .collect();
        held.sort();
        held
    }
}

/// Lock, list and unlock against a real (local) LFS locking server: your own
/// lock unlocks normally, someone else's only with force.
#[test]
fn lfs_lock_list_and_unlock_against_a_lock_server() {
    use gitcomet_core::large_files::LargeFileCommand as C;
    if !git_lfs_available() {
        return;
    }
    let server = LockServer::start(&[("theirs.psd", "alice")]);
    let dir = tempfile::tempdir().unwrap();
    let repo = dir.path().join("repo");
    init_lfs_repo(&repo);
    for name in ["ours.psd", "theirs.psd"] {
        fs::write(repo.join(name), format!("{name} pixels\n")).unwrap();
    }
    run_git(&repo, &["add", "."]);
    run_git(&repo, &["commit", "-qm", "art"]);
    run_git(&repo, &["config", "lfs.url", &server.url]);
    let opened = GixBackend.open(&repo).unwrap();
    let listed = || {
        let mut locks: Vec<_> = opened
            .lfs_locks(&CancellationToken::new())
            .unwrap()
            .into_iter()
            .map(|lock| {
                (
                    lock.path.display().to_string(),
                    lock.owner.unwrap_or_default(),
                )
            })
            .collect();
        locks.sort();
        locks
    };
    let held = |pairs: &[(&str, &str)]| -> Vec<(String, String)> {
        pairs
            .iter()
            .map(|(p, o)| (p.to_string(), o.to_string()))
            .collect()
    };
    assert_eq!(listed(), held(&[("theirs.psd", "alice")]));

    run_lfs(
        &repo,
        C::LfsLock {
            paths: vec!["ours.psd".into()],
        },
    );
    assert_eq!(
        server.held(),
        held(&[("ours.psd", "tester"), ("theirs.psd", "alice")])
    );
    assert_eq!(listed(), server.held(), "the listing shows the new lock");

    run_lfs(
        &repo,
        C::LfsUnlock {
            paths: vec!["ours.psd".into()],
            force: false,
        },
    );
    assert_eq!(server.held(), held(&[("theirs.psd", "alice")]));
    #[cfg(unix)]
    assert!(
        fs::metadata(repo.join("ours.psd"))
            .unwrap()
            .permissions()
            .readonly(),
        "a lockable file is read-only again once unlocked"
    );

    opened
        .run_large_file_command(&C::LfsUnlock {
            paths: vec!["theirs.psd".into()],
            force: false,
        })
        .expect_err("someone else's lock needs force");
    assert_eq!(server.held(), held(&[("theirs.psd", "alice")]));
    run_lfs(
        &repo,
        C::LfsUnlock {
            paths: vec!["theirs.psd".into()],
            force: true,
        },
    );
    assert!(server.held().is_empty());
    assert!(listed().is_empty());
}

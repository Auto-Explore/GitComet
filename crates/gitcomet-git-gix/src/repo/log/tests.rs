use super::*;
use crate::test_support::{
    git_command, git_stdout, git_success, init_test_repo, open_repo, write_file,
};
use gitcomet_core::domain::UpstreamDivergence;
use std::fs;

use gitcomet_core::services::GitRepository as _;
mod follow;
mod tracking;

#[test]
fn replay_order_reads_shared_ancestry_once_and_unblocks_every_branch() {
    use gitcomet_core::history_perf::{Work, capture, count};

    let dir = tempfile::tempdir().unwrap();
    let root = dir.path();
    init_test_repo(root);
    commit_file(root, "first", "a", "first");
    git_success(root, &["branch", "first"]);
    commit_file(root, "shared", "b", "shared");
    git_success(root, &["checkout", "-b", "left"]);
    commit_file(root, "left", "c", "left");
    git_success(root, &["checkout", "-b", "right", "HEAD~1"]);
    commit_file(root, "right", "d", "right");
    let repo = open_repo(root);
    let ids = ["right", "left", "first"].map(|tip| CommitId(tip.into()));
    let _capture = capture();
    let ordered = repo.topologically_order_commits_impl(&ids).unwrap();
    assert_eq!(ordered, [ids[2].clone(), ids[0].clone(), ids[1].clone()]);
    assert_eq!(count(Work::LogWalkObjectRead), 1);
}

#[test]
fn replay_order_stops_between_ancestor_reads_when_the_operation_is_cancelled() {
    use gitcomet_core::git_operation::{GitOperationContext, attach};

    struct CancelOnRead<'a> {
        repo: &'a gix::Repository,
        operation: &'a GitOperationContext,
    }

    impl gix::objs::Find for CancelOnRead<'_> {
        fn try_find<'a>(
            &self,
            id: &gix::oid,
            buffer: &'a mut Vec<u8>,
        ) -> gix::Result<Option<gix::objs::Data<'a>>> {
            assert!(
                !self.operation.is_cancelled(),
                "read another ancestor after cancellation"
            );
            self.operation.cancellation().cancel();
            self.repo.try_find(id, buffer)
        }
    }

    let dir = tempfile::tempdir().unwrap();
    init_test_repo(dir.path());
    for name in ["root", "first", "second", "tip"] {
        commit_file(dir.path(), name, name, name);
    }
    let repo = open_repo(dir.path()).repo();
    let operation = GitOperationContext::new("Export patches", |_, _| {});
    let _scope = attach(&operation);
    let shallow = shallow_snapshot(&repo).unwrap();
    let mut order = ReplayOrder::new(&shallow);
    for name in ["HEAD", "HEAD~3"] {
        let id = CommitId(name.into());
        let commit = find_commit_by_id(&repo, &id).unwrap();
        order.select(id, &commit).unwrap();
    }
    let error = order
        .finish(&CancelOnRead {
            repo: &repo,
            operation: &operation,
        })
        .unwrap_err();
    assert!(matches!(error.kind(), ErrorKind::Cancelled));
    assert!(operation.is_cancelled());
}

#[test]
fn replay_order_honours_the_attached_operation_cancellation() {
    use gitcomet_core::git_operation::{GitOperationContext, attach};

    let dir = tempfile::tempdir().unwrap();
    init_test_repo(dir.path());
    commit_file(dir.path(), "a", "base", "base");
    commit_file(dir.path(), "b", "next", "next");
    let repo = open_repo(dir.path());
    let ids = [CommitId("HEAD".into()), CommitId("HEAD~1".into())];
    let operation = GitOperationContext::new("Order commits", |_, _| {});
    let _scope = attach(&operation);
    operation.cancellation().cancel();
    let error = repo.topologically_order_commits_impl(&ids).unwrap_err();
    assert!(matches!(error.kind(), ErrorKind::Cancelled));
}

/// Runs git in `workdir` with `input` on its stdin; it must succeed.
pub(super) fn git_with_stdin(workdir: &Path, args: &[&str], input: &[u8]) {
    use std::io::Write as _;
    let mut child = git_command()
        .arg("-C")
        .arg(workdir)
        .args(args)
        .stdin(std::process::Stdio::piped())
        .stdout(std::process::Stdio::null())
        .stderr(std::process::Stdio::piped())
        .spawn()
        .expect("spawn git");
    // Checked after the exit: git rejecting the stream closes the pipe, and
    // its stderr says why where the write error would only say EPIPE.
    let written = child.stdin.take().expect("git stdin").write_all(input);
    let output = child.wait_with_output().expect("git exit");
    assert!(
        output.status.success(),
        "git {args:?} failed: {}",
        String::from_utf8_lossy(&output.stderr)
    );
    written.expect("write git stdin");
}

fn commit_file(workdir: &Path, path: &str, contents: &str, message: &str) {
    write_file(workdir, path, contents);
    git_success(workdir, &["add", path]);
    git_success(workdir, &["commit", "-m", message]);
}

/// Classification costs a header lookup and a small read per file (~2 us), so
/// it runs far past the line-stat limit: asset imports are the commits whose
/// badges matter. Only enormous commits skip it.
#[test]
fn commit_pointer_classification_outlasts_the_stats_limit() {
    for (count, classified) in [
        (COMMIT_STATS_MAX_FILES + 1, true),
        (COMMIT_POINTER_MAX_FILES + 1, false),
    ] {
        let dir = tempfile::tempdir().unwrap();
        let workdir = dir.path();
        init_test_repo(workdir);
        // Local attributes activate LFS without adding a file to the commit.
        write_file(workdir, ".git/info/attributes", "*.bin filter=lfs\n");
        let pointer = format!(
            "version https://git-lfs.github.com/spec/v1\noid sha256:{}\nsize 1\n",
            "1".repeat(64)
        );
        let mut stream = format!(
            "blob\nmark :1\ndata {}\n{pointer}\ncommit refs/heads/pointers\n\
             committer T <t@t> 1700000000 +0000\ndata 8\npointers\n",
            pointer.len()
        );
        for n in 0..count {
            stream.push_str(&format!("M 100644 :1 {n}.bin\n"));
        }
        git_with_stdin(workdir, &["fast-import", "--quiet"], stream.as_bytes());
        let id = CommitId(git_stdout(workdir, &["rev-parse", "pointers"]).into());
        let details = open_repo(workdir).commit_details_impl(&id).unwrap();
        assert_eq!(details.files.len(), count);
        assert!(
            details
                .files
                .iter()
                .all(|file| file.large_file.is_some() == classified),
            "{count} files"
        );
    }
}

#[test]
fn pointer_support_scan_is_lazy_reused_and_refreshed_with_support() {
    let dir = tempfile::tempdir().unwrap();
    let workdir = dir.path();
    init_test_repo(workdir);
    git_success(workdir, &["commit", "--allow-empty", "-m", "empty"]);
    let repo = open_repo(workdir);
    let head = || CommitId(git_stdout(workdir, &["rev-parse", "HEAD"]).into());
    assert!(repo.commit_details_impl(&head()).unwrap().files.is_empty());
    assert!(
        repo.large_file_scan.lock().unwrap().is_none(),
        "empty changes must not scan attributes, refs or the index"
    );
    commit_file(
        workdir,
        "example.bin",
        &format!(
            "version https://git-lfs.github.com/spec/v1\noid sha256:{}\nsize 12\n",
            "1".repeat(64)
        ),
        "example",
    );
    assert!(
        repo.commit_details_impl(&head()).unwrap().files[0]
            .large_file
            .is_none()
    );
    let cached = repo.large_file_scan.lock().unwrap().clone().unwrap();
    assert!(
        repo.commit_details_impl(&head()).unwrap().files[0]
            .large_file
            .is_none()
    );
    assert!(Arc::ptr_eq(
        &cached,
        repo.large_file_scan.lock().unwrap().as_ref().unwrap()
    ));
    write_file(workdir, ".gitattributes", "*.bin filter=lfs\n");
    repo.large_file_support_impl(&CancellationToken::new())
        .unwrap();
    assert!(
        repo.commit_details_impl(&head()).unwrap().files[0]
            .large_file
            .is_some()
    );
    assert!(!Arc::ptr_eq(
        &cached,
        repo.large_file_scan.lock().unwrap().as_ref().unwrap()
    ));
}

#[test]
fn cursor_gate_skips_until_after_last_seen() {
    let cursor = LogCursor {
        last_seen: CommitId("c2".into()),
        resume_from: None,
        resume_token: None,
    };
    let mut gate = CursorGate::new(Some(&cursor));

    assert!(gate.should_skip("c1"));
    assert!(gate.should_skip("c2"));
    assert!(!gate.should_skip("c3"));
    assert!(!gate.should_skip("c4"));
}

#[test]
fn object_id_from_commit_id_rejects_invalid_hex() {
    assert!(
        object_id_from_commit_id(&CommitId("not-a-sha".into()), gix::hash::Kind::Sha1).is_none()
    );
    let sha1 = CommitId("a".repeat(40).into());
    assert!(object_id_from_commit_id(&sha1, gix::hash::Kind::Sha1).is_some());
    assert!(object_id_from_commit_id(&sha1, gix::hash::Kind::Sha256).is_none());
}

#[test]
fn shallow_snapshot_uses_contents_even_when_stat_metadata_collides() {
    let tmp = tempfile::tempdir().expect("tempdir");
    let workdir = tmp.path();
    init_test_repo(workdir);
    let repo = open_repo(workdir);
    let local_repo = repo.repo();
    let shallow_file = local_repo.shallow_file().expect("shallow file path");

    fs::write(&shallow_file, b"1111111111111111111111111111111111111111\n")
        .expect("write first shallow boundary");
    let first_metadata = fs::metadata(&shallow_file).expect("first shallow metadata");
    let first_modified = first_metadata.modified().expect("first shallow mtime");
    let first = shallow_snapshot(&local_repo).expect("first shallow snapshot");

    fs::write(&shallow_file, b"2222222222222222222222222222222222222222\n")
        .expect("replace shallow boundary with the same length");
    fs::OpenOptions::new()
        .write(true)
        .open(&shallow_file)
        .expect("open shallow boundary")
        .set_times(fs::FileTimes::new().set_modified(first_modified))
        .expect("restore shallow mtime");

    let second_metadata = fs::metadata(&shallow_file).expect("second shallow metadata");
    assert_eq!(second_metadata.len(), first_metadata.len());
    assert_eq!(second_metadata.modified().ok(), Some(first_modified));
    let second = shallow_snapshot(&local_repo).expect("second shallow snapshot");
    assert_ne!(
        first, second,
        "cache identity must come from the object ids"
    );
}

#[test]
fn a_shallow_boundary_is_the_id_a_line_starts_with() {
    let tmp = tempfile::tempdir().expect("tempdir");
    let workdir = tmp.path();
    init_test_repo(workdir);
    let repo = open_repo(workdir);
    let local_repo = repo.repo();
    let shallow_file = local_repo.shallow_file().expect("shallow file path");
    let listed = |digit: &str| {
        let id = gix::ObjectId::from_hex(digit.repeat(40).as_bytes()).expect("object id");
        is_shallow_boundary(&local_repo, &id).expect("shallow boundary")
    };
    assert!(!listed("1"), "a full clone has no boundary");

    let line = |digit: &str, count: usize| digit.repeat(count);
    fs::write(
        &shallow_file,
        [
            line("1", 40),
            line("A", 40) + " and what follows it",
            line("b", 39),
            format!("not first {}", line("c", 40)),
            line("d", 40),
        ]
        .join("\n"),
    )
    .expect("write shallow boundary");
    assert!(listed("1"));
    assert!(listed("a"), "Git reads either case and stops after the id");
    assert!(!listed("b"), "one digit short");
    assert!(!listed("c"), "not where a line starts");
    assert!(listed("d"), "the last line needs no end");
    assert!(!listed("e"));
}

#[test]
fn only_a_missing_object_allows_the_date_order_fallback() {
    use gix::error::ErrorExt as _;
    // The classes gix raises for a missing object and for broken walk state.
    let missing = gix::error::not_found("An object with id 1111111 could not be found")
        .raise_erased()
        .raise(gix::error::message("date-order setup failed"))
        .erased()
        .into();
    let corrupt = gix::error::corruption("Internal state (bitflags) not found").into();
    let cancelled = gix::Error::from_error(std::io::Error::from(std::io::ErrorKind::Interrupted));

    assert!(topo_build_error_is_missing_object(&missing));
    assert!(!topo_build_error_is_missing_object(&corrupt));
    assert!(!topo_build_error_is_missing_object(&cancelled));
}

#[test]
fn compare_files_lists_changes_between_two_commits() {
    use gitcomet_core::domain::FileStatusKind;
    use gitcomet_core::services::{CancellationToken, ComparisonOptions, GitRepository};

    let tmp = tempfile::tempdir().expect("tempdir");
    let repo = tmp.path();
    init_test_repo(repo);

    // Base commit: two files.
    write_file(repo, "keep.txt", "one\ntwo\n");
    write_file(repo, "gone.txt", "delete me\n");
    git_success(repo, &["add", "."]);
    git_success(repo, &["commit", "-m", "base"]);
    let from = git_stdout(repo, &["rev-parse", "HEAD"]);

    // Target commit: modify keep.txt, delete gone.txt, add new.txt.
    write_file(repo, "keep.txt", "one\ntwo\nthree\n");
    fs::remove_file(repo.join("gone.txt")).expect("remove gone.txt");
    write_file(repo, "new.txt", "brand new\n");
    git_success(repo, &["add", "-A"]);
    git_success(repo, &["commit", "-m", "target"]);
    let to = git_stdout(repo, &["rev-parse", "HEAD"]);

    let opened = open_repo(repo);
    let mut files = opened
        .compare_files(
            &CommitId(from.into()),
            Some(&CommitId(to.into())),
            &ComparisonOptions::direct(),
            &CancellationToken::new(),
        )
        .expect("compare_files should succeed")
        .files;
    files.sort_by(|a, b| a.path.cmp(&b.path));

    let by_path: Vec<(String, FileStatusKind)> = files
        .iter()
        .map(|f| (f.path.to_string_lossy().into_owned(), f.kind))
        .collect();
    assert_eq!(
        by_path,
        vec![
            ("gone.txt".to_string(), FileStatusKind::Deleted),
            ("keep.txt".to_string(), FileStatusKind::Modified),
            ("new.txt".to_string(), FileStatusKind::Added),
        ]
    );
}

#[test]
fn compare_files_lists_changes_against_the_working_tree() {
    use gitcomet_core::domain::FileStatusKind;
    use gitcomet_core::services::{CancellationToken, ComparisonOptions, GitRepository};

    let tmp = tempfile::tempdir().expect("tempdir");
    let repo = tmp.path();
    init_test_repo(repo);

    // Committed base: two files.
    write_file(repo, "keep.txt", "one\ntwo\n");
    write_file(repo, "gone.txt", "delete me\n");
    git_success(repo, &["add", "."]);
    git_success(repo, &["commit", "-m", "base"]);
    let from = git_stdout(repo, &["rev-parse", "HEAD"]);

    // Uncommitted worktree changes: modify keep.txt (unstaged), delete
    // gone.txt (staged), add new.txt (staged). `git diff <from>` compares the
    // commit directly to the worktree, so all three show; the untracked
    // scratch file does not.
    write_file(repo, "keep.txt", "one\ntwo\nthree\n");
    fs::remove_file(repo.join("gone.txt")).expect("remove gone.txt");
    write_file(repo, "new.txt", "brand new\n");
    git_success(repo, &["add", "new.txt", "gone.txt"]);
    write_file(repo, "untracked.txt", "scratch\n");

    let opened = open_repo(repo);
    // `None` tip = compare `from` against the working tree.
    let mut files = opened
        .compare_files(
            &CommitId(from.into()),
            None,
            &ComparisonOptions::direct(),
            &CancellationToken::new(),
        )
        .expect("compare_files should succeed")
        .files;
    files.sort_by(|a, b| a.path.cmp(&b.path));

    let by_path: Vec<(String, FileStatusKind)> = files
        .iter()
        .map(|f| (f.path.to_string_lossy().into_owned(), f.kind))
        .collect();
    assert_eq!(
        by_path,
        vec![
            ("gone.txt".to_string(), FileStatusKind::Deleted),
            ("keep.txt".to_string(), FileStatusKind::Modified),
            ("new.txt".to_string(), FileStatusKind::Added),
        ]
    );
}

/// What `compare_files` lists against the working tree after a gitlink
/// `vendor/sub` is staged straight into the index: no submodule clone needed
/// for the 160000 entry mode. The directory has to exist or `git diff
/// <commit>` skips the entry when comparing against the working tree.
fn worktree_files_with_a_staged_gitlink() -> Vec<CommitFileChange> {
    use gitcomet_core::services::{CancellationToken, ComparisonOptions, GitRepository};

    let tmp = tempfile::tempdir().expect("tempdir");
    let repo = tmp.path();
    init_test_repo(repo);
    write_file(repo, "keep.txt", "one\n");
    git_success(repo, &["add", "."]);
    git_success(repo, &["commit", "-m", "base"]);
    let from = git_stdout(repo, &["rev-parse", "HEAD"]);
    fs::create_dir_all(repo.join("vendor/sub")).expect("create gitlink dir");
    git_success(
        repo,
        &[
            "update-index",
            "--add",
            "--cacheinfo",
            &format!(
                "160000,{},vendor/sub",
                "1".repeat(gix::open(repo).unwrap().object_hash().len_in_hex())
            ),
        ],
    );
    open_repo(repo)
        .compare_files(
            &CommitId(from.into()),
            None,
            &ComparisonOptions::direct(),
            &CancellationToken::new(),
        )
        .expect("compare_files should succeed")
        .files
}

fn staged_gitlink(files: &[CommitFileChange]) -> &CommitFileChange {
    files
        .iter()
        .find(|f| f.path.to_string_lossy() == "vendor/sub")
        .expect("the gitlink should be listed")
}

/// A gitlink has to be flagged as a submodule on both comparison paths. The
/// tree-diff path reads the entry mode; the working-tree path only gets modes
/// out of `git diff --raw`, so a plain `--name-status` listing would render
/// the same submodule as an ordinary file.
#[test]
fn compare_files_flags_a_submodule_pointer_against_the_working_tree() {
    let files = worktree_files_with_a_staged_gitlink();
    assert!(
        staged_gitlink(&files).is_submodule,
        "a gitlink must be reported as a submodule, not as a plain file"
    );
    assert!(
        files
            .iter()
            .all(|f| f.is_submodule == (f.path.to_string_lossy() == "vendor/sub")),
        "ordinary files must not be flagged as submodules"
    );
}

/// Numstat counts a gitlink's "Subproject commit" line; a submodule pointer
/// has no line counts here, as in a commit's file list.
#[test]
fn a_submodule_pointer_has_no_line_counts_against_the_working_tree() {
    let files = worktree_files_with_a_staged_gitlink();
    let gitlink = staged_gitlink(&files);
    assert_eq!(
        (gitlink.line_stats.additions, gitlink.line_stats.deletions),
        (None, None)
    );
}

/// A rename is the one `git diff --raw` record that carries *two* path
/// fields instead of one. Mis-counting them shifts every following record by
/// a field, silently pairing paths with the wrong statuses for the rest of
/// the listing, so the shape is worth pinning directly.
#[test]
fn compare_files_parses_renames_against_the_working_tree() {
    use gitcomet_core::domain::FileStatusKind;
    use gitcomet_core::services::{CancellationToken, ComparisonOptions, GitRepository};

    let tmp = tempfile::tempdir().expect("tempdir");
    let repo = tmp.path();
    init_test_repo(repo);

    // Enough identical content that git scores the move as a rename.
    let body = "alpha\nbeta\ngamma\ndelta\nepsilon\n";
    write_file(repo, "old_name.txt", body);
    write_file(repo, "untouched.txt", "steady\n");
    git_success(repo, &["add", "."]);
    git_success(repo, &["commit", "-m", "base"]);
    let from = git_stdout(repo, &["rev-parse", "HEAD"]);

    // Rename, then change a second file so a mis-parse would visibly shift
    // the records that follow the two-path one.
    fs::remove_file(repo.join("old_name.txt")).expect("remove old_name.txt");
    write_file(repo, "new_name.txt", body);
    write_file(repo, "untouched.txt", "steady\nplus one\n");
    git_success(repo, &["add", "-A"]);

    let opened = open_repo(repo);
    let mut files = opened
        .compare_files(
            &CommitId(from.into()),
            None,
            &ComparisonOptions::direct(),
            &CancellationToken::new(),
        )
        .expect("compare_files should succeed")
        .files;
    files.sort_by(|a, b| a.path.cmp(&b.path));

    let by_path: Vec<(String, FileStatusKind)> = files
        .iter()
        .map(|f| (f.path.to_string_lossy().into_owned(), f.kind))
        .collect();
    assert_eq!(
        by_path,
        vec![
            ("new_name.txt".to_string(), FileStatusKind::Renamed),
            ("untouched.txt".to_string(), FileStatusKind::Modified),
        ],
        "the rename must report its destination path, and the record after \
             it must not be shifted"
    );
}

/// The empty tree is how the changes a root commit *introduces* are
/// expressed — a root has no parent to diff from — so it has to resolve as a
/// comparison base even though it is not a commit.
#[test]
fn compare_files_accepts_the_empty_tree_as_a_base() {
    use gitcomet_core::domain::{FileStatusKind, empty_tree_id_like};
    use gitcomet_core::services::{CancellationToken, ComparisonOptions, GitRepository};

    let tmp = tempfile::tempdir().expect("tempdir");
    let repo = tmp.path();
    init_test_repo(repo);

    write_file(repo, "a.txt", "one\n");
    write_file(repo, "b.txt", "two\n");
    git_success(repo, &["add", "."]);
    git_success(repo, &["commit", "-m", "root"]);
    let root = git_stdout(repo, &["rev-parse", "HEAD"]);

    let opened = open_repo(repo);
    let mut files = opened
        .compare_files(
            &empty_tree_id_like(&CommitId(root.clone().into())).unwrap(),
            Some(&CommitId(root.into())),
            &ComparisonOptions::direct(),
            &CancellationToken::new(),
        )
        .expect("the empty tree should resolve as a base")
        .files;
    files.sort_by(|a, b| a.path.cmp(&b.path));

    let by_path: Vec<(String, FileStatusKind)> = files
        .iter()
        .map(|f| (f.path.to_string_lossy().into_owned(), f.kind))
        .collect();
    // Everything the root commit introduces shows up, rather than nothing.
    assert_eq!(
        by_path,
        vec![
            ("a.txt".to_string(), FileStatusKind::Added),
            ("b.txt".to_string(), FileStatusKind::Added),
        ]
    );
}

#[test]
fn rename_destination_at_commit_resolves_rename_introduced_at_merge() {
    // Regression: a bare `git diff-tree <merge>` prints nothing (it needs
    // -m/-c/--cc), so resolving a rename introduced at a merge commit used to
    // fail and the followed file fell back to a now-nonexistent path. The fix
    // diffs against the first parent explicitly, which works for merges too.
    let tmp = tempfile::tempdir().expect("tempdir");
    let repo = tmp.path();
    init_test_repo(repo);

    commit_file(repo, "src/old.txt", "alpha\nbeta\ngamma\n", "base");
    let main = git_stdout(repo, &["rev-parse", "--abbrev-ref", "HEAD"]);

    // A side branch edits the file so the merge is a real (non-ff) merge.
    git_success(repo, &["checkout", "-b", "feature"]);
    commit_file(
        repo,
        "src/old.txt",
        "alpha\nbeta two\ngamma\n",
        "edit on feature",
    );

    // Back on the mainline, advance unrelated history, then merge feature but
    // resolve it by renaming the file — a rename that exists only at the merge
    // commit relative to its first parent.
    git_success(repo, &["checkout", &main]);
    commit_file(repo, "other.txt", "x\n", "main advance");
    git_success(repo, &["merge", "--no-commit", "--no-ff", "feature"]);
    fs::create_dir_all(repo.join("lib")).expect("create lib dir");
    git_success(repo, &["mv", "src/old.txt", "lib/new.txt"]);
    git_success(repo, &["commit", "-m", "evil merge rename"]);
    let merge = git_stdout(repo, &["rev-parse", "HEAD"]);

    let opened = open_repo(repo);
    let resolved = opened
        .rename_destination_at_commit(&CommitId(merge.into()), Path::new("src/old.txt"))
        .expect("rename resolution should not error");
    assert_eq!(resolved, Some(PathBuf::from("lib/new.txt")));
}

/// A rename between names Git would quote, for a quote, a backslash or a
/// control character, resolves by the names themselves.
#[cfg(not(windows))]
#[test]
fn rename_destination_at_commit_reads_quoted_names() {
    use gitcomet_core::services::GitRepository as _;
    let tmp = tempfile::tempdir().expect("tempdir");
    let repo = tmp.path();
    init_test_repo(repo);
    let (old, new) = ("tab\told.txt", "new \"quoted\\name\".txt");
    commit_file(repo, old, "alpha\nbeta\n", "base");
    git_success(repo, &["mv", "--", old, new]);
    git_success(repo, &["commit", "-m", "rename"]);
    let rename = CommitId(git_stdout(repo, &["rev-parse", "HEAD"]).into());

    let opened = open_repo(repo);
    assert_eq!(
        opened
            .rename_destination_at_commit(&rename, Path::new(old))
            .expect("rename resolution should not error"),
        Some(PathBuf::from(new))
    );
    assert_eq!(
        opened
            .resolve_file_path_at_commit(Path::new(old), &rename)
            .expect("path resolution should not error"),
        Some(PathBuf::from(new))
    );
}

/// A name that is not UTF-8 resolves as the bytes it is, and a rename beside
/// it in the same commit resolves too. Not on macOS, whose file system takes
/// only UTF-8 names.
#[cfg(target_os = "linux")]
#[test]
fn rename_destination_at_commit_reads_names_that_are_not_utf8() {
    use std::ffi::OsStr;
    use std::os::unix::ffi::OsStrExt as _;
    let tmp = tempfile::tempdir().expect("tempdir");
    let repo = tmp.path();
    init_test_repo(repo);
    let latin1 = OsStr::from_bytes(b"caf\xe9 \"v1\".txt");
    fs::write(repo.join(latin1), "latin\n").expect("write the Latin-1 name");
    write_file(repo, "a.txt", "alpha\n");
    git_success(repo, &["add", "-A"]);
    git_success(repo, &["commit", "-m", "base"]);
    for (from, to) in [(latin1, "v1.txt"), (OsStr::new("a.txt"), "b.txt")] {
        let status = git_command()
            .arg("-C")
            .arg(repo)
            .args(["mv", "--"])
            .arg(from)
            .arg(to)
            .status()
            .expect("spawn git mv");
        assert!(status.success(), "git mv {from:?}");
    }
    git_success(repo, &["commit", "-m", "rename both"]);
    let rename = CommitId(git_stdout(repo, &["rev-parse", "HEAD"]).into());

    let opened = open_repo(repo);
    for (old, new) in [(Path::new("a.txt"), "b.txt"), (Path::new(latin1), "v1.txt")] {
        assert_eq!(
            opened
                .rename_destination_at_commit(&rename, old)
                .expect("rename resolution should not error"),
            Some(PathBuf::from(new)),
            "{old:?}"
        );
    }
}

#[test]
fn rename_source_at_commit_names_only_a_file_that_commit_renamed() {
    use gitcomet_core::services::GitRepository as _;
    let tmp = tempfile::tempdir().expect("tempdir");
    let repo = tmp.path();
    init_test_repo(repo);
    commit_file(repo, "src/old.txt", "alpha\nbeta\ngamma\n", "base");
    let base = CommitId(git_stdout(repo, &["rev-parse", "HEAD"]).into());
    commit_file(repo, "kept.txt", "one\n", "add kept");
    fs::create_dir_all(repo.join("lib")).expect("create lib dir");
    git_success(repo, &["mv", "src/old.txt", "lib/new.txt"]);
    write_file(repo, "kept.txt", "two\n");
    git_success(repo, &["add", "-A"]);
    git_success(repo, &["commit", "-m", "rename and edit another file"]);
    let rename = CommitId(git_stdout(repo, &["rev-parse", "HEAD"]).into());

    let opened = open_repo(repo);
    let source = |path: &str, commit: &CommitId| {
        opened
            .rename_source_at_commit(Path::new(path), commit)
            .expect("rename lookup should not error")
    };
    assert_eq!(
        source("lib/new.txt", &rename),
        Some(PathBuf::from("src/old.txt"))
    );
    assert_eq!(source("kept.txt", &rename), None);
    assert_eq!(source("src/old.txt", &base), None);
}

#[test]
fn rename_source_at_commit_finds_a_rename_onto_a_former_directory() {
    use gitcomet_core::services::GitRepository as _;
    let tmp = tempfile::tempdir().expect("tempdir");
    let repo = tmp.path();
    init_test_repo(repo);
    commit_file(repo, "docs/inner.txt", "inner\n", "add a directory");
    commit_file(repo, "notes.txt", "alpha\nbeta\ngamma\n", "add notes");
    git_success(repo, &["rm", "-r", "-q", "docs"]);
    git_success(repo, &["mv", "notes.txt", "docs"]);
    git_success(
        repo,
        &[
            "commit",
            "-m",
            "replace the directory with the renamed file",
        ],
    );
    let rename = CommitId(git_stdout(repo, &["rev-parse", "HEAD"]).into());

    assert_eq!(
        open_repo(repo)
            .rename_source_at_commit(Path::new("docs"), &rename)
            .expect("rename lookup should not error"),
        Some(PathBuf::from("notes.txt"))
    );
}

#[cfg(not(windows))]
#[test]
fn rename_source_at_commit_reads_quoted_names() {
    use gitcomet_core::services::GitRepository as _;
    let tmp = tempfile::tempdir().expect("tempdir");
    let repo = tmp.path();
    init_test_repo(repo);
    let (old, new) = ("editing.rs", "*ÄÅ`öå||.rs");
    commit_file(repo, old, "alpha\nbeta\n", "base");
    git_success(repo, &["mv", "--", old, new]);
    git_success(repo, &["commit", "-m", "rename"]);
    let rename = CommitId(git_stdout(repo, &["rev-parse", "HEAD"]).into());

    assert_eq!(
        open_repo(repo)
            .rename_source_at_commit(Path::new(new), &rename)
            .expect("rename lookup should not error"),
        Some(PathBuf::from(old))
    );
}

#[test]
fn recent_commit_message_limits_cap_large_requests_without_panicking() {
    assert_eq!(recent_commit_message_limits(0), None);
    assert_eq!(recent_commit_message_limits(1), Some((1, 5)));
    assert_eq!(recent_commit_message_limits(10), Some((10, 50)));
    assert_eq!(recent_commit_message_limits(20), Some((20, 100)));
    assert_eq!(recent_commit_message_limits(21), Some((21, 100)));
    assert_eq!(recent_commit_message_limits(100), Some((100, 100)));
    assert_eq!(recent_commit_message_limits(101), Some((100, 100)));
    assert_eq!(recent_commit_message_limits(usize::MAX), Some((100, 100)));
}

#[test]
fn recent_commit_messages_large_limit_reads_available_messages() {
    let tmp = tempfile::tempdir().expect("tempdir");
    let workdir = tmp.path();
    init_test_repo(workdir);

    commit_file(workdir, "tracked.txt", "one\n", "first");
    commit_file(workdir, "tracked.txt", "two\n", "second");
    commit_file(workdir, "tracked.txt", "three\n", "third");

    let repo = open_repo(workdir);
    let messages = repo
        .recent_commit_messages_impl(usize::MAX)
        .expect("recent commit messages");

    assert_eq!(messages.len(), 3);
    assert_eq!(messages[0].message, "third");
    assert_eq!(messages[1].message, "second");
    assert_eq!(messages[2].message, "first");
}

#[test]
fn apply_first_parent_resume_hint_uses_first_parent_of_last_commit() {
    let mut page = LogPage {
        commits: vec![
            Commit {
                id: CommitId("c1".into()),
                parent_ids: CommitParentIds::from_vec(vec![CommitId("p0".into())]),
                summary: Arc::from("one"),
                author: Arc::from("you"),
                time: std::time::SystemTime::UNIX_EPOCH,
            },
            Commit {
                id: CommitId("c2".into()),
                parent_ids: CommitParentIds::from_vec(vec![
                    CommitId("p1".into()),
                    CommitId("p2".into()),
                ]),
                summary: Arc::from("two"),
                author: Arc::from("you"),
                time: std::time::SystemTime::UNIX_EPOCH,
            },
        ],
        next_cursor: Some(LogCursor {
            last_seen: CommitId("c2".into()),
            resume_from: None,
            resume_token: None,
        }),
    };

    apply_first_parent_resume_hint(&mut page);

    assert_eq!(
        page.next_cursor
            .as_ref()
            .and_then(|cursor| cursor.resume_from.clone()),
        Some(CommitId("p1".into()))
    );
}

#[test]
fn apply_first_parent_resume_hint_clears_stale_resume_hint_when_no_parent_exists() {
    let mut page = LogPage {
        commits: vec![Commit {
            id: CommitId("c1".into()),
            parent_ids: CommitParentIds::new(),
            summary: Arc::from("one"),
            author: Arc::from("you"),
            time: std::time::SystemTime::UNIX_EPOCH,
        }],
        next_cursor: Some(LogCursor {
            last_seen: CommitId("c1".into()),
            resume_from: Some(CommitId("stale".into())),
            resume_token: None,
        }),
    };

    apply_first_parent_resume_hint(&mut page);

    assert_eq!(
        page.next_cursor.as_ref().expect("next cursor").resume_from,
        None
    );
}

#[test]
fn repeated_author_cache_reuses_arc_for_identical_names() {
    let mut cache = RepeatedAuthorCache::default();

    let first = cache.intern(b"Bench");
    let second = cache.intern(b"Bench");
    let third = cache.intern(b"Other");

    assert!(Arc::ptr_eq(&first, &second));
    assert!(!Arc::ptr_eq(&second, &third));
}

#[test]
fn next_commit_id_cache_reuses_commit_id_for_matching_first_parent() {
    let mut cache = NextCommitIdCache::default();

    let parent = CommitId(Arc::from("1111111111111111111111111111111111111111"));
    let oid = gix::ObjectId::from_hex(parent.as_ref().as_bytes()).expect("valid oid");
    cache.remember(oid.as_ref(), &parent);

    let reused = cache.reuse_or_new(oid.as_ref(), || CommitId(Arc::from("other")));
    let other_oid =
        gix::ObjectId::from_hex(b"2222222222222222222222222222222222222222").expect("valid oid");
    let fresh = cache.reuse_or_new(other_oid.as_ref(), || CommitId(Arc::from("fresh")));

    assert!(Arc::ptr_eq(&parent.0, &reused.0));
    assert_eq!(fresh.as_ref(), "fresh");
}

#[test]
fn cursor_file_history_pages_reuse_cached_follow_history() {
    let tmp = tempfile::tempdir().expect("tempdir");
    let workdir = tmp.path();
    init_test_repo(workdir);

    commit_file(workdir, "tracked.txt", "one\n", "one");
    commit_file(workdir, "tracked.txt", "two\n", "two");
    git_success(workdir, &["mv", "tracked.txt", "renamed.txt"]);
    git_success(workdir, &["commit", "-m", "rename"]);
    commit_file(workdir, "renamed.txt", "four\n", "four");

    let repo = open_repo(workdir);
    let page1 = repo
        .log_file_page(Path::new("renamed.txt"), 1, None)
        .expect("first file log page");
    assert_eq!(page1.commits.len(), 1);
    assert!(page1.next_cursor.is_some());
    assert!(
        repo.history_cache
            .file_follow
            .lock()
            .expect("log file follow cache")
            .is_empty(),
        "first page should stay bounded and avoid the full-history cache"
    );

    let page2 = repo
        .log_file_page(Path::new("renamed.txt"), 1, page1.next_cursor.as_ref())
        .expect("second file log page");
    assert_eq!(page2.commits.len(), 1);
    assert!(page2.next_cursor.is_some());

    let cached_commits = {
        let cache = repo
            .history_cache
            .file_follow
            .lock()
            .expect("log file follow cache");
        assert_eq!(cache.len(), 1);
        assert_eq!(cache[0].key.path.as_path(), Path::new("renamed.txt"));
        assert_eq!(cache[0].commits.len(), 4);
        Arc::clone(&cache[0].commits)
    };

    let page3 = repo
        .log_file_page(Path::new("renamed.txt"), 1, page2.next_cursor.as_ref())
        .expect("third file log page");
    assert_eq!(page3.commits.len(), 1);

    let cache = repo
        .history_cache
        .file_follow
        .lock()
        .expect("log file follow cache");
    assert_eq!(cache.len(), 1);
    assert!(
        Arc::ptr_eq(&cached_commits, &cache[0].commits),
        "third page should use the cached full follow result"
    );
}

/// `usize::MAX` reads as "every commit": both as a first page and as the
/// continuation the picker asks for after its bounded first page. Neither may
/// reserve that much up front or hand git a count it cannot parse.
#[test]
fn unbounded_file_history_pages_return_every_commit_without_a_cursor() {
    let tmp = tempfile::tempdir().expect("tempdir");
    let workdir = tmp.path();
    init_test_repo(workdir);

    commit_file(workdir, "tracked.txt", "one\n", "one");
    commit_file(workdir, "tracked.txt", "two\n", "two");
    git_success(workdir, &["mv", "tracked.txt", "renamed.txt"]);
    git_success(workdir, &["commit", "-m", "rename"]);
    commit_file(workdir, "renamed.txt", "four\n", "four");

    let repo = open_repo(workdir);
    let first = repo
        .log_file_page(Path::new("renamed.txt"), 1, None)
        .expect("bounded first page");
    assert_eq!(first.commits.len(), 1);

    let rest = repo
        .log_file_page(
            Path::new("renamed.txt"),
            usize::MAX,
            first.next_cursor.as_ref(),
        )
        .expect("unbounded continuation");
    let summaries: Vec<&str> = rest.commits.iter().map(|c| &*c.summary).collect();
    assert_eq!(summaries, ["rename", "two", "one"]);
    assert!(rest.next_cursor.is_none());

    let all = repo
        .log_file_page(Path::new("renamed.txt"), usize::MAX, None)
        .expect("unbounded first page");
    assert_eq!(all.commits.len(), 4);
    assert!(all.next_cursor.is_none());
}

#[test]
fn reflog_head_entries_carry_the_committer_as_author() {
    let tmp = tempfile::tempdir().expect("tempdir");
    let workdir = tmp.path();
    init_test_repo(workdir);

    commit_file(workdir, "a.txt", "one\n", "first");
    commit_file(workdir, "a.txt", "two\n", "second");

    let repo = open_repo(workdir);
    let entries = repo.reflog_head_impl(10).expect("reflog_head_impl");

    assert_eq!(entries.len(), 2);
    // Newest first: the reflog is read in reverse, matching `HEAD@{0}`
    // being the current position.
    assert_eq!(entries[0].selector.as_ref(), "HEAD@{0}");
    assert_eq!(entries[1].selector.as_ref(), "HEAD@{1}");
    for entry in &entries {
        // `user.name` from `init_test_repo` is what git records as the
        // reflog line's committer identity.
        assert_eq!(entry.author.as_ref(), "Test User");
    }
}

#[test]
fn reflog_head_impl_handles_an_unbounded_limit() {
    let tmp = tempfile::tempdir().expect("tempdir");
    let workdir = tmp.path();
    init_test_repo(workdir);
    commit_file(workdir, "a.txt", "one\n", "first");

    let repo = open_repo(workdir);
    // `usize::MAX` reads as "every entry": it must not be reserved up front.
    let entries = repo.reflog_head_impl(usize::MAX).expect("reflog_head_impl");
    assert_eq!(entries.len(), 1);
}

#[test]
fn reflog_head_impl_returns_empty_for_a_zero_limit() {
    let tmp = tempfile::tempdir().expect("tempdir");
    let workdir = tmp.path();
    init_test_repo(workdir);
    commit_file(workdir, "a.txt", "one\n", "first");

    let repo = open_repo(workdir);
    let entries = repo.reflog_head_impl(0).expect("reflog_head_impl");
    assert!(entries.is_empty());
}

#[test]
fn finishing_a_page_reports_a_request_that_was_superseded_while_it_was_built() {
    let tmp = tempfile::tempdir().expect("tempdir");
    let workdir = tmp.path();
    init_test_repo(workdir);
    commit_file(workdir, "a.txt", "one\n", "first");
    let repo = open_repo(workdir);
    let shallow = shallow_snapshot(&repo.repo()).expect("shallow snapshot");

    let key = repo.log_page_cache_key(
        HistoryMode::AllBranches,
        super::LogPageSeed::Tips(std::sync::Arc::from(Vec::new())),
        &shallow,
        10,
        None,
        None,
    );
    let page = empty_log_page();

    let live = CancellationToken::new();
    repo.finish_log_page(key.clone(), page.clone(), Some(&live))
        .expect("a live request gets its page");

    let cancelled = CancellationToken::new();
    cancelled.cancel();
    let error = repo
        .finish_log_page(key.clone(), page, Some(&cancelled))
        .expect_err("a superseded request must not be handed a page");
    assert!(
        matches!(error.kind(), ErrorKind::Cancelled),
        "expected Cancelled, got {:?}",
        error.kind()
    );

    assert!(
        repo.cached_log_page(&key).is_some(),
        "a cancelled request still leaves the page it finished in the cache"
    );
}

#[test]
fn deep_log_pages_share_a_total_cache_row_budget() {
    let tmp = tempfile::tempdir().expect("tempdir");
    init_test_repo(tmp.path());
    commit_file(tmp.path(), "a.txt", "one\n", "first");
    let repo = open_repo(tmp.path());
    let shallow = shallow_snapshot(&repo.repo()).expect("shallow snapshot");
    let commit = repo
        .log_head_page_cancellable_impl(1, None, &gitcomet_core::services::CancellationToken::new())
        .unwrap()
        .commits[0]
        .clone();
    for limit in [4000, 4001, 4002, 20_000] {
        let key = repo.log_page_cache_key(
            HistoryMode::AllBranches,
            super::LogPageSeed::Tips(Arc::from(Vec::new())),
            &shallow,
            limit,
            None,
            None,
        );
        repo.store_log_page(
            key.clone(),
            &Arc::new(LogPage {
                commits: vec![commit.clone(); limit],
                next_cursor: None,
            }),
        );
        let rows: usize = repo
            .history_cache
            .pages
            .lock()
            .unwrap()
            .iter()
            .map(|e| e.page.commits.len())
            .sum();
        assert!(rows <= 10_000, "cached {rows} rows");
        assert_eq!(repo.cached_log_page(&key).is_some(), limit <= 10_000);
    }
}

#[test]
fn a_cached_page_keeps_the_page_that_follows_it_from_being_evicted() {
    let tmp = tempfile::tempdir().expect("tempdir");
    let workdir = tmp.path();
    init_test_repo(workdir);
    for index in 0..12 {
        commit_file(
            workdir,
            "a.txt",
            &format!("v{index}\n"),
            &format!("c{index}"),
        );
    }
    let repo = open_repo(workdir);

    let mode = HistoryMode::FullReachable;
    let first = repo
        .log_history_mode_page_impl(mode, 4, None)
        .expect("first page");
    let cursor = first.next_cursor.clone().expect("a second page exists");
    repo.log_history_mode_page_impl(mode, 4, Some(&cursor))
        .expect("second page");

    let local_repo = repo.repo();
    let head = gix_head_id_or_none(&local_repo).expect("head");
    let shallow = shallow_snapshot(&local_repo).expect("shallow snapshot");
    let second_key = repo.log_page_cache_key(
        mode,
        super::LogPageSeed::Head(head),
        &shallow,
        4,
        Some(&cursor),
        None,
    );

    for round in 0..super::LOG_PAGE_CACHE_LIMIT + 4 {
        repo.log_history_mode_page_impl(mode, 5 + round, None)
            .expect("filler page");
        repo.log_history_mode_page_impl(mode, 4, None)
            .expect("refresh of the first page");
    }

    assert!(
        repo.cached_log_page(&second_key).is_some(),
        "the page below the one being refreshed was evicted, so scrolling \
             down rebuilds the walk instead of resuming it"
    );
}

#[test]
fn a_page_chunk_counts_lookahead_and_rejected_commits_as_visited() {
    let tmp = tempfile::tempdir().expect("tempdir");
    let workdir = tmp.path();
    init_test_repo(workdir);
    for index in 0..3 {
        commit_file(
            workdir,
            "a.txt",
            &format!("v{index}\n"),
            &format!("c{index}"),
        );
    }
    let repo = open_repo(workdir);
    let local_repo = repo.repo();
    let (store, _) = repo.thread_safe_repo();
    let shallow = shallow_snapshot(&local_repo).expect("shallow snapshot");
    let head = gix_head_id_or_none(&local_repo)
        .expect("read head")
        .expect("head commit");

    let mut walk = new_log_paged_walk(
        &store,
        [head],
        HistoryMode::FullReachable,
        &shallow,
        None,
        None,
        None,
    )
    .expect("build page walk");
    let mut scanned = Vec::new();
    let (commits, has_more) = {
        let mut on_chunk = |chunk: LogChunk| scanned.push(chunk.scanned);
        let mut emitter = ChunkEmitter::with_interval(&mut on_chunk, std::time::Duration::ZERO);
        log_page_from_paged_walk_state(
            &store,
            &mut walk,
            2,
            None,
            None,
            None,
            Some(&mut emitter),
            |_| true,
        )
        .expect("build page")
    };
    assert_eq!(commits.len(), 2);
    assert!(has_more);
    assert_eq!(
        scanned.last(),
        Some(&3),
        "the lookahead row was visited even though it was not decoded"
    );

    let mut rejected_walk = new_log_paged_walk(
        &store,
        [head],
        HistoryMode::FullReachable,
        &shallow,
        None,
        None,
        None,
    )
    .expect("build rejected-row walk");
    let mut rejected_scanned = Vec::new();
    let (commits, has_more) = {
        let mut on_chunk = |chunk: LogChunk| rejected_scanned.push(chunk.scanned);
        let mut emitter = ChunkEmitter::with_interval(&mut on_chunk, std::time::Duration::ZERO);
        log_page_from_paged_walk_state(
            &store,
            &mut rejected_walk,
            1,
            None,
            None,
            None,
            Some(&mut emitter),
            |_| false,
        )
        .expect("build page with rejected rows")
    };
    assert!(commits.is_empty());
    assert!(!has_more);
    assert_eq!(
        rejected_scanned.last(),
        Some(&3),
        "mode-rejected candidates still count as visited"
    );
}

#[test]
fn topo_setup_emits_a_chunk_and_honours_cancellation() {
    let tmp = tempfile::tempdir().expect("tempdir");
    let workdir = tmp.path();
    init_test_repo(workdir);
    commit_file(workdir, "a.txt", "one\n", "one");
    let repo = open_repo(workdir);
    let cancellation = CancellationToken::new();
    let cancel_from_chunk = cancellation.clone();
    let mut chunks = Vec::new();
    let error = {
        let mut on_chunk = |chunk: LogChunk| {
            chunks.push(chunk);
            cancel_from_chunk.cancel();
        };

        repo.log_history_mode_page_streaming_impl(
            HistoryMode::FullReachable,
            None,
            10,
            None,
            &cancellation,
            &mut on_chunk,
        )
        .expect_err("cancellation during topo setup must stop the request")
    };

    assert!(matches!(error.kind(), ErrorKind::Cancelled));
    assert_eq!(
        chunks,
        vec![LogChunk::default()],
        "the ordering phase must become visible before it starts"
    );
}

#[test]
fn a_resumed_topo_walk_uses_the_new_pages_cancellation_token() {
    let tmp = tempfile::tempdir().expect("tempdir");
    let workdir = tmp.path();
    init_test_repo(workdir);
    for index in 0..3 {
        commit_file(
            workdir,
            "a.txt",
            &format!("v{index}\n"),
            &format!("c{index}"),
        );
    }
    let repo = open_repo(workdir);
    let first_cancellation = CancellationToken::new();
    let first = repo
        .log_history_mode_page_streaming_impl(
            HistoryMode::FullReachable,
            None,
            1,
            None,
            &first_cancellation,
            &mut |_| {},
        )
        .expect("first page");
    first_cancellation.cancel();

    let second_cancellation = CancellationToken::new();
    let second = repo
        .log_history_mode_page_streaming_impl(
            HistoryMode::FullReachable,
            None,
            1,
            first.next_cursor.as_ref(),
            &second_cancellation,
            &mut |_| {},
        )
        .expect("the old page token must not cancel the resumed walk");

    assert_eq!(second.commits.len(), 1);
    assert!(second.next_cursor.is_some());
}

// ---------------------------------------------------------------------------
// Backend cache regression tests (object cache, commit stats, divergence memo,
// all-branches tips fingerprint, worktree-source and preview-blob memos).
// ---------------------------------------------------------------------------

/// Appends `count` linear commits on `branch` via `git fast-import`, each
/// touching `file`. `from` is the parent ref of the first commit, if any.
fn fast_import_commits(workdir: &Path, branch: &str, from: Option<&str>, count: usize, file: &str) {
    let mut stream = String::with_capacity(count * 160);
    for ix in 1..=count {
        let message = format!("commit {ix}");
        let content = format!("line {ix}\n");
        stream.push_str(&format!("commit refs/heads/{branch}\nmark :{ix}\n"));
        stream.push_str(&format!(
            "committer Test User <test@example.com> {} +0000\n",
            1_700_000_000 + ix as u64
        ));
        stream.push_str(&format!("data {}\n{message}\n", message.len()));
        if ix == 1 {
            if let Some(from) = from {
                stream.push_str(&format!("from {from}\n"));
            }
        } else {
            stream.push_str(&format!("from :{}\n", ix - 1));
        }
        stream.push_str(&format!(
            "M 100644 inline {file}\ndata {}\n{content}\n",
            content.len()
        ));
    }
    git_with_stdin(workdir, &["fast-import", "--quiet"], stream.as_bytes());
}

fn head_commit_id(workdir: &Path) -> CommitId {
    CommitId(git_stdout(workdir, &["rev-parse", "HEAD"]).into())
}

#[test]
fn commit_details_carry_the_commit_id_whatever_reference_named_it() {
    let tmp = tempfile::tempdir().expect("tempdir");
    init_test_repo(tmp.path());
    commit_file(tmp.path(), "a.txt", "a\n", "base");
    git_success(tmp.path(), &["tag", "-a", "v1", "-m", "release"]);
    let head = head_commit_id(tmp.path());
    let repo = open_repo(tmp.path());
    for reference in ["HEAD", "v1", &head.as_ref()[..8], head.as_ref()] {
        let details = repo
            .commit_details_impl(&CommitId(reference.into()))
            .unwrap();
        assert_eq!(details.id, head, "{reference}");
    }
}

#[test]
fn commit_details_stats_skip_oversized_blobs_without_inflating_them() {
    let tmp = tempfile::tempdir().expect("tempdir");
    init_test_repo(tmp.path());
    commit_file(tmp.path(), "small.txt", "a\nb\n", "base");
    let oversized = "x".repeat(COMMIT_STATS_MAX_BLOB_BYTES + 1);
    write_file(tmp.path(), "small.txt", "a\nb\nc\n");
    write_file(tmp.path(), "big.bin", &oversized);
    git_success(tmp.path(), &["add", "."]);
    git_success(tmp.path(), &["commit", "-m", "grow"]);

    let repo = open_repo(tmp.path());
    let details = repo
        .commit_details_impl(&head_commit_id(tmp.path()))
        .expect("commit details");
    let by_path = |name: &str| {
        details
            .files
            .iter()
            .find(|file| file.path == Path::new(name))
            .unwrap_or_else(|| panic!("{name} in details"))
    };
    assert_eq!(
        (
            by_path("small.txt").line_stats.additions,
            by_path("small.txt").line_stats.deletions
        ),
        (Some(1), Some(0))
    );
    assert_eq!(
        (
            by_path("big.bin").line_stats.additions,
            by_path("big.bin").line_stats.deletions
        ),
        (None, None),
        "a blob over the size cap must report unknown stats"
    );
}

#[test]
fn commit_details_stats_treat_binary_and_absent_sides_as_before() {
    let tmp = tempfile::tempdir().expect("tempdir");
    init_test_repo(tmp.path());
    commit_file(tmp.path(), "keep.txt", "one\ntwo\n", "base");
    write_file(tmp.path(), "binary.dat", "ab\0cd");
    std::fs::remove_file(tmp.path().join("keep.txt")).expect("delete keep");
    write_file(tmp.path(), "new.txt", "1\n2\n3\n");
    git_success(tmp.path(), &["add", "-A"]);
    git_success(tmp.path(), &["commit", "-m", "mixed"]);

    let repo = open_repo(tmp.path());
    let details = repo
        .commit_details_impl(&head_commit_id(tmp.path()))
        .expect("commit details");
    let stats = |name: &str| {
        let file = details
            .files
            .iter()
            .find(|file| file.path == Path::new(name))
            .unwrap_or_else(|| panic!("{name} in details"));
        (file.line_stats.additions, file.line_stats.deletions)
    };
    assert_eq!(stats("binary.dat"), (None, None));
    assert_eq!(stats("keep.txt"), (Some(0), Some(2)));
    assert_eq!(stats("new.txt"), (Some(3), Some(0)));
}

fn set_self_upstream(workdir: &Path, branch: &str) {
    let path = workdir.to_string_lossy().into_owned();
    git_success(workdir, &["remote", "add", "origin", &path]);
    git_success(workdir, &["fetch", "-q", "origin"]);
    git_success(
        workdir,
        &[
            "branch",
            &format!("--set-upstream-to=origin/{branch}"),
            branch,
        ],
    );
}

#[test]
fn upstream_divergence_is_memoized_by_tip_pair_and_recomputed_when_tips_move() {
    let tmp = tempfile::tempdir().expect("tempdir");
    init_test_repo(tmp.path());
    git_success(tmp.path(), &["checkout", "-q", "-b", "main"]);
    commit_file(tmp.path(), "a.txt", "1\n", "c1");
    set_self_upstream(tmp.path(), "main");
    commit_file(tmp.path(), "a.txt", "2\n", "c2");

    let repo = open_repo(tmp.path());
    let first = repo
        .upstream_divergence_cancellable_impl(&gitcomet_core::services::CancellationToken::new())
        .expect("divergence");
    assert_eq!(
        first,
        Some(UpstreamDivergence {
            ahead: 1,
            behind: 0
        })
    );
    assert_eq!(repo.divergence_cache.len(), 1);

    let again = repo
        .upstream_divergence_cancellable_impl(&gitcomet_core::services::CancellationToken::new())
        .expect("divergence again");
    assert_eq!(again, first);
    assert_eq!(repo.divergence_cache.len(), 1);

    commit_file(tmp.path(), "a.txt", "3\n", "c3");
    let moved = repo
        .upstream_divergence_cancellable_impl(&gitcomet_core::services::CancellationToken::new())
        .expect("divergence after move");
    assert_eq!(
        moved,
        Some(UpstreamDivergence {
            ahead: 2,
            behind: 0
        })
    );
    assert_eq!(repo.divergence_cache.len(), 2);

    // Upstream catching up produces the equal-tip fast path (no walk, no entry).
    git_success(tmp.path(), &["fetch", "-q", "origin"]);
    let caught_up = repo
        .upstream_divergence_cancellable_impl(&gitcomet_core::services::CancellationToken::new())
        .expect("divergence caught up");
    assert_eq!(caught_up, Some(UpstreamDivergence::default()));
    assert_eq!(repo.divergence_cache.len(), 2);
}

#[test]
fn upstream_divergence_honours_cancellation_inside_the_walk() {
    let tmp = tempfile::tempdir().expect("tempdir");
    init_test_repo(tmp.path());
    git_success(tmp.path(), &["checkout", "-q", "-b", "main"]);
    commit_file(tmp.path(), "a.txt", "1\n", "c1");
    set_self_upstream(tmp.path(), "main");
    fast_import_commits(tmp.path(), "main", Some("refs/heads/main^0"), 200, "a.txt");

    let repo = open_repo(tmp.path());
    let token = CancellationToken::new();
    token.cancel();
    let err = repo
        .upstream_divergence_cancellable_impl(&token)
        .expect_err("cancelled before walking");
    assert!(matches!(err.kind(), ErrorKind::Cancelled));
    assert!(
        repo.divergence_cache.len() == 0,
        "a cancelled walk must not be memoized"
    );
}

#[test]
fn upstream_divergence_cache_invalidates_on_shallow_boundary_changes() {
    let tmp = tempfile::tempdir().expect("tempdir");
    init_test_repo(tmp.path());
    git_success(tmp.path(), &["checkout", "-q", "-b", "main"]);
    commit_file(tmp.path(), "a.txt", "1\n", "c1");
    set_self_upstream(tmp.path(), "main");
    commit_file(tmp.path(), "a.txt", "2\n", "c2");
    commit_file(tmp.path(), "a.txt", "3\n", "c3");
    let middle = git_stdout(tmp.path(), &["rev-parse", "HEAD"]);
    commit_file(tmp.path(), "a.txt", "4\n", "c4");
    let tips = git_stdout(tmp.path(), &["show-ref"]);
    let head = git_stdout(tmp.path(), &["rev-parse", "HEAD"]);
    write_file(tmp.path(), ".git/shallow", &format!("{head}\n"));
    let repo = open_repo(tmp.path());
    // Model depth 1, depth 2, and unshallow without updating either ref.
    for (boundary, expected_ahead) in [(Some(head), 1), (Some(middle), 2), (None, 3)] {
        if let Some(boundary) = boundary {
            write_file(tmp.path(), ".git/shallow", &format!("{boundary}\n"));
        } else {
            fs::remove_file(tmp.path().join(".git/shallow")).expect("unshallow");
        }
        assert_eq!(git_stdout(tmp.path(), &["show-ref"]), tips);
        let fresh =
            open_repo(tmp.path())
                .upstream_divergence_cancellable_impl(
                    &gitcomet_core::services::CancellationToken::new(),
                )
                .expect("fresh divergence");
        let ahead: usize = git_stdout(
            tmp.path(),
            &["rev-list", "--count", "HEAD", "--not", "@{upstream}"],
        )
        .parse()
        .unwrap();
        assert_eq!(ahead, expected_ahead);
        assert_eq!(fresh.unwrap().ahead, ahead);
        assert_eq!(
            repo.upstream_divergence_cancellable_impl(
                &gitcomet_core::services::CancellationToken::new()
            )
            .expect("divergence"),
            fresh
        );
    }
}

#[test]
fn all_branches_tips_reuse_cached_tips_until_the_ref_namespace_changes() {
    let tmp = tempfile::tempdir().expect("tempdir");
    init_test_repo(tmp.path());
    git_success(tmp.path(), &["checkout", "-q", "-b", "main"]);
    commit_file(tmp.path(), "a.txt", "1\n", "c1");
    git_success(tmp.path(), &["branch", "topic"]);
    git_success(tmp.path(), &["tag", "-m", "v1", "v1"]);

    let repo = open_repo(tmp.path());
    let handle = repo.repo();
    let first = repo
        .all_branches_tips(&handle, &HistoryMode::AllBranches.into(), None)
        .expect("tips");
    let second = repo
        .all_branches_tips(&handle, &HistoryMode::AllBranches.into(), None)
        .expect("tips again");
    assert!(
        Arc::ptr_eq(&first, &second),
        "an unchanged ref namespace must serve the cached tips"
    );
    assert_eq!(
        first.len(),
        1,
        "main and topic share one tip; the tag is excluded"
    );

    commit_file(tmp.path(), "a.txt", "2\n", "c2");
    let handle = repo.repo();
    let moved = repo
        .all_branches_tips(&handle, &HistoryMode::AllBranches.into(), None)
        .expect("tips after commit");
    assert_eq!(moved.len(), 2, "main moved away from topic");
    assert!(!Arc::ptr_eq(&first, &moved));

    git_success(tmp.path(), &["tag", "-m", "v2", "v2"]);
    let tagged = repo
        .all_branches_tips(&handle, &HistoryMode::AllBranches.into(), None)
        .expect("tips after tag");
    assert!(
        Arc::ptr_eq(&moved, &tagged),
        "tags do not seed the walk, so a new tag must not invalidate"
    );

    git_success(tmp.path(), &["branch", "-D", "topic"]);
    let deleted = repo
        .all_branches_tips(&handle, &HistoryMode::AllBranches.into(), None)
        .expect("tips after delete");
    assert_eq!(deleted.len(), 1);

    write_file(tmp.path(), "a.txt", "dirty\n");
    git_success(tmp.path(), &["stash", "-q"]);
    let stashed = repo
        .all_branches_tips(&handle, &HistoryMode::AllBranches.into(), None)
        .expect("tips after stash");
    assert!(
        stashed.len() > deleted.len(),
        "a stash tip must be picked up: {} vs {}",
        stashed.len(),
        deleted.len()
    );
}

/// The refs are listed for the fingerprint and again for the tips, and Git can
/// change them in between.
#[test]
fn all_branches_tips_are_cached_for_the_refs_they_were_read_from() {
    let tmp = tempfile::tempdir().expect("tempdir");
    init_test_repo(tmp.path());
    git_success(tmp.path(), &["checkout", "-q", "-b", "main"]);
    commit_file(tmp.path(), "a.txt", "1\n", "c1");
    git_success(tmp.path(), &["branch", "topic"]);
    commit_file(tmp.path(), "a.txt", "2\n", "c2");
    let topic = git_stdout(tmp.path(), &["rev-parse", "topic"]);

    let repo = open_repo(tmp.path());
    let handle = repo.repo();
    let root = tmp.path().to_path_buf();
    super::repo_impl::BEFORE_TIPS.set(Some(Box::new(move || {
        git_success(&root, &["branch", "-D", "topic"]);
    })));
    let deleted = repo
        .all_branches_tips(&handle, &HistoryMode::AllBranches.into(), None)
        .expect("tips while topic is deleted");
    assert_eq!(deleted.len(), 1, "topic went before its tip was read");

    git_success(tmp.path(), &["branch", "topic", &topic]);
    let restored = repo
        .all_branches_tips(&handle, &HistoryMode::AllBranches.into(), None)
        .expect("tips after topic is back");
    assert_eq!(restored.len(), 2, "main and topic have a tip each");
}

/// The store tells a cancelled load from a failed one by the kind of the error.
#[test]
fn all_branches_tips_report_a_cancelled_listing_as_a_cancellation() {
    let tmp = tempfile::tempdir().expect("tempdir");
    init_test_repo(tmp.path());
    commit_file(tmp.path(), "a.txt", "1\n", "c1");

    let repo = open_repo(tmp.path());
    let handle = repo.repo();
    let cancellation = gitcomet_core::services::CancellationToken::new();
    let cancel = cancellation.clone();
    super::repo_impl::BEFORE_TIPS.set(Some(Box::new(move || cancel.cancel())));
    let error = repo
        .all_branches_tips(
            &handle,
            &HistoryMode::AllBranches.into(),
            Some(&cancellation),
        )
        .expect_err("the refs are not listed again");

    assert!(
        matches!(error.kind(), gitcomet_core::error::ErrorKind::Cancelled),
        "{error:?}"
    );
}

#[test]
fn all_branches_tips_follow_symbolic_refs_into_the_tag_namespace() {
    let tmp = tempfile::tempdir().expect("tempdir");
    init_test_repo(tmp.path());
    commit_file(tmp.path(), "a.txt", "1\n", "c1");
    git_success(tmp.path(), &["config", "tag.gpgSign", "false"]);
    git_success(tmp.path(), &["update-ref", "refs/tags/moving", "HEAD"]);
    git_success(
        tmp.path(),
        &["symbolic-ref", "refs/custom/latest", "refs/tags/moving"],
    );

    let repo = open_repo(tmp.path());
    let handle = repo.repo();
    let first = repo
        .all_branches_tips(&handle, &HistoryMode::AllBranches.into(), None)
        .expect("tips");
    assert_eq!(
        first.len(),
        1,
        "latest resolves through the tag to main's tip"
    );

    commit_file(tmp.path(), "a.txt", "2\n", "c2");
    let handle = repo.repo();
    let moved = repo
        .all_branches_tips(&handle, &HistoryMode::AllBranches.into(), None)
        .expect("tips after commit");
    assert_eq!(moved.len(), 2, "latest still reaches c1 through the tag");

    // Only the tag moved: its name is excluded from the fingerprint, but the
    // symbolic ref that follows it now seeds a different commit.
    git_success(tmp.path(), &["update-ref", "refs/tags/moving", "HEAD"]);
    let retagged = repo
        .all_branches_tips(&handle, &HistoryMode::AllBranches.into(), None)
        .expect("tips after retag");
    let fresh = open_repo(tmp.path())
        .all_branches_tips(&handle, &HistoryMode::AllBranches.into(), None)
        .expect("fresh tips");
    assert_eq!(retagged.as_ref(), fresh.as_ref());
    assert_eq!(retagged.len(), 1, "latest now resolves to main's tip");

    // An annotated tag makes the symbolic chain end at a tag object.
    git_success(tmp.path(), &["tag", "-f", "-m", "old", "moving", "HEAD~1"]);
    let annotated = repo
        .all_branches_tips(&handle, &HistoryMode::AllBranches.into(), None)
        .expect("tips after annotated retag");
    assert_eq!(annotated.len(), 2, "latest resolves back to c1");
}

#[test]
fn ref_metadata_cache_follows_symbolic_branches_into_the_tag_namespace() {
    let tmp = tempfile::tempdir().expect("tempdir");
    init_test_repo(tmp.path());
    commit_file(tmp.path(), "a.txt", "1\n", "c1");
    commit_file(tmp.path(), "a.txt", "2\n", "c2");
    git_success(tmp.path(), &["update-ref", "refs/tags/moving", "HEAD~1"]);
    git_success(
        tmp.path(),
        &["symbolic-ref", "refs/heads/latest", "refs/tags/moving"],
    );

    let repo = open_repo(tmp.path());
    let summary = |repo: &GixRepo| {
        repo.list_ref_metadata_impl().expect("ref metadata")["latest"]
            .summary
            .clone()
    };
    assert_eq!(summary(&repo), "c1");

    git_success(tmp.path(), &["update-ref", "refs/tags/moving", "HEAD"]);
    assert_eq!(summary(&open_repo(tmp.path())), "c2");
    assert_eq!(summary(&repo), "c2", "cache must follow the moved tag");
}

#[cfg(unix)]
#[test]
fn worktree_file_source_memo_serves_unchanged_files_and_notices_edits() {
    let tmp = tempfile::tempdir().expect("tempdir");
    init_test_repo(tmp.path());
    commit_file(tmp.path(), "src.txt", "one\ntwo\n", "base");
    let file = tmp.path().join("src.txt");
    let age_out = |path: &Path| {
        let stale = std::time::SystemTime::now() - std::time::Duration::from_secs(30);
        std::fs::File::options()
            .write(true)
            .open(path)
            .expect("open for utime")
            .set_modified(stale)
            .expect("set mtime");
    };
    age_out(&file);
    let clock = crate::repo::RacyClockSkew::set(std::time::Duration::from_secs(30));

    let repo = open_repo(tmp.path());
    let handle = repo.repo();
    let first = repo
        .cached_git_normalized_worktree_file_source(&handle, Path::new("src.txt"))
        .expect("source")
        .expect("file exists");
    // The fresh private cache file can be reused on the second read.
    let second = repo
        .cached_git_normalized_worktree_file_source(&handle, Path::new("src.txt"))
        .expect("source again")
        .expect("file exists");
    assert_eq!(repo.worktree_source_memo.lock().expect("memo").len(), 1);
    assert_eq!(first.path, second.path);
    assert_eq!(first.identity, second.identity);

    // Same length, different bytes: the in-place write changes ctime, so the
    // memo must miss and the identity (content hash) must change.
    std::fs::write(&file, "one\nTWO\n").expect("edit in place");
    age_out(&file);
    let edited = repo
        .cached_git_normalized_worktree_file_source(&handle, Path::new("src.txt"))
        .expect("source after edit")
        .expect("file exists");
    assert_ne!(edited.identity, first.identity);
    assert_eq!(
        std::fs::read(&edited.path).expect("read cache"),
        b"one\nTWO\n"
    );

    // A freshly written file (within the racy window) is served but not memoized.
    drop(clock);
    std::fs::write(&file, "fresh\n").expect("fresh write");
    let fresh = repo
        .cached_git_normalized_worktree_file_source(&handle, Path::new("src.txt"))
        .expect("fresh source")
        .expect("file exists");
    assert_eq!(std::fs::read(&fresh.path).expect("read cache"), b"fresh\n");
    let memo = repo.worktree_source_memo.lock().expect("memo");
    assert_ne!(
        memo.get(Path::new("src.txt"))
            .map(|entry| entry.identity.clone()),
        Some(fresh.identity.clone()),
        "a racy-fresh file must not be memoized"
    );
}

// A settled worktree file must memoize on its first read even though that read
// creates the cache file: the file is private to this process, so its fresh
// timestamps cannot hide a later write. Age only the worktree input: a skew
// applied to the cache file too would mask the difference.
#[cfg(unix)]
#[test]
fn worktree_file_source_memo_trusts_a_cache_file_it_just_created() {
    let tmp = tempfile::tempdir().expect("tempdir");
    init_test_repo(tmp.path());
    commit_file(tmp.path(), "settled.txt", "settled\n", "base");
    let _clock = crate::repo::RacyClockSkew::set_for_path(
        tmp.path().join("settled.txt"),
        std::time::Duration::from_secs(30),
    );

    let repo = open_repo(tmp.path());
    let handle = repo.repo();
    let read = || {
        repo.cached_git_normalized_worktree_file_source(&handle, Path::new("settled.txt"))
            .expect("source")
            .expect("file exists")
    };
    let first = read();
    assert!(
        crate::repo::DiskFileStamp::read_for_verification_memo(&first.path).is_none(),
        "the cache file must still be inside its timestamp race window"
    );
    assert_eq!(
        repo.worktree_source_memo.lock().expect("memo").len(),
        1,
        "the first read of a settled file must memoize"
    );
    let filtered = crate::repo::diff::worktree_filter_runs_for_test();
    let second = read();
    assert_eq!(
        crate::repo::diff::worktree_filter_runs_for_test(),
        filtered,
        "a read within 2 s of creating the cache file must still hit the memo"
    );
    assert_eq!(first.path, second.path);
    assert_eq!(first.identity, second.identity);
}

#[cfg(unix)]
#[test]
fn worktree_file_source_memo_invalidates_on_gitattributes_change() {
    let tmp = tempfile::tempdir().expect("tempdir");
    init_test_repo(tmp.path());
    commit_file(tmp.path(), "src.txt", "one\r\ntwo\r\n", "base");
    let file = tmp.path().join("src.txt");
    let stale = std::time::SystemTime::now() - std::time::Duration::from_secs(30);
    std::fs::File::options()
        .write(true)
        .open(&file)
        .expect("open")
        .set_modified(stale)
        .expect("mtime");

    let repo = open_repo(tmp.path());
    let handle = repo.repo();
    let first = repo
        .cached_git_normalized_worktree_file_source(&handle, Path::new("src.txt"))
        .expect("source")
        .expect("exists");
    assert_eq!(std::fs::read(&first.path).expect("read"), b"one\r\ntwo\r\n");

    write_file(tmp.path(), ".gitattributes", "*.txt text eol=lf\n");
    let handle = repo.repo();
    let normalized = repo
        .cached_git_normalized_worktree_file_source(&handle, Path::new("src.txt"))
        .expect("source after attributes")
        .expect("exists");
    assert_ne!(normalized.identity, first.identity);
    assert_eq!(
        std::fs::read(&normalized.path).expect("read"),
        b"one\ntwo\n"
    );
}

#[cfg(unix)]
#[test]
fn worktree_file_source_memo_bypasses_external_clean_filters() {
    let tmp = tempfile::tempdir().expect("tempdir");
    init_test_repo(tmp.path());
    commit_file(tmp.path(), "src.txt", "one\ntwo\n", "base");
    let scripts = tempfile::tempdir().expect("script dir");
    let script = scripts.path().join("clean.sh");
    fs::write(&script, "exec tr a-z A-Z\n").unwrap();
    git_success(
        tmp.path(),
        &[
            "config",
            "filter.upper.clean",
            &format!("sh {}", script.display()),
        ],
    );
    write_file(tmp.path(), ".gitattributes", "*.txt filter=upper\n");
    fs::File::options()
        .write(true)
        .open(tmp.path().join("src.txt"))
        .unwrap()
        .set_modified(std::time::SystemTime::now() - std::time::Duration::from_secs(30))
        .unwrap();

    let repo = open_repo(tmp.path());
    let read_source = |repo: &GixRepo| {
        let source = repo
            .cached_git_normalized_worktree_file_source(&repo.repo(), Path::new("src.txt"))
            .expect("source")
            .expect("exists");
        fs::read(source.path).unwrap()
    };
    assert_eq!(read_source(&repo), b"ONE\nTWO\n");
    assert!(
        repo.worktree_source_memo.lock().unwrap().is_empty(),
        "an external driver's output cannot be validated, so it is never memoized"
    );

    // The driver changes behind git's back: no tracked input differs.
    fs::write(&script, "exec sed s/one/uno/\n").unwrap();
    assert_eq!(read_source(&open_repo(tmp.path())), b"uno\ntwo\n");
    assert_eq!(
        read_source(&repo),
        b"uno\ntwo\n",
        "the open repository must run the changed driver"
    );
}

#[test]
fn worktree_file_source_memo_invalidates_on_global_attributes_change() {
    assert_attribute_source_invalidates_memo(false);
}

#[test]
fn worktree_file_source_memo_invalidates_on_config_change() {
    use gitcomet_core::domain::{DiffArea, DiffTarget};
    let tmp = tempfile::tempdir().expect("tempdir");
    init_test_repo(tmp.path());
    git_success(tmp.path(), &["config", "core.autocrlf", "false"]);
    commit_file(tmp.path(), "src.txt", "one\ntwo\n", "base");
    let path = tmp.path().join("src.txt");
    fs::write(&path, "one\r\nTWO\r\n").unwrap();
    fs::File::options()
        .write(true)
        .open(&path)
        .unwrap()
        .set_modified(std::time::SystemTime::now() - std::time::Duration::from_secs(30))
        .unwrap();
    let _clock = crate::repo::RacyClockSkew::set(std::time::Duration::from_secs(30));
    let repo = open_repo(tmp.path());
    let target = DiffTarget::working_tree("src.txt".into(), DiffArea::Unstaged);
    let read_source = || {
        let text = repo.diff_file_text_impl(&target).unwrap().unwrap();
        fs::read(text.new_source.unwrap().path).unwrap()
    };
    assert_eq!(read_source(), b"one\r\nTWO\r\n");
    assert_eq!(read_source(), b"one\r\nTWO\r\n");
    if cfg!(unix) {
        assert_eq!(repo.worktree_source_memo.lock().unwrap().len(), 1);
    }
    git_success(tmp.path(), &["config", "core.autocrlf", "true"]);
    assert_eq!(read_source(), b"one\nTWO\n");
    git_success(tmp.path(), &["config", "core.autocrlf", "false"]);
    assert_eq!(read_source(), b"one\r\nTWO\r\n");
}

#[test]
fn worktree_file_source_memo_invalidates_on_index_attributes_change() {
    assert_attribute_source_invalidates_memo(true);
}

fn assert_attribute_source_invalidates_memo(index_only: bool) {
    let tmp = tempfile::tempdir().expect("tempdir");
    init_test_repo(tmp.path());
    commit_file(tmp.path(), "src.txt", "one\r\ntwo\r\n", "base");
    let global = tempfile::NamedTempFile::new().expect("global attributes");
    git_success(
        tmp.path(),
        &[
            "config",
            "core.attributesFile",
            global.path().to_str().unwrap(),
        ],
    );
    let attributes = if index_only {
        tmp.path().join(".gitattributes")
    } else {
        global.path().to_path_buf()
    };
    fs::write(&attributes, "*.txt -text\n").unwrap();
    if index_only {
        git_success(tmp.path(), &["add", ".gitattributes"]);
        fs::remove_file(&attributes).unwrap();
    }
    fs::File::options()
        .write(true)
        .open(tmp.path().join("src.txt"))
        .unwrap()
        .set_modified(std::time::SystemTime::now() - std::time::Duration::from_secs(30))
        .unwrap();
    let _clock = crate::repo::RacyClockSkew::set(std::time::Duration::from_secs(30));
    let repo = open_repo(tmp.path());
    let read_source = |repo: &GixRepo| {
        let source = repo
            .cached_git_normalized_worktree_file_source(&repo.repo(), Path::new("src.txt"))
            .expect("source")
            .expect("exists");
        fs::read(source.path).unwrap()
    };
    assert_eq!(read_source(&repo), b"one\r\ntwo\r\n");
    // Re-reading also exercises the memo when the platform supports it.
    assert_eq!(read_source(&repo), b"one\r\ntwo\r\n");
    // DiskFileStamp has no inode/ctime off Unix, so nothing is memoized there.
    if cfg!(unix) {
        assert_eq!(repo.worktree_source_memo.lock().unwrap().len(), 1);
    }
    fs::write(&attributes, "*.txt text eol=lf\n").unwrap();
    if index_only {
        git_success(tmp.path(), &["add", ".gitattributes"]);
        fs::remove_file(&attributes).unwrap();
    }
    assert_eq!(
        read_source(&open_repo(tmp.path())),
        b"one\ntwo\n",
        "fresh repository sees changed attributes"
    );
    assert_eq!(
        read_source(&repo),
        b"one\ntwo\n",
        "memo must see changed attributes"
    );
}

#[cfg(unix)]
#[test]
fn preview_blob_verification_memo_rechecks_a_rewritten_cache_file() {
    let tmp = tempfile::tempdir().expect("tempdir");
    init_test_repo(tmp.path());
    write_file(tmp.path(), "image.bin", "real blob bytes");
    git_success(tmp.path(), &["add", "image.bin"]);
    let blob_id = gix::objs::compute_hash(
        gix::open(tmp.path()).unwrap().object_hash(),
        gix::objs::Kind::Blob,
        b"real blob bytes",
    )
    .expect("blob id");

    let repo = open_repo(tmp.path());
    let first = repo
        .cached_preview_blob_file_path(blob_id, Path::new("image.bin"))
        .expect("materialize")
        .expect("blob");
    assert!(
        repo.preview_blob_verified.lock().expect("memo").is_empty(),
        "a newly materialized file must be re-verified outside its timestamp race window"
    );
    let second = repo
        .cached_preview_blob_file_path(blob_id, Path::new("image.bin"))
        .expect("reuse")
        .expect("blob");
    assert_eq!(first, second);

    // Same-length tampering may preserve every stamp field on filesystems with
    // coarse timestamps. A fresh file must still be hashed again and repaired.
    std::fs::write(&first, b"fake blob bytes").expect("tamper");
    let third = repo
        .cached_preview_blob_file_path(blob_id, Path::new("image.bin"))
        .expect("re-verify")
        .expect("blob");
    assert_eq!(
        std::fs::read(&third).expect("read served"),
        b"real blob bytes"
    );
}

#[test]
fn commit_details_name_each_side_of_a_file_by_its_blob_id() {
    let tmp = tempfile::tempdir().expect("tempdir");
    init_test_repo(tmp.path());
    commit_file(tmp.path(), "a.txt", "one\n", "add");
    commit_file(tmp.path(), "a.txt", "two\n", "edit");

    let details = open_repo(tmp.path())
        .commit_details_impl(&head_commit_id(tmp.path()))
        .expect("details");
    let [file] = details.files.as_slice() else {
        panic!("one changed file, got {}", details.files.len());
    };
    let blob = |rev: &str| git_stdout(tmp.path(), &["rev-parse", rev]);
    assert_eq!(
        file.old_id.as_ref().map(|id| id.0.as_ref()),
        Some(blob("HEAD~1:a.txt").as_str())
    );
    assert_eq!(
        file.new_id.as_ref().map(|id| id.0.as_ref()),
        Some(blob("HEAD:a.txt").as_str())
    );
}

// Timing probes: `cargo test -p gitcomet-git-gix -- --ignored --nocapture timing_`
// They print durations rather than asserting them, for before/after comparison.

#[test]
#[ignore = "timing probe"]
fn timing_commit_details_with_oversized_blobs() {
    let tmp = tempfile::tempdir().expect("tempdir");
    init_test_repo(tmp.path());
    let files = 40;
    let oversized = "y".repeat(COMMIT_STATS_MAX_BLOB_BYTES + 1);
    for ix in 0..files {
        write_file(tmp.path(), &format!("big{ix}.bin"), &oversized);
    }
    git_success(tmp.path(), &["add", "."]);
    git_success(tmp.path(), &["commit", "-q", "-m", "base"]);
    for ix in 0..files {
        write_file(
            tmp.path(),
            &format!("big{ix}.bin"),
            &format!("z{oversized}"),
        );
    }
    git_success(tmp.path(), &["add", "."]);
    git_success(tmp.path(), &["commit", "-q", "-m", "grow"]);
    git_success(tmp.path(), &["gc", "-q"]);

    let repo = open_repo(tmp.path());
    let id = head_commit_id(tmp.path());
    let started = std::time::Instant::now();
    let details = repo.commit_details_impl(&id).expect("details");
    let elapsed = started.elapsed();
    assert_eq!(details.files.len(), files);
    println!("timing commit_details {files} oversized blobs: {elapsed:?}");
}

#[test]
#[ignore = "timing probe"]
fn timing_upstream_divergence_far_behind() {
    let tmp = tempfile::tempdir().expect("tempdir");
    init_test_repo(tmp.path());
    git_success(tmp.path(), &["checkout", "-q", "-b", "main"]);
    commit_file(tmp.path(), "a.txt", "1\n", "c1");
    fast_import_commits(
        tmp.path(),
        "upstream",
        Some("refs/heads/main^0"),
        20_000,
        "a.txt",
    );
    let path = tmp.path().to_string_lossy().into_owned();
    git_success(tmp.path(), &["remote", "add", "origin", &path]);
    git_success(tmp.path(), &["fetch", "-q", "origin"]);
    git_success(tmp.path(), &["config", "branch.main.remote", "origin"]);
    git_success(
        tmp.path(),
        &["config", "branch.main.merge", "refs/heads/upstream"],
    );
    git_success(tmp.path(), &["commit-graph", "write", "--reachable"]);

    let repo = open_repo(tmp.path());
    for round in 1..=3 {
        let started = std::time::Instant::now();
        let divergence =
            repo.upstream_divergence_cancellable_impl(
                &gitcomet_core::services::CancellationToken::new(),
            )
            .expect("divergence");
        println!(
            "timing upstream_divergence round {round}: {:?} -> {divergence:?}",
            started.elapsed()
        );
    }
}

#[test]
#[ignore = "timing probe"]
fn timing_all_branches_page_with_many_refs() {
    let tmp = tempfile::tempdir().expect("tempdir");
    init_test_repo(tmp.path());
    git_success(tmp.path(), &["checkout", "-q", "-b", "main"]);
    commit_file(tmp.path(), "a.txt", "1\n", "c1");
    fast_import_commits(
        tmp.path(),
        "main",
        Some("refs/heads/main^0"),
        2_000,
        "a.txt",
    );
    // One remote-tracking style ref per commit, as a fetched mirror would have.
    let mut refs = String::new();
    for ix in 0..2_000 {
        let id = git_stdout(tmp.path(), &["rev-parse", &format!("main~{ix}")]);
        refs.push_str(&format!("create refs/remotes/origin/b{ix} {id}\n"));
    }
    git_with_stdin(tmp.path(), &["update-ref", "--stdin"], refs.as_bytes());
    git_success(tmp.path(), &["pack-refs", "--all"]);

    let repo = open_repo(tmp.path());
    for round in 1..=3 {
        let started = std::time::Instant::now();
        let page = repo
            .log_all_branches_page_cancellable_impl(
                50,
                None,
                &gitcomet_core::services::CancellationToken::new(),
            )
            .expect("all branches page");
        println!(
            "timing all_branches_page round {round}: {:?} ({} commits)",
            started.elapsed(),
            page.commits.len()
        );
    }
}

#[test]
#[ignore = "timing probe"]
fn timing_ref_metadata_with_many_refs() {
    let tmp = tempfile::tempdir().expect("tempdir");
    init_test_repo(tmp.path());
    git_success(tmp.path(), &["checkout", "-q", "-b", "main"]);
    commit_file(tmp.path(), "a.txt", "1\n", "c1");
    fast_import_commits(
        tmp.path(),
        "main",
        Some("refs/heads/main^0"),
        2_000,
        "a.txt",
    );
    let mut refs = String::new();
    for ix in 0..2_000 {
        let id = git_stdout(tmp.path(), &["rev-parse", &format!("main~{ix}")]);
        refs.push_str(&format!("create refs/remotes/origin/b{ix} {id}\n"));
    }
    git_with_stdin(tmp.path(), &["update-ref", "--stdin"], refs.as_bytes());
    git_success(tmp.path(), &["pack-refs", "--all"]);

    let repo = open_repo(tmp.path());
    for round in 1..=3 {
        let started = std::time::Instant::now();
        let metadata = repo.list_ref_metadata_impl().expect("ref metadata");
        println!(
            "timing ref_metadata round {round}: {:?} ({} refs)",
            started.elapsed(),
            metadata.len()
        );
    }
}

#[test]
fn resolve_commit_upgrades_an_abbreviated_reference_to_the_full_oid() {
    let tmp = tempfile::tempdir().expect("tempdir");
    let workdir = tmp.path();
    init_test_repo(workdir);
    commit_file(workdir, "a.txt", "one\n", "first");
    commit_file(workdir, "a.txt", "two\n", "second");
    let repo = open_repo(workdir);

    let head = git_stdout(workdir, &["rev-parse", "HEAD"]);
    let short = &head[..7];

    let resolved = repo
        .resolve_commit_impl(&CommitId(short.into()))
        .expect("resolve short sha");
    assert_eq!(resolved.id.as_ref(), head);
    assert_eq!(resolved.summary.as_ref(), "second");
    assert_eq!(resolved.author.as_ref(), "Test User");
    assert_eq!(resolved.parent_ids.len(), 1);
}

#[test]
fn resolve_commit_accepts_any_revspec_git_understands() {
    let tmp = tempfile::tempdir().expect("tempdir");
    let workdir = tmp.path();
    init_test_repo(workdir);
    commit_file(workdir, "a.txt", "one\n", "first");
    commit_file(workdir, "a.txt", "two\n", "second");
    // A global `tag.gpgSign` would otherwise turn this into an annotated tag.
    git_success(workdir, &["config", "tag.gpgsign", "false"]);
    git_success(workdir, &["tag", "v1"]);
    let repo = open_repo(workdir);

    let head = git_stdout(workdir, &["rev-parse", "HEAD"]);
    let parent = git_stdout(workdir, &["rev-parse", "HEAD~1"]);
    let branch = git_stdout(workdir, &["rev-parse", "--abbrev-ref", "HEAD"]);

    for (spec, expected) in [
        ("HEAD", head.as_str()),
        ("HEAD~1", parent.as_str()),
        ("v1", head.as_str()),
        (branch.as_str(), head.as_str()),
    ] {
        let resolved = repo
            .resolve_commit_impl(&CommitId(spec.into()))
            .unwrap_or_else(|e| panic!("resolve {spec}: {e}"));
        assert_eq!(resolved.id.as_ref(), expected, "resolving {spec}");
    }
}

#[test]
fn resolve_commit_reports_an_unknown_reference() {
    let tmp = tempfile::tempdir().expect("tempdir");
    let workdir = tmp.path();
    init_test_repo(workdir);
    commit_file(workdir, "a.txt", "one\n", "first");
    let repo = open_repo(workdir);

    assert!(
        repo.resolve_commit_impl(&CommitId("nosuchref".into()))
            .is_err()
    );
}

/// Repo whose store has pack A's index loaded but its data unmapped, while a
/// repack replaced A and a directory now sits at A's `.pack` path: mapping it
/// fails with an error other than NotFound (ENODEV here, access denied on
/// Windows), which gix never recovers from by itself.
fn repo_with_unmappable_loaded_pack(workdir: &Path) -> (GixRepo, String) {
    init_test_repo(workdir);
    commit_file(workdir, "a.txt", "one\n", "first");
    let first = git_stdout(workdir, &["rev-parse", "HEAD"]);
    git_success(workdir, &["branch", "aaa"]);
    git_success(workdir, &["repack", "-a", "-d", "-q"]);
    let pack_dir = workdir.join(".git/objects/pack");
    let old_pack = fs::read_dir(&pack_dir)
        .expect("read pack dir")
        .map(|entry| entry.expect("pack dir entry").path())
        .find(|path| path.extension().is_some_and(|ext| ext == "pack"))
        .expect("pack after repack");

    let repo = open_repo(workdir);
    let first_id = gix::ObjectId::from_hex(first.as_bytes()).expect("first id");
    assert!(
        repo.repo().has_object(first_id),
        "loads only pack A's index"
    );

    // The new commit goes on another branch so HEAD and `aaa` still peel into
    // pack A before anything misses and makes gix rescan.
    git_success(workdir, &["checkout", "-q", "-b", "zzz"]);
    commit_file(workdir, "b.txt", "two\n", "second");
    git_success(workdir, &["checkout", "-q", "-"]);
    git_success(workdir, &["repack", "-a", "-d", "-q"]);
    assert!(!old_pack.is_file(), "repack removed pack A");
    fs::create_dir(&old_pack).expect("dir at old pack path");
    // Non-empty so its size can't read as a too-small pack.
    fs::write(old_pack.join("filler"), vec![b'x'; 4096]).expect("filler");
    (repo, first)
}

#[test]
fn all_branches_history_recovers_after_repack_replaces_loaded_pack_index() {
    let tmp = tempfile::tempdir().expect("tempdir");
    let (repo, first) = repo_with_unmappable_loaded_pack(tmp.path());

    let result = gitcomet_core::services::GitRepository::read_history(
        &repo,
        &HistoryMode::AllBranches.into(),
        None,
        &Default::default(),
        &gitcomet_core::services::HistoryReadRequest::Page {
            limit: 50,
            cursor: None,
            snapshot: None,
        },
        &CancellationToken::new(),
        &mut |_| {},
    )
    .expect("history after the store reopened");
    let gitcomet_core::services::HistoryReadResult::Page { page, .. } = result else {
        panic!("expected a page, got {result:?}");
    };
    assert_eq!(page.commits.len(), 2);
    assert!(page.commits.iter().any(|c| c.id.as_ref() == first));
}

#[test]
fn indexed_ranges_survive_automatic_and_later_pack_access_retries() {
    use gitcomet_core::services::GitRepository;

    for restore_before_retry in [false, true] {
        let tmp = tempfile::tempdir().unwrap();
        let workdir = tmp.path();
        init_test_repo(workdir);
        commit_file(workdir, "a.txt", "one\n", "first");
        git_success(workdir, &["repack", "-a", "-d", "-q"]);
        let repo = open_repo(workdir);
        let cancel = CancellationToken::new();
        let index = repo
            .build_history_index(
                &HistoryMode::FullReachable.into(),
                None,
                &Default::default(),
                &cancel,
                &mut |_| {},
            )
            .unwrap()
            .unwrap();
        let id = gix::ObjectId::from_bytes_or_panic(index.id_bytes(0).unwrap());
        assert!(
            repo.range_reader_repo().unwrap().has_object(id),
            "load the range reader's pack index without mapping its data"
        );
        let pack = fs::read_dir(workdir.join(".git/objects/pack"))
            .unwrap()
            .map(|entry| entry.unwrap().path())
            .find(|path| {
                path.extension()
                    .is_some_and(|extension| extension == "pack")
            })
            .unwrap();
        let backup = pack.with_extension("blocked");
        fs::rename(&pack, &backup).unwrap();
        fs::create_dir(&pack).unwrap();
        fs::write(pack.join("filler"), vec![b'x'; 4096]).unwrap();
        let restore = || {
            fs::remove_dir_all(&pack).unwrap();
            fs::rename(&backup, &pack).unwrap();
        };
        let before = repo.shared_store();
        let mut attempts = 0;
        let result = repo.with_store_retry(|| {
            attempts += 1;
            let result = repo.read_shared_history_range(&index, 0..1, &cancel);
            if attempts == 1 {
                assert!(result.is_err(), "the initial pack access must fail");
                if restore_before_retry {
                    restore();
                }
            }
            result
        });
        assert_eq!(
            attempts, 2,
            "a real pack I/O failure must trigger automatic recovery"
        );
        let block = if restore_before_retry {
            result.expect("the automatic retry must retain the index")
        } else {
            let error = result.unwrap_err();
            assert!(
                !error.to_string().contains("interpretation changed"),
                "{error}"
            );
            restore();
            repo.read_history_range_shared(&index, 0..1, &cancel)
                .expect("a later UI retry must retain the index")
        };
        let after = repo.shared_store();
        assert_ne!(before.mapping_id, after.mapping_id);
        assert_eq!(before.id, after.id);
        assert_eq!(block.snapshot, index.snapshot);
        assert_eq!(block.commits[0].id, index.commit_id(0).unwrap());
        let rebuilt = repo
            .build_history_index(
                &HistoryMode::FullReachable.into(),
                None,
                &Default::default(),
                &cancel,
                &mut |_| {},
            )
            .unwrap()
            .unwrap();
        assert!(Arc::ptr_eq(&index, &rebuilt));
    }
}

#[test]
fn peel_failure_reports_underlying_io_error() {
    let tmp = tempfile::tempdir().expect("tempdir");
    let (repo, _) = repo_with_unmappable_loaded_pack(tmp.path());

    let error = repo
        .all_branches_tips(&repo.repo(), &HistoryMode::AllBranches.into(), None)
        .expect_err("stale store cannot map pack A");
    let message = error.to_string();
    assert!(
        message.contains("Could not open pack data file"),
        "{message}"
    );
    assert!(message.contains("os error"), "{message}");
}

#[test]
fn reopen_object_store_drops_old_store_handles() {
    let tmp = tempfile::tempdir().expect("tempdir");
    let workdir = tmp.path();
    init_test_repo(workdir);
    for index in 0..3 {
        commit_file(
            workdir,
            "a.txt",
            &format!("v{index}\n"),
            &format!("c{index}"),
        );
    }
    let second = git_stdout(workdir, &["rev-parse", "HEAD~1"]);
    let repo = open_repo(workdir);
    let first_page = repo
        .log_history_mode_page_impl(HistoryMode::FullReachable, 1, None)
        .expect("first page");
    assert_eq!(repo.history_cache.walks.lock().unwrap().entries.len(), 1);
    repo.range_reader_repo().expect("range reader");

    let active_reader = repo.repo();
    let old_objects = Arc::downgrade(&repo.thread_safe_repo().0.objects);
    let old_generation = repo.store_generation();
    repo.reopen_object_store().expect("reopen");

    assert!(repo.history_cache.walks.lock().unwrap().entries.is_empty());
    assert!(repo.history_cache.range_reader.lock().unwrap().is_none());
    let (store, generation) = repo.thread_safe_repo();
    assert!(generation > old_generation);
    let config_store = repo
        .repo_with_current_config()
        .expect("config repo")
        .into_sync()
        .objects;
    assert!(Arc::ptr_eq(&config_store, &store.objects));
    assert!(
        old_objects.upgrade().is_some(),
        "active readers retain old mappings"
    );
    drop(active_reader);
    assert!(
        old_objects.upgrade().is_none(),
        "the final reader releases old mappings"
    );
    // The old token no longer resumes anything, but the page is still right.
    let next = repo
        .log_history_mode_page_impl(
            HistoryMode::FullReachable,
            1,
            first_page.next_cursor.as_ref(),
        )
        .expect("next page");
    assert_eq!(next.commits[0].id.as_ref(), second);
}

#[test]
fn config_change_reuses_the_object_store() {
    let tmp = tempfile::tempdir().expect("tempdir");
    let workdir = tmp.path();
    init_test_repo(workdir);
    commit_file(workdir, "a.txt", "one\n", "first");
    let repo = open_repo(workdir);
    repo.repo_with_current_config().expect("config repo");

    git_success(workdir, &["config", "gitcomet.test", "changed"]);
    let config = repo.repo_with_current_config().expect("reloaded config");

    assert_eq!(
        config
            .config_snapshot()
            .string("gitcomet.test")
            .map(|value| value.to_string()),
        Some("changed".to_string())
    );
    assert!(Arc::ptr_eq(
        &config.into_sync().objects,
        &repo.thread_safe_repo().0.objects
    ));
}

/// Refs in the namespaces a hidden-refs filter targets, beside branches.
fn hidden_refs_probe_repo(workdir: &Path, loose_checkpoints: usize) -> String {
    init_test_repo(workdir);
    git_success(workdir, &["checkout", "-q", "-b", "main"]);
    commit_file(workdir, "a.txt", "1\n", "c1");
    let head = git_stdout(workdir, &["rev-parse", "HEAD"]);
    let mut stdin = String::new();
    for i in 0..5_000 {
        stdin.push_str(&format!("create refs/heads/topic/{i} {head}\n"));
        stdin.push_str(&format!("create refs/remotes/origin/topic/{i} {head}\n"));
        stdin.push_str(&format!("create refs/pull/{i}/head {head}\n"));
    }
    for i in 0..2_000 {
        stdin.push_str(&format!("create refs/t3/checkpoints/t/turn/{i} {head}\n"));
        stdin.push_str(&format!("create refs/claude/checkpoint-{i} {head}\n"));
    }
    git_with_stdin(workdir, &["update-ref", "--stdin"], stdin.as_bytes());
    git_success(workdir, &["pack-refs", "--all"]);
    let mut loose = String::new();
    for i in 0..loose_checkpoints {
        loose.push_str(&format!(
            "create refs/t3/checkpoints/loose/turn/{i} {head}\n"
        ));
    }
    if !loose.is_empty() {
        git_with_stdin(workdir, &["update-ref", "--stdin"], loose.as_bytes());
    }
    head
}

const HIDDEN_REFS_PROBE_PREFIXES: [&str; 10] = [
    "refs/t3",
    "refs/claude",
    "refs/gitcomet-pro",
    "refs/jj/keep",
    "refs/wip",
    "refs/prefetch",
    "refs/original",
    "refs/notes",
    "refs/pull",
    "refs/changes",
];

#[test]
#[ignore = "timing probe"]
fn timing_all_branches_tips_hidden_refs() {
    for (label, loose, filtered) in [
        ("packed_unfiltered", 0, false),
        ("packed_filtered", 0, true),
        ("loose2k_filtered", 2_000, true),
    ] {
        let tmp = tempfile::tempdir().expect("tempdir");
        hidden_refs_probe_repo(tmp.path(), loose);
        let options = gitcomet_core::services::RepositoryOptions::default()
            .with_history_ref_filter(gitcomet_core::services::HistoryRefFilter::excluding(
                if filtered {
                    &HIDDEN_REFS_PROBE_PREFIXES[..]
                } else {
                    &[][..]
                }
                .iter()
                .copied(),
            ));
        let repo = crate::repo::GixRepo::new_with_options(
            tmp.path().to_path_buf(),
            crate::test_support::open_gix(tmp.path()).into_sync(),
            options,
        )
        .expect("open");
        let handle = repo.repo();
        let tips = repo
            .all_branches_tips(&handle, &HistoryMode::AllBranches.into(), None)
            .expect("tips");
        let runs = 30;
        let start = std::time::Instant::now();
        for _ in 0..runs {
            std::hint::black_box(
                repo.all_branches_tips(&handle, &HistoryMode::AllBranches.into(), None)
                    .expect("tips"),
            );
        }
        let warm = start.elapsed() / runs;
        let start = std::time::Instant::now();
        for _ in 0..runs {
            *repo.history_cache.tips.lock().unwrap() = None;
            std::hint::black_box(
                repo.all_branches_tips(&handle, &HistoryMode::AllBranches.into(), None)
                    .expect("tips"),
            );
        }
        let cold = start.elapsed() / runs;
        println!(
            "timing {label} tips={} warm={:.2}ms cold={:.2}ms",
            tips.len(),
            warm.as_secs_f64() * 1e3,
            cold.as_secs_f64() * 1e3
        );
    }
}

/// `names[i]` is the file's name in commit `i`; a changed name is a rename
/// that also edits the file. Returns the commit ids, oldest first.
fn renamed_file_history(workdir: &Path, names: &[&str]) -> Vec<CommitId> {
    init_test_repo(workdir);
    let mut ids = Vec::new();
    for (ix, name) in names.iter().enumerate() {
        if let Some(previous) = ix.checked_sub(1).map(|ix| names[ix])
            && previous != *name
        {
            if let Some(parent) = Path::new(name).parent() {
                std::fs::create_dir_all(workdir.join(parent)).expect("rename target directory");
            }
            git_success(workdir, &["mv", previous, name]);
        }
        // Long enough that one changed line still reads as a rename.
        let body: String = (0..40)
            .map(|line| format!("line {line} {}\n", if line == ix % 40 { ix } else { 0 }))
            .collect();
        commit_file(workdir, name, &body, &format!("change {ix}"));
        ids.push(CommitId(
            git_stdout(workdir, &["rev-parse", "HEAD"]).trim().into(),
        ));
    }
    ids
}

fn follow_walks(run: impl FnOnce()) -> usize {
    use gitcomet_core::history_perf::{Work, capture, count};
    let _work = capture();
    let ((), commands) = crate::command_trace::capture(run);
    let by_git = commands
        .iter()
        .filter(|command| command.label == "git log --follow --name-status")
        .count();
    count(Work::FileHistoryWalk) as usize + by_git
}

const RENAMED_NAMES: [&str; 9] = [
    "a.txt", "a.txt", "b/b.txt", "b/b.txt", "c.txt", "c.txt", "a.txt", "a.txt", "d/d.txt",
];

#[test]
fn a_followed_file_resolves_to_its_name_in_every_commit() {
    let tmp = tempfile::tempdir().expect("tempdir");
    let ids = renamed_file_history(tmp.path(), &RENAMED_NAMES);
    let repo = open_repo(tmp.path());
    // Twice: answered by a walk, then from what the walk left behind.
    for _ in 0..2 {
        for (id, name) in ids.iter().zip(RENAMED_NAMES) {
            assert_eq!(
                repo.resolve_file_path_at_commit_impl(Path::new("d/d.txt"), id)
                    .expect("resolve"),
                Some(PathBuf::from(name)),
                "at {id:?}"
            );
        }
    }
}

/// A commit that left a renamed file alone is not in `git log --follow`.
/// The file's name there read as unknown, so "Open file at parent" asked
/// that commit for the newest name, which its tree does not have.
#[test]
fn a_followed_file_resolves_in_commits_that_left_it_alone() {
    let tmp = tempfile::tempdir().expect("tempdir");
    let workdir = tmp.path();
    init_test_repo(workdir);
    // Long enough that one changed line still reads as a rename.
    let body = |edited: usize| -> String {
        (0..40)
            .map(|line| format!("line {line} {}\n", usize::from(line == edited)))
            .collect()
    };
    let head = || CommitId(git_stdout(workdir, &["rev-parse", "HEAD"]).trim().into());

    commit_file(workdir, "other.txt", "zero\n", "before the file exists");
    let before_the_file = head();
    commit_file(workdir, "old.txt", &body(0), "add old.txt");
    commit_file(workdir, "other.txt", "one\n", "unrelated");
    let after_the_add = head();
    commit_file(workdir, "old.txt", &body(1), "edit old.txt");
    commit_file(workdir, "other.txt", "two\n", "unrelated again");
    let before_the_rename = head();
    git_success(workdir, &["mv", "old.txt", "new.txt"]);
    git_success(workdir, &["commit", "-m", "rename to new.txt"]);
    commit_file(workdir, "other.txt", "three\n", "unrelated once more");
    let after_the_rename = head();

    let repo = open_repo(workdir);
    for (commit, name) in [
        (&before_the_file, None),
        (&after_the_add, Some("old.txt")),
        (&before_the_rename, Some("old.txt")),
        (&after_the_rename, Some("new.txt")),
    ] {
        // From the newest name back, and from the oldest name forward.
        for path in ["new.txt", "old.txt"] {
            assert_eq!(
                repo.resolve_file_path_at_commit_impl(Path::new(path), commit)
                    .expect("resolve"),
                name.map(PathBuf::from),
                "{path} at {commit:?}"
            );
        }
    }
}

/// Followed from its oldest name, a file renamed twice is listed only up to
/// its first rename. The name that rename gave it is not one a later
/// commit's tree holds, so it is not the answer there.
#[test]
fn a_followed_file_never_resolves_to_a_name_the_commit_lacks() {
    let tmp = tempfile::tempdir().expect("tempdir");
    let workdir = tmp.path();
    init_test_repo(workdir);
    let body: String = (0..40).map(|line| format!("line {line}\n")).collect();
    let head = || CommitId(git_stdout(workdir, &["rev-parse", "HEAD"]).trim().into());

    commit_file(workdir, "old.txt", &body, "add old.txt");
    git_success(workdir, &["mv", "old.txt", "middle.txt"]);
    git_success(workdir, &["commit", "-m", "rename to middle.txt"]);
    commit_file(workdir, "other.txt", "one\n", "unrelated");
    let under_the_middle_name = head();
    git_success(workdir, &["mv", "middle.txt", "new.txt"]);
    git_success(workdir, &["commit", "-m", "rename to new.txt"]);
    commit_file(workdir, "other.txt", "two\n", "unrelated again");
    let under_the_new_name = head();

    let repo = open_repo(workdir);
    let resolve = |commit: &CommitId| {
        repo.resolve_file_path_at_commit_impl(Path::new("old.txt"), commit)
            .expect("resolve")
    };
    assert_eq!(
        resolve(&under_the_middle_name),
        Some(PathBuf::from("middle.txt"))
    );
    assert_eq!(resolve(&under_the_new_name), None);
}

#[test]
fn selecting_commits_under_older_names_walks_the_renames_once() {
    let tmp = tempfile::tempdir().expect("tempdir");
    let ids = renamed_file_history(tmp.path(), &RENAMED_NAMES);
    let repo = open_repo(tmp.path());
    let resolve = |ix: usize| {
        repo.resolve_file_path_at_commit_impl(Path::new("d/d.txt"), &ids[ix])
            .expect("resolve")
    };

    assert_eq!(follow_walks(|| drop(resolve(2))), 1);
    assert_eq!(
        follow_walks(|| {
            for ix in [0, 2, 3, 4, 5, 6, 2] {
                resolve(ix);
            }
        }),
        0,
        "the first walk already read every commit's name"
    );
}

#[test]
fn a_new_commit_walks_the_renames_again() {
    let tmp = tempfile::tempdir().expect("tempdir");
    let ids = renamed_file_history(tmp.path(), &RENAMED_NAMES);
    let repo = open_repo(tmp.path());
    let resolve = |path: &str, id: &CommitId| {
        repo.resolve_file_path_at_commit_impl(Path::new(path), id)
            .expect("resolve")
    };
    assert_eq!(follow_walks(|| drop(resolve("d/d.txt", &ids[2]))), 1);

    git_success(tmp.path(), &["mv", "d/d.txt", "e.txt"]);
    git_success(tmp.path(), &["commit", "-m", "rename again"]);
    let mut resolved = None;
    assert_eq!(
        follow_walks(|| resolved = resolve("e.txt", &ids[8])),
        1,
        "HEAD moved, so the names are read again"
    );
    assert_eq!(resolved, Some(PathBuf::from("d/d.txt")));
    assert_eq!(follow_walks(|| drop(resolve("e.txt", &ids[2]))), 0);
}

/// A fetch that deepens a shallow clone leaves `HEAD` where it was, and the
/// commits it brings have names of their own.
#[test]
fn an_unshallowed_history_walks_the_renames_again() {
    let tmp = tempfile::tempdir().expect("tempdir");
    let source = tmp.path().join("source");
    std::fs::create_dir(&source).unwrap();
    let ids = renamed_file_history(&source, &RENAMED_NAMES);
    let clone = tmp.path().join("clone");
    let url = format!("file://{}", source.display());
    git_success(
        tmp.path(),
        &["clone", "-q", "--depth", "3", &url, clone.to_str().unwrap()],
    );
    let repo = open_repo(&clone);
    let resolve = |ix: usize| {
        repo.resolve_file_path_at_commit_impl(Path::new("d/d.txt"), &ids[ix])
            .expect("resolve")
    };
    assert_eq!(resolve(6), Some(PathBuf::from("a.txt")));

    git_success(&clone, &["fetch", "-q", "--unshallow"]);
    assert_eq!(resolve(0), Some(PathBuf::from("a.txt")));
    assert_eq!(resolve(2), Some(PathBuf::from("b/b.txt")));
}

/// A replace ref changes the history `git log` walks with `HEAD` and the
/// shallow boundary as they were.
#[test]
fn a_replaced_history_walks_the_renames_again() {
    let tmp = tempfile::tempdir().expect("tempdir");
    let ids = renamed_file_history(tmp.path(), &RENAMED_NAMES);
    let repo = open_repo(tmp.path());
    let resolve = |ix: usize| {
        repo.resolve_file_path_at_commit_impl(Path::new("d/d.txt"), &ids[ix])
            .expect("resolve")
    };
    assert_eq!(resolve(0), Some(PathBuf::from("a.txt")));

    // History now starts at the fifth commit.
    git_success(tmp.path(), &["replace", "--graft", ids[4].as_ref()]);
    assert_eq!(resolve(0), None);
    assert_eq!(resolve(4), Some(PathBuf::from("c.txt")));
}

#[test]
fn followed_names_keep_each_commits_first_status_line() {
    let (one, two, three) = ("1".repeat(40), "2".repeat(40), "3".repeat(40));
    let names = FollowedNames::parse(&format!(
        "\u{1e}{one}\n\nR090\told.txt\tnew.txt\n\u{1e}{two}\n\nM\told.txt\nM\tother.txt\n\u{1e}{three}\n"
    ));
    assert_eq!(names.commits(), 2);
    assert_eq!(names.status_line(&one), Some("R090\told.txt\tnew.txt"));
    assert_eq!(names.status_line(&two), Some("M\told.txt"));
    assert_eq!(
        names.status_line(&three),
        None,
        "a record without a status line"
    );
    assert_eq!(names.status_line("not an id"), None);
}

#[test]
fn tips_lie_far_apart_by_depth_and_by_its_share_of_the_history() {
    let far = |generations: &[u32]| walk::generations_lie_far_apart(generations.iter().copied());
    // No tip in the graph, one, and tips at the same depth.
    assert!(!far(&[]));
    assert!(!far(&[1_800_000]));
    assert!(!far(&[1_800_000, 1_800_000]));
    // A release branch cut ten thousand commits ago in a long history.
    assert!(!far(&[1_800_000, 1_790_000, 1_799_990]));
    // One old branch among them.
    assert!(far(&[1_800_000, 1_790_000, 600_000]));
    // A short history: far only when thousands of commits lie between.
    assert!(!far(&[3_000, 10]));
    assert!(far(&[6_000, 1_000]));
}

#[test]
fn stash_shapes_rule_out_what_the_walk_shows_to_be_a_merge() {
    let id = |byte: u8| gix::ObjectId::from_bytes_or_panic(&[byte; 20]);
    let walk: &[(u8, &[u8])] = &[
        // A stash with untracked files: its index on the base, a root.
        (1, &[2, 3, 4]),
        // A merge of a branch that has more than one commit.
        (5, &[2, 6]),
        // An octopus of two one-commit branches: the third is no root.
        (7, &[2, 8, 9]),
        // A merge whose second parent the walk never reaches.
        (10, &[2, 11]),
        // A stash without untracked files.
        (12, &[2, 13]),
        (13, &[2]),
        (9, &[2]),
        (8, &[2]),
        (6, &[14]),
        (4, &[]),
        (3, &[2]),
        (2, &[14]),
        (14, &[]),
    ];
    let mut shapes = index::StashShapes::default();
    for &(commit, parents) in walk {
        let parents: Vec<_> = parents.iter().map(|&parent| id(parent)).collect();
        shapes.visit(id(commit), &parents);
    }
    let ruled_out: Vec<u8> = walk
        .iter()
        .map(|&(commit, _)| commit)
        .filter(|&commit| shapes.rules_out(&id(commit)))
        .collect();
    assert_eq!(ruled_out, [5, 7]);
}

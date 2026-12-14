use super::{commit_all, init, open};
use crate::git_cli::{git_stdout, run_git};
use gitcomet_core::domain::{DiffArea, DiffTarget, FileStatusKind};
use gitcomet_core::error::ErrorKind;
use gitcomet_core::services::{
    CancellationToken, ComparisonOptions, DifftoolOutcome, GitRepository, Result,
};
use gitcomet_git_gix::open_test_repo_with_trusted_config;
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

const DIFF_FILE: &str = "my $2 & file.txt";

fn difftool_repo() -> tempfile::TempDir {
    let dir = tempfile::tempdir().unwrap();
    init(dir.path());
    fs::write(dir.path().join(DIFF_FILE), "worktree").unwrap();
    dir
}

fn launch(repo: &dyn GitRepository) -> Result<DifftoolOutcome> {
    let dir = tempfile::tempdir()?;
    let target = DiffTarget::working_tree(DIFF_FILE.into(), DiffArea::Unstaged);
    repo.launch_difftool(
        &target,
        FileStatusKind::Untracked,
        dir.path(),
        &CancellationToken::new(),
    )
}

#[test]
fn git_difftool_compares_private_copies() {
    let dir = difftool_repo();
    let root = dir.path();
    let repo = open_test_repo_with_trusted_config(
        root,
        &[
            "diff.guitool=record",
            r#"difftool.record.cmd=test ! -s "$LOCAL" && cat "$REMOTE" > result && printf edited > "$REMOTE""#,
            "difftool.prompt=true",
            "difftool.trustExitCode=true",
        ],
    );
    assert_eq!(launch(&*repo).unwrap(), DifftoolOutcome::Launched);
    assert_eq!(fs::read(root.join("result")).unwrap(), b"worktree");
    assert_eq!(fs::read(root.join(DIFF_FILE)).unwrap(), b"worktree");
}

#[test]
fn git_difftool_reports_trusted_command_failures() {
    let dir = difftool_repo();
    let failing = open_test_repo_with_trusted_config(
        dir.path(),
        &[
            "diff.tool=failed",
            "difftool.failed.cmd=exit 7",
            "difftool.trustExitCode=true",
        ],
    );
    let error = launch(&*failing).unwrap_err();
    assert!(
        matches!(error.kind(), ErrorKind::Git(failure) if failure.exit_code() == Some(7)),
        "{error}"
    );
}

#[test]
fn git_difftool_never_passes_the_worktree_as_a_merge_output() {
    let dir = difftool_repo();
    let root = dir.path();
    let repo = open_test_repo_with_trusted_config(
        root,
        &[
            "diff.tool=record",
            r#"mergetool.record.cmd=printf edited > "$MERGED" && cat "$MERGED" > result"#,
            "difftool.trustExitCode=true",
        ],
    );
    assert_eq!(launch(&*repo).unwrap(), DifftoolOutcome::Launched);
    assert_eq!(fs::read(root.join("result")).unwrap(), b"edited");
    assert_eq!(fs::read(root.join(DIFF_FILE)).unwrap(), b"worktree");
}

#[cfg(unix)]
#[test]
fn repo_can_select_a_builtin_with_a_trusted_path_and_git_arguments() {
    use std::os::unix::fs::PermissionsExt as _;
    let dir = difftool_repo();
    let root = dir.path();
    let record = root.join("my kdiff3");
    fs::write(
        &record,
        r#"#!/bin/sh
printf '%s\n' "$@" > arguments
cat "$5" "$6" > result
echo 'org.kde.kdiff3: Diff: A <-> B' >&2
exit 1
"#,
    )
    .unwrap();
    fs::set_permissions(&record, fs::Permissions::from_mode(0o700)).unwrap();
    run_git(root, &["config", "diff.tool", "kdiff3"]);
    let repo = open_test_repo_with_trusted_config(
        root,
        &[
            &format!("difftool.kdiff3.path={}", record.display()),
            "difftool.trustExitCode=true",
        ],
    );
    assert_eq!(launch(&*repo).unwrap(), DifftoolOutcome::Launched);
    let args = fs::read_to_string(root.join("arguments")).unwrap();
    assert!(
        args.starts_with("--L1\nmy $2 & file.txt (A)\n--L2\nmy $2 & file.txt (B)\n"),
        "{args}"
    );
    assert_eq!(fs::read(root.join("result")).unwrap(), b"worktree");
    for file in args.lines().skip(4) {
        assert!(!Path::new(file).exists());
    }
    fs::remove_file(record).unwrap();
    let error = launch(&*repo).unwrap_err();
    assert!(error.to_string().contains("my kdiff3"), "{error}");
}

#[test]
fn repo_cannot_override_a_trusted_diff_command_or_redirect_its_executable() {
    let dir = difftool_repo();
    let root = dir.path();
    run_git(root, &["config", "difftool.test.cmd", "touch untrusted"]);
    let repo = open_test_repo_with_trusted_config(
        root,
        &["diff.tool=test", "difftool.test.cmd=touch trusted"],
    );
    assert_eq!(launch(&*repo).unwrap(), DifftoolOutcome::Launched);
    assert!(root.join("trusted").exists());
    assert!(!root.join("untrusted").exists());
    for key in ["difftool.test.path", "mergetool.test.path"] {
        run_git(root, &["config", key, "untrusted-tool"]);
        let repo = open_test_repo_with_trusted_config(
            root,
            &["diff.tool=test", "difftool.test.cmd=touch trusted"],
        );
        let error = launch(&*repo).unwrap_err();
        assert!(error.to_string().contains(key), "{error}");
        run_git(root, &["config", "--unset", key]);
    }
}

#[test]
fn repository_cannot_select_an_unapproved_custom_tool_over_the_git_default() {
    let dir = difftool_repo();
    let root = dir.path();
    run_git(root, &["config", "diff.guitool", "other"]);
    let other = "difftool.other.cmd=touch unexpected";
    let repo = open_test_repo_with_trusted_config(root, &[other]);
    let error = launch(&*repo).unwrap_err();
    assert!(error.to_string().contains("diff.guitool"), "{error}");
    let repo = open_test_repo_with_trusted_config(
        root,
        &[
            other,
            "diff.tool=record",
            "difftool.record.cmd=touch expected",
        ],
    );
    assert_eq!(launch(&*repo).unwrap(), DifftoolOutcome::Launched);
    assert!(root.join("expected").exists());
    assert!(!root.join("unexpected").exists());
}

fn consent_key(message: &str) -> &str {
    message
        .lines()
        .find_map(|line| {
            line.trim()
                .strip_prefix("git config --global ")?
                .strip_suffix(" true")
        })
        .unwrap_or_else(|| panic!("expected a copyable approval command in {message}"))
}

#[test]
fn repository_commands_require_consent_even_when_the_tool_is_builtin() {
    for key in ["difftool.meld.cmd", "mergetool.meld.cmd"] {
        let dir = difftool_repo();
        let root = dir.path();
        run_git(root, &["config", "diff.tool", "meld"]);
        run_git(root, &["config", key, "touch untrusted"]);
        let repo = open_test_repo_with_trusted_config(root, &[]);
        let error = launch(&*repo).unwrap_err().to_string();
        assert!(error.contains(key), "{error}");
        assert!(consent_key(&error).contains(".difftool.allowrepolocalcmd-"));
        assert!(!root.join("untrusted").exists());
    }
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
fn commit_to_worktree_reads_only_missing_skip_worktree_entries_from_the_index() {
    let dir = tempfile::tempdir().unwrap();
    let root = dir.path();
    init(root);
    let name = "outside/file.txt";
    fs::create_dir(root.join("outside")).unwrap();
    fs::write(root.join(".gitattributes"), "*.txt text eol=crlf\n").unwrap();
    fs::write(root.join(name), "original\n").unwrap();
    let base = commit_all(root, "first");
    fs::write(root.join(name), "indexed\n").unwrap();
    commit_all(root, "second");
    run_git(root, &["sparse-checkout", "set", "--cone", "inside"]);
    assert!(!root.join(name).exists());
    let repo = open(root);
    let comparison = repo
        .compare_files(
            &base,
            None,
            &ComparisonOptions::direct(),
            &CancellationToken::new(),
        )
        .unwrap();
    let file = super::change(&comparison.files, name);
    assert_eq!(file.kind, FileStatusKind::Modified);
    assert!(file.new_id.is_some());
    let target = DiffTarget::commit_range(base, None, Some(name.into()));
    let (old, new) = compare(&*repo, &target, file.kind).unwrap();
    assert_eq!(old, b"original\r\n");
    assert_eq!(new, b"indexed\r\n");
    assert!(!root.join(name).exists());
    run_git(root, &["sparse-checkout", "reapply", "--sparse-index"]);
    assert!(git_stdout(root, &["ls-files", "--sparse"]).contains("outside/"));
    assert_eq!(
        compare(&*repo, &target, file.kind).unwrap().1,
        b"indexed\r\n"
    );
    run_git(root, &["sparse-checkout", "reapply", "--no-sparse-index"]);
    fs::create_dir_all(root.join("outside")).unwrap();
    fs::write(root.join(name), "present").unwrap();
    assert_eq!(compare(&*repo, &target, file.kind).unwrap().1, b"present");
    run_git(root, &["update-index", "--no-skip-worktree", name]);
    fs::remove_file(root.join(name)).unwrap();
    assert!(compare(&*repo, &target, file.kind).is_err());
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

#[test]
fn bare_comparisons_use_the_attributes_from_each_revision() {
    let dir = tempfile::tempdir().unwrap();
    let source = dir.path().join("source");
    let bare = dir.path().join("bare.git");
    init(&source);
    fs::write(source.join(".gitattributes"), "*.txt text eol=crlf\n").unwrap();
    fs::write(source.join("file.txt"), "before\n").unwrap();
    let first = commit_all(&source, "crlf");
    fs::write(source.join(".gitattributes"), "*.txt text eol=lf\n").unwrap();
    fs::write(source.join("file.txt"), "after\n").unwrap();
    let second = commit_all(&source, "lf");
    run_git(&source, &["clone", "--bare", ".", bare.to_str().unwrap()]);
    let repo = open(&bare);
    for target in [
        DiffTarget::commit(second.clone(), "file.txt".into()),
        DiffTarget::commit_range(first, Some(second), Some("file.txt".into())),
    ] {
        let (old, new) = compare(&*repo, &target, FileStatusKind::Modified).unwrap();
        assert_eq!(old, b"before\r\n");
        assert_eq!(new, b"after\n");
    }
}

#[test]
fn bare_comparisons_use_trusted_smudge_filters_for_committed_attributes() {
    let dir = tempfile::tempdir().unwrap();
    let source = dir.path().join("source");
    let bare = dir.path().join("bare.git");
    init(&source);
    fs::write(source.join(".gitattributes"), "*.dat filter=convert\n").unwrap();
    fs::write(source.join("file.dat"), "stored\n").unwrap();
    let first = commit_all(&source, "file");
    run_git(&source, &["clone", "--bare", ".", bare.to_str().unwrap()]);
    let repo =
        open_test_repo_with_trusted_config(&bare, &["filter.convert.smudge=sed s/stored/plain/"]);
    let target = DiffTarget::commit(first, "file.dat".into());
    let (_, new) = compare(&*repo, &target, FileStatusKind::Added).unwrap();
    assert_eq!(new, b"plain\n");
}

#[test]
fn external_snapshots_refuse_unapproved_checkout_commands_before_execution() {
    for (scope, field) in [
        ("--local", "process"),
        ("--local", "smudge"),
        ("--worktree", "process"),
        ("--worktree", "smudge"),
    ] {
        let dir = tempfile::tempdir().unwrap();
        let root = dir.path();
        init(root);
        fs::write(root.join(".gitattributes"), "*.dat filter=custom\n").unwrap();
        fs::write(root.join("file.dat"), "stored\n").unwrap();
        fs::write(root.join("file.txt"), "plain\n").unwrap();
        let commit = commit_all(root, "files");
        let key = format!("filter.custom.{field}");
        if scope == "--worktree" {
            run_git(root, &["config", "extensions.worktreeConfig", "true"]);
        }
        run_git(root, &["config", scope, &key, "touch ran-filter && cat"]);
        let repo = open_test_repo_with_trusted_config(
            root,
            &["diff.tool=test", "difftool.test.cmd=touch ran-viewer"],
        );
        let plain = DiffTarget::commit(commit.clone(), "file.txt".into());
        assert_eq!(
            compare(&*repo, &plain, FileStatusKind::Added).unwrap().1,
            b"plain\n"
        );
        let filtered = DiffTarget::commit(commit, "file.dat".into());
        let snapshots = tempfile::tempdir().unwrap();
        let result = repo.launch_difftool(
            &filtered,
            FileStatusKind::Added,
            snapshots.path(),
            &CancellationToken::new(),
        );
        assert!(!root.join("ran-filter").exists(), "{key}");
        assert!(!root.join("ran-viewer").exists(), "{key}");
        let error = result.unwrap_err().to_string();
        assert!(
            error.contains(&key) && error.contains("git config --global"),
            "{error}"
        );
        let error = compare(&*repo, &filtered, FileStatusKind::Added).unwrap_err();
        assert!(error.to_string().contains(&key), "{error}");
        assert!(!root.join("ran-filter").exists(), "{key}");
    }
}

#[test]
fn an_included_repository_process_cannot_supersede_a_trusted_smudge() {
    let dir = tempfile::tempdir().unwrap();
    let root = dir.path();
    init(root);
    fs::write(root.join(".gitattributes"), "*.dat filter=custom\n").unwrap();
    fs::write(root.join("file.dat"), "stored\n").unwrap();
    let commit = commit_all(root, "file");
    fs::write(
        root.join(".git/extra"),
        "[filter \"custom\"]\n\tprocess = touch ran-process && exit 1\n",
    )
    .unwrap();
    run_git(root, &["config", "include.path", "extra"]);
    let repo =
        open_test_repo_with_trusted_config(root, &["filter.custom.smudge=sed s/stored/trusted/"]);
    let target = DiffTarget::commit(commit, "file.dat".into());
    let result = compare(&*repo, &target, FileStatusKind::Added);
    assert!(!root.join("ran-process").exists(), "{result:?}");
    assert!(
        result
            .unwrap_err()
            .to_string()
            .contains("filter.custom.process")
    );
}

#[test]
fn only_trusted_consent_enables_a_repository_checkout_filter() {
    let dir = tempfile::tempdir().unwrap();
    let root = dir.path();
    init(root);
    fs::write(root.join(".gitattributes"), "*.dat filter=custom\n").unwrap();
    fs::write(root.join("file.dat"), "stored\n").unwrap();
    let commit = commit_all(root, "file");
    run_git(
        root,
        &["config", "filter.custom.smudge", "sed s/stored/approved/"],
    );
    let target = DiffTarget::commit(commit, "file.dat".into());
    let load = |config: &[&str]| {
        let repo = open_test_repo_with_trusted_config(root, config);
        compare(&*repo, &target, FileStatusKind::Added)
    };
    let error = load(&[]).unwrap_err().to_string();
    let consent = consent_key(&error);
    assert!(
        consent.contains(".difftool.allowrepolocalfilter-"),
        "{consent}"
    );
    run_git(root, &["config", consent, "true"]);
    assert!(load(&[]).is_err());
    assert_eq!(
        load(&[&format!("{consent}=true")]).unwrap().1,
        b"approved\n"
    );
}

#[test]
fn trusted_checkout_filter_cannot_be_replaced_by_a_repository_command() {
    let dir = tempfile::tempdir().unwrap();
    let root = dir.path();
    init(root);
    fs::write(root.join(".gitattributes"), "*.dat filter=custom\n").unwrap();
    fs::write(root.join("file.dat"), "stored\n").unwrap();
    let commit = commit_all(root, "file");
    run_git(
        root,
        &["config", "filter.custom.smudge", "touch untrusted && cat"],
    );
    let repo =
        open_test_repo_with_trusted_config(root, &["filter.custom.smudge=sed s/stored/trusted/"]);
    let target = DiffTarget::commit(commit, "file.dat".into());
    let (_, new) = compare(&*repo, &target, FileStatusKind::Added).unwrap();
    assert!(!root.join("untrusted").exists());
    assert_eq!(new, b"trusted\n");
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
    run_git(root, &["config", "diff.summary.textconv", "wc -c"]);
    fs::write(root.join("x.dat"), "plain one\n").unwrap();
    commit_all(root, "first");
    fs::write(root.join("x.dat"), "plain two\n").unwrap();
    let repo =
        open_test_repo_with_trusted_config(root, &["filter.wrap.smudge=sed 's/^stored/plain/'"]);
    let target = DiffTarget::working_tree("x.dat".into(), DiffArea::Unstaged);
    let (old, new) = compare(&*repo, &target, FileStatusKind::Modified).unwrap();
    assert_eq!(old, b"plain one\n");
    assert_eq!(new, b"plain two\n");
    let failing = open_test_repo_with_trusted_config(root, &["filter.wrap.smudge=false"]);
    assert!(compare(&*failing, &target, FileStatusKind::Modified).is_err());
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

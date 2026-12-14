use super::{Snapshots, Tool};
use crate::test_support::git;
use gitcomet_core::domain::{CommitId, DiffArea, DiffTarget, FileStatusKind};
use gitcomet_core::services::GitBackend as _;
use std::fs;
use std::path::Path;

#[test]
fn expands_arguments_once_after_parsing_quotes() {
    let tool =
        Tool::parse(r#""/my tools/compare" --label "two words" --prefix "" --right=$2 "$1" $2"#)
            .unwrap();
    let command = tool.command(Path::new("one $2; 'a'"), Path::new("two $1 & b"));
    assert_eq!(command.get_program(), "/my tools/compare");
    assert_eq!(
        command.get_args().collect::<Vec<_>>(),
        [
            "--label",
            "two words",
            "--prefix",
            "",
            "--right=two $1 & b",
            "one $2; 'a'",
            "two $1 & b"
        ]
    );
}

/// A POSIX splitter drops these backslashes and launches `C:Toolsmeld.exe`.
#[test]
fn keeps_backslashes_in_unquoted_windows_paths() {
    let tool = Tool::parse(r"C:\Tools\meld.exe --output=D:\out $1 $2").unwrap();
    let command = tool.command(Path::new("old"), Path::new("new"));
    assert_eq!(command.get_program(), r"C:\Tools\meld.exe");
    assert_eq!(
        command.get_args().collect::<Vec<_>>(),
        [r"--output=D:\out", "old", "new"]
    );
}

#[test]
fn keeps_unc_paths_in_quoted_and_unquoted_commands() {
    let tool = Tool::parse(r#""\\server\tools share\diff.exe" \\server\logs $1 $2"#).unwrap();
    let command = tool.command(Path::new("old"), Path::new("new"));
    assert_eq!(command.get_program(), r"\\server\tools share\diff.exe");
    assert_eq!(command.get_args().next().unwrap(), r"\\server\logs");
}

#[test]
fn rejects_invalid_commands_before_launch() {
    for command in [
        "",
        "'' $1 $2",
        "'' meld $1 $2",
        "$1 $2",
        "meld $1",
        "meld $2",
        "meld $10 $2",
        "meld '$1 $2",
    ] {
        assert!(Tool::parse(command).is_err(), "{command}");
    }
}

#[test]
#[cfg(unix)]
fn command_reads_snapshot_paths_with_spaces_and_cleans_up_after_exit() {
    let dir = tempfile::tempdir().unwrap();
    let root = dir.path();
    git(root, &["init", "-q"]);
    let path = Path::new("one $2 & two.txt");
    fs::write(root.join(path), "before").unwrap();
    git(root, &["add", "."]);
    fs::write(root.join(path), "after").unwrap();
    let repo = gitcomet_git_gix::GixBackend.open(root).unwrap();
    let script = root.join("compare files.sh");
    fs::write(
        &script,
        r#"set -eu
cat "$1" "$2" > "$0.output"
printf '%s\n' "$1" "$2" > "$0.paths"
printf edited > "$2"
"#,
    )
    .unwrap();
    let tool = Tool::parse(&format!(
        "sh {} $1 $2",
        shlex::try_quote(script.to_str().unwrap()).unwrap()
    ))
    .unwrap();
    tool.run(
        repo.as_ref(),
        &DiffTarget::working_tree(path.into(), DiffArea::Unstaged),
        FileStatusKind::Modified,
        Snapshots::default(),
    )
    .unwrap();
    assert_eq!(
        fs::read(root.join("compare files.sh.output")).unwrap(),
        b"beforeafter"
    );
    assert_eq!(fs::read(root.join(path)).unwrap(), b"after");
    let paths = fs::read_to_string(root.join("compare files.sh.paths")).unwrap();
    assert_eq!(paths.lines().count(), 2);
    for path in paths.lines() {
        assert!(!Path::new(path).exists());
    }
}

#[test]
fn snapshots_follow_the_clicked_versions_and_isolate_tool_edits() {
    let dir = tempfile::tempdir().unwrap();
    let root = dir.path();
    init(root);
    let old = Path::new("old.txt");
    let path = Path::new("new $1.txt");
    fs::write(root.join(old), "first").unwrap();
    let first = commit_all(root);
    fs::rename(root.join(old), root.join(path)).unwrap();
    fs::write(root.join(path), "second").unwrap();
    let second = commit_all(root);
    fs::write(root.join(path), "index").unwrap();
    git(root, &["add", "."]);
    fs::write(root.join(path), b"work\0tree").unwrap();
    let repo = gitcomet_git_gix::GixBackend.open(root).unwrap();
    let check = |target, kind, before: &[u8], after: &[u8]| {
        let snapshots = Snapshots::default();
        let files = snapshots.load(repo.as_ref(), &target, kind).unwrap();
        assert_eq!(fs::read(&files.old).unwrap(), before);
        assert_eq!(fs::read(&files.new).unwrap(), after);
        assert_eq!(
            files.new.file_name(),
            target.file_path().unwrap().file_name()
        );
        fs::write(&files.new, "tool edit").unwrap();
        let new = files.new.clone();
        drop(snapshots);
        assert!(!new.exists());
    };
    check(
        DiffTarget::commit(first.clone(), old.into()),
        FileStatusKind::Added,
        b"",
        b"first",
    );
    check(
        DiffTarget::commit(second.clone(), path.into()).with_old_path(Some(old.into())),
        FileStatusKind::Renamed,
        b"first",
        b"second",
    );
    check(
        DiffTarget::commit_range(first, Some(second), Some(path.into()))
            .with_old_path(Some(old.into())),
        FileStatusKind::Renamed,
        b"first",
        b"second",
    );
    check(
        DiffTarget::working_tree(path.into(), DiffArea::Staged),
        FileStatusKind::Modified,
        b"second",
        b"index",
    );
    let unstaged = DiffTarget::working_tree(path.into(), DiffArea::Unstaged);
    check(
        unstaged.clone(),
        FileStatusKind::Modified,
        b"index",
        b"work\0tree",
    );
    assert_eq!(fs::read(root.join(path)).unwrap(), b"work\0tree");
    fs::remove_file(root.join(path)).unwrap();
    check(unstaged, FileStatusKind::Deleted, b"index", b"");
}

#[test]
fn staged_rename_uses_the_source_in_head_and_the_destination_in_the_index() {
    let dir = tempfile::tempdir().unwrap();
    let root = dir.path();
    init(root);
    fs::write(root.join("old.txt"), "original").unwrap();
    git(root, &["add", "."]);
    git(root, &["commit", "-qm", "original"]);
    git(root, &["mv", "old.txt", "new.txt"]);
    fs::write(root.join("new.txt"), "unstaged").unwrap();
    let repo = gitcomet_git_gix::GixBackend.open(root).unwrap();
    let target = DiffTarget::working_tree("new.txt".into(), DiffArea::Staged);
    let snapshots = Snapshots::default();
    let files = snapshots
        .load(repo.as_ref(), &target, FileStatusKind::Renamed)
        .unwrap();
    assert!(files.old.ends_with("old.txt"));
    assert_eq!(fs::read(files.old).unwrap(), b"original");
    assert!(files.new.ends_with("new.txt"));
    assert_eq!(fs::read(files.new).unwrap(), b"original");
}

#[cfg(unix)]
#[test]
fn staged_directory_symlinks_compare_the_link_text() {
    let dir = tempfile::tempdir().unwrap();
    let root = dir.path();
    git(root, &["init", "-q"]);
    fs::create_dir(root.join("src")).unwrap();
    std::os::unix::fs::symlink("src", root.join("alias")).unwrap();
    git(root, &["add", "alias"]);
    let repo = gitcomet_git_gix::GixBackend.open(root).unwrap();
    let target = DiffTarget::working_tree("alias".into(), DiffArea::Staged);
    let snapshots = Snapshots::default();
    let files = snapshots
        .load(repo.as_ref(), &target, FileStatusKind::Added)
        .unwrap();
    assert_eq!(fs::read(files.old).unwrap(), b"");
    assert_eq!(fs::read(files.new).unwrap(), b"src");
}

fn init(root: &Path) {
    git(root, &["init", "-q"]);
    git(root, &["config", "user.name", "T"]);
    git(root, &["config", "user.email", "t@example.com"]);
    git(root, &["config", "core.autocrlf", "false"]);
}

fn commit_all(root: &Path) -> CommitId {
    git(root, &["add", "-A"]);
    git(root, &["commit", "-qm", "change"]);
    CommitId(
        String::from_utf8(git(root, &["rev-parse", "HEAD"]))
            .unwrap()
            .trim()
            .into(),
    )
}

#[gpui::test]
fn app_quit_cleans_open_comparisons_and_cancels_pending_ones(cx: &mut gpui::TestAppContext) {
    let dir = tempfile::tempdir().unwrap();
    let root = dir.path();
    init(root);
    fs::write(root.join("file"), "first").unwrap();
    let repo = gitcomet_git_gix::GixBackend.open(root).unwrap();
    let target = DiffTarget::working_tree("file".into(), DiffArea::Unstaged);
    let app = cx.new_app();
    let (active, _active_cleanup) = app.update(|cx| Snapshots::for_app(cx));
    let (pending, _pending_cleanup) = app.update(|cx| Snapshots::for_app(cx));
    let files = active
        .load(repo.as_ref(), &target, FileStatusKind::Untracked)
        .unwrap();
    assert_eq!(fs::read(&files.new).unwrap(), b"first");
    app.quit();
    assert!(!files.old.exists());
    assert!(!files.new.exists());
    assert!(
        pending
            .load(repo.as_ref(), &target, FileStatusKind::Untracked)
            .is_err()
    );
}

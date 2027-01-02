use super::*;
use std::fs;

fn repo_dir(root: &Path, relative: &str) {
    let git_dir = root.join(relative).join(".git");
    fs::create_dir_all(git_dir.join("objects")).unwrap();
    fs::create_dir(git_dir.join("refs")).unwrap();
    fs::write(git_dir.join("HEAD"), "ref: refs/heads/main\n").unwrap();
}

fn relative_paths(scan: &NestedScan) -> Vec<&str> {
    scan.repos
        .iter()
        .map(|repo| repo.relative_path.as_str())
        .collect()
}

fn scan(root: &Path) -> NestedScan {
    scan_nested_repos(root, NestedScanLimits::default(), &CancellationToken::new())
}

#[test]
fn finds_git_directories_and_git_files_but_not_the_root() {
    let temp = tempfile::tempdir().unwrap();
    let root = temp.path();
    repo_dir(root, "");
    repo_dir(root, "services/api");
    let private = root.join(".git/worktrees/worktree");
    fs::create_dir_all(&private).unwrap();
    fs::write(private.join("HEAD"), "ref: refs/heads/topic\n").unwrap();
    fs::write(private.join("commondir"), "../..\n").unwrap();
    fs::create_dir(root.join("worktree")).unwrap();
    fs::write(
        root.join("worktree/.git"),
        "gitdir: ../.git/worktrees/worktree\n",
    )
    .unwrap();

    let found = scan(root);
    assert_eq!(relative_paths(&found), ["services/api", "worktree"]);
    assert!(!found.truncated);
    let canonical = crate::path_utils::canonicalize_or_original(root.join("services/api"));
    assert!(same_path(&found.repos[0].root, &canonical));
}

#[test]
fn empty_git_directories_are_not_repositories_and_do_not_hide_descendants() {
    let temp = tempfile::tempdir().unwrap();
    let root = temp.path();
    repo_dir(root, "");
    fs::create_dir_all(root.join("desktop/.git")).unwrap();
    fs::create_dir_all(root.join("infra/.git")).unwrap();
    assert_eq!(scan(root), NestedScan::default());

    repo_dir(root, "desktop/tools");
    assert_eq!(relative_paths(&scan(root)), ["desktop/tools"]);
}

#[test]
fn ignores_incomplete_git_directories_and_invalid_git_files() {
    let temp = tempfile::tempdir().unwrap();
    let root = temp.path();
    fs::create_dir_all(root.join("partial/.git")).unwrap();
    fs::write(root.join("partial/.git/HEAD"), "ref: refs/heads/main\n").unwrap();
    for (name, contents) in [
        ("malformed", "not a gitfile\n"),
        ("missing", "gitdir: ../missing-target\n"),
        ("incomplete", "gitdir: ../partial/.git\n"),
    ] {
        fs::create_dir(root.join(name)).unwrap();
        fs::write(root.join(name).join(".git"), contents).unwrap();
    }
    assert_eq!(scan(root), NestedScan::default());
}

#[test]
fn a_git_directory_with_shared_storage_needs_a_worktree_link() {
    let temp = tempfile::tempdir().unwrap();
    let root = temp.path();
    repo_dir(root, "");
    let private = root.join("shared/.git");
    fs::create_dir_all(&private).unwrap();
    fs::write(private.join("HEAD"), "ref: refs/heads/topic\n").unwrap();
    fs::write(private.join("commondir"), "../../.git\n").unwrap();
    assert_eq!(scan(root), NestedScan::default());

    fs::write(private.join("gitdir"), "../.git\n").unwrap();
    assert_eq!(relative_paths(&scan(root)), ["shared"]);
}

#[test]
fn recognizes_symbolic_and_detached_heads_but_skips_broken_ones() {
    let temp = tempfile::tempdir().unwrap();
    let root = temp.path();
    for (name, head) in [
        ("empty", String::new()),
        ("garbage", "not a reference".into()),
        ("short", "a".repeat(12)),
        ("sha1", "a".repeat(40)),
        ("sha256", "b".repeat(64)),
        ("reftable", "ref: refs/heads/.invalid".into()),
    ] {
        repo_dir(root, name);
        fs::write(root.join(name).join(".git/HEAD"), format!("{head}\n")).unwrap();
    }
    assert_eq!(relative_paths(&scan(root)), ["reftable", "sha1", "sha256"]);
}

#[test]
fn does_not_look_inside_a_found_repository() {
    let temp = tempfile::tempdir().unwrap();
    repo_dir(temp.path(), "outer");
    repo_dir(temp.path(), "outer/inner");
    assert_eq!(relative_paths(&scan(temp.path())), ["outer"]);
}

#[test]
fn stops_at_the_depth_limit() {
    let temp = tempfile::tempdir().unwrap();
    repo_dir(temp.path(), "a/b/c/four");
    repo_dir(temp.path(), "a/b/c/d/five");
    assert_eq!(relative_paths(&scan(temp.path())), ["a/b/c/four"]);

    let shallow = scan_nested_repos(
        temp.path(),
        NestedScanLimits {
            max_depth: 1,
            max_dirs: 100,
        },
        &CancellationToken::new(),
    );
    assert!(shallow.repos.is_empty());
}

#[test]
fn skips_hidden_and_generated_folders() {
    let temp = tempfile::tempdir().unwrap();
    for skipped in [".hidden", "node_modules", "target", "build", "venv", "tmp"] {
        repo_dir(temp.path(), &format!("{skipped}/repo"));
        repo_dir(temp.path(), skipped);
    }
    repo_dir(temp.path(), "kept");
    assert_eq!(relative_paths(&scan(temp.path())), ["kept"]);
}

#[cfg(unix)]
#[test]
fn never_follows_symbolic_links() {
    let temp = tempfile::tempdir().unwrap();
    repo_dir(temp.path(), "real");
    std::os::unix::fs::symlink(temp.path().join("real"), temp.path().join("link")).unwrap();
    fs::create_dir(temp.path().join("alias")).unwrap();
    std::os::unix::fs::symlink(
        temp.path().join("real/.git"),
        temp.path().join("alias/.git"),
    )
    .unwrap();
    let linked = temp.path().join("linked-head/.git");
    fs::create_dir_all(linked.join("objects")).unwrap();
    fs::create_dir(linked.join("refs")).unwrap();
    std::os::unix::fs::symlink(temp.path().join("real/.git/HEAD"), linked.join("HEAD")).unwrap();
    fs::create_dir(temp.path().join("loop")).unwrap();
    std::os::unix::fs::symlink(temp.path(), temp.path().join("loop/back")).unwrap();
    assert_eq!(relative_paths(&scan(temp.path())), ["real"]);
}

#[test]
fn reports_truncation_at_the_folder_limit() {
    let temp = tempfile::tempdir().unwrap();
    for index in 0..10 {
        fs::create_dir_all(temp.path().join(format!("dir{index}/sub"))).unwrap();
    }
    repo_dir(temp.path(), "dir9/sub/repo");
    let limited = scan_nested_repos(
        temp.path(),
        NestedScanLimits {
            max_depth: 4,
            max_dirs: 3,
        },
        &CancellationToken::new(),
    );
    assert!(limited.truncated);
    assert!(limited.repos.is_empty());
    assert!(!scan(temp.path()).truncated);
}

#[test]
fn repositories_side_by_side_count_towards_the_folder_limit() {
    let temp = tempfile::tempdir().unwrap();
    for index in 0..10 {
        repo_dir(temp.path(), &format!("repo{index}"));
    }
    fs::create_dir(temp.path().join("node_modules")).unwrap();
    for (max_dirs, truncated) in [(3, true), (10, false)] {
        let limits = NestedScanLimits {
            max_depth: 4,
            max_dirs,
        };
        let found = scan_nested_repos(temp.path(), limits, &CancellationToken::new());
        assert_eq!(found.repos.len(), max_dirs);
        assert_eq!(found.truncated, truncated);
    }
}

#[test]
fn a_cancelled_scan_stops_and_says_so() {
    let temp = tempfile::tempdir().unwrap();
    repo_dir(temp.path(), "repo");
    let cancellation = CancellationToken::new();
    cancellation.cancel();
    let cancelled = scan_nested_repos(temp.path(), NestedScanLimits::default(), &cancellation);
    assert!(cancelled.truncated);
    assert!(cancelled.repos.is_empty());
}

#[test]
fn excluded_paths_are_removed_after_canonicalization() {
    let temp = tempfile::tempdir().unwrap();
    repo_dir(temp.path(), "submodule");
    repo_dir(temp.path(), "nested");
    let found = scan(temp.path()).without([temp.path().join("submodule")]);
    assert_eq!(relative_paths(&found), ["nested"]);
}

#[test]
fn an_unreadable_root_yields_an_empty_scan() {
    let temp = tempfile::tempdir().unwrap();
    let missing = temp.path().join("missing");
    assert_eq!(scan(&missing), NestedScan::default());
}

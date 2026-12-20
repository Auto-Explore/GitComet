use super::*;
use std::fs;

fn repo_dir(root: &Path, relative: &str) {
    fs::create_dir_all(root.join(relative).join(".git")).unwrap();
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
    fs::create_dir(root.join(".git")).unwrap();
    repo_dir(root, "services/api");
    fs::create_dir_all(root.join("worktree")).unwrap();
    fs::write(root.join("worktree/.git"), "gitdir: /elsewhere\n").unwrap();

    let found = scan(root);
    assert_eq!(relative_paths(&found), ["services/api", "worktree"]);
    assert!(!found.truncated);
    let canonical = crate::path_utils::canonicalize_or_original(root.join("services/api"));
    assert!(same_path(&found.repos[0].root, &canonical));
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

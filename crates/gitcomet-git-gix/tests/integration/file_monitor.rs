use crate::git_cli::git_stdout;
use gitcomet_core::domain::{DiffArea, DiffTarget};
use gitcomet_core::services::{CancellationToken, GitBackend};
use gitcomet_core::test_support::git_fixture::configure_file_monitor_marker;
use gitcomet_git_gix::GixBackend;
use std::fs;
use std::path::{Path, PathBuf};

fn shell_path(path: &Path) -> String {
    path.to_string_lossy().replace('\\', "/")
}

fn repository(root: &Path, name: &str) -> PathBuf {
    let path = root.join(name);
    fs::create_dir_all(&path).expect("create fixture repository");
    git_stdout(&path, &["init", "-b", "main"]);
    for (key, value) in [
        ("user.name", "Test"),
        ("user.email", "test@example.com"),
        ("commit.gpgsign", "false"),
    ] {
        git_stdout(&path, &["config", key, value]);
    }
    fs::write(path.join("file.txt"), "one\n").expect("write fixture file");
    git_stdout(&path, &["add", "file.txt"]);
    git_stdout(&path, &["commit", "-m", "one"]);
    path
}

/// Git starts the program for its own `status`, so a marker that stays away
/// in a test is the backend's doing.
fn assert_git_itself_starts_the_file_monitor(repo: &Path, marker: &Path) {
    git_stdout(repo, &["status", "--porcelain"]);
    assert!(marker.exists(), "the fixture's file monitor never runs");
}

#[test]
fn discarding_an_untracked_file_does_not_start_the_file_monitor() {
    let root = tempfile::tempdir().unwrap();
    let repo = repository(root.path(), "user's repo");
    let marker = configure_file_monitor_marker(&repo);
    let index = fs::read(repo.join(".git/index")).unwrap();
    let file = Path::new("untracked[1]");
    fs::write(repo.join(file), "discard").unwrap();
    fs::write(repo.join("untracked1"), "keep").unwrap();
    GixBackend
        .open(&repo)
        .unwrap()
        .discard_worktree_changes(&[file])
        .unwrap();
    assert!(!repo.join(file).exists());
    assert!(repo.join("untracked1").exists());
    assert_eq!(fs::read(repo.join(".git/index")).unwrap(), index);
    assert!(!marker.exists());
    assert_git_itself_starts_the_file_monitor(&repo, &marker);
}

#[test]
fn git_started_by_a_clean_filter_inherits_the_read_guard() {
    if !gitcomet_core::test_support::child_test::in_child(
        "GITCOMET_TEST_FILTER_ENV",
        module_path!(),
        "git_started_by_a_clean_filter_inherits_the_read_guard",
        |child| {
            child
                .env(
                    "GIT_CONFIG_PARAMETERS",
                    "'example.value'='inherited setting'",
                )
                .env("GIT_OPTIONAL_LOCKS", "1")
                // Status skips a filter that the repository names, so this
                // one is the user's. It must see its path, and the guard must
                // apply to the second command in the script as well as the
                // first.
                .env("GIT_CONFIG_COUNT", "2")
                .env("GIT_CONFIG_KEY_0", "filter.probe.clean")
                .env(
                    "GIT_CONFIG_VALUE_0",
                    concat!(
                        "test %f = file.txt && git ls-files --stage > .git/filtered && ",
                        "git config example.value >> .git/filtered && ",
                        r#"echo "$GIT_OPTIONAL_LOCKS" >> .git/filtered && cat"#,
                    ),
                )
                .env("GIT_CONFIG_KEY_1", "filter.probe.required")
                .env("GIT_CONFIG_VALUE_1", "true");
        },
    ) {
        return;
    }
    let root = tempfile::tempdir().unwrap();
    let repo = repository(root.path(), "repo");
    let marker = configure_file_monitor_marker(&repo);
    let file = Path::new("file.txt");
    fs::write(repo.join(".git/info/attributes"), "file.txt filter=probe\n").unwrap();
    fs::write(repo.join(file), "two\n").unwrap();
    let opened = GixBackend.open(&repo).unwrap();
    let cancel = CancellationToken::new();
    let status = opened.status(&cancel).unwrap();
    assert_eq!(status.unstaged.len(), 1);
    let filtered = repo.join(".git/filtered");
    let output = fs::read_to_string(&filtered).unwrap();
    assert!(output.contains("file.txt"));
    let mut lines = output.lines().rev();
    assert_eq!(lines.next(), Some("0"));
    assert_eq!(lines.next(), Some("inherited setting"));
    assert!(!marker.exists(), "status started the monitor");
    fs::remove_file(&filtered).unwrap();
    opened
        .uncommitted_line_stats_for_status(&status, &cancel)
        .unwrap();
    assert!(filtered.exists());
    assert!(!marker.exists(), "line counts started the monitor");
    fs::remove_file(&filtered).unwrap();
    let target = DiffTarget::working_tree(file.into(), DiffArea::Unstaged);
    assert!(
        opened
            .diff_file_text(&target, None, &cancel)
            .unwrap()
            .is_some()
    );
    assert!(filtered.exists());
    assert!(!marker.exists(), "text diff started the monitor");
    assert_git_itself_starts_the_file_monitor(&repo, &marker);
}

#[test]
fn blame_of_a_working_tree_file_does_not_start_the_file_monitor() {
    let root = tempfile::tempdir().expect("fixture directory");
    let repo = repository(root.path(), "repo");
    fs::write(repo.join("file.txt"), "one\ntwo\n").expect("edit fixture file");
    let marker = configure_file_monitor_marker(&repo);
    let opened = GixBackend.open(&repo).expect("open repository");

    let unstaged = opened
        .blame_worktree_file(Path::new("file.txt"), DiffArea::Unstaged)
        .expect("blame the unstaged file");
    assert_eq!(unstaged.len(), 2);
    assert!(!marker.exists(), "unstaged blame started the file monitor");

    let staged = opened
        .blame_worktree_file(Path::new("file.txt"), DiffArea::Staged)
        .expect("blame the staged file");
    assert_eq!(staged.len(), 1);
    assert!(!marker.exists(), "staged blame started the file monitor");

    assert_git_itself_starts_the_file_monitor(&repo, &marker);
}

#[test]
fn fetch_does_not_start_the_file_monitor() {
    let root = tempfile::tempdir().expect("fixture directory");
    let origin = repository(root.path(), "origin");
    let repo = repository(root.path(), "repo");
    let url = if cfg!(windows) {
        format!("file:///{}", shell_path(&origin))
    } else {
        shell_path(&origin)
    };
    git_stdout(&repo, &["remote", "add", "origin", &url]);
    let marker = configure_file_monitor_marker(&repo);
    let opened = GixBackend.open(&repo).expect("open repository");

    opened
        .fetch_all_background(false, &CancellationToken::new())
        .expect("background fetch");
    assert!(
        !marker.exists(),
        "background fetch started the file monitor"
    );
    opened.fetch_all(false).expect("fetch");
    assert!(!marker.exists(), "fetch started the file monitor");
    let fetched = git_stdout(&repo, &["rev-parse", "--verify", "origin/main"]);
    assert_eq!(fetched, git_stdout(&origin, &["rev-parse", "main"]));

    assert_git_itself_starts_the_file_monitor(&repo, &marker);
}

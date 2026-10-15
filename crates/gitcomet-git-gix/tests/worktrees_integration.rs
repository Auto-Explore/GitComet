use gitcomet_core::path_utils::canonicalize_or_original;
use gitcomet_core::services::GitBackend;
use gitcomet_git_gix::GixBackend;
#[path = "support/test_git_env.rs"]
mod test_git_env;
use std::fs;
use std::path::Path;
use std::process::Command;

fn git_command() -> Command {
    let mut cmd = Command::new("git");
    test_git_env::apply(&mut cmd);
    cmd
}

fn run_git(repo: &Path, args: &[&str]) {
    let status = git_command()
        .arg("-C")
        .arg(repo)
        .args(args)
        .status()
        .expect("git command to run");
    assert!(status.success(), "git {:?} failed", args);
}

fn same_path(lhs: &Path, rhs: &Path) -> bool {
    canonicalize_or_original(lhs.to_path_buf()) == canonicalize_or_original(rhs.to_path_buf())
}

#[test]
fn worktree_add_list_remove_round_trip() {
    let dir = tempfile::tempdir().expect("create tempdir");
    let root = dir.path();
    let repo = root.join("repo");
    fs::create_dir_all(&repo).expect("create repo directory");

    run_git(&repo, &["init"]);
    run_git(&repo, &["config", "user.email", "you@example.com"]);
    run_git(&repo, &["config", "user.name", "You"]);
    run_git(&repo, &["config", "commit.gpgsign", "false"]);
    run_git(&repo, &["config", "core.autocrlf", "false"]);
    run_git(&repo, &["config", "core.eol", "lf"]);

    fs::write(repo.join("seed.txt"), "seed\n").expect("write seed file");
    run_git(&repo, &["add", "seed.txt"]);
    run_git(
        &repo,
        &["-c", "commit.gpgsign=false", "commit", "-m", "seed"],
    );

    let backend = GixBackend;
    let opened = backend.open(&repo).expect("open repository");

    let before = opened.list_worktrees().expect("list initial worktrees");
    let primary = before
        .iter()
        .find(|worktree| same_path(&worktree.path, &repo))
        .expect("primary worktree should be listed");
    assert!(primary.head.is_some());
    assert!(!primary.detached);
    if let Some(branch) = primary.branch.as_deref() {
        assert!(
            !branch.starts_with("refs/heads/"),
            "branch name should be normalized: {branch}"
        );
    }

    #[cfg(unix)]
    let linked_path = root.join("linked\ntree");
    #[cfg(not(unix))]
    let linked_path = root.join("linked tree");
    // `HEAD` is not a branch, so git checks the new worktree out detached.
    let add_output = opened
        .add_worktree_with_output(&linked_path, Some("HEAD"))
        .expect("add linked worktree");
    assert_eq!(add_output.exit_code, Some(0));

    let listed = opened.list_worktrees().expect("list worktrees after add");
    let linked = listed
        .iter()
        .find(|worktree| same_path(&worktree.path, &linked_path))
        .expect("linked worktree should be listed");
    assert!(linked.detached);
    assert!(linked.branch.is_none());
    assert!(linked.head.is_some());

    let remove_output = opened
        .remove_worktree_with_output(&linked_path)
        .expect("remove linked worktree");
    assert_eq!(remove_output.exit_code, Some(0));

    let after = opened
        .list_worktrees()
        .expect("list worktrees after remove");
    assert!(
        after
            .iter()
            .all(|worktree| !same_path(&worktree.path, &linked_path)),
        "linked worktree should be removed"
    );
}

fn git_at(repo: &Path, unix: i64, args: &[&str]) -> bool {
    git_command()
        .arg("-C")
        .arg(repo)
        .args(args)
        .env("GIT_COMMITTER_DATE", format!("{unix} +0000"))
        .env("GIT_AUTHOR_DATE", format!("{unix} +0000"))
        .output()
        .expect("git command to run")
        .status
        .success()
}

fn set_mtime(path: &Path, unix: u64) {
    fs::File::options()
        .write(true)
        .open(path)
        .expect("open for mtime")
        .set_modified(std::time::UNIX_EPOCH + std::time::Duration::from_secs(unix))
        .expect("set mtime");
}

#[test]
fn listed_worktrees_report_the_later_of_index_write_and_head_move() {
    for refs in ["files", "reftable"] {
        let dir = tempfile::tempdir().expect("create tempdir");
        let repo = dir.path().join("repo");
        let linked = dir.path().join("linked");
        fs::create_dir_all(&repo).expect("create repo directory");
        let init_format = format!("--ref-format={refs}");
        if !git_at(&repo, 0, &["init", "--initial-branch=main", &init_format]) {
            assert_eq!(refs, "reftable", "files refs must always init");
            continue;
        }
        run_git(&repo, &["config", "user.email", "you@example.com"]);
        run_git(&repo, &["config", "user.name", "You"]);
        fs::write(repo.join("seed.txt"), "seed\n").expect("write seed file");
        run_git(&repo, &["add", "seed.txt"]);
        assert!(git_at(&repo, 1_700_000_100, &["commit", "-m", "seed"]));
        let linked_arg = linked.to_str().expect("utf-8 temp path");
        assert!(git_at(
            &repo,
            1_700_000_200,
            &["worktree", "add", "-b", "linked", linked_arg]
        ));
        // Index writes older than both HEAD moves: the reflog decides.
        set_mtime(&repo.join(".git/index"), 1_600_000_000);
        set_mtime(&repo.join(".git/worktrees/linked/index"), 1_600_000_000);

        let changed_at = |open_at: &Path| {
            let listed = GixBackend
                .open(open_at)
                .expect("open repository")
                .list_worktrees()
                .expect("list worktrees");
            let at = |path: &Path| {
                listed
                    .iter()
                    .find(|worktree| same_path(&worktree.path, path))
                    .expect("worktree listed")
                    .changed_at
            };
            (at(&repo), at(&linked))
        };
        let expected = (Some(1_700_000_100), Some(1_700_000_200));
        assert_eq!(changed_at(&repo), expected, "{refs}: from main");
        assert_eq!(changed_at(&linked), expected, "{refs}: from linked");

        // Staging without moving HEAD still counts as a change.
        set_mtime(&repo.join(".git/index"), 1_700_000_300);
        assert_eq!(
            changed_at(&linked),
            (Some(1_700_000_300), Some(1_700_000_200)),
            "{refs}: index write"
        );
    }
}

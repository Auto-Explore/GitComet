use crate::git_cli::{git_cmd, git_stdout, run_git};
use gitcomet_core::path_utils::canonicalize_or_original;
use gitcomet_core::process::{GitVersion, refresh_git_runtime};
use gitcomet_core::services::{GitBackend, MAINTENANCE_CHECK_COMMAND};
use gitcomet_core::test_support::git_fixture::{LinearCommit, import_linear_history};
use gitcomet_git_gix::GixBackend;
use std::fs;
use std::path::{Path, PathBuf};
use std::sync::OnceLock;

/// `git maintenance is-needed` arrived in 2.53; older git skips these tests.
/// Probed once: a refresh racing another test's probe returns the unprobed
/// runtime, which would skip the test.
fn supports_is_needed() -> bool {
    static SUPPORTED: OnceLock<bool> = OnceLock::new();
    let supported = *SUPPORTED.get_or_init(|| {
        refresh_git_runtime()
            .version()
            .is_some_and(|version| version >= GitVersion::MAINTENANCE_IS_NEEDED)
    });
    if !supported {
        eprintln!(
            "skipping: git older than {}",
            GitVersion::MAINTENANCE_IS_NEEDED
        );
    }
    supported
}

fn init_repo(repo: &Path) {
    fs::create_dir_all(repo).expect("create repo dir");
    run_git(repo, &["init", "--quiet"]);
    for (key, value) in [
        ("user.name", "Test"),
        ("user.email", "test@example.com"),
        ("commit.gpgsign", "false"),
        ("core.autocrlf", "false"),
    ] {
        run_git(repo, &["config", key, value]);
    }
}

/// A repository with four packs where git's limit is two.
fn repo_with_too_many_packs(root: &Path) -> PathBuf {
    let repo = root.join("repo");
    init_repo(&repo);
    run_git(&repo, &["config", "gc.autoPackLimit", "2"]);
    for index in 0..4 {
        fs::write(repo.join(format!("file-{index}.txt")), format!("{index}\n"))
            .expect("write file");
        run_git(&repo, &["add", "."]);
        run_git(&repo, &["commit", "--quiet", "-m", &format!("c{index}")]);
        run_git(&repo, &["repack", "-q"]);
    }
    repo
}

fn pack_count(repo: &Path) -> usize {
    fs::read_dir(repo.join(".git/objects/pack"))
        .expect("read pack dir")
        .filter(|entry| {
            entry
                .as_ref()
                .is_ok_and(|entry| entry.path().extension().is_some_and(|ext| ext == "pack"))
        })
        .count()
}

#[test]
fn maintenance_is_recommended_until_it_runs() {
    if !supports_is_needed() {
        return;
    }
    let dir = tempfile::tempdir().expect("tempdir");
    let repo = repo_with_too_many_packs(dir.path());
    let opened = GixBackend.open(&repo).expect("open repo");

    assert!(opened.maintenance_needed().expect("check"));
    let output = opened.run_maintenance_with_output().expect("maintenance");

    assert_eq!(output.exit_code, Some(0));
    assert!(
        pack_count(&repo) <= 2,
        "packs consolidated: {}",
        pack_count(&repo)
    );
    assert!(!opened.maintenance_needed().expect("check after run"));
}

#[test]
fn scheduled_maintenance_is_never_recommended() {
    if !supports_is_needed() {
        return;
    }
    let dir = tempfile::tempdir().expect("tempdir");
    let repo = repo_with_too_many_packs(dir.path());
    // What `git maintenance register` writes: a scheduler runs it instead.
    run_git(&repo, &["config", "maintenance.auto", "false"]);

    let opened = GixBackend.open(&repo).expect("open repo");
    assert!(!opened.maintenance_needed().expect("check"));
}

/// A committed repository using git's geometric strategy, the default for
/// manual maintenance since git 2.54.
fn geometric_repo(root: &Path) -> PathBuf {
    let repo = root.join("repo");
    init_repo(&repo);
    run_git(&repo, &["config", "maintenance.strategy", "geometric"]);
    fs::write(repo.join("seed.txt"), "seed\n").expect("write seed");
    run_git(&repo, &["add", "seed.txt"]);
    run_git(&repo, &["commit", "--quiet", "-m", "seed"]);
    repo
}

#[test]
fn trivial_upkeep_is_not_recommended() {
    if !supports_is_needed() {
        return;
    }
    let dir = tempfile::tempdir().expect("tempdir");
    let repo = geometric_repo(dir.path());
    // A deleted worktree is enough for git's own auto check to ask for
    // maintenance, but pruning it is not worth asking the user about.
    run_git(&repo, &["config", "gc.worktreePruneExpire", "now"]);
    let linked = dir.path().join("linked");
    run_git(
        &repo,
        &[
            "worktree",
            "add",
            "--quiet",
            "-b",
            "linked",
            linked.to_str().unwrap(),
        ],
    );
    fs::remove_dir_all(&linked).expect("delete worktree");

    let opened = GixBackend.open(&repo).expect("open repo");
    assert!(!opened.maintenance_needed().expect("check"));
}

#[test]
fn run_without_pending_work_reports_the_check() {
    if !supports_is_needed() {
        return;
    }
    let dir = tempfile::tempdir().expect("tempdir");
    let repo = geometric_repo(dir.path());
    let opened = GixBackend.open(&repo).expect("open repo");

    let output = opened.run_maintenance_with_output().expect("maintenance");

    assert_eq!(output.command, MAINTENANCE_CHECK_COMMAND);
    assert_eq!(pack_count(&repo), 0, "nothing was repacked");
}

#[test]
fn held_maintenance_lock_is_reported() {
    if !supports_is_needed() {
        return;
    }
    let dir = tempfile::tempdir().expect("tempdir");
    let repo = repo_with_too_many_packs(dir.path());
    let packs = pack_count(&repo);
    let lock = repo.join(".git/objects/maintenance.lock");
    fs::write(&lock, b"").expect("lock");
    let opened = GixBackend.open(&repo).expect("open repo");

    let error = opened
        .run_maintenance_with_output()
        .expect_err("a held lock makes git skip maintenance silently");

    assert!(
        error.to_string().contains("maintenance.lock"),
        "the error names the lock: {error}"
    );
    assert_eq!(pack_count(&repo), packs, "nothing was repacked");
    assert!(lock.exists(), "someone else's lock is left alone");
}

/// One packed branch of `commits` commits and no commit-graph.
fn repo_with_linear_history(root: &Path, commits: usize) -> PathBuf {
    let repo = root.join("repo");
    init_repo(&repo);
    run_git(&repo, &["symbolic-ref", "HEAD", "refs/heads/main"]);
    let messages: Vec<String> = (0..commits).map(|index| format!("c{index}")).collect();
    import_linear_history(
        &mut git_cmd(&repo),
        "main",
        messages
            .iter()
            .enumerate()
            .map(|(index, message)| LinearCommit {
                author: "Test <test@example.com>",
                timestamp: 1_600_000_000 + index as i64,
                message,
                path: "file.txt",
                contents: message,
            }),
    );
    repo
}

fn commit_graph_chain(repo: &Path) -> PathBuf {
    repo.join(".git/objects/info/commit-graphs/commit-graph-chain")
}

/// Whether each layer of the commit-graph has a chunk of changed-path filters.
fn layers_have_filters(repo: &Path) -> Vec<bool> {
    let chain = commit_graph_chain(repo);
    fs::read_to_string(&chain)
        .expect("commit-graph chain")
        .lines()
        .map(|id| {
            let layer = chain.with_file_name(format!("graph-{id}.graph"));
            let bytes = fs::read(layer).expect("commit-graph layer");
            let chunks = usize::from(bytes[6]);
            bytes[8..]
                .chunks(12)
                .take(chunks)
                .any(|chunk| chunk.starts_with(b"BIDX"))
        })
        .collect()
}

/// Writes a commit-graph of `commit` and its ancestors.
fn write_commit_graph_up_to(repo: &Path, commit: &str, args: &[&str]) {
    let id = git_stdout(repo, &["rev-parse", commit]);
    let mut child = git_cmd(repo)
        .args(["commit-graph", "write", "--split", "--stdin-commits"])
        .args(args)
        .stdin(std::process::Stdio::piped())
        .spawn()
        .expect("write the graph");
    std::io::Write::write_all(&mut child.stdin.take().expect("stdin"), id.as_bytes())
        .expect("name the commit");
    assert!(child.wait().expect("write the graph").success());
}

/// History reads walk every commit outside the commit-graph, so a repository
/// with thousands of them is offered maintenance, and Start writes the graph.
#[test]
fn many_commits_outside_the_commit_graph_are_recommended_then_covered() {
    let dir = tempfile::tempdir().expect("tempdir");
    let repo = repo_with_linear_history(dir.path(), 5_000);
    let opened = GixBackend.open(&repo).expect("open repo");
    assert!(!commit_graph_chain(&repo).exists());

    assert!(opened.maintenance_needed().expect("check"));
    let output = opened.run_maintenance_with_output().expect("maintenance");

    assert_eq!(output.exit_code, Some(0));
    assert_eq!(layers_have_filters(&repo), [true]);
    run_git(&repo, &["commit-graph", "verify"]);
    assert!(!opened.maintenance_needed().expect("check after run"));

    // A few commits on top of a written graph are not worth another run.
    run_git(&repo, &["checkout", "--quiet", "main"]);
    run_git(&repo, &["commit", "--quiet", "--allow-empty", "-m", "next"]);
    assert!(!opened.maintenance_needed().expect("check after a commit"));
}

/// A graph from before has no filters, and Git would leave its layers so.
#[test]
fn maintenance_gives_filters_to_the_commits_already_in_the_graph() {
    let dir = tempfile::tempdir().expect("tempdir");
    let repo = repo_with_linear_history(dir.path(), 5_100);
    write_commit_graph_up_to(&repo, "main~5050", &[]);
    assert_eq!(layers_have_filters(&repo), [false]);

    let opened = GixBackend.open(&repo).expect("open repo");
    opened.run_maintenance_with_output().expect("maintenance");
    assert_eq!(layers_have_filters(&repo), [true]);
    run_git(&repo, &["commit-graph", "verify"]);
}

/// Left to itself, Git adds to the filters that a graph already has.
#[test]
fn filters_that_are_turned_off_or_go_unread_are_not_written() {
    for (key, value) in [
        ("commitGraph.changedPaths", "false"),
        ("commitGraph.changedPathsVersion", "0"),
    ] {
        let dir = tempfile::tempdir().expect("tempdir");
        let repo = repo_with_linear_history(dir.path(), 15_100);
        // Too large for Git to merge the next layer into it.
        write_commit_graph_up_to(&repo, "main~5000", &["--changed-paths"]);
        assert_eq!(layers_have_filters(&repo), [true]);
        run_git(&repo, &["config", key, value]);
        let opened = GixBackend.open(&repo).expect("open repo");
        opened.run_maintenance_with_output().expect("maintenance");
        assert_eq!(layers_have_filters(&repo), [true, false], "{key}");
        run_git(&repo, &["commit-graph", "verify"]);
    }
}

#[test]
fn few_commits_outside_the_commit_graph_are_not_recommended() {
    let dir = tempfile::tempdir().expect("tempdir");
    let repo = repo_with_linear_history(dir.path(), 4_999);
    let opened = GixBackend.open(&repo).expect("open repo");

    assert!(!opened.maintenance_needed().expect("check"));
}

/// Git ignores the commit-graph where `core.commitGraph` is off, so writing
/// one would never end the recommendation.
#[test]
fn a_disabled_commit_graph_is_not_recommended() {
    let dir = tempfile::tempdir().expect("tempdir");
    let repo = repo_with_linear_history(dir.path(), 5_000);
    run_git(&repo, &["config", "core.commitGraph", "false"]);
    let opened = GixBackend.open(&repo).expect("open repo");

    assert!(!opened.maintenance_needed().expect("check"));
}

#[test]
fn linked_worktree_shares_the_main_repository_common_dir() {
    let dir = tempfile::tempdir().expect("tempdir");
    let repo = dir.path().join("repo");
    init_repo(&repo);
    fs::write(repo.join("seed.txt"), "seed\n").expect("write seed");
    run_git(&repo, &["add", "seed.txt"]);
    run_git(&repo, &["commit", "--quiet", "-m", "seed"]);
    let linked = dir.path().join("linked");
    run_git(
        &repo,
        &[
            "worktree",
            "add",
            "--quiet",
            "-b",
            "linked",
            linked.to_str().unwrap(),
        ],
    );

    let main = GixBackend.open(&repo).expect("open main");
    let worktree = GixBackend.open(&linked).expect("open linked worktree");
    let expected = canonicalize_or_original(repo.join(".git"));
    assert_eq!(main.common_dir(), Some(expected.clone()));
    assert_eq!(worktree.common_dir(), Some(expected));
}

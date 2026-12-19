//! "Shelve and commit": the commit's own step stashes the changes inside the
//! first-level submodules it leaves behind, and commits nothing if that fails.

use super::repository_operations::apply_effect_with_state_for_test;
use super::*;
use crate::model::{CommitRequest, SubmoduleShelve};
use crate::store::repository_runtime::RepositoryRuntimes;

const REPO: RepoId = RepoId(9540);

fn git_out(repo: &Path, args: &[&str]) -> String {
    let output = gitcomet_core::test_support::git_fixture::git_command()
        .current_dir(repo)
        .args(args)
        .output()
        .unwrap();
    assert!(output.status.success(), "git {args:?}: {output:?}");
    String::from_utf8(output.stdout).unwrap().trim().to_owned()
}

fn init(repo: &Path, file: &str) {
    fs::create_dir_all(repo).unwrap();
    run_git(repo, &["init", "-q", "-b", "main"]);
    gitcomet_core::test_support::git_fixture::append_config(
        repo,
        &[
            ("user.name", "Test"),
            ("user.email", "test@example.com"),
            ("commit.gpgsign", "false"),
        ],
    );
    fs::write(repo.join(file), "seed\n").unwrap();
    run_git(repo, &["add", file]);
    run_git(repo, &["commit", "-qm", "seed"]);
}

/// `parent` records `child` at `mods/child`; `child.txt` is edited inside it,
/// `notes.txt` is new there, and `parent.txt` is staged in the parent.
fn fixture() -> (tempfile::TempDir, PathBuf) {
    let dir = tempfile::tempdir().unwrap();
    let root = dir.path().canonicalize().unwrap();
    let (child, parent) = (root.join("child"), root.join("parent"));
    init(&child, "child.txt");
    init(&parent, "parent.txt");
    run_git(
        &parent,
        &[
            "-c",
            "protocol.file.allow=always",
            "submodule",
            "add",
            "-q",
            child.to_str().unwrap(),
            "mods/child",
        ],
    );
    run_git(&parent, &["commit", "-qm", "add child"]);
    fs::write(parent.join("mods/child/child.txt"), "edited\n").unwrap();
    fs::write(parent.join("mods/child/notes.txt"), "untracked\n").unwrap();
    fs::write(parent.join("parent.txt"), "staged\n").unwrap();
    run_git(&parent, &["add", "parent.txt"]);
    (dir, parent)
}

fn commit_shelving(parent: &Path, paths: Vec<PathBuf>) {
    let backend: Arc<dyn GitBackend> = Arc::new(gitcomet_git_gix::GixBackend);
    let repo = backend.open(parent).unwrap();
    let mut repos = RepositoryRuntimes::default();
    repos.attach_repository_for_test(REPO, repo.clone());
    let mut state = AppState::test_default();
    let mut repo_state = RepoState::new_opening(REPO, repo.spec().clone());
    repo_state.set_open(Loadable::Ready(()));
    state.repos.push(repo_state);
    state.active_repo = Some(REPO);
    let executor = super::super::executor::TaskExecutor::new(1);
    apply_effect_with_state_for_test(
        &executor,
        &backend,
        &mut repos,
        &mut state,
        Effect::Commit {
            repo_id: REPO,
            request: CommitRequest {
                message: "ship".into(),
                amend: false,
                push_after_commit: false,
                hooks: gitcomet_core::services::GitHooks::Run,
            },
            identity: None,
            auth: None,
            shelve: Some(SubmoduleShelve {
                paths,
                message: "Shelved while committing parent: ship".into(),
            }),
        },
    );
    executor.join();
}

#[test]
fn shelving_stashes_tracked_changes_in_the_submodule_then_commits() {
    let (_dir, parent) = fixture();
    let child = parent.join("mods/child");

    commit_shelving(&parent, vec![PathBuf::from("mods/child")]);

    assert_eq!(git_out(&parent, &["log", "-1", "--format=%s"]), "ship");
    assert_eq!(
        fs::read_to_string(child.join("child.txt")).unwrap(),
        "seed\n"
    );
    assert!(
        child.join("notes.txt").exists(),
        "untracked files stay, as the guard counted only tracked changes"
    );
    assert!(
        git_out(&child, &["stash", "list"]).contains("Shelved while committing parent: ship"),
        "the changes wait in the submodule's stash"
    );
}

#[test]
fn a_failed_shelve_commits_nothing() {
    let (_dir, parent) = fixture();

    commit_shelving(&parent, vec![PathBuf::from("mods/missing")]);

    assert_eq!(git_out(&parent, &["log", "-1", "--format=%s"]), "add child");
    assert_eq!(
        git_out(&parent, &["diff", "--cached", "--name-only"]),
        "parent.txt",
        "the staged change stays staged"
    );
}

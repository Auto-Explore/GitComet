//! "Shelve and commit": the commit's own step stashes the changes inside the
//! first-level submodules it leaves behind, and commits nothing if that fails.
//! Stashes inside a submodule wait for that submodule's own mutation gate.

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
    run_effect(
        parent,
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
}

fn run_effect(parent: &Path, effect: Effect) {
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
    apply_effect_with_state_for_test(&executor, &backend, &mut repos, &mut state, effect);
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

#[test]
fn a_commit_that_fails_gives_the_shelved_changes_back() {
    let (_dir, parent) = fixture();
    let child = parent.join("mods/child");
    let hook = parent.join(".git/hooks/pre-commit");
    fs::create_dir_all(hook.parent().unwrap()).unwrap();
    fs::write(&hook, "#!/bin/sh\nexit 1\n").unwrap();
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt as _;
        fs::set_permissions(&hook, fs::Permissions::from_mode(0o755)).unwrap();
    }

    commit_shelving(&parent, vec![PathBuf::from("mods/child")]);

    assert_eq!(git_out(&parent, &["log", "-1", "--format=%s"]), "add child");
    assert_eq!(
        fs::read_to_string(child.join("child.txt")).unwrap(),
        "edited\n"
    );
    assert_eq!(git_out(&child, &["stash", "list"]), "");
}

#[test]
fn a_later_failed_shelve_gives_the_earlier_ones_back() {
    let (_dir, parent) = fixture();
    let child = parent.join("mods/child");

    commit_shelving(
        &parent,
        vec![PathBuf::from("mods/child"), PathBuf::from("mods/missing")],
    );

    assert_eq!(git_out(&parent, &["log", "-1", "--format=%s"]), "add child");
    assert_eq!(
        fs::read_to_string(child.join("child.txt")).unwrap(),
        "edited\n"
    );
    assert_eq!(git_out(&child, &["stash", "list"]), "");
}

/// Runs `effect` while the test holds `child`'s mutation gate, as a stash
/// action in the submodule's own tab would; checks `waiting` before letting
/// it go.
fn run_holding_child_gate(parent: &Path, effect: Effect, waiting: impl FnOnce()) {
    let child = gitcomet_git_gix::GixBackend
        .open(&parent.join("mods/child"))
        .unwrap();
    let gate = crate::store::mutation_gate::for_repo(child.as_ref());
    let held = gate.write().unwrap();
    let worker = std::thread::spawn({
        let parent = parent.to_path_buf();
        move || run_effect(&parent, effect)
    });
    std::thread::sleep(std::time::Duration::from_millis(300));
    waiting();
    drop(held);
    worker.join().unwrap();
}

#[test]
fn shelving_waits_for_the_submodules_own_stash_actions() {
    let (_dir, parent) = fixture();
    let child = parent.join("mods/child");
    let effect = Effect::Commit {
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
            paths: vec![PathBuf::from("mods/child")],
            message: "Shelved while committing parent: ship".into(),
        }),
    };

    run_holding_child_gate(&parent, effect, || {
        assert_eq!(git_out(&child, &["stash", "list"]), "", "still waiting");
    });

    assert_eq!(git_out(&parent, &["log", "-1", "--format=%s"]), "ship");
    assert_ne!(git_out(&child, &["stash", "list"]), "");
}

#[test]
fn a_discard_that_stashes_in_a_submodule_waits_for_its_stash_actions() {
    let (_dir, parent) = fixture();
    let child = parent.join("mods/child");
    let recorded = git_out(&child, &["rev-parse", "HEAD"]);
    fs::write(child.join("moved.txt"), "moved\n").unwrap();
    run_git(&child, &["add", "moved.txt"]);
    run_git(&child, &["commit", "-qm", "move"]);
    let effect = Effect::DiscardWorktreeChangesPaths {
        repo_id: REPO,
        paths: vec![PathBuf::from("mods/child")],
        submodules: gitcomet_core::submodule_checkout::SubmoduleCheckoutPolicy::KeepWorkAndCheckOut,
    };

    run_holding_child_gate(&parent, effect, || {
        assert_eq!(git_out(&child, &["stash", "list"]), "", "still waiting");
    });

    assert_eq!(git_out(&child, &["rev-parse", "HEAD"]), recorded);
    assert_ne!(git_out(&child, &["stash", "list"]), "");
}

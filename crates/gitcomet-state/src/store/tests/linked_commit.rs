//! End-to-end: a commit in a submodule tab recorded in its parent's tab,
//! through the real gix backend.
use super::worktree_redirect::{open_repo_and_wait, wait_until};
use super::*;
use crate::model::CommitRequest;
use crate::msg::{RepoTabLocation, RepoTabsMsg};
use gitcomet_core::commit_identity::CommitIdentity;
use gitcomet_core::services::GitHooks;

fn git_out(repo: &Path, args: &[&str]) -> String {
    let output = gitcomet_core::test_support::git_fixture::git_command()
        .current_dir(repo)
        .args(args)
        .output()
        .expect("git runs");
    assert!(output.status.success(), "git {args:?}: {output:?}");
    String::from_utf8_lossy(&output.stdout).trim().to_string()
}

fn init(repo: &Path, file: &str) {
    fs::create_dir_all(repo).expect("repo dir");
    run_git(repo, &["init", "-q", "-b", "main"]);
    gitcomet_core::test_support::git_fixture::append_config(
        repo,
        &[
            ("user.name", "Test"),
            ("user.email", "test@example.com"),
            ("commit.gpgsign", "false"),
        ],
    );
    fs::write(repo.join(file), "seed\n").expect("write seed");
    run_git(repo, &["add", file]);
    run_git(repo, &["commit", "-qm", "seed"]);
}

/// `parent` records `child` at `mods/child`, with `parent.txt` staged in the
/// parent and `child.txt` staged in the submodule.
fn fixture() -> (tempfile::TempDir, PathBuf) {
    let dir = tempfile::tempdir().expect("tempdir");
    let root = canonicalize_or_original(dir.path().to_path_buf());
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
            child.to_str().expect("utf-8 path"),
            "mods/child",
        ],
    );
    run_git(&parent, &["commit", "-qm", "add child"]);
    let checkout = parent.join("mods/child");
    gitcomet_core::test_support::git_fixture::append_submodule_config(
        &checkout,
        &[
            ("user.name", "Test"),
            ("user.email", "test@example.com"),
            ("commit.gpgsign", "false"),
        ],
    );
    fs::write(checkout.join("child.txt"), "edited\n").expect("edit child");
    run_git(&checkout, &["add", "child.txt"]);
    fs::write(parent.join("parent.txt"), "staged\n").expect("edit parent");
    run_git(&parent, &["add", "parent.txt"]);
    (dir, parent)
}

#[test]
fn a_submodule_commit_is_recorded_in_the_parent_with_the_parents_identity() {
    let (_dir, parent) = fixture();
    let checkout = parent.join("mods/child");
    let (store, _events) = AppStore::new_test(Arc::new(gitcomet_git_gix::GixBackend));
    let parent_workdir = parent.clone();
    store.set_commit_identity_resolver(Some(Arc::new(move |workdir: &Path| {
        Some(if workdir == parent_workdir {
            CommitIdentity {
                name: "Parent Owner".into(),
                email: "parent@example.com".into(),
            }
        } else {
            CommitIdentity {
                name: "Child Owner".into(),
                email: "child@example.com".into(),
            }
        })
    })));
    open_repo_and_wait(&store, &parent);
    let child = open_repo_and_wait(&store, &checkout);
    // The window reads each tab's superprojects; this is what it sends.
    let lifetime = store
        .snapshot()
        .repos
        .iter()
        .find(|repo| repo.id == child)
        .expect("child tab")
        .lifetime_id();
    store.dispatch(Msg::RepoTabs(RepoTabsMsg::Locations(vec![
        RepoTabLocation {
            lifetime,
            workdir: checkout.clone(),
            superprojects: Some(vec![parent.clone()].into()),
            common_dir: None,
            branch: None,
        },
    ])));
    wait_until("the parent tab to be known", || {
        store.snapshot().submodule_parent_tab(child).is_some()
    });

    store.dispatch(Msg::CommitLinked {
        child,
        request: CommitRequest {
            message: "Fix x".into(),
            amend: false,
            push_after_commit: false,
            hooks: GitHooks::Run,
            selection: None,
        },
        parent_message: "Bump child".into(),
        shelve: None,
    });
    wait_until("the parent to record the submodule", || {
        git_out(&parent, &["log", "-1", "--format=%s"]) == "Bump child"
    });
    wait_until("the plan to end", || {
        store.snapshot().linked_commit.is_none()
    });

    assert_eq!(
        git_out(&checkout, &["log", "-1", "--format=%an|%s"]),
        "Child Owner|Fix x"
    );
    assert_eq!(
        git_out(&parent, &["log", "-1", "--format=%an"]),
        "Parent Owner"
    );
    assert_eq!(
        git_out(&parent, &["rev-parse", "HEAD:mods/child"]),
        git_out(&checkout, &["rev-parse", "HEAD"])
    );
    assert_eq!(
        git_out(&parent, &["diff", "--cached", "--name-only"]),
        "parent.txt"
    );
}

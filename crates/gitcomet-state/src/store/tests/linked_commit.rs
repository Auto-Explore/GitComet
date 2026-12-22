//! End-to-end: a commit in a submodule tab recorded in its parent's tab,
//! through the real gix backend.
use super::worktree_redirect::{open_repo_and_wait, wait_until};
use super::*;
use crate::model::{CommitPushPlan, CommitRequest, LinkedPushChoice};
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

fn open_linked_repos(store: &AppStore, parent: &Path, checkout: &Path) -> RepoId {
    let parent_id = open_repo_and_wait(store, parent);
    wait_until("the parent's active branch and remotes", || {
        store.snapshot().repos.iter().any(|repo| {
            repo.id == parent_id
                && repo.current_local_branch().is_some()
                && repo.remotes.ready().is_some()
        })
    });
    let child = open_repo_and_wait(store, checkout);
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
            workdir: checkout.to_path_buf(),
            superprojects: Some(vec![parent.to_path_buf()].into()),
            common_dir: None,
            branch: None,
        },
    ])));
    wait_until("the parent tab to be known", || {
        store.snapshot().submodule_parent_tab(child).is_some()
    });
    child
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
    let child = open_linked_repos(&store, &parent, &checkout);

    store.dispatch(Msg::CommitLinked {
        child,
        request: CommitRequest {
            push_plan: None,
            message: "Fix x".into(),
            amend: false,
            push_after_commit: false,
            hooks: GitHooks::Run,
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

fn track_remote_default(repo: &Path, bare: &Path, local: &str, action: &str) {
    run_git(
        repo,
        &["init", "-q", "--bare", "-b", "main", bare.to_str().unwrap()],
    );
    run_git(repo, &["remote", action, "origin", bare.to_str().unwrap()]);
    run_git(repo, &["push", "-q", "origin", "HEAD:main"]);
    run_git(repo, &["remote", "set-head", "origin", "main"]);
    run_git(repo, &["checkout", "-qb", local, "--track", "origin/main"]);
}

struct LinkedPush {
    store: AppStore,
    _events: smol::channel::Receiver<StoreEvent>,
    dir: tempfile::TempDir,
    parent: PathBuf,
    checkout: PathBuf,
    child_remote: PathBuf,
    parent_remote: PathBuf,
    child: RepoId,
}

impl LinkedPush {
    fn new() -> Self {
        let (dir, parent) = fixture();
        let checkout = parent.join("mods/child");
        let child_remote = dir.path().join("child.git");
        let parent_remote = dir.path().join("parent.git");
        track_remote_default(&checkout, &child_remote, "fix/lib", "set-url");
        track_remote_default(&parent, &parent_remote, "fix/app", "add");

        let (store, events) = AppStore::new_test(Arc::new(gitcomet_git_gix::GixBackend));
        let child = open_linked_repos(&store, &parent, &checkout);
        wait_until("both tracked branches and remote defaults", || {
            CommitPushPlan::capture(&store.snapshot(), child, true)
                .is_some_and(|targets| targets.warnings().count() == 2)
        });
        Self {
            store,
            _events: events,
            dir,
            parent,
            checkout,
            child_remote,
            parent_remote,
            child,
        }
    }

    fn submit(&self, mut plan: CommitPushPlan) {
        assert!(plan.warnings().all(|(_, push)| push.check_default_branch));
        plan.confirm();
        assert!(plan.warnings().all(|(_, push)| !push.check_default_branch));
        self.store.dispatch(Msg::CommitLinked {
            child: self.child,
            request: CommitRequest {
                push_plan: Some(Arc::new(plan)),
                message: "Publish child".into(),
                amend: false,
                push_after_commit: true,
                hooks: GitHooks::Run,
            },
            parent_message: "Publish new pointer".into(),
            shelve: None,
        });
    }

    fn start(&self) {
        self.submit(CommitPushPlan::capture(&self.store.snapshot(), self.child, true).unwrap());
    }

    fn diverge_and_start(&self) {
        let other = self.dir.path().join("child");
        fs::write(other.join("other.txt"), "concurrent edit\n").unwrap();
        run_git(&other, &["add", "other.txt"]);
        run_git(&other, &["commit", "-qm", "Concurrent change"]);
        run_git(
            &other,
            &[
                "push",
                "-q",
                self.child_remote.to_str().unwrap(),
                "HEAD:main",
            ],
        );

        self.start();
        wait_until("the child to need a pull", || {
            self.store.snapshot().linked_push_prompt.is_some()
        });
    }

    fn retry(&self, choice: LinkedPushChoice) {
        let prompt = self.store.snapshot().linked_push_prompt.clone().unwrap();
        self.store
            .dispatch(Msg::AnswerLinkedPushPrompt { prompt, choice });
        self.finish();
    }

    fn finish(&self) {
        wait_until("the linked operation to finish", || {
            self.store.snapshot().linked_commit.is_none()
        });
    }
}

fn tip(repo: &Path) -> String {
    git_out(repo, &["rev-parse", "HEAD"])
}

#[test]
fn confirmed_linked_push_updates_both_defaults_and_records_the_published_child() {
    let fx = LinkedPush::new();
    fx.start();
    wait_until("the parent's push", || {
        git_out(&fx.parent_remote, &["log", "-1", "--format=%s"]) == "Publish new pointer"
    });
    fx.finish();
    assert_eq!(
        git_out(&fx.child_remote, &["log", "-1", "--format=%s"]),
        "Publish child"
    );
    assert_eq!(tip(&fx.child_remote), tip(&fx.checkout));
    assert_eq!(
        tip(&fx.child_remote),
        git_out(&fx.parent_remote, &["rev-parse", "main:mods/child"])
    );
    assert_eq!(
        git_out(&fx.parent, &["diff", "--cached", "--name-only"]),
        "parent.txt"
    );
}

/// A background parent tab is not watched everywhere, so its branch list can
/// trail a commit made elsewhere. The plan names the branch, not that tip.
#[test]
fn a_linked_push_plan_holds_when_the_parent_tip_moved_after_its_branches_loaded() {
    let fx = LinkedPush::new();
    let plan = CommitPushPlan::capture(&fx.store.snapshot(), fx.child, true).unwrap();
    let tree = git_out(&fx.parent, &["rev-parse", "HEAD^{tree}"]);
    let elsewhere = git_out(
        &fx.parent,
        &["commit-tree", &tree, "-p", "HEAD", "-m", "Elsewhere"],
    );
    run_git(&fx.parent, &["update-ref", "HEAD", &elsewhere]);
    fx.submit(plan);
    wait_until("the parent's push", || {
        git_out(&fx.parent_remote, &["log", "-1", "--format=%s"]) == "Publish new pointer"
    });
    fx.finish();
    assert_eq!(
        git_out(&fx.parent_remote, &["rev-parse", "main~1"]),
        elsewhere
    );
    assert_eq!(tip(&fx.child_remote), tip(&fx.checkout));
}

#[test]
fn missing_parent_branch_data_stops_the_child_before_either_commit() {
    let fx = LinkedPush::new();
    let mut snapshot = fx.store.snapshot().as_ref().clone();
    let parent = snapshot
        .repos
        .iter_mut()
        .find(|repo| repo.id != fx.child)
        .unwrap();
    parent.set_branches(Loadable::Loading);
    let plan = CommitPushPlan::capture(&snapshot, fx.child, true).unwrap();
    assert_eq!(plan.warnings().count(), 1);
    let child_head = tip(&fx.checkout);
    let parent_head = tip(&fx.parent);
    fx.submit(plan);
    wait_until("the guard to report the missing confirmation", || {
        fx.store.snapshot().repos.iter().any(|repo| {
            repo.feedback
                .last_error
                .as_ref()
                .is_some_and(|error| error.contains("default branch"))
        })
    });
    fx.finish();
    assert_eq!(tip(&fx.checkout), child_head);
    assert_eq!(tip(&fx.parent), parent_head);
    assert_eq!(tip(&fx.child_remote), child_head);
    assert_eq!(tip(&fx.parent_remote), parent_head);
    assert_eq!(
        git_out(&fx.checkout, &["diff", "--cached", "--name-only"]),
        "child.txt"
    );
}

#[test]
fn a_linked_retry_refuses_a_changed_upstream_before_merging() {
    let fx = LinkedPush::new();
    fx.diverge_and_start();
    let original = tip(&fx.child_remote);
    let local = tip(&fx.checkout);
    let parent = tip(&fx.parent_remote);
    run_git(&fx.child_remote, &["branch", "redirect", "main"]);
    run_git(&fx.checkout, &["fetch", "-q", "origin"]);
    run_git(&fx.checkout, &["branch", "-u", "origin/redirect"]);
    fx.retry(LinkedPushChoice::Merge);
    assert_eq!(tip(&fx.checkout), local);
    assert_eq!(tip(&fx.child_remote), original);
    assert_eq!(
        git_out(&fx.child_remote, &["rev-parse", "redirect"]),
        original
    );
    assert_eq!(tip(&fx.parent_remote), parent);
}

#[test]
fn a_linked_rebase_cannot_amend_another_parent_branch_at_the_same_commit() {
    let fx = LinkedPush::new();
    fx.diverge_and_start();
    let original = tip(&fx.parent);
    let remote = tip(&fx.parent_remote);
    let child = tip(&fx.child_remote);
    run_git(&fx.parent, &["checkout", "-qb", "unrelated"]);
    fx.retry(LinkedPushChoice::Rebase);
    assert_eq!(tip(&fx.parent), original);
    assert_eq!(tip(&fx.parent_remote), remote);
    assert_eq!(tip(&fx.child_remote), child);
}

#[test]
fn a_linked_retry_pushes_the_merged_or_rebased_child_to_the_confirmed_upstream() {
    for choice in [LinkedPushChoice::Merge, LinkedPushChoice::Rebase] {
        let fx = LinkedPush::new();
        fx.diverge_and_start();
        let original = tip(&fx.child_remote);
        let before_pull = tip(&fx.checkout);
        fx.retry(choice);
        let published = tip(&fx.child_remote);
        assert_ne!(original, published);
        assert_ne!(before_pull, published);
        assert_eq!(tip(&fx.checkout), published);
        assert_eq!(tip(&fx.parent_remote), tip(&fx.parent));
        let recorded = git_out(&fx.parent_remote, &["rev-parse", "main:mods/child"]);
        if choice == LinkedPushChoice::Rebase {
            assert_eq!(recorded, published);
        } else {
            assert_eq!(recorded, before_pull);
        }
    }
}

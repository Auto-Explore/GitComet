//! First-level submodules kept in step with their parent: which recorded
//! commits the submodules' remotes lack, the push guard, and pushing them.

use super::git_flow_finish;
use super::submodules::{add_submodule_raw, init_repo_with_seed, setup_submodule_test};
use crate::git_cli::{git_command, git_stdout, run_git};
use gitcomet_core::domain::{CommitId, SubmodulePointer};
use gitcomet_core::error::ErrorKind;
use gitcomet_core::git_flow::record::FlowPause;
use gitcomet_core::git_flow::run::{FlowOutcome, continue_operation};
use gitcomet_core::path_utils::canonicalize_or_original;
use gitcomet_core::services::{CancellationToken, GitBackend, GitRepository};
use gitcomet_core::submodule_push::SubmodulePushGuard;
use gitcomet_git_gix::GixBackend;
use std::fs;
use std::path::{Path, PathBuf};
use std::sync::Arc;

/// `parent` records `child` at `mods/child`, checked out and in sync. The
/// child's origin is a non-bare repository, so pushes go to other branches.
struct Fixture {
    _dir: tempfile::TempDir,
    root: PathBuf,
    parent: PathBuf,
}

impl Fixture {
    fn child(&self) -> PathBuf {
        self.parent.join("mods/child")
    }

    fn open_parent(&self) -> Arc<dyn GitRepository> {
        GixBackend.open(&self.parent).expect("open repository")
    }

    fn head(&self) -> CommitId {
        CommitId(git_stdout(&self.parent, &["rev-parse", "HEAD"]).into())
    }

    fn unpushed(&self) -> Vec<SubmodulePointer> {
        self.open_parent()
            .unpushed_submodule_pointers(&[self.head()])
            .expect("unpushed submodule pointers")
    }

    /// Commits a change in the child and records it in the parent.
    fn record_child_commit(&self) -> String {
        let commit = commit_in(&self.child(), "a.txt", "a\n");
        run_git(&self.parent, &["add", "mods/child"]);
        run_git(&self.parent, &["commit", "-q", "-m", "Update mods/child"]);
        commit
    }
}

fn commit_all(repo: &Path, message: &str) {
    run_git(repo, &["add", "-A"]);
    run_git(
        repo,
        &["-c", "commit.gpgsign=false", "commit", "-q", "-m", message],
    );
}

fn commit_in(repo: &Path, file: &str, contents: &str) -> String {
    fs::write(repo.join(file), contents).expect("write file");
    commit_all(repo, file);
    git_stdout(repo, &["rev-parse", "HEAD"])
}

fn pointer(path: &str, commit: &str) -> SubmodulePointer {
    SubmodulePointer {
        path: PathBuf::from(path),
        commit: CommitId(commit.into()),
    }
}

fn fixture() -> Fixture {
    let dir = tempfile::tempdir().expect("create tempdir");
    let root = canonicalize_or_original(dir.path().to_path_buf());
    let child = root.join("child");
    let parent = root.join("parent");
    for repo in [&child, &parent] {
        fs::create_dir_all(repo).expect("create repository directory");
    }
    init_repo_with_seed(&child, "child.txt", "child\n", "seed child");
    init_repo_with_seed(&parent, "parent.txt", "parent\n", "seed parent");
    add_submodule_raw(&parent, &child, Path::new("mods/child"), None);
    commit_all(&parent, "add child");
    let checkout = parent.join("mods/child");
    for (key, value) in [
        ("user.email", "you@example.com"),
        ("user.name", "You"),
        ("commit.gpgsign", "false"),
    ] {
        run_git(&checkout, &["config", key, value]);
    }
    Fixture {
        _dir: dir,
        root,
        parent,
    }
}

#[test]
fn unpushed_submodule_pointers_lists_commits_missing_from_the_submodule_remote() {
    let _guard = setup_submodule_test();
    let fixture = fixture();
    assert!(fixture.unpushed().is_empty());

    let local = fixture.record_child_commit();
    assert_eq!(fixture.unpushed(), vec![pointer("mods/child", &local)]);

    run_git(
        &fixture.child(),
        &["push", "-q", "origin", "HEAD:refs/heads/shared"],
    );
    run_git(&fixture.child(), &["fetch", "-q", "origin"]);
    assert!(fixture.unpushed().is_empty());
}

#[test]
fn only_commits_reachable_from_the_pushed_tips_are_checked() {
    let _guard = setup_submodule_test();
    let fixture = fixture();
    let before = fixture.head();
    fixture.record_child_commit();

    let parent = fixture.open_parent();
    assert!(
        parent
            .unpushed_submodule_pointers(&[before])
            .unwrap()
            .is_empty(),
        "the recording commit is not part of this push"
    );
}

#[test]
fn a_signed_recording_commit_is_still_reported_unpushed() {
    let _guard = setup_submodule_test();
    let fixture = fixture();
    let local = fixture.record_child_commit();

    // Wrap the recording commit in a signature header. Whether it verifies
    // does not matter: with `log.showSignature` Git prints what the verifier
    // says, and Git itself, run as the verifier, always prints its usage.
    let raw = git_stdout(&fixture.parent, &["cat-file", "commit", "HEAD"]);
    let (headers, message) = raw.split_once("\n\n").expect("commit headers");
    let signed_raw = format!(
        "{headers}\ngpgsig -----BEGIN PGP SIGNATURE-----\n \n iQEzBAABCAAdFiEE\n -----END PGP SIGNATURE-----\n\n{message}\n"
    );
    let mut cmd = git_command();
    cmd.arg("-C")
        .arg(&fixture.parent)
        .args(["hash-object", "-t", "commit", "-w", "--stdin"])
        .stdin(std::process::Stdio::piped())
        .stdout(std::process::Stdio::piped());
    let mut hash = cmd.spawn().expect("spawn git hash-object");
    {
        use std::io::Write as _;
        hash.stdin
            .as_mut()
            .expect("stdin")
            .write_all(signed_raw.as_bytes())
            .expect("write commit object");
    }
    let output = hash.wait_with_output().expect("hash-object output");
    assert!(output.status.success(), "git hash-object failed");
    let signed = String::from_utf8_lossy(&output.stdout).trim().to_string();
    run_git(&fixture.parent, &["update-ref", "HEAD", &signed]);
    run_git(&fixture.parent, &["config", "log.showSignature", "true"]);
    run_git(&fixture.parent, &["config", "gpg.program", "git"]);

    assert_eq!(fixture.unpushed(), vec![pointer("mods/child", &local)]);
}

#[test]
fn a_submodule_pinned_to_a_tag_is_not_reported_unpushed() {
    let _guard = setup_submodule_test();
    let fixture = fixture();
    fixture.record_child_commit();
    assert_eq!(fixture.unpushed().len(), 1);

    run_git(&fixture.child(), &["tag", "v1"]);
    assert!(fixture.unpushed().is_empty());
}

#[test]
fn pushing_a_detached_submodule_pushes_the_branch_that_holds_the_commit() {
    let _guard = setup_submodule_test();
    let fixture = fixture();
    let child = fixture.child();
    run_git(&child, &["checkout", "-q", "--detach"]);
    run_git(&child, &["push", "-q", "origin", "HEAD:refs/heads/topic"]);
    run_git(&child, &["fetch", "-q", "origin"]);
    run_git(&child, &["branch", "--track", "topic", "origin/topic"]);
    let local = commit_in(&child, "a.txt", "a\n");
    run_git(&child, &["update-ref", "refs/heads/topic", &local]);
    assert_eq!(
        git_stdout(&child, &["rev-parse", "--abbrev-ref", "HEAD"]),
        "HEAD"
    );

    fixture
        .open_parent()
        .push_submodule_commit_with_output(&pointer("mods/child", &local))
        .expect("push the branch that holds the commit");
    assert_eq!(
        git_stdout(
            &fixture.root.join("child"),
            &["rev-parse", "refs/heads/topic"]
        ),
        local
    );
}

#[test]
fn pushing_a_submodule_commit_no_branch_holds_says_what_to_do() {
    let _guard = setup_submodule_test();
    let fixture = fixture();
    run_git(&fixture.child(), &["checkout", "-q", "--detach"]);
    let local = commit_in(&fixture.child(), "a.txt", "a\n");
    let error = fixture
        .open_parent()
        .push_submodule_commit_with_output(&pointer("mods/child", &local))
        .expect_err("no branch holds the commit");
    assert!(
        error.to_string().contains("No branch with an upstream"),
        "{error}"
    );
}

#[test]
fn pushing_a_submodule_skips_a_branch_tracking_a_local_branch() {
    let _guard = setup_submodule_test();
    let fixture = fixture();
    let child = fixture.child();
    let master = git_stdout(&child, &["rev-parse", "HEAD"]);
    run_git(&child, &["checkout", "-q", "-b", "feature"]);
    run_git(&child, &["config", "branch.feature.remote", "."]);
    run_git(
        &child,
        &["config", "branch.feature.merge", "refs/heads/master"],
    );
    let local = commit_in(&child, "a.txt", "a\n");

    let error = fixture
        .open_parent()
        .push_submodule_commit_with_output(&pointer("mods/child", &local))
        .expect_err("a local upstream is no remote to push to");
    assert!(
        error.to_string().contains("No branch with an upstream"),
        "{error}"
    );
    assert_eq!(
        git_stdout(&child, &["rev-parse", "refs/heads/master"]),
        master,
        "the local branch it tracks did not move"
    );
}

#[test]
fn a_git_flow_push_stops_for_an_unpushed_submodule_commit_until_pushed_anyway() {
    let _guard = setup_submodule_test();
    let flow = git_flow_finish::fixture();
    let repo = &flow.repo;
    let child = flow.repo.parent().expect("fixture root").join("child");
    fs::create_dir_all(&child).expect("create child directory");
    init_repo_with_seed(&child, "child.txt", "child\n", "seed child");
    git_flow_finish::topic(repo, "feature/x", "develop", &[]);
    add_submodule_raw(repo, &child, Path::new("mods/child"), None);
    commit_all(repo, "add child");
    let checkout = repo.join("mods/child");
    for (key, value) in [
        ("user.email", "you@example.com"),
        ("user.name", "You"),
        ("commit.gpgsign", "false"),
    ] {
        run_git(&checkout, &["config", key, value]);
    }
    let local = commit_in(&checkout, "a.txt", "a\n");
    commit_all(repo, "Update mods/child");
    let remote_develop = git_flow_finish::rev(&flow.remote, "develop");

    let outcome =
        git_flow_finish::finish(repo, "feature/x", |options| options.push = true).unwrap();
    let FlowOutcome::PushFailed { error, .. } = outcome else {
        panic!("expected the push to stop, got {outcome:?}");
    };
    let ErrorKind::UnpushedSubmodulePointers(refusal) = error.kind() else {
        panic!("expected the submodule guard, got {error}");
    };
    assert_eq!(refusal.0, vec![pointer("mods/child", &local)]);
    assert_eq!(
        git_flow_finish::rev(&flow.remote, "develop"),
        remote_develop
    );
    assert_eq!(git_flow_finish::paused(repo), Some(FlowPause::Push));

    let outcome = continue_operation(
        git_flow_finish::open(repo).as_ref(),
        SubmodulePushGuard::Skip,
        &CancellationToken::new(),
    )
    .unwrap();
    assert!(
        matches!(outcome, FlowOutcome::Completed { .. }),
        "{outcome:?}"
    );
    assert_eq!(
        git_flow_finish::rev(&flow.remote, "develop"),
        git_flow_finish::rev(repo, "develop")
    );
}

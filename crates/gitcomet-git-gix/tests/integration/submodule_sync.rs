//! First-level submodules kept in step with their parent: which recorded
//! commits the submodules' remotes lack, the push guard, and pushing them.

use super::git_flow_finish;
use super::git_hooks::write_failing_hook;
use super::submodules::{add_submodule_raw, init_repo_with_seed, setup_submodule_test};
use crate::git_cli::{git_command, git_stdout, run_git};
use gitcomet_core::commit_identity::CommitIdentity;
use gitcomet_core::domain::{CommitId, SubmodulePointer};
use gitcomet_core::error::ErrorKind;
use gitcomet_core::git_flow::record::FlowPause;
use gitcomet_core::git_flow::run::{FlowOutcome, continue_operation};
use gitcomet_core::path_utils::canonicalize_or_original;
use gitcomet_core::services::{CancellationToken, GitBackend, GitHooks, GitRepository};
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
    crate::git_cli::configure_submodule_test_commits(&checkout);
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
fn a_submodule_pinned_to_a_tag_counts_as_pushed_once_the_remote_has_the_tag() {
    let _guard = setup_submodule_test();
    let fixture = fixture();
    fixture.record_child_commit();
    assert_eq!(fixture.unpushed().len(), 1);

    run_git(&fixture.child(), &["tag", "v1"]);
    assert_eq!(
        fixture.unpushed().len(),
        1,
        "a local tag is not on the remote"
    );

    // The remote's own v1 names another commit.
    let source = fixture.root.join("child");
    run_git(&source, &["tag", "v1", "HEAD"]);
    assert_eq!(
        fixture.unpushed().len(),
        1,
        "the remote's v1 is another commit"
    );

    run_git(&fixture.child(), &["push", "-q", "-f", "origin", "v1"]);
    assert!(fixture.unpushed().is_empty(), "the remote has v1 now");
}

#[test]
fn a_pointer_only_a_merge_records_is_reported_unpushed() {
    let _guard = setup_submodule_test();
    let fixture = fixture();
    let child = fixture.child();
    let shared = |file: &str| {
        let commit = commit_in(&child, file, "shared\n");
        run_git(
            &child,
            &["push", "-q", "origin", &format!("HEAD:refs/heads/{file}")],
        );
        commit
    };
    run_git(&fixture.parent, &["checkout", "-q", "-b", "side"]);
    shared("side.txt");
    commit_all(&fixture.parent, "side moves child");
    run_git(&fixture.parent, &["checkout", "-q", "-"]);
    run_git(&child, &["checkout", "-q", "HEAD~1"]);
    shared("main.txt");
    commit_all(&fixture.parent, "main moves child");
    run_git(&child, &["fetch", "-q", "origin"]);
    // Resolve the merge to a commit no remote has, as picking a new one
    // while resolving the gitlink conflict does.
    let _ = git_command()
        .arg("-C")
        .arg(&fixture.parent)
        .args(["merge", "-q", "--no-commit", "side"])
        .output()
        .expect("run git merge");
    let local = commit_in(&child, "resolved.txt", "local\n");
    run_git(&fixture.parent, &["add", "mods/child"]);
    run_git(&fixture.parent, &["commit", "-q", "--no-edit"]);

    assert_eq!(fixture.unpushed(), vec![pointer("mods/child", &local)]);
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
    crate::git_cli::configure_submodule_test_commits(&checkout);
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

fn record(
    fixture: &Fixture,
    identity: Option<&CommitIdentity>,
    hooks: GitHooks,
) -> gitcomet_core::services::Result<gitcomet_core::services::CommitOperationOutcome> {
    fixture.open_parent().record_submodule_commit(
        Path::new("mods/child"),
        "Update mods/child",
        identity,
        hooks,
    )
}

#[test]
fn recording_a_submodule_commit_leaves_other_staged_files_staged() {
    let _guard = setup_submodule_test();
    let fixture = fixture();
    let moved = commit_in(&fixture.child(), "a.txt", "a\n");
    fs::write(fixture.parent.join("parent.txt"), "staged\n").expect("write file");
    run_git(&fixture.parent, &["add", "parent.txt"]);
    let identity = CommitIdentity {
        name: "Parent Owner".into(),
        email: "owner@example.com".into(),
    };

    let outcome = record(&fixture, Some(&identity), GitHooks::Run).expect("record");

    assert_eq!(outcome.post_head, Some(fixture.head()));
    assert_ne!(outcome.pre_head, outcome.post_head);
    assert_eq!(
        git_stdout(&fixture.parent, &["rev-parse", "HEAD:mods/child"]),
        moved
    );
    assert_eq!(
        git_stdout(&fixture.parent, &["log", "-1", "--format=%an <%ae>|%s"]),
        "Parent Owner <owner@example.com>|Update mods/child"
    );
    assert_eq!(
        git_stdout(&fixture.parent, &["diff", "--cached", "--name-only"]),
        "parent.txt",
        "the other staged change is neither committed nor unstaged"
    );
}

#[test]
fn recording_a_submodule_commit_runs_the_hooks_unless_skipped() {
    let _guard = setup_submodule_test();
    let fixture = fixture();
    commit_in(&fixture.child(), "a.txt", "a\n");
    let hooks = fixture.root.join("hooks");
    write_failing_hook(&hooks, "pre-commit");
    run_git(
        &fixture.parent,
        &[
            "config",
            "core.hooksPath",
            hooks.to_str().expect("utf-8 path"),
        ],
    );
    let before = fixture.head();

    let refused = record(&fixture, None, GitHooks::Run).expect_err("the hook refuses");
    assert!(
        refused.to_string().contains("pre-commit refused"),
        "{refused}"
    );
    assert_eq!(fixture.head(), before);

    record(&fixture, None, GitHooks::Skip).expect("skipped hooks");
    assert_ne!(fixture.head(), before);
}

#[test]
fn re_recording_amends_only_while_head_is_the_recording_commit() {
    let _guard = setup_submodule_test();
    let fixture = fixture();
    commit_in(&fixture.child(), "a.txt", "a\n");
    let recorded = record(&fixture, None, GitHooks::Run)
        .expect("record")
        .post_head
        .expect("a commit");
    run_git(
        &fixture.child(),
        &[
            "-c",
            "commit.gpgsign=false",
            "commit",
            "-q",
            "--amend",
            "-m",
            "rebased",
        ],
    );
    let rebased = git_stdout(&fixture.child(), &["rev-parse", "HEAD"]);
    let parent = fixture.open_parent();

    let amended = parent
        .amend_submodule_record(Path::new("mods/child"), &recorded, None, GitHooks::Run)
        .expect("amend");

    assert_eq!(amended.pre_head, Some(recorded));
    assert_eq!(
        git_stdout(&fixture.parent, &["rev-parse", "HEAD:mods/child"]),
        rebased
    );
    assert_eq!(
        git_stdout(&fixture.parent, &["log", "-1", "--format=%s"]),
        "Update mods/child"
    );
    assert_eq!(
        git_stdout(&fixture.parent, &["rev-list", "--count", "HEAD"]),
        "3",
        "the recording commit was replaced, not added to"
    );

    commit_in(&fixture.parent, "later.txt", "later\n");
    let later = fixture.head();
    let refused = parent
        .amend_submodule_record(
            Path::new("mods/child"),
            &amended.post_head.expect("a commit"),
            None,
            GitHooks::Run,
        )
        .expect_err("HEAD moved");
    assert!(refused.to_string().contains("mods/child"), "{refused}");
    assert_eq!(
        fixture.head(),
        later,
        "a commit made since is never rewritten"
    );
}

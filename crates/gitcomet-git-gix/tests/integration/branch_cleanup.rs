use crate::git_cli::{git_output, git_stdout, run_git, run_git_with_env};
use crate::git_flow_finish::delegate;
use gitcomet_core::branch_cleanup::{
    BranchCleanupChoice, BranchCleanupOutcome, BranchCleanupResult, BranchCleanupTarget,
    CleanupBlocker, CleanupBranch, CleanupReason, CleanupRequest, INACTIVE_AFTER, LostCommits,
    clean_up_branches, list_cleanup_branches, outcome_details,
};
use gitcomet_core::domain::*;
use gitcomet_core::error::{Error, ErrorKind, WorktreeRemovalBlocker};
use gitcomet_core::git_flow::inputs::GitFlowInputs;
use gitcomet_core::git_operation::{self, GitOperationContext, GitOperationEvent};
use gitcomet_core::services::{CancellationToken, GitBackend, GitRepository, Result};
use gitcomet_git_gix::GixBackend;
use std::fs;
use std::io::Write;
use std::path::{Path, PathBuf};
use std::sync::{Arc, mpsc};
use std::time::{Duration, SystemTime};

/// When every fixture commit was made, and so "now" for a list that has
/// nothing inactive.
const COMMITTED: u64 = 1_700_000_000;

struct Fixture {
    root: tempfile::TempDir,
    server: PathBuf,
    work: PathBuf,
}

/// A server with `main` as its default branch, and a clone of it.
fn fixture() -> Fixture {
    let root = tempfile::tempdir().unwrap();
    let path = gitcomet_core::path_utils::canonicalize_or_original(root.path().to_path_buf());
    let (server, work) = (path.join("server.git"), path.join("work"));
    fs::create_dir_all(&server).unwrap();
    fs::create_dir_all(&work).unwrap();
    run_git(&server, &["init", "-q", "--bare", "-b", "main"]);
    run_git(&work, &["init", "-q", "-b", "main"]);
    crate::git_cli::configure_test_commits(&work);
    run_git(&work, &["config", "commit.gpgsign", "false"]);
    commit(&work, "base");
    let url = server.to_string_lossy().into_owned();
    run_git(&work, &["remote", "add", "origin", &url]);
    run_git(&work, &["push", "-q", "-u", "origin", "main"]);
    run_git(&work, &["remote", "set-head", "origin", "main"]);
    Fixture { root, server, work }
}

fn commit(repo: &Path, name: &str) {
    fs::write(repo.join(name), name).unwrap();
    run_git(repo, &["add", name]);
    let date = format!("{COMMITTED} +0000");
    let dates = [
        ("GIT_AUTHOR_DATE", date.as_str()),
        ("GIT_COMMITTER_DATE", date.as_str()),
    ];
    run_git_with_env(repo, &["commit", "-qm", name], &dates);
}

/// `name` from `main` with one commit of its own, and back to `main`.
fn branch(repo: &Path, name: &str) {
    run_git(repo, &["checkout", "-qb", name, "main"]);
    commit(repo, &name.replace('/', "-"));
    run_git(repo, &["checkout", "-q", "main"]);
}

fn publish(fixture: &Fixture, name: &str) {
    run_git(&fixture.work, &["push", "-q", "-u", "origin", name]);
}

fn delete_on_server(fixture: &Fixture, name: &str) {
    let name = format!("refs/heads/{name}");
    run_git(&fixture.server, &["update-ref", "-d", &name]);
}

fn merge(repo: &Path, name: &str) {
    run_git(repo, &["merge", "-q", "--no-ff", "--no-edit", name]);
}

fn worktree(fixture: &Fixture, name: &str) -> PathBuf {
    let path = fixture.work.parent().unwrap().join(format!("tree-{name}"));
    let path_arg = path.to_string_lossy().into_owned();
    run_git(&fixture.work, &["worktree", "add", "-q", &path_arg, name]);
    path
}

fn open(repo: &Path) -> Arc<dyn GitRepository> {
    GixBackend.open(repo).unwrap()
}

fn now() -> SystemTime {
    SystemTime::UNIX_EPOCH + Duration::from_secs(COMMITTED)
}

fn list(repo: &Path) -> Vec<CleanupBranch> {
    list_cleanup_branches(open(repo).as_ref(), now(), &CancellationToken::new()).unwrap()
}

fn names(branches: &[CleanupBranch]) -> Vec<&str> {
    branches.iter().map(|branch| branch.name.as_str()).collect()
}

fn row(branches: &[CleanupBranch], name: &str) -> CleanupBranch {
    let row = branches.iter().find(|branch| branch.name == name);
    row.unwrap_or_else(|| panic!("no row for {name} in {:?}", names(branches)))
        .clone()
}

fn targets(branches: &[CleanupBranch]) -> Vec<BranchCleanupTarget> {
    branches.iter().map(CleanupBranch::target).collect()
}

fn choice(targets: &[BranchCleanupTarget]) -> BranchCleanupChoice {
    BranchCleanupChoice {
        listed_at: now(),
        targets: targets.to_vec(),
    }
}

fn clean_up(repo: &Path, targets: &[BranchCleanupTarget]) -> Vec<BranchCleanupOutcome> {
    let cancellation = CancellationToken::new();
    clean_up_branches(open(repo).as_ref(), &choice(targets), &cancellation).unwrap()
}

fn exists(repo: &Path, name: &str) -> bool {
    let name = format!("refs/heads/{name}");
    git_output(repo, &["show-ref", "--verify", "--quiet", &name])
        .status
        .success()
}

fn problem(outcome: &BranchCleanupOutcome) -> &str {
    match &outcome.result {
        BranchCleanupResult::Kept(reason) => reason,
        other => panic!("{} did not stay: {other:?}", outcome.name),
    }
}

#[test]
fn merged_branches_are_listed_and_unmerged_ones_are_not() {
    let fixture = fixture();
    let work = &fixture.work;
    branch(work, "merged");
    merge(work, "merged");
    run_git(work, &["branch", "at-main"]);
    branch(work, "open");

    let rows = list(work);

    assert_eq!(names(&rows), ["at-main", "merged"]);
    for row in &rows {
        assert_eq!(row.reason, CleanupReason::MergedInto("main".into()));
        assert_eq!(row.lost_commits, LostCommits::Counted(0));
        assert_eq!(row.worktree, None);
    }
    assert_eq!(rows[1].committed_at, Some(COMMITTED as i64));
}

#[test]
fn a_squash_merged_branch_is_listed_with_its_commits() {
    let fixture = fixture();
    let work = &fixture.work;
    branch(work, "squashed");
    publish(&fixture, "squashed");
    run_git(work, &["merge", "-q", "--squash", "squashed"]);
    run_git(work, &["commit", "-qm", "squashed"]);
    delete_on_server(&fixture, "squashed");
    open(work).fetch_all(true).unwrap();

    let row = row(&list(work), "squashed");

    assert_eq!(row.reason, CleanupReason::RemoteDeleted);
    assert_eq!(row.lost_commits, LostCommits::Counted(1));
}

#[test]
fn a_deleted_remote_branch_is_known_before_and_after_fetch_all_unlinks_it() {
    let fixture = fixture();
    let work = &fixture.work;
    for name in ["topic", "stays"] {
        branch(work, name);
        publish(&fixture, name);
    }
    delete_on_server(&fixture, "topic");
    assert!(list(work).is_empty(), "no fetch has told of it yet");

    run_git(work, &["fetch", "-q", "--prune"]);
    let rows = list(work);
    assert_eq!(names(&rows), ["topic"]);
    assert_eq!(rows[0].reason, CleanupReason::UpstreamMissing);
    assert!(!rows[0].can_delete());

    open(work).fetch_all(true).unwrap();
    let upstream = git_output(work, &["config", "branch.topic.merge"]);
    assert!(!upstream.status.success(), "Fetch All unlinks the upstream");
    let rows = list(work);
    assert_eq!(names(&rows), ["topic"]);
    assert_eq!(rows[0].reason, CleanupReason::RemoteDeleted);
}

/// The record says what was true at the fetch; a push or a new upstream made
/// outside GitComet since then must end it.
#[test]
fn an_upstream_that_came_back_ends_the_record_of_its_deletion() {
    let fixture = fixture();
    let work = &fixture.work;
    for name in ["pushed", "relinked", "still-gone"] {
        branch(work, name);
        publish(&fixture, name);
        delete_on_server(&fixture, name);
    }
    open(work).fetch_all(true).unwrap();
    assert_eq!(names(&list(work)), ["pushed", "relinked", "still-gone"]);

    run_git(work, &["push", "-q", "origin", "pushed"]);
    run_git(work, &["branch", "-q", "-u", "origin/main", "relinked"]);

    assert_eq!(names(&list(work)), ["still-gone"]);
}

#[test]
fn setting_or_unsetting_an_upstream_here_clears_the_record() {
    let fixture = fixture();
    let work = &fixture.work;
    for name in ["set", "unset"] {
        branch(work, name);
        publish(&fixture, name);
        delete_on_server(&fixture, name);
    }
    let opened = open(work);
    opened.fetch_all(true).unwrap();
    let upstream = gitcomet_core::domain::Upstream {
        remote: "origin".into(),
        branch: "main".into(),
    };
    opened
        .set_upstream_branch_with_output("set", &upstream)
        .unwrap();
    // Set outside GitComet, so the record is still there to be cleared.
    for (key, value) in [("remote", "origin"), ("merge", "refs/heads/unset")] {
        let key = format!("branch.unset.{key}");
        run_git(work, &["config", &key, value]);
    }
    opened.unset_upstream_branch_with_output("unset").unwrap();

    let config = git_stdout(work, &["config", "--local", "--list"]);
    assert!(!config.to_lowercase().contains("gitcometdeletedupstream"));
    assert!(list(work).is_empty());
}

#[test]
fn a_branch_without_a_remote_copy_to_miss_is_not_one_whose_remote_branch_was_deleted() {
    let fixture = fixture();
    let work = &fixture.work;
    for name in ["unpublished", "unmapped", "local"] {
        branch(work, name);
    }
    // An upstream chosen before the first push.
    open(work)
        .set_upstream_branch_with_output(
            "unpublished",
            &gitcomet_core::domain::Upstream {
                remote: "origin".into(),
                branch: "unpublished".into(),
            },
        )
        .unwrap();
    // A remote whose fetches keep no copy of its branches.
    let url = fixture.server.to_string_lossy().into_owned();
    run_git(work, &["config", "remote.bare.url", &url]);
    run_git(work, &["update-ref", "refs/remotes/bare/main", "main"]);
    run_git(work, &["remote", "set-head", "bare", "main"]);
    run_git(work, &["config", "branch.unmapped.remote", "bare"]);
    run_git(work, &["config", "branch.unmapped.merge", "refs/heads/x"]);
    run_git(work, &["branch", "-q", "-u", "unpublished", "local"]);

    assert!(list(work).is_empty());
}

#[test]
fn a_branch_is_inactive_only_past_the_limit() {
    let fixture = fixture();
    branch(&fixture.work, "old");
    let opened = open(&fixture.work);
    let at = |now| list_cleanup_branches(opened.as_ref(), now, &CancellationToken::new()).unwrap();

    assert!(at(now() + INACTIVE_AFTER).is_empty());
    let rows = at(now() + INACTIVE_AFTER + Duration::from_secs(1));

    assert_eq!(names(&rows), ["old"]);
    assert_eq!(rows[0].reason, CleanupReason::Inactive);
    assert_eq!(rows[0].lost_commits, LostCommits::Counted(1));
}

#[test]
fn branches_others_stand_on_are_never_listed() {
    let fixture = fixture();
    let work = &fixture.work;
    for name in ["develop", "in-main-worktree", "in-linked", "plain"] {
        run_git(work, &["branch", name]);
    }
    run_git(work, &["config", "gitflow.branch.main", "main"]);
    run_git(work, &["config", "gitflow.branch.master", "main"]);
    run_git(work, &["config", "gitflow.branch.develop", "develop"]);
    // The server's default branch under another name.
    run_git(work, &["branch", "-q", "--track", "trunk", "origin/main"]);
    run_git(work, &["checkout", "-q", "in-main-worktree"]);
    commit(work, "ahead of main");
    run_git(work, &["branch", "on-top"]);
    let linked = worktree(&fixture, "in-linked");

    let rows = list(&linked);
    assert_eq!(names(&rows), ["on-top", "plain"]);
    let merged = CleanupReason::MergedInto("in-main-worktree".into());
    assert_eq!(row(&rows, "on-top").reason, merged);
    let rows = list(work);
    assert_eq!(names(&rows), ["in-linked", "on-top", "plain"]);
    assert_eq!(row(&rows, "in-linked").worktree.unwrap().path, linked);
}

#[test]
fn a_branch_in_a_paused_rebase_here_is_not_listed() {
    let fixture = fixture();
    let work = &fixture.work;
    branch(work, "topic");
    publish(&fixture, "topic");
    delete_on_server(&fixture, "topic");
    run_git(work, &["fetch", "-q", "--prune"]);
    assert_eq!(names(&list(work)), ["topic"]);

    run_git(work, &["checkout", "-q", "topic"]);
    let paused = git_output(work, &["rebase", "--exec", "false", "main"]);
    assert!(!paused.status.success());

    assert!(list(work).is_empty());
}

#[test]
fn a_repository_without_a_remote_or_a_branch_checked_out_still_lists() {
    let dir = tempfile::tempdir().unwrap();
    let repo = dir.path();
    run_git(repo, &["init", "-q", "-b", "main"]);
    crate::git_cli::configure_test_commits(repo);
    assert!(list(repo).is_empty(), "no commit yet");

    commit(repo, "base");
    run_git(repo, &["branch", "topic"]);
    assert_eq!(names(&list(repo)), ["topic"]);

    // Nothing is left to be merged into.
    run_git(repo, &["checkout", "-q", "--detach"]);
    assert!(list(repo).is_empty());
}

#[test]
fn only_commits_nothing_else_keeps_are_lost() {
    let fixture = fixture();
    let work = &fixture.work;
    for name in ["tagged", "held", "contained", "pushed", "alone"] {
        branch(work, name);
        publish(&fixture, name);
        if name != "pushed" {
            delete_on_server(&fixture, name);
        }
    }
    run_git(work, &["fetch", "-q", "--prune"]);
    run_git(work, &["tag", "-am", "v1", "v1", "tagged"]);
    run_git(work, &["branch", "open", "contained"]);
    run_git(work, &["branch", "stacked", "pushed"]);
    run_git(work, &["config", "branch.stacked.remote", "origin"]);
    run_git(work, &["config", "branch.stacked.merge", "refs/heads/gone"]);
    // Only the server keeps what `stacked` has.
    run_git(work, &["branch", "-qD", "pushed"]);
    let detached = fixture.root.path().join("detached");
    let detached = detached.to_string_lossy().into_owned();
    run_git(
        work,
        &["worktree", "add", "-q", "--detach", &detached, "held"],
    );

    let rows = list(work);

    let lost = |name: &str| row(&rows, name).lost_commits;
    for kept in ["tagged", "contained"] {
        assert_eq!(lost(kept), LostCommits::Counted(0), "{kept}");
    }
    for unprotected in ["alone", "held", "stacked"] {
        assert_eq!(lost(unprotected), LostCommits::Counted(1), "{unprotected}");
    }
}

#[test]
fn listed_branches_that_share_commits_each_count_them() {
    let fixture = fixture();
    let work = &fixture.work;
    branch(work, "first");
    run_git(work, &["checkout", "-qb", "second", "first"]);
    commit(work, "more");
    run_git(work, &["checkout", "-q", "main"]);
    for name in ["first", "second"] {
        publish(&fixture, name);
        delete_on_server(&fixture, name);
    }
    open(work).fetch_all(true).unwrap();

    let rows = list(work);
    assert_eq!(row(&rows, "first").lost_commits, LostCommits::Counted(1));
    assert_eq!(row(&rows, "second").lost_commits, LostCommits::Counted(2));

    let outcomes = clean_up(work, &targets(&rows));
    assert!(
        outcomes.iter().all(|outcome| !outcome.deleted()),
        "{outcomes:?}"
    );
    assert!(exists(work, "first") && exists(work, "second"));
}

#[test]
fn commits_past_the_counting_limit_are_unknown_not_none() {
    let fixture = fixture();
    let work = &fixture.work;
    let mut import = crate::git_cli::git_cmd(work)
        .args(["fast-import", "--quiet"])
        .stdin(std::process::Stdio::piped())
        .spawn()
        .unwrap();
    let mut commits = String::new();
    for index in 0..100_001 {
        commits.push_str(&format!(
            "commit refs/heads/huge\ncommitter T <t@example.com> {COMMITTED} +0000\ndata 0\n"
        ));
        if index == 0 {
            commits.push_str("from refs/heads/main^0\n");
        }
    }
    let mut stdin = import.stdin.take().unwrap();
    stdin.write_all(commits.as_bytes()).unwrap();
    drop(stdin);
    assert!(import.wait().unwrap().success());
    run_git(work, &["config", "branch.huge.remote", "origin"]);
    run_git(work, &["config", "branch.huge.merge", "refs/heads/huge"]);

    assert_eq!(row(&list(work), "huge").lost_commits, LostCommits::Unknown);
}

#[test]
fn a_chosen_branch_goes_with_its_worktree_and_settings() {
    let fixture = fixture();
    let work = &fixture.work;
    for name in ["plain", "in-tree"] {
        run_git(work, &["branch", name]);
        let key = format!("branch.{name}.description");
        run_git(work, &["config", &key, "text"]);
        let key = format!("gitflow.branch.{name}.base");
        run_git(work, &["config", &key, "main"]);
    }
    let tree = worktree(&fixture, "in-tree");
    let rows = list(work);
    assert_eq!(names(&rows), ["in-tree", "plain"]);

    let outcomes = clean_up(work, &targets(&rows));

    let tip = git_stdout(work, &["rev-parse", "main"]);
    for (outcome, removed) in outcomes.iter().zip([Some(tree.clone()), None]) {
        assert_eq!(outcome.result, BranchCleanupResult::Deleted);
        assert_eq!(outcome.removed_worktree, removed);
        assert_eq!(outcome.tip.as_ref(), tip);
        assert!(!exists(work, &outcome.name));
    }
    assert!(!tree.exists());
    let config = git_stdout(work, &["config", "--local", "--list"]);
    assert!(!config.contains("plain"), "{config}");
    assert!(!config.contains("in-tree"), "{config}");
}

#[test]
fn a_branch_that_changed_after_the_list_was_read_stays() {
    let fixture = fixture();
    let work = &fixture.work;
    for name in ["moved", "loses-more", "checked-out", "merged-again", "same"] {
        run_git(work, &["branch", name]);
    }
    let merged_again = worktree(&fixture, "merged-again");
    run_git(work, &["checkout", "-q", "loses-more"]);
    commit(work, "only-here");
    run_git(work, &["checkout", "-q", "main"]);
    run_git(work, &["branch", "keeps-it", "loses-more"]);
    publish(&fixture, "loses-more");
    delete_on_server(&fixture, "loses-more");
    open(work).fetch_all(true).unwrap();
    let rows = list(work);
    assert_eq!(
        row(&rows, "loses-more").lost_commits,
        LostCommits::Counted(0)
    );

    let tree = worktree(&fixture, "moved");
    commit(&tree, "later");
    run_git(&tree, &["checkout", "-q", "--detach"]);
    run_git(work, &["branch", "-qD", "keeps-it"]);
    worktree(&fixture, "checked-out");
    commit(&merged_again, "more");
    merge(work, "merged-again");
    let outcomes = clean_up(work, &targets(&rows));

    for outcome in &outcomes {
        let stays = outcome.name != "same";
        assert_eq!(outcome.deleted(), !stays, "{outcome:?}");
        assert_eq!(exists(work, &outcome.name), stays, "{}", outcome.name);
        let reason = match outcome.name.as_str() {
            "same" => continue,
            "checked-out" => "another worktree has it checked out now",
            _ => "it changed since the list was read",
        };
        assert_eq!(problem(outcome), reason);
    }
    assert!(merged_again.exists());
}

/// Each state is made after the list was read, and is also what the list says.
#[test]
fn a_worktree_with_something_to_lose_keeps_its_branch() {
    type Change = fn(&Path);
    let cases: [(&str, Change, CleanupBlocker); 6] = [
        (
            "changed",
            |tree| fs::write(tree.join("base"), "mine").unwrap(),
            CleanupBlocker::Removal(WorktreeRemovalBlocker::Changes),
        ),
        (
            "untracked",
            |tree| fs::write(tree.join("new"), "mine").unwrap(),
            CleanupBlocker::Removal(WorktreeRemovalBlocker::Changes),
        ),
        (
            "locked",
            |tree| run_git(tree, &["worktree", "lock", "."]),
            CleanupBlocker::Locked,
        ),
        (
            "missing",
            |tree| fs::rename(tree, tree.with_extension("away")).unwrap(),
            CleanupBlocker::Missing,
        ),
        (
            "bisecting",
            |tree| run_git(tree, &["bisect", "start"]),
            CleanupBlocker::Operation,
        ),
        (
            // Git would remove it: no file has changed.
            "merging",
            |tree| {
                let ours = ["-q", "--no-commit", "--no-ff", "-s", "ours", "other"];
                run_git(tree, &[&["merge"], &ours[..]].concat());
            },
            CleanupBlocker::Operation,
        ),
    ];
    let fixture = fixture();
    let work = &fixture.work;
    branch(work, "other");
    let trees: Vec<PathBuf> = cases
        .iter()
        .map(|(name, ..)| {
            run_git(work, &["branch", name]);
            worktree(&fixture, name)
        })
        .collect();
    let before = list(work);
    assert!(before.iter().all(|row| row.blocked().is_none()));

    for ((_, change, _), tree) in cases.iter().zip(&trees) {
        change(tree);
    }

    let outcomes = clean_up(work, &targets(&before));
    let after = list(work);
    for (name, _, blocker) in &cases {
        let outcome = outcomes.iter().find(|outcome| outcome.name == *name);
        let outcome = outcome.unwrap();
        assert!(exists(work, name), "{name}");
        assert_eq!(outcome.removed_worktree, None, "{name}");
        assert_ne!(problem(outcome), "", "{name}");
        assert_eq!(row(&after, name).blocked(), Some(*blocker), "{name}");
    }
    for ((name, ..), tree) in cases.iter().zip(&trees) {
        assert_eq!(tree.exists(), *name != "missing", "{name}");
    }
}

#[test]
fn a_branch_in_two_worktrees_stays_with_both() {
    let fixture = fixture();
    let work = &fixture.work;
    run_git(work, &["branch", "topic"]);
    let first = worktree(&fixture, "topic");
    let second = first.with_extension("second");
    let path = second.to_string_lossy().into_owned();
    run_git(work, &["worktree", "add", "-q", "-f", &path, "topic"]);

    let rows = list(work);
    assert_eq!(rows[0].blocked(), Some(CleanupBlocker::SeveralWorktrees));
    let outcomes = clean_up(work, &targets(&rows));

    assert!(!outcomes[0].deleted());
    assert!(first.exists() && second.exists());
}

#[test]
fn a_worktree_with_a_loaded_submodule_keeps_its_branch() {
    let fixture = fixture();
    let work = &fixture.work;
    let url = fixture.server.to_string_lossy().into_owned();
    let allow = "protocol.file.allow=always";
    run_git(work, &["-c", allow, "submodule", "add", "-q", &url, "sub"]);
    run_git(work, &["commit", "-qm", "submodule"]);
    for name in ["loaded", "not-loaded"] {
        run_git(work, &["branch", name]);
        worktree(&fixture, name);
    }
    let tree = work.parent().unwrap().join("tree-loaded");
    run_git(&tree, &["-c", allow, "submodule", "update", "-q", "--init"]);

    let rows = list(work);

    assert_eq!(
        row(&rows, "loaded").blocked(),
        Some(CleanupBlocker::Removal(WorktreeRemovalBlocker::Submodules))
    );
    assert_eq!(row(&rows, "not-loaded").blocked(), None);
    let outcomes = clean_up(work, &targets(&rows));
    assert!(tree.join("sub/base").exists());
    let deleted: Vec<bool> = outcomes.iter().map(|outcome| outcome.deleted()).collect();
    assert_eq!(deleted, [false, true], "{outcomes:?}");
}

#[test]
fn a_worktree_that_moved_on_to_another_branch_stays() {
    let fixture = fixture();
    let work = &fixture.work;
    run_git(work, &["branch", "topic"]);
    let tree = worktree(&fixture, "topic");
    let rows = list(work);
    run_git(&tree, &["checkout", "-qb", "next"]);

    let outcomes = clean_up(work, &targets(&rows));

    assert_eq!(
        problem(&outcomes[0]),
        format!(
            "its worktree at {} no longer has it checked out",
            tree.display()
        )
    );
    assert!(tree.exists());
    assert!(exists(work, "topic"));
}

#[test]
fn a_cancelled_clean_up_changes_nothing_more() {
    let fixture = fixture();
    let work = &fixture.work;
    run_git(work, &["branch", "topic"]);
    let rows = list(work);
    let cancelled = CancellationToken::new();
    cancelled.cancel();

    let result = clean_up_branches(open(work).as_ref(), &choice(&targets(&rows)), &cancelled);

    assert!(result.is_err());
    assert!(exists(work, "topic"));
}

/// Runs `after_removal` once a worktree was removed, as a user or another
/// program can meanwhile.
struct Interrupted<'a> {
    inner: Arc<dyn GitRepository>,
    settings_fail: bool,
    after_removal: Box<dyn Fn() + Send + Sync + 'a>,
}

impl GitRepository for Interrupted<'_> {
    fn spec(&self) -> &RepoSpec {
        self.inner.spec()
    }

    fn remove_cleanup_worktree(
        &self,
        target: &BranchCleanupTarget,
        excluded: &[String],
    ) -> Result<()> {
        let removed = self.inner.remove_cleanup_worktree(target, excluded);
        (self.after_removal)();
        removed
    }

    fn delete_branch_at(
        &self,
        name: &str,
        tip: &CommitId,
        excluded: &[String],
    ) -> Result<Result<()>> {
        let settings = self.inner.delete_branch_at(name, tip, excluded)?;
        Ok(if self.settings_fail {
            Err(Error::new(ErrorKind::Backend("the disk is full".into())))
        } else {
            settings
        })
    }

    gitcomet_core::unimplemented_repository_methods!(
        log_head_page,
        commit_details,
        reflog_head,
        list_remote_branches,
        status,
        diff_unified,
        create_branch,
        delete_branch,
        checkout_branch,
        checkout_commit,
        stash_create,
        stash_list,
        stash_apply,
        stash_drop,
        stage,
        unstage,
        commit_with_outcome,
        fetch_all,
        pull,
        push_with_output,
        discard_worktree_changes_with_submodules
    );
    delegate! {
        current_branch(&self, cancellation: &CancellationToken) -> Result<String>;
        list_branches(&self, cancellation: &CancellationToken) -> Result<Vec<Branch>>;
        list_remotes(&self, cancellation: &CancellationToken) -> Result<Vec<Remote>>;
        list_worktrees(&self, cancellation: &CancellationToken) -> Result<Vec<Worktree>>;
        git_flow_inputs(&self, cancellation: &CancellationToken) -> Result<GitFlowInputs>;
        cleanup_candidates(&self, request: &CleanupRequest, cancellation: &CancellationToken) -> Result<Vec<CleanupBranch>>;
        branch_worktree(&self, name: &str) -> Result<Option<PathBuf>>;
        check_cleanup_worktree(&self, branch: &str, tip: &CommitId, path: &Path, cancellation: &CancellationToken) -> Result<Option<CleanupBlocker>>;
        open_worktree(&self, path: &Path) -> Result<Arc<dyn GitRepository>>;
        common_dir(&self) -> Option<PathBuf>;
    }
}

/// Two merged branches, each in a worktree of its own, cleaned up while
/// `after_removal` runs after each removal.
fn clean_up_interrupted(
    fixture: &Fixture,
    cancellation: &CancellationToken,
    after_removal: impl Fn() + Send + Sync,
) -> Vec<BranchCleanupOutcome> {
    let rows = targets(&list(&fixture.work));
    let repo = Interrupted {
        inner: open(&fixture.work),
        settings_fail: false,
        after_removal: Box::new(after_removal),
    };
    clean_up_branches(&repo, &choice(&rows), cancellation).unwrap()
}

fn two_worktrees(fixture: &Fixture) -> [PathBuf; 2] {
    ["one", "two"].map(|name| {
        run_git(&fixture.work, &["branch", name]);
        worktree(fixture, name)
    })
}

#[test]
fn a_clean_up_reports_the_branch_it_is_at_and_no_command_output() {
    let fixture = fixture();
    two_worktrees(&fixture);
    let rows = targets(&list(&fixture.work));
    let (sender, events) = mpsc::channel();
    let operation = GitOperationContext::new("Clean up branches", move |_, event| {
        let _ = sender.send(event);
    });
    {
        let _scope = git_operation::attach(&operation);
        clean_up(&fixture.work, &rows);
    }

    let (mut phases, mut output) = (Vec::new(), String::new());
    for event in events.try_iter() {
        match event {
            GitOperationEvent::Progress(meter) => {
                phases.push((meter.title.to_string(), meter.percent));
            }
            GitOperationEvent::Output { chunks } => {
                output.extend(chunks.into_iter().map(|chunk| chunk.text));
            }
            _ => {}
        }
    }
    assert_eq!(
        phases,
        [
            ("Deleting one".into(), Some(0)),
            ("Deleting two".into(), Some(50))
        ]
    );
    assert_eq!(output, "");
}

#[test]
fn stopping_a_clean_up_finishes_the_branch_it_is_at_and_keeps_the_rest() {
    let fixture = fixture();
    let [first, second] = two_worktrees(&fixture);
    let cancellation = CancellationToken::new();

    let outcomes = clean_up_interrupted(&fixture, &cancellation, || cancellation.cancel());

    assert_eq!(outcomes[0].result, BranchCleanupResult::Deleted);
    assert!(!first.exists() && !exists(&fixture.work, "one"));
    assert_eq!(problem(&outcomes[1]), "cancelled");
    assert!(second.exists() && exists(&fixture.work, "two"));
}

#[test]
fn work_that_starts_in_a_worktree_during_the_clean_up_is_kept() {
    let fixture = fixture();
    let [_, second] = two_worktrees(&fixture);
    let new_file = second.join("new-work");

    let outcomes = clean_up_interrupted(&fixture, &CancellationToken::new(), || {
        fs::write(&new_file, "mine").unwrap();
    });

    assert_eq!(outcomes[0].result, BranchCleanupResult::Deleted);
    assert!(problem(&outcomes[1]).contains("has changes or untracked files"));
    assert!(new_file.exists() && exists(&fixture.work, "two"));
}

#[test]
fn a_branch_that_moves_once_its_worktree_is_gone_stays_without_it() {
    let fixture = fixture();
    let work = &fixture.work;
    run_git(work, &["branch", "topic"]);
    let tree = worktree(&fixture, "topic");
    branch(work, "newer");

    let outcomes = clean_up_interrupted(&fixture, &CancellationToken::new(), || {
        run_git(work, &["branch", "-f", "topic", "newer"]);
    });

    assert!(!tree.exists());
    assert_eq!(
        outcomes[0].problem().unwrap(),
        "Kept topic without its worktree: it changed since the list was read"
    );
    assert!(exists(work, "topic"));
}

#[cfg(unix)]
fn set_mode(path: &Path, mode: u32) {
    use std::os::unix::fs::PermissionsExt as _;
    fs::set_permissions(path, fs::Permissions::from_mode(mode)).unwrap();
}

/// Whether the folder now takes no new files. Root writes regardless.
#[cfg(unix)]
fn lock_folder(path: &Path) -> bool {
    set_mode(path, 0o555);
    fs::write(path.join("probe"), "").is_err()
}

/// Git deletes what it can, forgets the worktree and only then fails.
#[cfg(unix)]
#[test]
fn a_worktree_that_is_removed_in_part_is_reported_as_such() {
    let fixture = fixture();
    let work = &fixture.work;
    fs::create_dir(work.join("stuck")).unwrap();
    commit(work, "stuck/file");
    run_git(work, &["branch", "topic"]);
    let tree = worktree(&fixture, "topic");
    let rows = list(work);
    if !lock_folder(&tree.join("stuck")) {
        return;
    }

    let outcomes = clean_up(work, &targets(&rows));
    set_mode(&tree.join("stuck"), 0o755);

    let expected = format!(
        "only part of its worktree at {} could be removed: ",
        tree.display()
    );
    assert!(problem(&outcomes[0]).starts_with(&expected), "{outcomes:?}");
    assert!(tree.join("stuck/file").exists());
    assert!(open(work).branch_worktree("topic").unwrap().is_none());
    assert!(exists(work, "topic"));
}

/// The commit in the message may be the last record of the branch.
#[test]
fn a_deleted_branch_whose_settings_are_left_names_its_commit() {
    let fixture = fixture();
    run_git(&fixture.work, &["branch", "topic"]);
    let targets = targets(&list(&fixture.work));
    let repo = Interrupted {
        inner: open(&fixture.work),
        settings_fail: true,
        after_removal: Box::new(|| {}),
    };

    let outcomes = clean_up_branches(&repo, &choice(&targets), &CancellationToken::new()).unwrap();

    assert!(!exists(&fixture.work, "topic"));
    let left = BranchCleanupResult::SettingsLeft("the disk is full".into());
    assert_eq!(outcomes[0].result, left);
    assert!(outcome_details(&outcomes).contains(targets[0].tip.as_ref()));
}

#[cfg(unix)]
#[test]
fn a_deleted_branch_whose_settings_cannot_be_written_is_not_called_kept() {
    let fixture = fixture();
    let work = &fixture.work;
    run_git(work, &["branch", "topic"]);
    run_git(work, &["config", "branch.topic.description", "old branch"]);
    let row = row(&list(work), "topic");
    // Git follows the link, so the lock file goes where nothing can be made.
    let elsewhere = work.parent().unwrap().join("config");
    fs::create_dir(&elsewhere).unwrap();
    fs::rename(work.join(".git/config"), elsewhere.join("config")).unwrap();
    std::os::unix::fs::symlink(elsewhere.join("config"), work.join(".git/config")).unwrap();
    if !lock_folder(&elsewhere) {
        return;
    }

    let outcomes = clean_up(work, &[row.target()]);
    set_mode(&elsewhere, 0o755);

    assert!(!exists(work, "topic"));
    let BranchCleanupResult::SettingsLeft(reason) = &outcomes[0].result else {
        panic!("{outcomes:?}");
    };
    assert!(reason.contains("local config"), "{reason}");
    assert!(outcome_details(&outcomes).contains(row.tip.as_ref()));
}

/// A tag of the same name must not be taken for the branch.
#[test]
fn a_branch_that_shares_its_name_with_a_tag_goes_and_the_tag_stays() {
    let fixture = fixture();
    let work = &fixture.work;
    run_git(work, &["branch", "topic"]);
    run_git(work, &["tag", "topic", "main"]);

    let outcomes = clean_up(work, &targets(&list(work)));

    assert!(outcomes[0].deleted(), "{outcomes:?}");
    assert!(!exists(work, "topic"));
    run_git(work, &["rev-parse", "--verify", "-q", "refs/tags/topic"]);
}

fn published_then_pruned(f: &Fixture, name: &str) {
    publish(f, name);
    delete_on_server(f, name);
    open(&f.work).fetch_all(true).unwrap();
}

mod retention;
mod settings;

mod upstream;

mod worktree;

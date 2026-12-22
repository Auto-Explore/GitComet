use crate::git_cli::{git_output, git_stdout, run_git, run_git_with_env};
use gitcomet_core::branch_cleanup::{
    BranchCleanupChoice, BranchCleanupOutcome, BranchCleanupResult, BranchCleanupTarget,
    CleanupBlocker, CleanupBranch, CleanupReason, INACTIVE_AFTER, LostCommits, clean_up_branches,
    list_cleanup_branches,
};
use gitcomet_core::error::WorktreeRemovalBlocker;
use gitcomet_core::services::{CancellationToken, GitBackend, GitRepository};
use gitcomet_git_gix::GixBackend;
use std::fs;
use std::io::Write;
use std::path::{Path, PathBuf};
use std::sync::Arc;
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
    run_git(work, &["fetch", "-q", "--prune"]);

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
    assert_eq!(names(&list(work)), ["topic"]);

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
    for kept in ["tagged", "held", "contained", "stacked"] {
        assert_eq!(lost(kept), LostCommits::Counted(0), "{kept}");
    }
    assert_eq!(lost("alone"), LostCommits::Counted(1));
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
    run_git(work, &["fetch", "-q", "--prune"]);

    let rows = list(work);
    assert_eq!(row(&rows, "first").lost_commits, LostCommits::Counted(1));
    assert_eq!(row(&rows, "second").lost_commits, LostCommits::Counted(2));

    // Neither needs the other to stay, since both rows said so.
    let outcomes = clean_up(work, &targets(&rows));
    assert!(
        outcomes.iter().all(|outcome| outcome.deleted()),
        "{outcomes:?}"
    );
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
    run_git(work, &["fetch", "-q", "--prune"]);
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
        "another worktree has it checked out now"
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

use super::{
    GitBackend, GixBackend, configure_repo_with_user, git_remote_url, init_work_repo_with_remote,
    ref_exists, run_git, run_git_capture,
};
use gitcomet_core::services::{CancellationToken, GitRepository};
use gitcomet_core::workspace_sync::{
    BranchSyncResult, BranchSyncStatus, RepositorySyncPreview, SyncFetchMode,
};
use std::fs;
use std::path::{Path, PathBuf};

struct Fixture {
    dir: tempfile::TempDir,
    remote: PathBuf,
    work: PathBuf,
    writer: PathBuf,
}

impl Fixture {
    fn new() -> Self {
        let dir = tempfile::tempdir().unwrap();
        let (remote, work) = init_work_repo_with_remote(dir.path(), "origin");
        let writer = dir.path().join("writer");
        run_git(
            dir.path(),
            &["clone", "-q", &git_remote_url(&remote), "writer"],
        );
        configure_repo_with_user(&writer);
        Self {
            dir,
            remote,
            work,
            writer,
        }
    }

    fn advance(&self) {
        fs::write(self.writer.join("incoming"), "new\n").unwrap();
        run_git(&self.writer, &["add", "incoming"]);
        run_git(&self.writer, &["commit", "-qm", "incoming"]);
        run_git(&self.writer, &["push", "-q", "origin", "main"]);
    }

    fn repo(&self) -> std::sync::Arc<dyn GitRepository> {
        GixBackend.open(&self.work).unwrap()
    }

    fn preview(&self) -> RepositorySyncPreview {
        self.repo()
            .preview_branch_sync(SyncFetchMode::Interactive, &CancellationToken::new())
            .unwrap()
    }

    fn apply(&self, preview: &RepositorySyncPreview, name: &str) -> BranchSyncResult {
        let plan = preview
            .branches
            .iter()
            .find(|branch| branch.name == name)
            .unwrap();
        self.repo()
            .apply_branch_sync(&preview.common_dir, plan)
            .unwrap()
    }
}

fn tip(path: &Path, branch: &str) -> String {
    run_git_capture(path, &["rev-parse", branch])
        .trim()
        .to_owned()
}

fn status<'a>(preview: &'a RepositorySyncPreview, name: &str) -> &'a BranchSyncStatus {
    &preview
        .branches
        .iter()
        .find(|b| b.name == name)
        .unwrap()
        .status
}

#[test]
fn preview_verifies_unchanged_tracking_refs_and_does_not_move_local_branches() {
    let f = Fixture::new();
    let before = tip(&f.work, "main");
    run_git(&f.work, &["branch", "--track", "another", "origin/main"]);
    run_git(&f.work, &["branch", "private"]);
    f.advance();
    run_git(&f.work, &["fetch", "origin"]);
    let p = f.preview();
    assert_eq!(p.branches.len(), 3);
    for name in ["main", "another"] {
        let BranchSyncStatus::Ready(target) = status(&p, name) else {
            panic!("{p:?}")
        };
        assert_eq!(target.incoming, 1);
        assert_eq!(target.commit.as_ref(), tip(&f.remote, "main"));
        assert!(!target.set_upstream);
        assert_eq!(tip(&f.work, name), before);
    }
    assert!(matches!(
        status(&p, "private"),
        BranchSyncStatus::Skipped(_)
    ));
    assert!(!f.work.join("incoming").exists());
}

#[test]
fn preview_ignores_stale_deleted_upstream_even_without_pruning() {
    let f = Fixture::new();
    f.advance();
    run_git(&f.work, &["fetch", "origin"]);
    run_git(&f.remote, &["update-ref", "-d", "refs/heads/main"]);
    let p = f.preview();
    assert!(matches!(status(&p, "main"), BranchSyncStatus::Skipped(_)));
    assert!(ref_exists(&f.work, "refs/remotes/origin/main"));
    assert_eq!(
        run_git_capture(&f.work, &["config", "branch.main.merge"]).trim(),
        "refs/heads/main"
    );
}

#[test]
fn preview_offers_only_unique_fresh_suggestions_and_never_configures_them() {
    let f = Fixture::new();
    run_git(&f.work, &["branch", "--unset-upstream"]);
    f.advance();
    let p = f.preview();
    assert!(matches!(status(&p, "main"), BranchSyncStatus::Ready(t) if t.set_upstream));
    assert!(
        run_git_capture(
            &f.work,
            &["for-each-ref", "--format=%(upstream)", "refs/heads/main"]
        )
        .trim()
        .is_empty()
    );
    let other = f.dir.path().join("other");
    run_git(
        &f.work,
        &["remote", "add", "other", &git_remote_url(&other)],
    );
    assert!(matches!(
        status(&f.preview(), "main"),
        BranchSyncStatus::Skipped(_)
    ));
    run_git(
        f.dir.path(),
        &["clone", "-q", "--bare", &git_remote_url(&f.remote), "other"],
    );
    assert!(matches!(
        status(&f.preview(), "main"),
        BranchSyncStatus::Skipped(_)
    ));
}

#[test]
fn linked_checkouts_resolve_relative_remote_urls_from_their_own_folder() {
    let f = Fixture::new();
    let parent = f.dir.path().join("elsewhere");
    fs::create_dir(&parent).unwrap();
    let linked = parent.join("linked");
    run_git(
        &parent,
        &[
            "clone",
            "-q",
            "--bare",
            &git_remote_url(&f.remote),
            "remote.git",
        ],
    );
    run_git(
        &f.work,
        &[
            "worktree",
            "add",
            "-b",
            "feature",
            "--track",
            linked.to_str().unwrap(),
            "origin/main",
        ],
    );
    run_git(&f.work, &["remote", "set-url", "origin", "../remote.git"]);
    assert!(matches!(
        status(&f.preview(), "feature"),
        BranchSyncStatus::Skipped(_)
    ));
    f.advance();
    let preview = f.preview();
    assert!(matches!(
        status(&preview, "feature"),
        BranchSyncStatus::Skipped(_)
    ));
    assert!(matches!(
        status(&preview, "main"),
        BranchSyncStatus::Ready(_)
    ));
    assert_eq!(f.apply(&preview, "main"), BranchSyncResult::Updated);
    assert!(!linked.join("incoming").exists());
}

#[test]
fn a_new_graft_stops_an_inactive_branch_update() {
    let f = Fixture::new();
    run_git(&f.work, &["branch", "--track", "release", "origin/main"]);
    let old = tip(&f.work, "release");
    f.advance();
    let preview = f.preview();
    let grafts = f.work.join(".git/info/grafts");
    fs::create_dir_all(grafts.parent().unwrap()).unwrap();
    fs::write(&grafts, format!("{old}\n")).unwrap();
    assert!(
        matches!(f.apply(&preview,"release"), BranchSyncResult::Skipped(reason) if reason.contains("history"))
    );
    assert_eq!(tip(&f.work, "release"), old);
}

#[test]
fn linked_checkout_settings_must_match_the_reviewed_upstream() {
    let f = Fixture::new();
    let linked = f.dir.path().join("linked");
    run_git(&f.work, &["config", "extensions.worktreeConfig", "true"]);
    run_git(
        &f.work,
        &[
            "worktree",
            "add",
            "-b",
            "feature",
            "--track",
            linked.to_str().unwrap(),
            "origin/main",
        ],
    );
    let before = tip(&linked, "HEAD");
    f.advance();
    let reviewed = f.preview();
    assert!(matches!(
        status(&reviewed, "feature"),
        BranchSyncStatus::Ready(_)
    ));
    run_git(
        &linked,
        &[
            "config",
            "--worktree",
            "branch.feature.merge",
            "refs/heads/another",
        ],
    );
    assert!(matches!(
        f.apply(&reviewed, "feature"),
        BranchSyncResult::Skipped(_)
    ));
    assert_eq!(tip(&linked, "HEAD"), before);
    assert!(!linked.join("incoming").exists());
    let preview = f.preview();
    assert!(matches!(
        status(&preview, "feature"),
        BranchSyncStatus::Skipped(_)
    ));
    let feature = preview
        .branches
        .iter()
        .find(|b| b.name == "feature")
        .unwrap();
    assert!(feature.upstream.is_none());
    assert!(matches!(
        status(&preview, "main"),
        BranchSyncStatus::Ready(_)
    ));
    run_git(
        &linked,
        &["config", "--worktree", "--unset", "branch.feature.merge"],
    );
    run_git(
        &linked,
        &["config", "--worktree", "remote.origin.skipFetchAll", "true"],
    );
    assert!(matches!(
        status(&f.preview(), "feature"),
        BranchSyncStatus::Skipped(_)
    ));
    assert_eq!(f.apply(&reviewed, "main"), BranchSyncResult::Updated);
}

#[test]
fn a_replacement_commit_cannot_change_the_tree_after_review() {
    let f = Fixture::new();
    let original = tip(&f.work, "HEAD");
    run_git(&f.work, &["switch", "-c", "alternative"]);
    fs::write(f.work.join("other-content"), "different tree\n").unwrap();
    run_git(&f.work, &["add", "other-content"]);
    run_git(&f.work, &["commit", "-qm", "different content"]);
    run_git(&f.work, &["switch", "main"]);
    f.advance();
    let reviewed = f.preview();
    let new = tip(&f.work, "origin/main");
    run_git(&f.work, &["replace", &new, "alternative"]);
    assert!(matches!(
        f.apply(&reviewed, "main"),
        BranchSyncResult::Skipped(_)
    ));
    assert_eq!(tip(&f.work, "HEAD"), original);
    assert!(!f.work.join("incoming").exists());
    assert!(!f.work.join("other-content").exists());
    assert!(matches!(
        status(&f.preview(), "main"),
        BranchSyncStatus::Skipped(_)
    ));
}

#[test]
fn an_unconfigured_match_is_not_reported_as_a_tracked_branch_without_a_fast_forward() {
    let f = Fixture::new();
    run_git(&f.work, &["branch", "--unset-upstream"]);
    let p = f.preview();
    assert!(
        matches!(status(&p, "main"), BranchSyncStatus::Skipped(reason) if reason.contains("upstream"))
    );
    assert!(p.branches[0].upstream.is_none());
    run_git(&f.work, &["commit", "-qm", "local", "--allow-empty"]);
    let p = f.preview();
    assert!(
        matches!(status(&p, "main"), BranchSyncStatus::Skipped(reason) if reason.contains("ahead"))
    );
    assert!(p.branches[0].upstream.is_none());
}

#[test]
fn detached_and_unborn_checkouts_explain_why_their_files_stay_put() {
    let f = Fixture::new();
    let extra = f.dir.path().join("detached");
    run_git(
        &f.work,
        &[
            "worktree",
            "add",
            "--detach",
            extra.to_str().unwrap(),
            "main",
        ],
    );
    run_git(&f.work, &["switch", "--orphan", "empty"]);
    f.advance();
    let p = f.preview();
    assert!(
        p.issues
            .iter()
            .any(|issue| issue.worktree.as_deref() == Some(extra.as_path())
                && issue.reason.contains("detached")),
        "{p:?}"
    );
    assert!(
        p.issues
            .iter()
            .any(|issue| issue.worktree.as_deref() == Some(f.work.as_path())
                && issue.reason.contains("no commits")),
        "{p:?}"
    );
    assert_eq!(f.apply(&p, "main"), BranchSyncResult::Updated);
    for path in [&extra, &f.work] {
        assert!(!path.join("incoming").exists());
    }
}

#[test]
fn populated_submodule_changes_are_identified_before_any_file_update() {
    let f = Fixture::new();
    let module = f.dir.path().join("module");
    run_git(
        f.dir.path(),
        &["clone", "-q", &git_remote_url(&f.remote), "module"],
    );
    configure_repo_with_user(&module);
    run_git(
        &f.writer,
        &[
            "-c",
            "protocol.file.allow=always",
            "submodule",
            "add",
            &git_remote_url(&module),
            "lib",
        ],
    );
    run_git(&f.writer, &["commit", "-qm", "add library"]);
    run_git(&f.writer, &["push", "origin", "main"]);
    run_git(
        &f.work,
        &[
            "pull",
            "--ff-only",
            "--no-recurse-submodules",
            "origin",
            "main",
        ],
    );
    run_git(
        &f.work,
        &[
            "-c",
            "protocol.file.allow=always",
            "submodule",
            "update",
            "--init",
        ],
    );
    let old = tip(&f.work, "HEAD");
    run_git(
        &module,
        &["commit", "--allow-empty", "-qm", "updated library"],
    );
    run_git(
        &f.writer.join("lib"),
        &["pull", "--ff-only", "origin", "main"],
    );
    run_git(&f.writer, &["add", "lib"]);
    f.advance();
    let p = f.preview();
    assert!(
        matches!(status(&p,"main"),BranchSyncStatus::Skipped(reason) if reason.contains("submodule")),
        "{p:?}"
    );
    assert_eq!(tip(&f.work, "HEAD"), old);
    assert!(!f.work.join("incoming").exists());
    assert!(
        run_git_capture(&f.work, &["status", "--porcelain"])
            .trim()
            .is_empty()
    );
}

#[test]
fn sparse_worktree_is_skipped_before_an_out_of_cone_addition() {
    let f = Fixture::new();
    run_git(&f.work, &["sparse-checkout", "set", "--cone", "source"]);
    run_git(&f.work, &["branch", "--track", "inactive", "origin/main"]);
    fs::create_dir(f.writer.join("docs")).unwrap();
    fs::write(f.writer.join("docs/page"), "new").unwrap();
    run_git(&f.writer, &["add", "docs/page"]);
    f.advance();
    let p = f.preview();
    assert!(
        matches!(status(&p,"main"),BranchSyncStatus::Skipped(reason) if reason.contains("sparse")),
        "{p:?}"
    );
    assert_eq!(f.apply(&p, "inactive"), BranchSyncResult::Updated);
    assert!(!f.work.join("incoming").exists());
}

#[test]
fn a_checked_out_annex_adjustment_protects_its_base_and_metadata() {
    let f = Fixture::new();
    let adjusted = "adjusted/main(unlocked)";
    let other = "adjusted/other(unlocked)";
    for branch in [adjusted, other, "inactive"] {
        run_git(&f.work, &["branch", "--track", branch, "origin/main"]);
    }
    run_git(&f.work, &["switch", adjusted]);
    let old = tip(&f.work, "HEAD");
    f.advance();
    let plain = f.preview();
    for branch in [adjusted, other, "main"] {
        assert!(matches!(status(&plain, branch), BranchSyncStatus::Ready(_)));
    }
    run_git(&f.work, &["branch", "git-annex", &old]);
    run_git(
        &f.work,
        &["branch", "--set-upstream-to=origin/main", "git-annex"],
    );
    let annex = f.preview();
    for branch in [adjusted, other, "main", "git-annex"] {
        assert!(
            matches!(status(&annex, branch), BranchSyncStatus::Skipped(reason) if reason.contains("git-annex")),
            "{branch} {annex:?}"
        );
        if branch != "git-annex" {
            assert!(
                matches!(f.apply(&plain, branch), BranchSyncResult::Skipped(reason) if reason.contains("git-annex"))
            );
        }
        assert_eq!(tip(&f.work, branch), old, "{branch}");
    }
    assert_eq!(f.apply(&annex, "inactive"), BranchSyncResult::Updated);
    assert!(!f.work.join("incoming").exists());
}

#[test]
fn an_adjusted_worktree_holds_the_base_while_offline_or_rebasing() {
    let f = Fixture::new();
    let adjusted = "adjusted/main(unlocked)";
    run_git(&f.work, &["branch", adjusted]);
    run_git(&f.work, &["branch", "git-annex"]);
    let old = tip(&f.work, "main");
    f.advance();
    let before = f.preview();
    assert!(matches!(
        status(&before, "main"),
        BranchSyncStatus::Ready(_)
    ));
    let linked = f.dir.path().join("adjustment");
    run_git(
        &f.work,
        &["worktree", "add", linked.to_str().unwrap(), adjusted],
    );
    let offline = f.dir.path().join("offline");
    fs::rename(&linked, &offline).unwrap();
    let verify = || {
        assert!(
            matches!(status(&f.preview(), "main"), BranchSyncStatus::Skipped(reason) if reason.contains("git-annex"))
        );
        assert!(
            matches!(f.apply(&before, "main"), BranchSyncResult::Skipped(reason) if reason.contains("git-annex"))
        );
        assert_eq!(tip(&f.work, "main"), old);
    };
    verify();
    fs::rename(&offline, &linked).unwrap();
    run_git(&linked, &["checkout", "--detach"]);
    let gitdir = run_git_capture(&linked, &["rev-parse", "--absolute-git-dir"]);
    let state = Path::new(gitdir.trim()).join("rebase-merge");
    fs::create_dir(&state).unwrap();
    fs::write(state.join("head-name"), format!("refs/heads/{adjusted}\n")).unwrap();
    verify();
}

#[test]
fn active_and_linked_updates_preserve_the_index_and_unrelated_work() {
    let f = Fixture::new();
    let linked = f.dir.path().join("linked checkout");
    run_git(
        &f.work,
        &[
            "worktree",
            "add",
            "--track",
            "-b",
            "other",
            linked.to_str().unwrap(),
            "origin/main",
        ],
    );
    for path in [&f.work, &linked] {
        fs::write(path.join("file.txt"), "staged\n").unwrap();
        run_git(path, &["add", "file.txt"]);
        fs::write(path.join("file.txt"), "unstaged\n").unwrap();
        fs::write(path.join("draft"), "untracked\n").unwrap();
    }
    let old = tip(&f.work, "HEAD");
    f.advance();
    let preview = f.preview();
    assert_eq!(f.apply(&preview, "other"), BranchSyncResult::Updated);
    assert_eq!(tip(&f.work, "HEAD"), old);
    assert!(!f.work.join("incoming").exists());
    assert_eq!(f.apply(&preview, "main"), BranchSyncResult::Updated);
    for (path, name) in [(&f.work, "main"), (&linked, "other")] {
        assert_eq!(
            run_git_capture(path, &["branch", "--show-current"]).trim(),
            name
        );
        assert_eq!(tip(path, "HEAD"), tip(&f.remote, "main"));
        assert_eq!(
            run_git_capture(path, &["show", ":file.txt"]).trim(),
            "staged"
        );
        assert_eq!(
            fs::read_to_string(path.join("file.txt")).unwrap(),
            "unstaged\n"
        );
        assert_eq!(
            fs::read_to_string(path.join("draft")).unwrap(),
            "untracked\n"
        );
        assert_eq!(fs::read_to_string(path.join("incoming")).unwrap(), "new\n");
    }
}

#[test]
fn a_new_collision_or_operation_after_review_leaves_the_checkout_untouched() {
    let f = Fixture::new();
    run_git(&f.work, &["branch", "--track", "inactive", "origin/main"]);
    let old = tip(&f.work, "HEAD");
    f.advance();
    let p = f.preview();
    assert!(matches!(status(&p, "main"), BranchSyncStatus::Ready(_)));
    fs::write(f.work.join(".git/info/exclude"), "incoming\n").unwrap();
    fs::write(f.work.join("incoming"), "new local file").unwrap();
    assert!(matches!(f.apply(&p, "main"), BranchSyncResult::Skipped(_)));
    assert_eq!(
        fs::read_to_string(f.work.join("incoming")).unwrap(),
        "new local file"
    );
    fs::remove_file(f.work.join("incoming")).unwrap();
    fs::write(f.work.join(".git/MERGE_HEAD"), format!("{old}\n")).unwrap();
    assert!(matches!(f.apply(&p, "main"), BranchSyncResult::Skipped(_)));
    assert_eq!(f.apply(&p, "inactive"), BranchSyncResult::Updated);
    assert_eq!(tip(&f.work, "HEAD"), old);
    assert!(!f.work.join("incoming").exists());
}

#[test]
fn multiple_checkouts_of_one_branch_are_checked_and_applied_together() {
    let f = Fixture::new();
    let linked = f.dir.path().join("extra");
    run_git(
        &f.work,
        &[
            "worktree",
            "add",
            "--force",
            linked.to_str().unwrap(),
            "main",
        ],
    );
    let old = tip(&f.work, "HEAD");
    f.advance();
    let p = f.preview();
    assert_eq!(p.branches[0].worktrees.len(), 2);
    fs::write(linked.join("incoming"), "keep").unwrap();
    assert!(matches!(f.apply(&p, "main"), BranchSyncResult::Skipped(_)));
    assert!(!f.work.join("incoming").exists());
    assert_eq!(tip(&f.work, "HEAD"), old);
    fs::remove_file(linked.join("incoming")).unwrap();
    assert_eq!(f.apply(&p, "main"), BranchSyncResult::Updated);
    for path in [&linked, &f.work] {
        assert_eq!(tip(path, "HEAD"), tip(&f.remote, "main"));
        assert_eq!(fs::read_to_string(path.join("incoming")).unwrap(), "new\n");
        assert!(
            run_git_capture(path, &["status", "--porcelain"])
                .trim()
                .is_empty()
        );
    }
}

#[test]
fn suggestion_requires_the_same_unique_match_and_no_new_configuration() {
    let f = Fixture::new();
    let old = tip(&f.work, "main");
    let other = f.dir.path().join("other");
    run_git(
        f.dir.path(),
        &["clone", "-q", "--bare", &git_remote_url(&f.remote), "other"],
    );
    run_git(
        &f.work,
        &["remote", "add", "other", &git_remote_url(&other)],
    );
    f.advance();
    for branch in ["topic", "mine", "safe"] {
        run_git(&f.work, &["branch", branch]);
        run_git(
            &f.writer,
            &["push", "origin", &format!("HEAD:refs/heads/{branch}")],
        );
    }
    let p = f.preview();
    assert!(matches!(status(&p, "topic"), BranchSyncStatus::Ready(t) if t.set_upstream));
    run_git(&other, &["branch", "topic", "main"]);
    run_git(&f.work, &["fetch", "other"]);
    run_git(&f.work, &["branch", "--set-upstream-to=other/main", "mine"]);
    for branch in ["topic", "mine"] {
        assert!(matches!(f.apply(&p, branch), BranchSyncResult::Skipped(_)));
        assert_eq!(tip(&f.work, branch), old);
    }
    assert_eq!(
        run_git_capture(&f.work, &["config", "branch.mine.remote"]).trim(),
        "other"
    );
    assert_eq!(f.apply(&p, "safe"), BranchSyncResult::Updated);
}

#[test]
fn config_write_failure_does_not_hide_a_completed_fast_forward() {
    let f = Fixture::new();
    run_git(&f.work, &["branch", "topic"]);
    f.advance();
    run_git(&f.writer, &["push", "origin", "HEAD:refs/heads/topic"]);
    let p = f.preview();
    fs::write(f.work.join(".git/config.lock"), "busy").unwrap();
    assert!(matches!(
        f.apply(&p, "topic"),
        BranchSyncResult::UpstreamFailed(_)
    ));
    assert_eq!(tip(&f.work, "topic"), tip(&f.remote, "topic"));
    assert!(
        run_git_capture(
            &f.work,
            &["for-each-ref", "--format=%(upstream)", "refs/heads/topic"]
        )
        .trim()
        .is_empty()
    );
    assert_eq!(
        fs::read_to_string(f.work.join(".git/config.lock")).unwrap(),
        "busy"
    );
}

#[test]
fn a_bare_repository_updates_only_its_unchecked_out_tracked_branch() {
    let f = Fixture::new();
    let bare = f.dir.path().join("bare");
    run_git(
        f.dir.path(),
        &["clone", "-q", "--bare", &git_remote_url(&f.remote), "bare"],
    );
    run_git(
        &bare,
        &[
            "config",
            "remote.origin.fetch",
            "+refs/heads/*:refs/remotes/origin/*",
        ],
    );
    run_git(&bare, &["config", "branch.main.remote", "origin"]);
    run_git(&bare, &["config", "branch.main.merge", "refs/heads/main"]);
    f.advance();
    let repo = GixBackend.open(&bare).unwrap();
    let p = repo
        .preview_branch_sync(SyncFetchMode::Interactive, &CancellationToken::new())
        .unwrap();
    assert!(
        matches!(status(&p, "main"), BranchSyncStatus::Ready(_)),
        "{p:?}"
    );
    assert_eq!(
        repo.apply_branch_sync(&p.common_dir, &p.branches[0])
            .unwrap(),
        BranchSyncResult::Updated
    );
    assert_eq!(tip(&bare, "main"), tip(&f.remote, "main"));
    assert!(!bare.join("incoming").exists());
}

#[test]
fn a_changed_remote_url_or_conflicting_mapping_makes_a_plan_stale() {
    let f = Fixture::new();
    run_git(&f.work, &["branch", "--track", "inactive", "origin/main"]);
    let old = tip(&f.work, "inactive");
    f.advance();
    let p = f.preview();
    run_git(
        &f.work,
        &["remote", "set-url", "origin", &git_remote_url(&f.writer)],
    );
    assert!(matches!(
        f.apply(&p, "inactive"),
        BranchSyncResult::Skipped(_)
    ));
    run_git(
        &f.work,
        &["remote", "add", "other", &git_remote_url(&f.remote)],
    );
    run_git(
        &f.work,
        &[
            "config",
            "remote.other.fetch",
            "+refs/heads/*:refs/remotes/origin/*",
        ],
    );
    let overlapping = f.preview();
    assert!(matches!(
        status(&overlapping, "inactive"),
        BranchSyncStatus::Skipped(_)
    ));
    assert_eq!(tip(&f.work, "inactive"), old);
}

#[test]
fn applying_an_inactive_branch_updates_only_its_reviewed_tip() {
    let f = Fixture::new();
    run_git(&f.work, &["branch", "--track", "inactive", "origin/main"]);
    let before = tip(&f.work, "HEAD");
    f.advance();
    let preview = f.preview();
    assert_eq!(f.apply(&preview, "inactive"), BranchSyncResult::Updated);
    assert_eq!(tip(&f.work, "inactive"), tip(&f.remote, "main"));
    assert_eq!(tip(&f.work, "HEAD"), before);
    assert_eq!(
        run_git_capture(&f.work, &["branch", "--show-current"]).trim(),
        "main"
    );
    assert!(!f.work.join("incoming").exists());
    assert!(matches!(
        f.apply(&preview, "inactive"),
        BranchSyncResult::Skipped(_)
    ));
}

#[test]
fn applying_a_suggestion_sets_tracking_only_after_success() {
    let f = Fixture::new();
    run_git(&f.work, &["branch", "feature/x"]);
    f.advance();
    run_git(&f.writer, &["push", "origin", "HEAD:refs/heads/feature/x"]);
    let preview = f.preview();
    assert!(matches!(status(&preview, "feature/x"), BranchSyncStatus::Ready(t) if t.set_upstream));
    assert_eq!(f.apply(&preview, "feature/x"), BranchSyncResult::Updated);
    assert_eq!(tip(&f.work, "feature/x"), tip(&f.remote, "main"));
    assert_eq!(
        run_git_capture(&f.work, &["config", "branch.feature/x.remote"]).trim(),
        "origin"
    );
    assert_eq!(
        run_git_capture(&f.work, &["config", "branch.feature/x.merge"]).trim(),
        "refs/heads/feature/x"
    );
}

#[test]
fn changed_local_remote_mapping_or_checkout_invalidates_only_that_branch() {
    let f = Fixture::new();
    let old = tip(&f.work, "main");
    for name in ["moved", "reconfigured", "opened", "ok"] {
        run_git(&f.work, &["branch", "--track", name, "origin/main"]);
    }
    f.advance();
    let p = f.preview();
    run_git(&f.work, &["commit", "--allow-empty", "-qm", "mine"]);
    let mine = tip(&f.work, "main");
    run_git(&f.work, &["branch", "-f", "moved", "main"]);
    run_git(&f.work, &["branch", "--unset-upstream", "reconfigured"]);
    let other = f.dir.path().join("new checkout");
    run_git(
        &f.work,
        &["worktree", "add", other.to_str().unwrap(), "opened"],
    );
    for name in ["moved", "reconfigured", "opened"] {
        assert!(matches!(f.apply(&p, name), BranchSyncResult::Skipped(_)));
    }
    assert_eq!(tip(&f.work, "moved"), mine);
    assert_eq!(tip(&f.work, "reconfigured"), old);
    assert_eq!(tip(&other, "HEAD"), old);
    assert!(!other.join("incoming").exists());
    assert_eq!(f.apply(&p, "ok"), BranchSyncResult::Updated);
    run_git(&f.work, &["update-ref", "refs/remotes/origin/main", &old]);
    assert!(matches!(f.apply(&p, "main"), BranchSyncResult::Skipped(_)));
    assert_eq!(tip(&f.work, "main"), mine);
}

#[test]
fn a_new_upstream_tip_is_not_silently_substituted_after_preview() {
    let f = Fixture::new();
    run_git(&f.work, &["branch", "--track", "inactive", "origin/main"]);
    let old = tip(&f.work, "inactive");
    f.advance();
    let p = f.preview();
    run_git(&f.writer, &["commit", "--allow-empty", "-qm", "newer"]);
    run_git(&f.writer, &["push", "origin", "main"]);
    run_git(&f.work, &["fetch", "origin"]);
    assert!(matches!(
        f.apply(&p, "inactive"),
        BranchSyncResult::Skipped(_)
    ));
    assert_eq!(tip(&f.work, "inactive"), old);
}

#[test]
fn preview_restricts_fetch_destinations_and_skips_failed_or_excluded_upstreams() {
    let f = Fixture::new();
    f.advance();
    run_git(
        &f.work,
        &[
            "remote",
            "add",
            "offline",
            &git_remote_url(&f.dir.path().join("offline")),
        ],
    );
    run_git(
        &f.work,
        &[
            "config",
            "--add",
            "remote.origin.fetch",
            "+refs/heads/main:refs/heads/injected",
        ],
    );
    run_git(&f.work, &["config", "fetch.prune", "true"]);
    let p = f.preview();
    assert!(
        matches!(status(&p, "main"), BranchSyncStatus::Ready(_)),
        "{p:?}"
    );
    assert!(!ref_exists(&f.work, "refs/heads/injected"));
    assert!(!p.issues.is_empty());
    assert!(matches!(&p.fetch, Some(Err(message)) if message.contains("offline")));
    run_git(
        &f.work,
        &["config", "--add", "remote.origin.fetch", "^refs/heads/main"],
    );
    assert!(matches!(
        status(&f.preview(), "main"),
        BranchSyncStatus::Skipped(_)
    ));
    run_git(
        &f.work,
        &[
            "config",
            "--fixed-value",
            "--unset-all",
            "remote.origin.fetch",
            "^refs/heads/main",
        ],
    );
    run_git(&f.work, &["config", "remote.origin.skipFetchAll", "true"]);
    assert!(matches!(
        status(&f.preview(), "main"),
        BranchSyncStatus::Skipped(_)
    ));
}

#[test]
fn preview_never_updates_a_local_branch_through_a_symbolic_tracking_reference() {
    let f = Fixture::new();
    run_git(&f.work, &["branch", "keep"]);
    run_git(
        &f.work,
        &[
            "symbolic-ref",
            "refs/remotes/origin/main",
            "refs/heads/keep",
        ],
    );
    let old = tip(&f.work, "keep");
    f.advance();
    let preview = f.preview();
    assert_eq!(tip(&f.work, "keep"), old);
    assert!(matches!(
        status(&preview, "main"),
        BranchSyncStatus::Skipped(_)
    ));
}

#[test]
fn preview_distinguishes_ahead_diverged_and_current_branches_in_parked_repository() {
    let f = Fixture::new();
    run_git(&f.work, &["branch", "--track", "unchanged", "origin/main"]);
    run_git(&f.work, &["commit", "--allow-empty", "-qm", "mine"]);
    let repo = f.repo();
    let background = || {
        repo.preview_branch_sync(SyncFetchMode::Background, &CancellationToken::new())
            .unwrap()
    };
    let first = background();
    assert_eq!(status(&first, "main"), &BranchSyncStatus::Ahead(1));
    assert_eq!(status(&first, "unchanged"), &BranchSyncStatus::Current);
    f.advance();
    let second = background();
    let BranchSyncStatus::Diverged(counts) = status(&second, "main") else {
        panic!("{second:?}")
    };
    assert_eq!((counts.ahead, counts.behind), (1, 1));
    assert!(matches!(
        status(&second, "unchanged"),
        BranchSyncStatus::Ready(_)
    ));
}

#[test]
fn preview_reports_symbolic_heads_without_hiding_ordinary_branches() {
    let f = Fixture::new();
    run_git(
        &f.work,
        &["symbolic-ref", "refs/heads/alias", "refs/heads/main"],
    );
    f.advance();
    let preview = f.preview();
    assert!(matches!(
        status(&preview, "main"),
        BranchSyncStatus::Ready(_)
    ));
    assert!(
        preview
            .issues
            .iter()
            .any(|issue| issue.reason.contains("alias")),
        "{preview:?}"
    );
    assert_eq!(preview.branches.len(), 1);
}

#[cfg(unix)]
#[test]
fn preview_does_not_use_a_lossy_branch_name_to_update_a_ref() {
    use std::ffi::OsStr;
    use std::os::unix::ffi::OsStrExt;
    let f = Fixture::new();
    fs::write(
        f.work
            .join(".git/refs/heads")
            .join(OsStr::from_bytes(b"bad\xff")),
        tip(&f.work, "main"),
    )
    .unwrap();
    f.advance();
    let preview = f.preview();
    assert!(matches!(
        status(&preview, "main"),
        BranchSyncStatus::Ready(_)
    ));
    assert!(!preview.issues.is_empty());
    assert_eq!(preview.branches.len(), 1);
}

#[test]
fn preview_checks_every_checkout_without_requiring_a_clean_worktree() {
    let f = Fixture::new();
    let linked = f.dir.path().join("linked");
    run_git(
        &f.work,
        &[
            "worktree",
            "add",
            "--track",
            "-b",
            "linked",
            linked.to_str().unwrap(),
            "origin/main",
        ],
    );
    run_git(&f.work, &["branch", "--track", "inactive", "origin/main"]);
    fs::write(f.work.join("file.txt"), "staged\n").unwrap();
    run_git(&f.work, &["add", "file.txt"]);
    fs::write(f.work.join("file.txt"), "unstaged\n").unwrap();
    fs::write(f.work.join("other"), "untracked\n").unwrap();
    fs::write(linked.join("incoming"), "do not replace\n").unwrap();
    let before = run_git_capture(&f.work, &["status", "--porcelain"]);
    let head = tip(&f.work, "HEAD");
    f.advance();
    let preview = f.preview();
    assert!(
        matches!(status(&preview, "main"), BranchSyncStatus::Ready(_)),
        "{preview:?}"
    );
    assert!(matches!(
        status(&preview, "inactive"),
        BranchSyncStatus::Ready(_)
    ));
    assert!(matches!(
        status(&preview, "linked"),
        BranchSyncStatus::Skipped(_)
    ));
    assert_eq!(tip(&f.work, "HEAD"), head);
    assert_eq!(tip(&linked, "HEAD"), head);
    assert_eq!(before, run_git_capture(&f.work, &["status", "--porcelain"]));
    assert_eq!(
        fs::read_to_string(linked.join("incoming")).unwrap(),
        "do not replace\n"
    );
    run_git(&f.work, &["config", "merge.autoStash", "true"]);
    fs::write(f.work.join(".git/info/exclude"), "incoming\n").unwrap();
    fs::write(f.work.join("incoming"), "ignored secret\n").unwrap();
    assert!(matches!(
        status(&f.preview(), "main"),
        BranchSyncStatus::Skipped(_)
    ));
    assert_eq!(
        fs::read_to_string(f.work.join("incoming")).unwrap(),
        "ignored secret\n"
    );
}

#[test]
fn preview_blocks_overlapping_edits_and_in_progress_operations() {
    let f = Fixture::new();
    fs::write(f.writer.join("file.txt"), "remote\n").unwrap();
    run_git(&f.writer, &["add", "file.txt"]);
    f.advance();
    fs::write(f.work.join("file.txt"), "local\n").unwrap();
    assert!(matches!(
        status(&f.preview(), "main"),
        BranchSyncStatus::Skipped(_)
    ));
    assert_eq!(
        fs::read_to_string(f.work.join("file.txt")).unwrap(),
        "local\n"
    );
    run_git(&f.work, &["add", "file.txt"]);
    assert!(matches!(
        status(&f.preview(), "main"),
        BranchSyncStatus::Skipped(_)
    ));
    run_git(
        &f.work,
        &[
            "restore",
            "--source=HEAD",
            "--staged",
            "--worktree",
            "file.txt",
        ],
    );
    fs::write(
        f.work.join(".git/MERGE_HEAD"),
        format!("{}\n", tip(&f.work, "HEAD")),
    )
    .unwrap();
    assert!(matches!(
        status(&f.preview(), "main"),
        BranchSyncStatus::Skipped(_)
    ));
}

#[test]
fn a_paused_sequence_blocks_a_checked_out_branch_between_commits() {
    let f = Fixture::new();
    f.advance();
    let before = f.preview();
    let sequencer = f.work.join(".git/sequencer");
    fs::create_dir(&sequencer).unwrap();
    let old = tip(&f.work, "main");
    fs::write(sequencer.join("todo"), format!("pick {old} replay\n")).unwrap();
    let paused = f.preview();
    assert!(matches!(
        status(&paused, "main"),
        BranchSyncStatus::Skipped(_)
    ));
    assert_eq!(
        paused.branches[0].upstream.as_ref(),
        before.branches[0].upstream.as_ref()
    );
    assert!(matches!(
        f.apply(&before, "main"),
        BranchSyncResult::Skipped(_)
    ));
    assert_eq!(tip(&f.work, "main"), old);
    assert!(!f.work.join("incoming").exists());
}

#[test]
fn reftable_fast_forwards_respect_pending_merges_for_both_object_formats() {
    if !crate::formats::reftable_available() {
        return;
    }
    for hash in ["sha1", "sha256"] {
        let server = crate::formats::fixture(hash, "reftable");
        let checkout = crate::formats::fixture(hash, "reftable");
        let work = checkout.path();
        run_git(server.path(), &["commit", "--allow-empty", "-qm", "first"]);
        run_git(
            work,
            &["remote", "add", "origin", &git_remote_url(server.path())],
        );
        run_git(work, &["fetch", "-q", "origin"]);
        run_git(
            work,
            &["checkout", "-q", "-b", "main", "--track", "origin/main"],
        );
        let old = tip(work, "main");
        fs::write(server.path().join("change"), "new").unwrap();
        run_git(server.path(), &["add", "change"]);
        run_git(server.path(), &["commit", "-qm", "second"]);
        let repo = GixBackend.open(work).unwrap();
        let preview = || {
            repo.preview_branch_sync(SyncFetchMode::Interactive, &CancellationToken::new())
                .unwrap()
        };
        let update = preview();
        let apply = || {
            repo.apply_branch_sync(&update.common_dir, &update.branches[0])
                .unwrap()
        };
        let marker = work.join(".git/MERGE_HEAD");
        fs::write(&marker, format!("{old}\n")).unwrap();
        assert!(matches!(
            status(&preview(), "main"),
            BranchSyncStatus::Skipped(_)
        ));
        assert!(matches!(apply(), BranchSyncResult::Skipped(_)));
        assert_eq!(tip(work, "main"), old);
        fs::remove_file(marker).unwrap();
        assert_eq!(apply(), BranchSyncResult::Updated);
        assert_eq!(tip(work, "main"), tip(server.path(), "main"));
        assert_eq!(fs::read_to_string(work.join("change")).unwrap(), "new");
    }
}

#[test]
fn preview_recognizes_an_apparently_inactive_branch_held_by_a_rebase() {
    let f = Fixture::new();
    f.advance();
    run_git(&f.work, &["branch", "--track", "moving", "origin/main"]);
    run_git(
        &f.work,
        &["branch", "--track", "independent", "origin/main"],
    );
    run_git(&f.work, &["checkout", "--detach"]);
    let state = f.work.join(".git/rebase-merge");
    fs::create_dir(&state).unwrap();
    fs::write(state.join("head-name"), "refs/heads/main\n").unwrap();
    let id = tip(&f.work, "HEAD");
    fs::write(
        state.join("update-refs"),
        format!("refs/heads/moving\n{id}\n{}\n", "0".repeat(id.len())),
    )
    .unwrap();
    let preview = f.preview();
    assert!(matches!(
        status(&preview, "main"),
        BranchSyncStatus::Skipped(_)
    ));
    assert!(matches!(
        status(&preview, "moving"),
        BranchSyncStatus::Skipped(_)
    ));
    assert!(matches!(
        status(&preview, "independent"),
        BranchSyncStatus::Ready(_)
    ));
}

#[test]
fn preview_preserves_unstaged_deletions_and_paused_squashes() {
    let f = Fixture::new();
    fs::write(f.writer.join("file.txt"), "incoming\n").unwrap();
    run_git(&f.writer, &["add", "file.txt"]);
    f.advance();
    fs::remove_file(f.work.join("file.txt")).unwrap();
    let preview = f.preview();
    assert!(matches!(
        status(&preview, "main"),
        BranchSyncStatus::Skipped(_)
    ));
    assert!(!f.work.join("file.txt").exists());
    run_git(&f.work, &["restore", "file.txt"]);
    fs::write(f.work.join(".git/SQUASH_MSG"), "uncommitted squash\n").unwrap();
    assert!(matches!(
        status(&f.preview(), "main"),
        BranchSyncStatus::Skipped(_)
    ));
}

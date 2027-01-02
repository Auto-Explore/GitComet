//! A first-level submodule's checkout kept on the commit its parent records:
//! drift and inner-change facts, guarded discards and updates, and following
//! moved pointers.

use super::submodules::{
    Fixture, add_submodule_raw, commit_all, commit_in, fixture, fixture_with_child,
    in_isolated_submodule_config_of, init_repo_with_seed,
};
use crate::git_cli::{git_stdout, run_git};
use gitcomet_core::domain::{SubmoduleChanges, SubmoduleDrift, SubmoduleStatus, SubmoduleSync};
use gitcomet_core::error::{Error, ErrorKind};
use gitcomet_core::remote_url::RemoteUrlPolicy;
use gitcomet_core::services::{CancellationToken, GitRepository, SubmoduleTrustDecision};
use gitcomet_core::submodule_checkout::{
    DiscardTarget, SubmoduleCheckoutPolicy, SubmoduleCheckoutReport, SubmoduleCheckoutRisk,
};
use std::fs;
use std::path::{Path, PathBuf};
use std::sync::Arc;

fn head_of(repo: &Path) -> String {
    git_stdout(repo, &["rev-parse", "HEAD"])
}

fn recorded_in_index(parent: &Path, path: &str) -> String {
    git_stdout(parent, &["rev-parse", &format!(":{path}")])
}

/// Only the drift test needs a second checkout nested inside the first.
fn nested_fixture() -> Fixture {
    let fixture = fixture_with_child(|root, child| {
        let grand = root.join("grand");
        fs::create_dir(&grand).unwrap();
        init_repo_with_seed(&grand, "grand.txt", "grand\n", "seed grand");
        add_submodule_raw(child, &grand, Path::new("nested/grand"), None);
        run_git(child, &["commit", "-q", "-m", "add grand"]);
    });
    run_git(
        &fixture.parent,
        &[
            "-c",
            "protocol.file.allow=always",
            "submodule",
            "update",
            "--init",
            "--recursive",
        ],
    );
    crate::git_cli::configure_submodule_test_commits(&fixture.child().join("nested/grand"));
    fixture
}

fn discard(
    repo: &Arc<dyn GitRepository>,
    policy: SubmoduleCheckoutPolicy,
) -> Result<SubmoduleCheckoutReport, Error> {
    discard_to(repo, policy, DiscardTarget::Index)
}

fn discard_to(
    repo: &Arc<dyn GitRepository>,
    policy: SubmoduleCheckoutPolicy,
    target: DiscardTarget,
) -> Result<SubmoduleCheckoutReport, Error> {
    repo.discard_worktree_changes_with_submodules(&[Path::new("mods/child")], policy, target)
}

fn blocked_risks(error: Error) -> Vec<SubmoduleCheckoutRisk> {
    match error.kind() {
        ErrorKind::SubmoduleCheckoutBlocked(blocked) => blocked.0.clone(),
        other => panic!("expected the checkout guard, got {other:?}"),
    }
}

#[test]
fn first_level_rows_count_drift_and_nested_rows_do_not() {
    let fixture = nested_fixture();
    let parent = fixture.open_parent();
    let list = || {
        parent
            .list_submodules(&CancellationToken::new())
            .expect("list submodules")
    };

    let sync = |ahead, behind| {
        Some(SubmoduleSync {
            drift: Some(SubmoduleDrift { ahead, behind }),
            has_inner_changes: false,
        })
    };

    let rows = list();
    assert_eq!(rows.len(), 2);
    assert_eq!(rows[0].path, Path::new("mods/child"));
    assert_eq!(rows[1].path, Path::new("mods/child/nested/grand"));
    assert!(!rows[0].nested && rows[1].nested);
    assert_eq!(rows[0].sync, sync(0, 0));
    assert_eq!(rows[1].sync, None, "deeper levels carry no sync facts");

    let recorded = rows[0].recorded_head.clone();
    commit_in(&fixture.child(), "a.txt", "a\n");
    commit_in(&fixture.child(), "b.txt", "b\n");
    let rows = list();
    assert_eq!(rows[0].status, SubmoduleStatus::HeadMismatch);
    assert_eq!(rows[0].sync, sync(2, 0));

    // The recorded commit moves past the checkout: behind.
    commit_all(&fixture.parent, "bump");
    run_git(
        &fixture.child(),
        &["checkout", "-q", "--detach", recorded.as_ref()],
    );
    assert_eq!(list()[0].sync, sync(0, 2));

    commit_in(&fixture.child().join("nested/grand"), "deep.txt", "deep\n");
    let rows = list();
    let nested = rows.iter().find(|row| row.nested).unwrap();
    assert_eq!(nested.status, SubmoduleStatus::HeadMismatch);
    assert_eq!(nested.sync, None);
}

#[test]
fn the_parent_status_says_what_changed_inside_a_submodule() {
    let fixture = fixture();
    let parent = fixture.open_parent();
    let path = Path::new("mods/child");
    let changes = || {
        parent
            .status(&CancellationToken::new())
            .expect("status")
            .unstaged
            .iter()
            .find(|entry| entry.path == path)
            .and_then(|entry| entry.submodule)
    };
    let changed = |commit_changed, tracked_changes, untracked| {
        Some(SubmoduleChanges {
            commit_changed,
            tracked_changes,
            untracked,
        })
    };

    assert_eq!(changes(), None);
    fs::write(fixture.child().join("untracked.txt"), "new\n").unwrap();
    assert_eq!(changes(), changed(false, false, true));
    fs::write(fixture.child().join("child.txt"), "edited\n").unwrap();
    assert_eq!(changes(), changed(false, true, true));
    fs::write(fixture.child().join("child.txt"), "child\n").unwrap();
    fs::remove_file(fixture.child().join("untracked.txt")).unwrap();
    commit_in(&fixture.child(), "a.txt", "a\n");
    assert_eq!(changes(), changed(true, false, false));
}

#[test]
fn discarding_a_moved_pointer_checks_the_submodule_out_at_the_recorded_commit() {
    let fixture = fixture();
    let recorded = head_of(&fixture.child());
    commit_in(&fixture.child(), "a.txt", "a\n");

    let report = discard(&fixture.open_parent(), SubmoduleCheckoutPolicy::Guarded)
        .expect("the moved commit stays on master, so nothing is at risk");
    assert_eq!(report.checked_out.len(), 1);
    assert_eq!(report.checked_out[0].commit.as_ref(), recorded);
    assert_eq!(head_of(&fixture.child()), recorded);
}

#[test]
fn the_plain_discard_is_guarded_too() {
    let fixture = fixture();
    let moved = commit_in(&fixture.child(), "a.txt", "a\n");
    fs::write(fixture.child().join("child.txt"), "edited\n").unwrap();

    let error = fixture
        .open_parent()
        .discard_worktree_changes(&[Path::new("mods/child")])
        .expect_err("uncommitted changes in the submodule stop the discard");
    assert_eq!(blocked_risks(error).len(), 1);
    assert_eq!(head_of(&fixture.child()), moved);
    assert_eq!(
        fs::read_to_string(fixture.child().join("child.txt")).unwrap(),
        "edited\n"
    );
}

#[test]
fn discarding_a_staged_pointer_restores_the_index_and_the_checkout() {
    let fixture = fixture();
    let recorded = head_of(&fixture.child());
    let moved = commit_in(&fixture.child(), "a.txt", "a\n");
    run_git(&fixture.parent, &["add", "mods/child"]);
    assert_eq!(recorded_in_index(&fixture.parent, "mods/child"), moved);
    let parent = fixture.open_parent();

    discard(&parent, SubmoduleCheckoutPolicy::Guarded).expect("discard");
    assert_eq!(recorded_in_index(&fixture.parent, "mods/child"), recorded);
    assert_eq!(head_of(&fixture.child()), recorded);
    let status = parent.status(&CancellationToken::new()).expect("status");
    assert!(
        status.staged.is_empty() && status.unstaged.is_empty(),
        "nothing is left to discard: {status:?}"
    );
}

#[test]
fn discarding_a_moved_checkout_keeps_the_staged_pointer() {
    let fixture = fixture();
    let staged = commit_in(&fixture.child(), "a.txt", "a\n");
    run_git(&fixture.parent, &["add", "mods/child"]);
    commit_in(&fixture.child(), "b.txt", "b\n");
    let parent = fixture.open_parent();

    // As `git checkout -- <file>`: the checkout goes back to the index,
    // which keeps its staged pointer.
    discard(&parent, SubmoduleCheckoutPolicy::Guarded).expect("both commits stay on master");
    assert_eq!(recorded_in_index(&fixture.parent, "mods/child"), staged);
    assert_eq!(head_of(&fixture.child()), staged);
    let status = parent.status(&CancellationToken::new()).expect("status");
    assert_eq!(
        status
            .staged
            .iter()
            .map(|entry| entry.path.clone())
            .collect::<Vec<_>>(),
        vec![PathBuf::from("mods/child")],
    );
    assert!(status.unstaged.is_empty(), "{status:?}");
}

#[test]
fn the_staged_lists_discard_takes_a_staged_pointer_and_a_moved_checkout_to_head() {
    let fixture = fixture();
    let recorded = head_of(&fixture.child());
    commit_in(&fixture.child(), "a.txt", "a\n");
    run_git(&fixture.parent, &["add", "mods/child"]);
    commit_in(&fixture.child(), "b.txt", "b\n");
    let parent = fixture.open_parent();

    discard_to(
        &parent,
        SubmoduleCheckoutPolicy::Guarded,
        DiscardTarget::Head,
    )
    .expect("both commits stay on master");
    assert_eq!(recorded_in_index(&fixture.parent, "mods/child"), recorded);
    assert_eq!(head_of(&fixture.child()), recorded);
    let status = parent.status(&CancellationToken::new()).expect("status");
    assert!(
        status.staged.is_empty() && status.unstaged.is_empty(),
        "the staged row is gone too: {status:?}"
    );
}

#[test]
fn a_dirty_submodule_blocks_the_discard_until_the_user_picks_how() {
    let fixture = fixture();
    let recorded = head_of(&fixture.child());
    let moved = commit_in(&fixture.child(), "a.txt", "a\n");
    fs::write(fixture.child().join("child.txt"), "edited\n").unwrap();
    let parent = fixture.open_parent();

    let risks = blocked_risks(
        discard(&parent, SubmoduleCheckoutPolicy::Guarded).expect_err("the guard stops it"),
    );
    assert_eq!(risks.len(), 1);
    assert!(risks[0].has_inner_changes && !risks[0].unreferenced);
    assert_eq!(risks[0].checked_out.as_ref(), moved);
    assert_eq!(risks[0].target.as_ref(), recorded);
    assert_eq!(head_of(&fixture.child()), moved, "nothing changed");

    let kept = discard(&parent, SubmoduleCheckoutPolicy::KeepCheckout).expect("keep checkout");
    assert!(kept.is_empty());
    assert_eq!(head_of(&fixture.child()), moved);
    assert_eq!(
        fs::read_to_string(fixture.child().join("child.txt")).unwrap(),
        "edited\n"
    );

    let stashed =
        discard(&parent, SubmoduleCheckoutPolicy::KeepWorkAndCheckOut).expect("stash and update");
    assert_eq!(stashed.stashed, vec![PathBuf::from("mods/child")]);
    assert_eq!(head_of(&fixture.child()), recorded);
    assert_eq!(
        fs::read_to_string(fixture.child().join("child.txt")).unwrap(),
        "child\n"
    );
    let stash = git_stdout(&fixture.child(), &["stash", "list"]);
    assert!(
        stash.contains(&format!("Before checking out {} to match", &recorded[..7])),
        "{stash}"
    );
}

#[test]
fn a_commit_on_no_branch_is_kept_on_a_branch_before_the_checkout_moves() {
    let fixture = fixture();
    let recorded = head_of(&fixture.child());
    run_git(&fixture.child(), &["checkout", "-q", "--detach"]);
    let orphan = commit_in(&fixture.child(), "a.txt", "a\n");
    let parent = fixture.open_parent();

    let risks = blocked_risks(
        discard(&parent, SubmoduleCheckoutPolicy::Guarded).expect_err("the guard stops it"),
    );
    assert!(risks[0].unreferenced && !risks[0].has_inner_changes);

    let kept = discard(&parent, SubmoduleCheckoutPolicy::KeepWorkAndCheckOut).expect("keep");
    assert_eq!(kept.kept_on_branch.len(), 1);
    let branch = &kept.kept_on_branch[0].1;
    assert_eq!(
        git_stdout(&fixture.child(), &["rev-parse", branch.as_str()]),
        orphan
    );
    assert_eq!(head_of(&fixture.child()), recorded);
}

#[test]
fn a_failed_checkout_after_stashing_gives_the_changes_back() {
    let fixture = fixture();
    let child = fixture.child();
    commit_in(&child, "extra.txt", "theirs\n");
    commit_all(&fixture.parent, "record extra");
    run_git(&child, &["rm", "-q", "extra.txt"]);
    commit_all(&child, "drop extra");
    let moved = head_of(&child);
    // The recorded commit tracks extra.txt, untracked here now, so the
    // checkout refuses to overwrite it after the stash took the edit.
    fs::write(child.join("extra.txt"), "mine\n").unwrap();
    fs::write(child.join("child.txt"), "edited\n").unwrap();

    let report = discard(
        &fixture.open_parent(),
        SubmoduleCheckoutPolicy::KeepWorkAndCheckOut,
    )
    .expect("discard");
    let [(path, reason)] = report.failed.as_slice() else {
        panic!("the checkout cannot overwrite the untracked file: {report:?}");
    };
    assert_eq!(path, Path::new("mods/child"));
    assert!(
        !reason.contains("stash@{0}"),
        "the changes came back, so the reason does not point at the stash: {reason}"
    );
    assert!(report.stashed.is_empty(), "the stash was given back");
    assert_eq!(head_of(&child), moved, "the checkout did not move");
    assert_eq!(
        fs::read_to_string(child.join("child.txt")).unwrap(),
        "edited\n"
    );
    assert_eq!(
        fs::read_to_string(child.join("extra.txt")).unwrap(),
        "mine\n"
    );
    assert_eq!(git_stdout(&child, &["stash", "list"]), "");
}

#[test]
fn a_failed_checkout_still_reports_what_the_other_submodules_did() {
    let fixture = fixture();
    let source = fixture.root.join("other");
    fs::create_dir_all(&source).unwrap();
    init_repo_with_seed(&source, "other.txt", "other\n", "seed other");
    add_submodule_raw(&fixture.parent, &source, Path::new("mods/other"), None);
    commit_all(&fixture.parent, "add other");
    let other = fixture.parent.join("mods/other");
    crate::git_cli::configure_submodule_test_commits(&other);
    // As in the test above: the recorded commit tracks extra.txt, which is
    // untracked in the checkout, so this checkout fails.
    let child = fixture.child();
    commit_in(&child, "extra.txt", "theirs\n");
    commit_all(&fixture.parent, "record extra");
    run_git(&child, &["rm", "-q", "extra.txt"]);
    commit_all(&child, "drop extra");
    fs::write(child.join("extra.txt"), "mine\n").unwrap();
    let recorded = head_of(&other);
    commit_in(&other, "b.txt", "b\n");
    fs::write(other.join("other.txt"), "edited\n").unwrap();

    let report = fixture
        .open_parent()
        .discard_worktree_changes_with_submodules(
            &[Path::new("mods/other"), Path::new("mods/child")],
            SubmoduleCheckoutPolicy::KeepWorkAndCheckOut,
            gitcomet_core::submodule_checkout::DiscardTarget::Index,
        )
        .expect("the discard reports what each submodule did");

    assert_eq!(report.stashed, vec![PathBuf::from("mods/other")]);
    assert_eq!(head_of(&other), recorded);
    assert_eq!(
        report
            .failed
            .iter()
            .map(|(path, _)| path.clone())
            .collect::<Vec<_>>(),
        vec![PathBuf::from("mods/child")]
    );
}

#[test]
fn the_plain_discard_fails_when_a_submodule_checkout_fails() {
    let fixture = fixture();
    // The recorded commit tracks extra.txt, untracked in the checkout.
    let child = fixture.child();
    commit_in(&child, "extra.txt", "theirs\n");
    commit_all(&fixture.parent, "record extra");
    run_git(&child, &["rm", "-q", "extra.txt"]);
    let moved = commit_in(&child, "other.txt", "other\n");
    fs::write(child.join("extra.txt"), "mine\n").unwrap();

    let error = fixture
        .open_parent()
        .discard_worktree_changes(&[Path::new("mods/child")])
        .expect_err("a checkout that fails fails the discard");
    assert!(
        error.to_string().contains("Could not check out mods/child"),
        "{error}"
    );
    assert_eq!(head_of(&child), moved);
}

#[test]
fn discarding_an_unloaded_submodules_pointer_restores_only_the_pointer() {
    if !in_isolated_submodule_config_of(
        module_path!(),
        "discarding_an_unloaded_submodules_pointer_restores_only_the_pointer",
    ) {
        return;
    }
    let fixture = fixture();
    let parent = fixture.open_parent();
    // Its source is approved, so loading it would need no question.
    let approved = match parent
        .check_submodule_load_trust(Path::new("mods/child"), RemoteUrlPolicy::default())
        .expect("trust check")
    {
        SubmoduleTrustDecision::Prompt { sources } => sources,
        SubmoduleTrustDecision::Proceed => Vec::new(),
    };
    run_git(
        &fixture.parent,
        &["submodule", "deinit", "-q", "-f", "mods/child"],
    );
    parent
        .load_submodule_with_output(
            Path::new("mods/child"),
            &approved,
            RemoteUrlPolicy::default(),
        )
        .expect("approve the source by loading once");
    let recorded = head_of(&fixture.child());
    let other = commit_in(&fixture.child(), "a.txt", "a\n");
    run_git(
        &fixture.parent,
        &["submodule", "deinit", "-q", "-f", "mods/child"],
    );
    run_git(
        &fixture.parent,
        &[
            "update-index",
            "--cacheinfo",
            &format!("160000,{other},mods/child"),
        ],
    );

    let report =
        discard(&fixture.open_parent(), SubmoduleCheckoutPolicy::Guarded).expect("discard");
    assert!(report.is_empty(), "{report:?}");
    assert_eq!(recorded_in_index(&fixture.parent, "mods/child"), recorded);
    assert!(
        !fixture.child().join(".git").exists(),
        "a discard never loads a submodule"
    );
}

#[test]
fn update_to_recorded_moves_only_the_checkout_and_is_guarded() {
    let fixture = fixture();
    let recorded = head_of(&fixture.child());
    let moved = commit_in(&fixture.child(), "a.txt", "a\n");
    let parent = fixture.open_parent();
    let update = |policy| parent.update_submodule_to_recorded(Path::new("mods/child"), policy);

    fs::write(fixture.child().join("child.txt"), "edited\n").unwrap();
    let risks = blocked_risks(update(SubmoduleCheckoutPolicy::Guarded).expect_err("guarded"));
    assert!(risks[0].has_inner_changes);
    assert_eq!(head_of(&fixture.child()), moved);

    fs::write(fixture.child().join("child.txt"), "child\n").unwrap();
    let report = update(SubmoduleCheckoutPolicy::Guarded).expect("update");
    assert_eq!(report.checked_out.len(), 1);
    assert_eq!(head_of(&fixture.child()), recorded);
    assert_eq!(
        recorded_in_index(&fixture.parent, "mods/child"),
        recorded,
        "the pointer stays"
    );
}

#[test]
fn the_guard_sees_changes_the_ignore_setting_hides() {
    for ignore in ["dirty", "all"] {
        let fixture = fixture();
        let moved = commit_in(&fixture.child(), "a.txt", "a\n");
        run_git(
            &fixture.parent,
            &["config", "submodule.mods/child.ignore", ignore],
        );
        fs::write(fixture.child().join("child.txt"), "edited\n").unwrap();
        let parent = fixture.open_parent();

        let risks = blocked_risks(
            parent
                .update_submodule_to_recorded(
                    Path::new("mods/child"),
                    SubmoduleCheckoutPolicy::Guarded,
                )
                .err()
                .unwrap_or_else(|| panic!("ignore={ignore} must not hide the work")),
        );
        assert!(risks[0].has_inner_changes, "ignore={ignore}");
        assert_eq!(head_of(&fixture.child()), moved, "ignore={ignore}");
    }
}

#[test]
fn a_submodule_dirty_under_an_ignore_setting_stays_put_when_its_pointer_moves() {
    let fixture = fixture();
    let (original, _) = side_branch_moves_the_pointer(&fixture);
    run_git(
        &fixture.parent,
        &["config", "submodule.mods/child.ignore", "dirty"],
    );
    let parent = fixture.open_parent();
    let snapshot = parent.submodule_pointer_snapshot().unwrap().unwrap();
    fs::write(fixture.child().join("child.txt"), "edited\n").unwrap();
    run_git(&fixture.parent, &["checkout", "-q", "side"]);

    let report = parent.follow_submodule_pointers(&snapshot).unwrap();
    assert!(report.checked_out.is_empty());
    assert_eq!(report.left_with_changes.len(), 1);
    assert_eq!(head_of(&fixture.child()), original);
}

/// Leaves `parent` on master, where `mods/child` records the original
/// commit and is checked out there, with branch `side` recording a newer
/// one. Returns (original, newer).
fn side_branch_moves_the_pointer(fixture: &Fixture) -> (String, String) {
    let original = head_of(&fixture.child());
    run_git(&fixture.parent, &["checkout", "-q", "-b", "side"]);
    let newer = commit_in(&fixture.child(), "a.txt", "a\n");
    commit_all(&fixture.parent, "bump child");
    run_git(&fixture.parent, &["checkout", "-q", "master"]);
    run_git(
        &fixture.child(),
        &["checkout", "-q", "--detach", original.as_str()],
    );
    (original, newer)
}

#[test]
fn submodules_in_sync_follow_their_pointer_after_a_parent_checkout() {
    let fixture = fixture();
    let (_, newer) = side_branch_moves_the_pointer(&fixture);
    let parent = fixture.open_parent();

    let snapshot = parent
        .submodule_pointer_snapshot()
        .unwrap()
        .expect("the submodule is in sync on master");
    run_git(&fixture.parent, &["checkout", "-q", "side"]);
    let report = parent.follow_submodule_pointers(&snapshot).unwrap();
    assert_eq!(report.checked_out.len(), 1);
    assert_eq!(report.checked_out[0].commit.as_ref(), newer);
    assert_eq!(head_of(&fixture.child()), newer);

    // With `submodule.recurse` Git moves them itself.
    run_git(&fixture.parent, &["config", "submodule.recurse", "true"]);
    assert_eq!(parent.submodule_pointer_snapshot().unwrap(), None);
}

/// Commits `file` in `source` and records that commit for `mods/child`.
fn record_commit_of(fixture: &Fixture, source: &Path, file: &str) -> String {
    let commit = commit_in(source, file, "new\n");
    let pointer = format!("160000,{commit},mods/child");
    run_git(&fixture.parent, &["update-index", "--cacheinfo", &pointer]);
    run_git(&fixture.parent, &["commit", "-q", "-m", file]);
    commit
}

#[test]
fn a_missing_commit_is_fetched_only_from_an_approved_local_source() {
    if !in_isolated_submodule_config_of(
        module_path!(),
        "a_missing_commit_is_fetched_only_from_an_approved_local_source",
    ) {
        return;
    }
    let fixture = fixture();
    let (child, path) = (fixture.child(), Path::new("mods/child"));
    let root = fixture.parent.parent().unwrap();
    let replacement = root.join("replacement");
    run_git(root, &["clone", "-q", "child", "replacement"]);
    crate::git_cli::configure_test_commits(&replacement);
    let url = replacement.to_str().unwrap();
    run_git(&child, &["remote", "set-url", "origin", url]);
    // Git alone would allow the fetch.
    run_git(&child, &["config", "protocol.file.allow", "always"]);
    let original = head_of(&child);
    let parent = fixture.open_parent();
    let snapshot = parent.submodule_pointer_snapshot().unwrap().unwrap();
    let newer = record_commit_of(&fixture, &replacement, "a.txt");

    let report = parent.follow_submodule_pointers(&snapshot).unwrap();
    assert_eq!(report.awaiting_approval.len(), 1, "{report:?}");
    assert_eq!(report.awaiting_approval[0].commit.as_ref(), newer);
    assert!(report.checked_out.is_empty() && report.failed.is_empty());

    fs::write(child.join("child.txt"), "edited\n").unwrap();
    let error = parent
        .update_submodule_to_recorded(path, SubmoduleCheckoutPolicy::KeepWorkAndCheckOut)
        .expect_err("the source is not approved");
    assert!(
        matches!(error.kind(), ErrorKind::SubmoduleSourceNotApproved(_)),
        "{error:?}"
    );
    assert_eq!(git_stdout(&child, &["stash", "list"]), "");
    assert_eq!(
        fs::read_to_string(child.join("child.txt")).unwrap(),
        "edited\n"
    );
    assert_eq!(head_of(&child), original);
    let fetched = crate::git_cli::git_output(&child, &["cat-file", "-e", &newer]);
    assert!(!fetched.status.success(), "nothing was fetched");

    fs::write(child.join("child.txt"), "child\n").unwrap();
    let policy = RemoteUrlPolicy::default();
    let SubmoduleTrustDecision::Prompt { sources } =
        parent.check_submodule_load_trust(path, policy).unwrap()
    else {
        panic!("the source needs approval");
    };
    assert!(
        sources
            .iter()
            .any(|source| source.local_source_path == replacement)
    );
    parent
        .load_submodule_with_output(path, &sources, policy)
        .expect("approve the source");
    assert_eq!(head_of(&child), newer);

    // The approval is enough, whatever Git's own setting says.
    run_git(&child, &["config", "--unset", "protocol.file.allow"]);
    let snapshot = parent.submodule_pointer_snapshot().unwrap().unwrap();
    let followed = record_commit_of(&fixture, &replacement, "b.txt");
    let report = parent.follow_submodule_pointers(&snapshot).unwrap();
    assert_eq!(report.checked_out.len(), 1, "{report:?}");
    assert_eq!(head_of(&child), followed);
    let recorded = record_commit_of(&fixture, &replacement, "c.txt");
    parent
        .update_submodule_to_recorded(path, SubmoduleCheckoutPolicy::Guarded)
        .expect("update to the recorded commit");
    assert_eq!(head_of(&child), recorded);
}

#[test]
fn a_dirty_submodule_stays_put_when_its_pointer_moves() {
    let fixture = fixture();
    let (original, _) = side_branch_moves_the_pointer(&fixture);
    let parent = fixture.open_parent();
    let snapshot = parent.submodule_pointer_snapshot().unwrap().unwrap();
    fs::write(fixture.child().join("child.txt"), "edited\n").unwrap();
    run_git(&fixture.parent, &["checkout", "-q", "side"]);

    let report = parent.follow_submodule_pointers(&snapshot).unwrap();
    assert!(report.checked_out.is_empty());
    assert_eq!(report.left_with_changes.len(), 1);
    assert_eq!(head_of(&fixture.child()), original);
}

#[test]
fn a_submodule_moved_away_before_the_operation_does_not_follow() {
    let fixture = fixture();
    let (_, _) = side_branch_moves_the_pointer(&fixture);
    let own = commit_in(&fixture.child(), "mine.txt", "mine\n");
    let parent = fixture.open_parent();

    assert_eq!(
        parent.submodule_pointer_snapshot().unwrap(),
        None,
        "an out-of-sync checkout is the user's choice"
    );
    run_git(&fixture.parent, &["checkout", "-q", "side"]);
    assert_eq!(head_of(&fixture.child()), own);
}

#[test]
fn a_conflicted_submodule_is_not_discarded() {
    let fixture = fixture();
    let original = head_of(&fixture.child());
    run_git(&fixture.parent, &["checkout", "-q", "-b", "side"]);
    commit_in(&fixture.child(), "side.txt", "side\n");
    commit_all(&fixture.parent, "side bump");
    run_git(&fixture.parent, &["checkout", "-q", "master"]);
    run_git(
        &fixture.child(),
        &["checkout", "-q", "--detach", original.as_str()],
    );
    commit_in(&fixture.child(), "main.txt", "main\n");
    commit_all(&fixture.parent, "main bump");
    let merge = crate::git_cli::git_output(&fixture.parent, &["merge", "-q", "side"]);
    assert!(!merge.status.success(), "the pointers conflict");
    let checked_out = head_of(&fixture.child());

    let error = discard(&fixture.open_parent(), SubmoduleCheckoutPolicy::Guarded)
        .expect_err("a conflict is resolved, not discarded");
    assert_eq!(
        error.to_string(),
        "Cannot discard changes for conflicted submodules."
    );
    assert_eq!(head_of(&fixture.child()), checked_out);
}

#[test]
fn a_new_submodule_with_a_moved_checkout_goes_back_to_its_staged_pointer() {
    let fixture = fixture();
    let source = fixture.root.join("child");
    add_submodule_raw(&fixture.parent, &source, Path::new("libs/again"), None);
    let again = fixture.parent.join("libs/again");
    crate::git_cli::configure_submodule_test_commits(&again);
    let staged = recorded_in_index(&fixture.parent, "libs/again");
    commit_in(&again, "a.txt", "a\n");

    let report = fixture
        .open_parent()
        .discard_worktree_changes_with_submodules(
            &[Path::new("libs/again")],
            SubmoduleCheckoutPolicy::Guarded,
            gitcomet_core::submodule_checkout::DiscardTarget::Index,
        )
        .expect("the moved commit stays on master");
    assert_eq!(report.checked_out.len(), 1);
    assert_eq!(head_of(&again), staged);
    assert_eq!(
        recorded_in_index(&fixture.parent, "libs/again"),
        staged,
        "the new submodule stays staged"
    );
}

use super::git_flow_finish::{
    Fixture, clean, commit, completed, config_value, conflicting_feature, continued, exists,
    finish, fixture, head_branch, open, parents, paused, preview, refusal, rev, snapshot,
    stopped_at_conflicts, topic,
};
use crate::git_cli::{git_output, git_stdout, run_git};
use gitcomet_core::git_flow::finish::MergeMethod;
use gitcomet_core::git_flow::record::FlowPause;
use gitcomet_core::git_flow::run::{
    FlowOutcome, FlowRefusal, abort_operation, continue_operation, undo_finish,
};
use gitcomet_core::services::CancellationToken;
use gitcomet_core::submodule_push::SubmodulePushGuard;
use gitcomet_core::test_support::script::write_executable;
use std::fs;
use std::path::Path;

fn feature(repo: &Path) {
    topic(repo, "feature/x", "develop", &[("x", "1\n"), ("y", "2\n")]);
}

#[test]
fn a_second_open_of_the_worktree_cannot_start_a_run_during_a_pre_hook() {
    let fixture = fixture();
    let repo = &fixture.repo;
    feature(repo);
    let path = repo.clone();
    let outer = super::git_flow_finish::CutOff {
        inner: open(repo),
        saves: std::sync::atomic::AtomicUsize::new(usize::MAX),
        cancel_after_post_hook: None,
        during_pre_hook: Some(Box::new(move || {
            let nested = finish(&path, "feature/x", |_| {});
            assert_eq!(refusal(nested.unwrap_err()), FlowRefusal::OperationBusy);
            assert!(exists(&path, "feature/x"));
            assert!(snapshot(&path).paused.is_none());
        })),
    };
    completed(super::git_flow_finish::finish_with(
        &outer,
        "feature/x",
        |_| {},
    ));
    assert!(!exists(repo, "feature/x"));
    assert!(clean(repo));
}

#[test]
fn no_commit_merge_options_cannot_leave_only_staged_changes_after_finish() {
    let fixture = fixture();
    let repo = &fixture.repo;
    feature(repo);
    let source = rev(repo, "feature/x");
    run_git(
        repo,
        &["config", "branch.develop.mergeOptions", "--no-commit"],
    );
    completed(finish(repo, "feature/x", |_| {}));
    assert!(parents(repo, "develop").contains(&source));
    assert!(clean(repo));
    assert!(!exists(repo, "MERGE_HEAD"));
}

#[test]
fn continue_commits_a_staged_merge_after_its_hook_failed() {
    let fixture = fixture();
    let repo = &fixture.repo;
    feature(repo);
    let source = rev(repo, "feature/x");
    let hook = repo.join(".git/hooks/pre-merge-commit");
    write_executable(&hook, "#!/bin/sh\nexit 1\n");
    assert!(finish(repo, "feature/x", |_| {}).is_err());
    assert_eq!(rev(repo, "MERGE_HEAD"), source);
    assert_eq!(paused(repo), Some(FlowPause::Merge));
    fs::remove_file(hook).unwrap();
    continued(repo);
    assert_eq!(parents(repo, "develop")[1], source);
    assert!(!exists(repo, "feature/x"));
    assert!(clean(repo));
}

#[test]
fn neither_recovery_command_takes_over_a_different_merge_on_the_same_branch() {
    let fixture = fixture();
    let repo = &fixture.repo;
    conflicting_feature(repo);
    stopped_at_conflicts(finish(repo, "feature/x", |_| {}));
    run_git(repo, &["merge", "--abort"]);
    run_git(repo, &["checkout", "-qb", "unrelated"]);
    commit(repo, "extra", "unrelated\n", "unrelated");
    run_git(repo, &["checkout", "-q", "develop"]);
    run_git(repo, &["merge", "--no-ff", "--no-commit", "unrelated"]);
    let head = rev(repo, "MERGE_HEAD");
    let opened = open(repo);
    assert!(
        continue_operation(
            opened.as_ref(),
            SubmodulePushGuard::Check,
            &CancellationToken::new()
        )
        .is_err()
    );
    assert!(abort_operation(opened.as_ref(), &CancellationToken::new()).is_err());
    assert_eq!(rev(repo, "MERGE_HEAD"), head);
    assert_eq!(paused(repo), Some(FlowPause::Merge));
}

#[test]
fn abort_refuses_a_replacement_rebase() {
    let fixture = fixture();
    let repo = &fixture.repo;
    conflicting_feature(repo);
    assert!(finish(repo, "feature/x", |options| options.rebase_first = true).is_err());
    run_git(repo, &["rebase", "--abort"]);
    run_git(repo, &["checkout", "-qb", "unrelated"]);
    assert!(!git_output(repo, &["rebase", "develop"]).status.success());
    assert!(abort_operation(open(repo).as_ref(), &CancellationToken::new()).is_err());
    assert!(repo.join(".git/rebase-merge").exists());
    assert_eq!(paused(repo), Some(FlowPause::Rebase));
}

#[test]
fn abort_does_not_discard_a_replacement_squash_touching_the_same_file() {
    let fixture = fixture();
    let repo = &fixture.repo;
    squash_conflict(repo);
    run_git(repo, &["reset", "--merge", "HEAD"]);
    topic(repo, "feature/y", "develop^", &[("a.txt", "other\n")]);
    run_git(repo, &["checkout", "-q", "develop"]);
    assert!(
        !git_output(repo, &["merge", "--squash", "feature/y"])
            .status
            .success()
    );
    let before = git_stdout(repo, &["ls-files", "-u"]);
    assert!(!before.is_empty());
    assert!(abort_operation(open(repo).as_ref(), &CancellationToken::new()).is_err());
    assert_eq!(git_stdout(repo, &["ls-files", "-u"]), before);
    assert_eq!(head_branch(repo), "develop");
}

#[test]
fn an_unrelated_merge_cannot_be_consumed_by_continue_after_a_push_failure() {
    let fixture = rejected_push("feature/x");
    let repo = &fixture.repo;
    run_git(repo, &["checkout", "-qb", "unrelated"]);
    commit(repo, "extra", "unrelated\n", "unrelated");
    run_git(repo, &["checkout", "-q", "develop"]);
    run_git(repo, &["merge", "--no-ff", "--no-commit", "unrelated"]);
    let head = rev(repo, "MERGE_HEAD");
    let remote = rev(&fixture.remote, "develop");
    assert!(
        continue_operation(
            open(repo).as_ref(),
            SubmodulePushGuard::Check,
            &CancellationToken::new()
        )
        .is_err()
    );
    assert_eq!(rev(repo, "MERGE_HEAD"), head);
    assert_eq!(rev(&fixture.remote, "develop"), remote);
    assert_eq!(paused(repo), Some(FlowPause::Push));
}

#[test]
fn abort_keeps_newly_staged_files_during_a_squash_conflict() {
    let fixture = fixture();
    let repo = &fixture.repo;
    squash_conflict(repo);
    fs::write(repo.join("extra"), "unrelated\n").unwrap();
    run_git(repo, &["add", "extra"]);
    assert!(abort_operation(open(repo).as_ref(), &CancellationToken::new()).is_err());
    assert_eq!(git_stdout(repo, &["show", ":extra"]).trim(), "unrelated");
}

#[test]
fn rejected_squash_commit_is_retried_without_reapplying_the_squash() {
    let fixture = fixture();
    let repo = &fixture.repo;
    feature(repo);
    let hook = repo.join(".git/hooks/pre-commit");
    write_executable(&hook, "#!/bin/sh\nexit 1\n");
    assert!(
        finish(repo, "feature/x", |options| options.method =
            MergeMethod::Squash)
        .is_err()
    );
    assert_eq!(paused(repo), Some(FlowPause::Squash));
    fs::remove_file(hook).unwrap();
    continued(repo);
    assert!(!exists(repo, "feature/x"));
    assert_eq!(git_stdout(repo, &["show", "develop:y"]).trim(), "2");
}

fn squash_conflict(repo: &Path) {
    conflicting_feature(repo);
    stopped_at_conflicts(finish(repo, "feature/x", |options| {
        options.method = MergeMethod::Squash;
    }));
}

#[test]
fn abort_cannot_reset_another_branch_after_a_manual_squash_commit() {
    let fixture = fixture();
    let repo = &fixture.repo;
    squash_conflict(repo);
    commit(repo, "a.txt", "resolved\n", "manual squash");
    run_git(repo, &["checkout", "-q", "main"]);
    commit(repo, "work", "unrelated\n", "unrelated");
    let before = rev(repo, "main");
    let aborted = abort_operation(open(repo).as_ref(), &CancellationToken::new());
    assert_eq!(rev(repo, "main"), before);
    assert_eq!(head_branch(repo), "main");
    assert!(aborted.is_err());
    assert_eq!(paused(repo), Some(FlowPause::Squash));
}

#[test]
fn abort_cannot_discard_new_edits_after_the_squash_was_reset() {
    let fixture = fixture();
    let repo = &fixture.repo;
    squash_conflict(repo);
    run_git(repo, &["reset", "--hard", "HEAD"]);
    fs::write(repo.join("a.txt"), "new work\n").unwrap();
    let aborted = abort_operation(open(repo).as_ref(), &CancellationToken::new());
    assert_eq!(
        fs::read_to_string(repo.join("a.txt")).unwrap(),
        "new work\n"
    );
    assert!(aborted.is_err());
}

#[test]
fn continue_does_not_count_an_unrelated_commit_as_a_squash() {
    let fixture = fixture();
    let repo = &fixture.repo;
    squash_conflict(repo);
    let tip = rev(repo, "feature/x");
    run_git(repo, &["reset", "--hard", "HEAD"]);
    commit(repo, "unrelated", "new work\n", "unrelated");
    let before = rev(repo, "develop");
    let result = continue_operation(
        open(repo).as_ref(),
        SubmodulePushGuard::Check,
        &CancellationToken::new(),
    );
    assert!(result.is_err(), "{result:?}");
    assert_eq!(rev(repo, "feature/x"), tip);
    assert_eq!(rev(repo, "develop"), before);
}

#[test]
fn rebase_does_not_move_an_unplanned_intermediate_branch() {
    let fixture = fixture();
    let repo = &fixture.repo;
    feature(repo);
    run_git(repo, &["branch", "keep", "HEAD^"]);
    let keep = rev(repo, "keep");
    run_git(repo, &["checkout", "-q", "develop"]);
    commit(repo, "d", "moved\n", "develop moved");
    run_git(repo, &["checkout", "-q", "feature/x"]);
    run_git(repo, &["config", "rebase.updateRefs", "true"]);
    completed(finish(repo, "feature/x", |options| {
        options.rebase_first = true;
        options.method = MergeMethod::FastForwardOnly;
    }));
    assert_eq!(rev(repo, "keep"), keep);
}

#[test]
fn publication_ignores_follow_tags() {
    let fixture = fixture();
    let repo = &fixture.repo;
    feature(repo);
    run_git(repo, &["config", "push.followTags", "true"]);
    run_git(repo, &["tag", "-am", "private", "private"]);
    completed(finish(repo, "feature/x", |options| options.push = true));
    assert_eq!(rev(repo, "develop"), rev(&fixture.remote, "develop"));
    assert!(!exists(&fixture.remote, "refs/tags/private"));
}

fn rejected_push(branch: &str) -> Fixture {
    let fixture = fixture();
    let hook = fixture.remote.join("hooks/pre-receive");
    write_executable(&hook, "#!/bin/sh\nexit 1\n");
    topic(&fixture.repo, branch, "develop", &[("x", "topic\n")]);
    let outcome = finish(&fixture.repo, branch, |options| options.push = true).unwrap();
    assert!(matches!(outcome, FlowOutcome::PushFailed { .. }));
    fs::remove_file(hook).unwrap();
    fixture
}

#[test]
fn only_a_reviewed_push_may_replace_a_newer_remote_tip() {
    let fixture = fixture();
    let repo = &fixture.repo;
    run_git(repo, &["checkout", "-qb", "newer", "develop"]);
    commit(repo, "new", "remote work\n", "remote only");
    run_git(repo, &["push", "origin", "newer:develop"]);
    let remote = rev(&fixture.remote, "develop");
    let hook = fixture.remote.join("hooks/pre-receive");
    write_executable(&hook, "#!/bin/sh\nexit 1\n");
    feature(repo);
    let result = finish(repo, "feature/x", |options| {
        options.fast_forward_stale = false;
        options.push = true;
    })
    .unwrap();
    assert!(matches!(result, FlowOutcome::PushFailed { .. }));
    fs::remove_file(hook).unwrap();

    let handle = open(repo);
    let token = CancellationToken::new();
    let inputs = handle.git_flow_inputs(&token).unwrap();
    let saved = inputs.state_files.own_operation.unwrap();
    let mut legacy: serde_json::Value = serde_json::from_slice(&saved).unwrap();
    let last = legacy["plan"]["steps"]
        .as_array_mut()
        .unwrap()
        .last_mut()
        .unwrap();
    last["push"]["branches"][0]
        .as_object_mut()
        .unwrap()
        .remove("allow_non_fast_forward");
    handle
        .store_git_flow_operation(Some(&legacy.to_string()))
        .unwrap();
    let result = continue_operation(handle.as_ref(), SubmodulePushGuard::Check, &token).unwrap();
    assert_eq!(rev(&fixture.remote, "develop"), remote);
    assert!(matches!(result, FlowOutcome::PushFailed { .. }));

    handle
        .store_git_flow_operation(Some(std::str::from_utf8(&saved).unwrap()))
        .unwrap();
    continued(repo);
    assert_eq!(rev(&fixture.remote, "develop"), rev(repo, "develop"));
}

#[test]
fn retry_does_not_publish_new_local_work() {
    let fixture = rejected_push("feature/x");
    let repo = &fixture.repo;
    let before = rev(&fixture.remote, "develop");
    commit(repo, "new", "private\n", "unrelated");
    let local = rev(repo, "develop");
    let _ = continue_operation(
        open(repo).as_ref(),
        SubmodulePushGuard::Check,
        &CancellationToken::new(),
    );
    assert_eq!(rev(&fixture.remote, "develop"), before);
    assert_eq!(rev(repo, "develop"), local);
    assert_eq!(paused(repo), Some(FlowPause::Push));
}

#[test]
fn retry_does_not_publish_a_replacement_tag_on_the_same_commit() {
    let fixture = rejected_push("release/1.4");
    let repo = &fixture.repo;
    let original = rev(repo, "v1.4");
    run_git(repo, &["tag", "-fam", "replacement", "v1.4", "main"]);
    assert_ne!(rev(repo, "v1.4"), original);
    let _ = continue_operation(
        open(repo).as_ref(),
        SubmodulePushGuard::Check,
        &CancellationToken::new(),
    );
    assert!(!exists(&fixture.remote, "v1.4"));
    assert_eq!(paused(repo), Some(FlowPause::Push));
}

#[test]
fn abort_of_a_rejected_push_leaves_an_independent_merge_alone() {
    let fixture = rejected_push("feature/x");
    let repo = &fixture.repo;
    run_git(repo, &["checkout", "-qb", "other", "main"]);
    commit(repo, "x", "other\n", "other work");
    run_git(repo, &["checkout", "-q", "develop"]);
    assert!(!git_output(repo, &["merge", "other"]).status.success());
    let index = git_stdout(repo, &["ls-files", "-u"]);
    assert!(!index.is_empty());
    let aborted = abort_operation(open(repo).as_ref(), &CancellationToken::new());
    assert_eq!(git_stdout(repo, &["ls-files", "-u"]), index);
    assert_eq!(rev(repo, "MERGE_HEAD"), rev(repo, "other"));
    assert!(aborted.is_err());
    assert_eq!(paused(repo), Some(FlowPause::Push));
}

#[test]
fn a_missing_tag_never_resolves_to_another_tag_with_a_similar_name() {
    for refs in ["files", "reftable"] {
        if refs == "reftable" && !crate::formats::reftable_available() {
            continue;
        }
        let dir = crate::formats::fixture("sha1", refs);
        let repo = dir.path();
        commit(repo, "a", "initial\n", "base");
        run_git(repo, &["tag", "-am", "release", "v1"]);
        let opened = open(repo);
        let object = opened.git_flow_tag_object("v1").unwrap().unwrap();
        let other = "refs/tags/refs/tags/v1";
        run_git(repo, &["update-ref", other, object.as_ref()]);
        run_git(repo, &["update-ref", "-d", "refs/tags/v1"]);
        assert_eq!(opened.git_flow_tag_object("v1").unwrap(), None, "{refs}");
        assert!(!opened.delete_git_flow_tag("v1", &object).unwrap());
        assert_eq!(rev(repo, other), object.as_ref());
    }
}

#[test]
fn undo_keeps_a_replacement_tag_pointing_to_the_same_commit() {
    let fixture = fixture();
    let repo = &fixture.repo;
    topic(repo, "release/1.4", "develop", &[("r", "release\n")]);
    completed(finish(repo, "release/1.4", |_| {}));
    let created = rev(repo, "v1.4");
    run_git(repo, &["tag", "-fam", "new signature", "v1.4", "main"]);
    let replacement = rev(repo, "v1.4");
    assert_ne!(created, replacement);
    undo_finish(open(repo).as_ref(), &CancellationToken::new()).unwrap();
    assert_eq!(rev(repo, "v1.4"), replacement);
}

#[test]
fn invalid_tag_names_are_blocked_in_the_preview() {
    let fixture = fixture();
    let repo = &fixture.repo;
    topic(repo, "release/1.4", "develop", &[("r", "release\n")]);
    for name in [
        "",
        "a b",
        "foo..bar",
        ".hidden",
        "a/b.lock",
        "a@{b",
        "trailing.",
        "-flag",
    ] {
        let (_, plan) = preview(open(repo).as_ref(), "release/1.4", |options| {
            options.tag.as_mut().unwrap().name = name.to_owned();
        });
        assert!(plan.is_err(), "{name:?} produced {plan:?}");
    }
}

#[test]
fn undo_restores_the_managed_worktree_and_custom_base_keys() {
    let fixture = fixture();
    let repo = &fixture.repo;
    run_git(repo, &["branch", "team", "develop"]);
    topic(repo, "feature/x", "team", &[("x", "feature\n")]);
    let key = "gitflow.worktree.feature/x.managed";
    run_git(repo, &["config", key, "true"]);
    completed(finish(repo, "feature/x", |_| {}));
    assert!(config_value(repo, key).is_none());
    undo_finish(open(repo).as_ref(), &CancellationToken::new()).unwrap();
    assert_eq!(
        config_value(repo, "gitflow.branch.feature/x.base").as_deref(),
        Some("team")
    );
    assert_eq!(config_value(repo, key).as_deref(), Some("true"));
}

#[test]
fn abort_recovers_a_deletion_interrupted_before_its_completion_was_saved() {
    let fixture = fixture();
    let repo = &fixture.repo;
    run_git(repo, &["branch", "team", "develop"]);
    topic(repo, "feature/x", "team", &[("x", "feature\n")]);
    let tip = rev(repo, "feature/x");
    let key = "gitflow.worktree.feature/x.managed";
    run_git(repo, &["config", key, "true"]);
    let inner = open(repo);
    let plan = preview(inner.as_ref(), "feature/x", |_| {}).1.unwrap();
    let delete = plan
        .steps
        .iter()
        .position(|step| {
            matches!(
                step,
                gitcomet_core::git_flow::plan::FlowStep::DeleteBranch { .. }
            )
        })
        .unwrap();
    let cut = super::git_flow_finish::CutOff {
        inner,
        saves: std::sync::atomic::AtomicUsize::new(delete + 2),
        during_pre_hook: None,
        cancel_after_post_hook: None,
    };
    assert!(super::git_flow_finish::finish_with(&cut, "feature/x", |_| {}).is_err());
    assert!(!exists(repo, "feature/x"));
    abort_operation(open(repo).as_ref(), &CancellationToken::new()).unwrap();
    assert!(exists(repo, "feature/x"));
    assert_eq!(rev(repo, "feature/x"), tip);
    assert_eq!(
        config_value(repo, "gitflow.branch.feature/x.base").as_deref(),
        Some("team")
    );
    assert_eq!(config_value(repo, key).as_deref(), Some("true"));
}

#[test]
fn cleanup_will_not_delete_an_unmerged_branch_if_the_destination_was_reset() {
    for method in [MergeMethod::MergeCommit, MergeMethod::Squash] {
        let fixture = fixture();
        let repo = &fixture.repo;
        feature(repo);
        let before = rev(repo, "develop");
        let tip = rev(repo, "feature/x");
        let lock = repo.join(".git/refs/heads/feature/x.lock");
        fs::write(&lock, "").unwrap();
        assert!(finish(repo, "feature/x", |options| options.method = method).is_err());
        fs::remove_file(lock).unwrap();
        assert_ne!(rev(repo, "develop"), before);
        run_git(repo, &["reset", "--hard", &before]);
        let result = continue_operation(
            open(repo).as_ref(),
            SubmodulePushGuard::Check,
            &CancellationToken::new(),
        );
        assert!(exists(repo, "feature/x"), "{method:?} {result:?}");
        assert_eq!(rev(repo, "feature/x"), tip);
        assert_eq!(
            refusal(result.unwrap_err()),
            FlowRefusal::IntegrationMissing {
                branch: "feature/x".into(),
                into: "develop".into(),
            }
        );
    }
}

#[test]
fn a_locked_branch_does_not_lose_base_or_managed_keys() {
    let fixture = fixture();
    let repo = &fixture.repo;
    run_git(repo, &["branch", "team", "develop"]);
    topic(repo, "feature/x", "team", &[("x", "feature\n")]);
    let key = "gitflow.worktree.feature/x.managed";
    run_git(repo, &["config", key, "true"]);
    let lock = repo.join(".git/refs/heads/feature/x.lock");
    fs::write(&lock, "").unwrap();
    assert!(finish(repo, "feature/x", |_| {}).is_err());
    fs::remove_file(lock).unwrap();
    assert!(exists(repo, "feature/x"));
    abort_operation(open(repo).as_ref(), &CancellationToken::new()).unwrap();
    assert_eq!(
        config_value(repo, "gitflow.branch.feature/x.base").as_deref(),
        Some("team")
    );
    assert_eq!(config_value(repo, key).as_deref(), Some("true"));
}

#[test]
fn fast_forward_only_allows_an_already_integrated_feature() {
    let fixture = fixture();
    let repo = &fixture.repo;
    feature(repo);
    run_git(repo, &["checkout", "-q", "develop"]);
    run_git(repo, &["merge", "--ff-only", "feature/x"]);
    commit(repo, "d", "newer\n", "newer");
    let before = rev(repo, "develop");
    completed(finish(repo, "feature/x", |options| {
        options.method = MergeMethod::FastForwardOnly
    }));
    assert_eq!(rev(repo, "develop"), before);
    assert!(!exists(repo, "feature/x"));
}

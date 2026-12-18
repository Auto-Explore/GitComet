use super::git_flow_finish::{
    clean, commit, continued, exists, fixture, head_branch, open, parents, rev, topic,
};
use crate::git_cli::run_git;
use gitcomet_core::git_flow::run::{abort_operation, continue_operation};
use gitcomet_core::services::CancellationToken;
use gitcomet_core::submodule_push::SubmodulePushGuard;
use std::fs;
use std::path::Path;

const NEXT: &str = ".git/gitflow/state/merge.json";
const AVH: &str = ".git/.gitflow/MERGE_BASE";

fn state(repo: &Path, path: &str, data: &str) {
    let file = repo.join(path);
    fs::create_dir_all(file.parent().unwrap()).unwrap();
    fs::write(file, data).unwrap();
}

fn next(repo: &Path, parent: &str, method: &str, step: &str) {
    state(
        repo,
        NEXT,
        &format!(
            r#"{{"action":"finish","branchType":"feature","currentStep":"{step}","parentBranch":"{parent}","mergeStrategy":"{method}","fullBranchName":"feature/x","squashMessage":"squashed"}}"#
        ),
    );
}

fn pending(repo: &Path, parent: &str) {
    topic(repo, "feature/x", "develop", &[("x", "feature\n")]);
    run_git(repo, &["checkout", "-q", parent]);
    run_git(repo, &["merge", "--no-ff", "--no-commit", "feature/x"]);
}

#[test]
fn a_foreign_finish_never_publishes_based_on_local_push_defaults() {
    let fixture = fixture();
    let repo = &fixture.repo;
    run_git(repo, &["config", "gitflow.feature.finish.push", "true"]);
    run_git(repo, &["checkout", "-qb", "newer", "develop"]);
    commit(repo, "remote", "only on origin\n", "remote work");
    run_git(repo, &["push", "origin", "newer:develop"]);
    let remote = rev(&fixture.remote, "develop");
    assert_eq!(rev(repo, "origin/develop"), remote);
    pending(repo, "develop");
    next(repo, "develop", "merge", "merge");
    continued(repo);
    assert_eq!(rev(&fixture.remote, "develop"), remote);
    assert_ne!(rev(repo, "develop"), remote);
}

#[test]
fn both_tools_finish_only_on_the_recorded_parent() {
    for avh in [true, false] {
        let fixture = fixture();
        let repo = &fixture.repo;
        run_git(repo, &["branch", "custom", "develop"]);
        pending(repo, "custom");
        let before = rev(repo, "develop");
        let feature = rev(repo, "feature/x");
        if avh {
            state(repo, AVH, "custom\n");
        } else {
            next(repo, "custom", "merge", "merge");
        }
        continued(repo);
        assert_eq!(parents(repo, "custom")[1], feature);
        assert_eq!(rev(repo, "develop"), before, "AVH {avh}");
        assert_eq!(head_branch(repo), "custom");
    }
}

#[test]
fn a_different_active_merge_cannot_be_claimed_by_a_foreign_finish() {
    for abort in [false, true] {
        let fixture = fixture();
        let repo = &fixture.repo;
        pending(repo, "main");
        let before = rev(repo, "main");
        next(repo, "develop", "merge", "merge");
        let repo_handle = open(repo);
        let token = CancellationToken::new();
        if abort {
            assert!(abort_operation(repo_handle.as_ref(), &token).is_err());
        } else {
            assert!(
                continue_operation(repo_handle.as_ref(), SubmodulePushGuard::Check, &token)
                    .is_err()
            );
        }
        assert_eq!(rev(repo, "main"), before);
        assert!(exists(repo, "MERGE_HEAD"));
        assert!(repo.join(NEXT).exists());
    }
}

#[test]
fn a_bad_tag_in_a_paused_release_is_reported_before_committing_the_merge() {
    let fixture = fixture();
    let repo = &fixture.repo;
    topic(repo, "release/1", "develop", &[("x", "release\n")]);
    run_git(repo, &["checkout", "-q", "main"]);
    let before = rev(repo, "main");
    run_git(repo, &["merge", "--no-ff", "--no-commit", "release/1"]);
    state(
        repo,
        NEXT,
        r#"{"action":"finish","branchType":"release","currentStep":"merge","parentBranch":"main","mergeStrategy":"merge","fullBranchName":"release/1","shouldTag":true,"tagName":"bad tag"}"#,
    );
    let error = continue_operation(
        open(repo).as_ref(),
        SubmodulePushGuard::Check,
        &CancellationToken::new(),
    )
    .unwrap_err();
    assert_eq!(rev(repo, "main"), before);
    assert!(error.to_string().contains("bad tag"), "{error}");
    assert!(exists(repo, "MERGE_HEAD"));
    assert!(repo.join(NEXT).exists());
    abort_operation(open(repo).as_ref(), &CancellationToken::new()).unwrap();
    assert!(!exists(repo, "MERGE_HEAD"));
}

#[test]
fn a_next_finish_leaves_completed_children_untouched_and_updates_remaining_children() {
    let fixture = fixture();
    let repo = &fixture.repo;
    run_git(repo, &["branch", "child", "main"]);
    pending(repo, "main");
    run_git(repo, &["commit", "-qm", "integrate"]);
    let completed = rev(repo, "develop");
    state(
        repo,
        NEXT,
        r#"{"action":"finish","branchType":"feature","currentStep":"update_children","parentBranch":"main","mergeStrategy":"merge","fullBranchName":"feature/x","childBranches":["develop","child"],"updatedBranches":["develop"],"currentChildBranch":"child"}"#,
    );
    continued(repo);
    assert_eq!(rev(repo, "develop"), completed);
    assert_eq!(parents(repo, "child")[1], rev(repo, "main"));
}

#[test]
fn a_foreign_squash_cannot_take_over_another_topic() {
    let fixture = fixture();
    let repo = &fixture.repo;
    topic(repo, "feature/x", "develop", &[("x", "feature\n")]);
    topic(repo, "feature/y", "develop", &[("y", "unrelated\n")]);
    run_git(repo, &["checkout", "-q", "develop"]);
    let before = rev(repo, "develop");
    run_git(repo, &["merge", "--squash", "feature/y"]);
    next(repo, "develop", "squash", "merge");
    assert!(
        continue_operation(
            open(repo).as_ref(),
            SubmodulePushGuard::Check,
            &CancellationToken::new()
        )
        .is_err()
    );
    assert_eq!(rev(repo, "develop"), before);
    assert!(exists(repo, "feature/x"));
    assert!(repo.join(NEXT).exists());
}

#[test]
fn a_foreign_squash_is_committed_exactly_once() {
    for step in ["merge", "create_tag", "delete_branch"] {
        let fixture = fixture();
        let repo = &fixture.repo;
        topic(repo, "feature/x", "develop", &[("x", "feature\n")]);
        run_git(repo, &["checkout", "-q", "develop"]);
        let before = rev(repo, "develop");
        run_git(repo, &["merge", "--squash", "feature/x"]);
        if step != "merge" {
            run_git(repo, &["commit", "-qm", "squashed"]);
        }
        next(repo, "develop", "squash", step);
        continued(repo);
        assert_eq!(parents(repo, "develop"), [before]);
        assert!(!exists(repo, "feature/x"));
        assert!(!repo.join(NEXT).exists());
        assert!(clean(repo));
    }
}

#[test]
fn continuing_or_aborting_avh_preserves_an_unrelated_next_record() {
    for abort in [true, false] {
        let fixture = fixture();
        let repo = &fixture.repo;
        pending(repo, "develop");
        state(repo, AVH, "develop\n");
        let other = r#"{"action":"update","fullBranchName":"other"}"#;
        state(repo, NEXT, other);
        if abort {
            abort_operation(open(repo).as_ref(), &CancellationToken::new()).unwrap();
        } else {
            continued(repo);
        }
        assert!(!repo.join(AVH).exists());
        assert_eq!(fs::read_to_string(repo.join(NEXT)).unwrap(), other);
    }
}

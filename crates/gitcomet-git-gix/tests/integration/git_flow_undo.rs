//! Undoing a Git Flow finish, and each condition that withholds Undo.

use crate::git_cli::run_git;
use crate::git_flow_finish::{
    clean, commit, completed, config_value, exists, feature_in_its_own_worktree, finish, fixture,
    head_branch, open, read_config, refusal, rev, snapshot, topic,
};
use gitcomet_core::error::Error;
use gitcomet_core::git_flow::facts::gather;
use gitcomet_core::git_flow::plan::{FlowOptions, StartOptions, start_plan};
use gitcomet_core::git_flow::record::FlowOperationRecord;
use gitcomet_core::git_flow::run::{FlowRefusal, execute, undo_finish};
use gitcomet_core::git_flow::undo::{FinishUndo, UndoWithheld};
use gitcomet_core::path_utils::canonicalize_or_original;
use gitcomet_core::services::{CancellationToken, CommandOutput};
use gitcomet_core::submodule_push::SubmodulePushGuard;
use std::path::Path;

fn undo(repo: &Path) -> Result<CommandOutput, Error> {
    undo_finish(open(repo).as_ref(), &CancellationToken::new())
}

fn withheld(repo: &Path) -> UndoWithheld {
    match refusal(undo(repo).unwrap_err()) {
        FlowRefusal::UndoWithheld(reason) => reason,
        other => panic!("expected Undo to be withheld, got {other:?}"),
    }
}

/// The refs and HEAD, to show a refused Undo changed nothing.
fn refs(repo: &Path) -> String {
    crate::git_cli::git_stdout(repo, &["for-each-ref", "--format=%(refname) %(objectname)"])
        + &head_branch(repo)
}

#[test]
fn undo_puts_a_release_finish_back() {
    let fixture = fixture();
    let repo = &fixture.repo;
    topic(repo, "release/1.4", "develop", &[("r.txt", "1.4\n")]);
    let (main, develop, tip) = (
        rev(repo, "main"),
        rev(repo, "develop"),
        rev(repo, "release/1.4"),
    );
    completed(finish(repo, "release/1.4", |_| {}));
    assert!(exists(repo, "refs/tags/v1.4"));
    assert_eq!(
        snapshot(repo).undo.map(|undo| undo.branch),
        Some("release/1.4".to_owned())
    );

    undo(repo).unwrap();

    assert_eq!(rev(repo, "main"), main);
    assert_eq!(rev(repo, "develop"), develop);
    assert_eq!(rev(repo, "release/1.4"), tip);
    assert!(!exists(repo, "refs/tags/v1.4"));
    assert_eq!(
        config_value(repo, "gitflow.branch.release/1.4.base").as_deref(),
        Some("develop")
    );
    assert_eq!(head_branch(repo), "release/1.4");
    assert!(clean(repo));
    assert_eq!(snapshot(repo).undo, None);
    assert_eq!(withheld(repo), UndoWithheld::NoFinish);
}

#[test]
fn undo_recreates_a_rebased_branch_at_its_tip_before_the_rebase() {
    let fixture = fixture();
    let repo = &fixture.repo;
    topic(repo, "feature/x", "develop", &[("f.txt", "1\n")]);
    run_git(repo, &["checkout", "-q", "develop"]);
    commit(repo, "d.txt", "1\n", "develop moves on");
    let (develop, tip) = (rev(repo, "develop"), rev(repo, "feature/x"));
    completed(finish(repo, "feature/x", |options| {
        options.rebase_first = true;
    }));
    assert_ne!(rev(repo, "develop"), develop);

    undo(repo).unwrap();

    assert_eq!(rev(repo, "develop"), develop);
    assert_eq!(rev(repo, "feature/x"), tip);
    assert_eq!(head_branch(repo), "feature/x");
}

#[test]
fn a_locked_tag_leaves_a_retryable_undo_and_blocks_new_runs_until_recovery() {
    let fixture = fixture();
    let repo = &fixture.repo;
    topic(repo, "release/1.4", "develop", &[("r", "release\n")]);
    completed(finish(repo, "release/1.4", |_| {}));
    let lock = repo.join(".git/refs/tags/v1.4.lock");
    std::fs::write(&lock, "").unwrap();
    assert!(undo(repo).is_err());
    assert!(exists(repo, "release/1.4"));
    assert!(exists(repo, "v1.4"));
    std::fs::remove_file(lock).unwrap();
    let handle = open(repo);
    let config = read_config(handle.as_ref());
    let feature = config
        .topics
        .iter()
        .find(|topic| topic.id == "feature")
        .unwrap();
    let options = StartOptions::new(feature, "new");
    let token = CancellationToken::new();
    let facts = gather(handle.as_ref(), &config, &options.facts_request(), &token).unwrap();
    let plan = start_plan(&config, &facts, &options).unwrap();
    assert!(
        execute(
            handle.as_ref(),
            &FlowOptions::Start(options),
            &plan,
            SubmodulePushGuard::Check,
            &token
        )
        .is_err()
    );
    undo(repo).unwrap();
    assert!(!exists(repo, "v1.4"));
    assert_eq!(head_branch(repo), "release/1.4");
}

#[test]
fn undo_completes_a_restore_cut_off_after_its_journal() {
    let fixture = fixture();
    let repo = &fixture.repo;
    topic(repo, "release/1.4", "develop", &[("r.txt", "1.4\n")]);
    let (main, develop) = (rev(repo, "main"), rev(repo, "develop"));
    completed(finish(repo, "release/1.4", |_| {}));
    let handle = open(repo);
    let inputs = handle.git_flow_inputs(&CancellationToken::new()).unwrap();
    let mut record =
        FlowOperationRecord::parse(&inputs.state_files.own_operation.unwrap()).unwrap();
    record.restoring = Some(FinishUndo::of(&record).unwrap().moved);
    handle
        .store_git_flow_operation(Some(&record.to_json().unwrap()))
        .unwrap();
    run_git(repo, &["update-ref", "refs/heads/main", &main]);

    undo(repo).unwrap();

    assert_eq!(rev(repo, "main"), main);
    assert_eq!(rev(repo, "develop"), develop);
    assert!(exists(repo, "refs/heads/release/1.4"));
    assert!(!exists(repo, "refs/tags/v1.4"));
}

#[test]
fn undo_is_withheld_after_a_push_and_changes_nothing() {
    let fixture = fixture();
    let repo = &fixture.repo;
    topic(repo, "feature/x", "develop", &[("f.txt", "1\n")]);
    completed(finish(repo, "feature/x", |options| options.push = true));
    let before = refs(repo);

    assert_eq!(snapshot(repo).undo, None);
    assert_eq!(withheld(repo), UndoWithheld::Pushed);
    assert_eq!(refs(repo), before);
}

#[test]
fn undo_is_withheld_after_the_finish_removed_the_branch_worktree() {
    let fixture = fixture();
    let repo = &fixture.repo;
    let worktree = canonicalize_or_original(feature_in_its_own_worktree(repo, true));
    completed(finish(repo, "feature/x", |_| {}));
    let before = refs(repo);

    assert_eq!(snapshot(repo).undo, None);
    assert_eq!(withheld(repo), UndoWithheld::RemovedWorktree(worktree));
    assert_eq!(refs(repo), before);
}

#[test]
fn undo_is_withheld_once_a_branch_the_finish_moved_moves_again() {
    let moved = fixture();
    let repo = &moved.repo;
    topic(repo, "release/1.4", "develop", &[("r.txt", "1.4\n")]);
    completed(finish(repo, "release/1.4", |_| {}));
    commit(repo, "d.txt", "after\n", "develop after the finish");
    let before = refs(repo);

    assert_eq!(
        withheld(repo),
        UndoWithheld::Moved {
            branch: "develop".to_owned()
        }
    );
    assert_eq!(refs(repo), before);
    assert!(exists(repo, "refs/tags/v1.4"));

    let recreated = fixture();
    let repo = &recreated.repo;
    topic(repo, "feature/x", "develop", &[("f.txt", "1\n")]);
    completed(finish(repo, "feature/x", |_| {}));
    run_git(repo, &["branch", "feature/x", "main"]);

    assert_eq!(
        withheld(repo),
        UndoWithheld::Moved {
            branch: "feature/x".to_owned()
        }
    );
}

#[test]
fn undo_is_withheld_once_another_git_flow_command_ran() {
    let fixture = fixture();
    let repo = &fixture.repo;
    topic(repo, "feature/x", "develop", &[("f.txt", "1\n")]);
    completed(finish(repo, "feature/x", |_| {}));
    let handle = open(repo);
    let config = read_config(handle.as_ref());
    let feature = config.topics.iter().find(|t| t.id == "feature").unwrap();
    let options = StartOptions::new(feature, "y");
    let token = CancellationToken::new();
    let facts = gather(handle.as_ref(), &config, &options.facts_request(), &token).unwrap();
    let plan = start_plan(&config, &facts, &options).unwrap();
    completed(execute(
        handle.as_ref(),
        &FlowOptions::Start(options),
        &plan,
        SubmodulePushGuard::Check,
        &CancellationToken::new(),
    ));
    let before = refs(repo);

    assert_eq!(snapshot(repo).undo, None);
    assert_eq!(withheld(repo), UndoWithheld::NoFinish);
    assert_eq!(refs(repo), before);
}

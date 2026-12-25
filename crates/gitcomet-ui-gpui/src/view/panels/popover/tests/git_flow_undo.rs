//! Undo of a Git Flow finish: the success toast's button, its confirmation
//! and its palette row.

use super::git_flow::{
    REPO, apply_repo, classic_snapshot, click, is_open, open, open_kind, window_with,
};
use super::git_flow_finish::{FEATURE, facts, feature_repo, tip};
use super::*;
use crate::view::command_palette::{COMMANDS, Needs, PaletteContext, unavailable_reason};
use crate::view::commands::Command;
use crate::view::panels::popover::git_flow::availability::undo_unavailable;
use gitcomet_core::git_flow::record::BranchPosition;
use gitcomet_core::git_flow::snapshot::GitFlowSnapshot;
use gitcomet_core::git_flow::undo::FinishUndo;
use gitcomet_state::model::{CommandLogEntry, CommandLogKind, Loadable, RepoState};
use gitcomet_ui_kit::test_support::VisualTestContext;

/// A repository on `develop` whose last finish merged `feature/login` into
/// `develop`, moving it from `b` to `d`, and deleted the branch; `develop`
/// is at `develop_tip`.
fn finished_repo(workdir: std::path::PathBuf, develop_tip: char) -> RepoState {
    let mut repo = feature_repo(workdir, facts(false, true), None);
    repo.head_branch = Loadable::Ready("develop".to_owned());
    let mut branches = super::git_flow::repo_with("/r".into(), &["main", "develop"])
        .branches
        .ready()
        .unwrap()
        .as_ref()
        .clone();
    branches[1].target = tip(develop_tip);
    repo.branches = Loadable::Ready(Arc::new(branches));
    let Loadable::Ready(snapshot) = classic_snapshot() else {
        unreachable!("the classic snapshot is ready")
    };
    repo.git_flow = Loadable::Ready(Arc::new(GitFlowSnapshot {
        undo: Some(FinishUndo {
            restoring: false,
            branch: FEATURE.to_owned(),
            moved: vec![
                BranchPosition {
                    branch: "develop".to_owned(),
                    original: tip('b'),
                    current: Some(tip('d')),
                },
                BranchPosition {
                    branch: FEATURE.to_owned(),
                    original: tip('c'),
                    current: None,
                },
            ],
            tag: None,
        }),
        ..snapshot.as_ref().clone()
    }));
    repo
}

fn entry(kind: CommandLogKind) -> CommandLogEntry {
    CommandLogEntry {
        source: gitcomet_state::model::CommandSource::User,
        time: SystemTime::UNIX_EPOCH,
        ok: true,
        kind,
        command: "Git Flow finish".to_owned(),
        summary: format!("Git Flow: Finished {FEATURE}"),
        stdout: Arc::from(""),
        stderr: Arc::from(""),
        announce_success: true,
        handled_by_prompt: false,
        failure_id: None,
        hook_operation_id: None,
    }
}

#[test]
fn only_an_undoable_finish_toast_offers_undo() {
    assert_eq!(
        ToastAction::for_success(REPO, &entry(CommandLogKind::GitFlowUndoableFinish)),
        [ToastAction::UndoGitFlowFinish { repo_id: REPO }]
    );
    for kind in [CommandLogKind::Other, CommandLogKind::Pull] {
        assert!(ToastAction::for_success(REPO, &entry(kind)).is_empty());
    }
}

#[gpui::test]
fn the_finish_toast_undo_button_opens_the_confirmation(cx: &mut gpui::TestAppContext) {
    let temp = tempfile::tempdir().unwrap();
    let tracking = Arc::new(super::branch::TrackingRepo::new(temp.path().to_path_buf()));
    let repo = finished_repo(temp.path().into(), 'd');
    let (view, cx) = window_with(cx, repo.clone(), tracking);
    let mut logged = repo;
    logged
        .feedback_mut()
        .push_command_result(entry(CommandLogKind::GitFlowUndoableFinish));
    apply_repo(&view, logged, cx);
    cx.run_until_parked();

    let buttons =
        cx.update(|_window, app| view.read(app).toast_host.read(app).toast_buttons_for_test());
    let [(selector, label)] = buttons.as_slice() else {
        panic!("expected one toast button, got {buttons:?}");
    };
    assert_eq!(label, "Undo");
    let selector: &'static str = selector.clone().leak();
    click(cx, selector);

    assert_eq!(
        open_kind(&view, cx),
        Some(PopoverKind::git_flow(REPO, GitFlowPopoverKind::UndoConfirm))
    );
}

#[gpui::test]
fn the_confirmation_runs_undo(cx: &mut gpui::TestAppContext) {
    let temp = tempfile::tempdir().unwrap();
    let tracking = Arc::new(super::branch::TrackingRepo::new(temp.path().to_path_buf()));
    let (view, cx) = window_with(cx, finished_repo(temp.path().into(), 'd'), tracking);
    open(&view, GitFlowPopoverKind::UndoConfirm, cx);
    assert!(cx.debug_bounds("git_flow_undo_go").is_some());

    click(cx, "git_flow_undo_go");

    assert!(!is_open(&view, cx));
    let undo_logged = |cx: &mut VisualTestContext| {
        cx.update(|_window, app| {
            view.read(app).store.snapshot().repos[0]
                .feedback
                .command_log
                .iter()
                .any(|entry| entry.summary.contains("Git Flow undo"))
        })
    };
    let deadline = std::time::Instant::now() + std::time::Duration::from_secs(30);
    while std::time::Instant::now() < deadline {
        cx.run_until_parked();
        if undo_logged(cx) {
            return;
        }
        std::thread::sleep(std::time::Duration::from_millis(10));
    }
    panic!("the confirmation never ran the undo");
}

#[gpui::test]
fn a_withheld_undo_only_explains_and_closes(cx: &mut gpui::TestAppContext) {
    let temp = tempfile::tempdir().unwrap();
    let tracking = Arc::new(super::branch::TrackingRepo::new(temp.path().to_path_buf()));
    let (view, cx) = window_with(cx, finished_repo(temp.path().into(), 'e'), tracking);
    open(&view, GitFlowPopoverKind::UndoConfirm, cx);

    assert!(cx.debug_bounds("git_flow_undo_go").is_none());
    click(cx, "git_flow_undo_close");

    assert!(!is_open(&view, cx));
    let running =
        cx.update(|_window, app| view.read(app).store.snapshot().repos[0].local_actions_in_flight);
    assert_eq!(running, 0);
}

#[test]
fn an_interrupted_undo_can_resume_after_it_restored_the_branch_tips() {
    use gitcomet_core::git_flow::plan::{FlowCommand, FlowPlan};
    use gitcomet_core::git_flow::record::FlowOperationRecord;
    let mut repo = finished_repo("/r".into(), 'b');
    let mut record = FlowOperationRecord::new(
        FlowPlan {
            command: FlowCommand::Finish {
                type_id: "feature".into(),
                branch: FEATURE.into(),
                worktree: None,
            },
            steps: Vec::new(),
            reads: Vec::new(),
        },
        Vec::new(),
    );
    let Loadable::Ready(snapshot) = &mut repo.git_flow else {
        unreachable!()
    };
    let snapshot = Arc::make_mut(snapshot);
    record.branches = snapshot.undo.as_ref().unwrap().moved.clone();
    record.restoring = Some(record.branches.clone());
    snapshot.undo = Some(FinishUndo::of(&record).unwrap());
    assert_eq!(undo_unavailable(&repo), None);
}

#[test]
fn the_palette_row_follows_the_undoable_finish() {
    let row = COMMANDS
        .iter()
        .find(|entry| entry.id == Command::UndoGitFlowFinish.id())
        .unwrap();
    assert_eq!((row.label, row.needs), ("Undo Finish", Needs::GitFlowUndo));
    let reason = |repo: &RepoState| {
        unavailable_reason(
            Needs::GitFlowUndo,
            &PaletteContext {
                has_active_repo: true,
                git_flow_undo_unavailable: undo_unavailable(repo),
                ..PaletteContext::default()
            },
        )
    };

    assert_eq!(reason(&finished_repo("/r".into(), 'd')), None);
    assert_eq!(
        reason(&finished_repo("/r".into(), 'e')),
        Some("A branch the finish moved has moved since.")
    );
    let mut nothing = finished_repo("/r".into(), 'd');
    nothing.git_flow = classic_snapshot();
    assert_eq!(
        reason(&nothing),
        Some("There is no Git Flow finish to undo.")
    );
}

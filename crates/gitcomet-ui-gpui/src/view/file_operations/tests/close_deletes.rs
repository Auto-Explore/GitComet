//! The delete-in-progress dialog of a close: rows, settling, and the answer.
//!
//! A delete is held "running" by putting its request where a submitted one
//! waits for its result, without giving it to the store; the test then
//! delivers the result it wants. One test runs the real engine, inside a
//! temporary folder, because the shape of its result is the point.

use super::*;
use crate::app::PendingRestart;
use crate::view::close_deletes::{self, CloseDeletesAction, ClosePhase, DeleteStatus};
use crate::view::test_support::quit_is_pending;
use gitcomet_core::filesystem::{ItemResult, OperationResult};
use gitcomet_state::model::{
    AppState, Loadable, RepoId, RepoState, WorktreeRemovalRecord, WorktreeRemovalStatus,
};

type Root = gpui::Entity<GitCometView>;

/// A submitted delete whose result has not arrived.
fn hold(root: &Root, cx: &mut gpui::VisualTestContext, operation: Operation) -> Request {
    let request = Request::new(operation);
    cx.update(|_, app| {
        root.update(app, |root, _| {
            root.file_operations
                .requests
                .insert(request.id, (request.clone(), None));
        })
    });
    request
}

fn trash(paths: &[&str]) -> Operation {
    Operation::Trash {
        sources: paths.iter().map(PathBuf::from).collect(),
    }
}

fn result(id: OperationId, items: &[(&str, ItemOutcome)]) -> OperationResult {
    OperationResult {
        saved_version: None,
        moved_versions: BTreeMap::new(),
        id,
        items: items
            .iter()
            .map(|(source, outcome)| ItemResult {
                source: PathBuf::from(source),
                destination: None,
                outcome: outcome.clone(),
            })
            .collect(),
        changes: Vec::new(),
        journal: None,
        undo_available: false,
        redo_available: false,
    }
}

/// The store reports `result` to this window.
fn deliver(root: &Root, cx: &mut gpui::VisualTestContext, result: OperationResult) {
    let mut state = AppState::test_default();
    state.filesystem.completed.push_back(result);
    cx.update(|_, app| {
        root.update(app, |root, cx| {
            crate::view::test_support::push_test_state(root, Arc::new(state), cx)
        })
    });
    cx.run_until_parked();
}

fn close_window(cx: &mut gpui::VisualTestContext) {
    let window_id = cx.update(|window, _| window.window_handle().window_id());
    cx.cx
        .update(|app| crate::app::close_window_by_id_or_warn(app, window_id));
    cx.run_until_parked();
    draw(cx);
}

fn quit(cx: &mut gpui::VisualTestContext) {
    cx.cx.update(crate::app::quit_app_or_warn);
    cx.run_until_parked();
    draw(cx);
}

/// A quit that ends is a restart here, which the test platform records.
fn expect_restart_on_quit(cx: &mut gpui::VisualTestContext) {
    cx.cx.update(|app| {
        gitcomet_ui_kit::globals::set(app, PendingRestart::Restart { executable: None })
    });
}

fn window_count(cx: &mut gpui::VisualTestContext) -> usize {
    cx.cx.update(|app| app.windows().len())
}

fn dialog_open(root: &Root, cx: &mut gpui::VisualTestContext) -> bool {
    cx.update(|_, app| popover_kind(root.read(app), app)) == Some(PopoverKind::CloseDeletesConfirm)
}

fn phase(cx: &mut gpui::VisualTestContext) -> Option<ClosePhase> {
    cx.cx
        .update(|app| close_deletes::record(app).map(|record| record.read(app).phase))
}

fn action(cx: &mut gpui::VisualTestContext) -> Option<CloseDeletesAction> {
    cx.cx
        .update(|app| close_deletes::record(app).map(|record| record.read(app).action.clone()))
}

fn rows(cx: &mut gpui::VisualTestContext) -> Vec<(String, DeleteStatus)> {
    cx.cx.update(|app| {
        close_deletes::record(app)
            .map(|record| {
                record
                    .read(app)
                    .rows
                    .iter()
                    .map(|row| (row.label.to_string(), row.status))
                    .collect()
            })
            .unwrap_or_default()
    })
}

fn statuses(cx: &mut gpui::VisualTestContext) -> Vec<DeleteStatus> {
    rows(cx).into_iter().map(|(_, status)| status).collect()
}

fn confirm_label(cx: &mut gpui::VisualTestContext) -> Option<&'static str> {
    cx.cx
        .update(|app| close_deletes::record(app).map(|record| record.read(app).confirm_label()))
}

fn drawn(cx: &mut gpui::VisualTestContext, selector: &'static str) -> bool {
    draw(cx);
    cx.debug_bounds(selector).is_some()
}

/// A click whose result may close the window: nothing is drawn after it.
fn click_and_settle(cx: &mut gpui::VisualTestContext, selector: &'static str) {
    draw(cx);
    let center = cx
        .debug_bounds(selector)
        .unwrap_or_else(|| panic!("{selector} must be drawn"))
        .center();
    cx.simulate_mouse_down(center, MouseButton::Left, Modifiers::default());
    cx.simulate_mouse_up(center, MouseButton::Left, Modifiers::default());
    cx.run_until_parked();
}

#[gpui::test]
fn closing_a_window_during_a_delete_lists_each_path_and_asks(cx: &mut gpui::TestAppContext) {
    let (root, cx) = open_window(cx);
    hold(&root, cx, trash(&["/work/a.txt", "/work/dir"]));
    hold(
        &root,
        cx,
        Operation::DeletePermanently {
            sources: vec!["/work/gone.txt".into()],
            confirmed: true,
        },
    );
    // A copy is not a delete: the close waits for it as before.
    hold(
        &root,
        cx,
        Operation::Duplicate {
            sources: vec!["/work/copy.txt".into()],
        },
    );

    close_window(cx);

    assert_eq!(window_count(cx), 1, "the window waits for the answer");
    assert!(dialog_open(&root, cx));
    assert_eq!(
        rows(cx),
        vec![
            (
                "Moving /work/a.txt to Trash".to_string(),
                DeleteStatus::Running
            ),
            (
                "Moving /work/dir to Trash".to_string(),
                DeleteStatus::Running
            ),
            ("Deleting /work/gone.txt".to_string(), DeleteStatus::Running),
        ]
    );
    for selector in [
        "close_deletes_row_0_running",
        "close_deletes_row_1_running",
        "close_deletes_row_2_running",
        "close_deletes_anyway",
        "close_deletes_cancel",
    ] {
        assert!(drawn(cx, selector), "{selector}");
    }
    assert!(!drawn(cx, "close_deletes_confirm"));
    assert_eq!(confirm_label(cx), Some("Close anyway"));
    assert!(drawn(cx, "close_confirmation_scrim"), "it is modal");
}

#[gpui::test]
fn a_close_with_no_delete_running_is_not_asked(cx: &mut gpui::TestAppContext) {
    let (root, cx) = open_window(cx);
    let window_id = cx.update(|window, _| window.window_handle().window_id());
    let taken = cx.update(|_, app| {
        root.update(app, |root, cx| {
            root.request_close_deletes(CloseDeletesAction::CloseWindow(window_id), cx)
        })
    });
    assert!(!taken);
    assert_eq!(phase(cx), None);
}

#[gpui::test]
fn a_finished_delete_shows_a_check_and_the_regular_button_without_closing(
    cx: &mut gpui::TestAppContext,
) {
    let (root, cx) = open_window(cx);
    let request = hold(&root, cx, trash(&["/work/a.txt", "/work/b.txt"]));
    close_window(cx);
    assert!(drawn(cx, "close_deletes_anyway"));

    deliver(
        &root,
        cx,
        result(
            request.id,
            &[
                ("/work/a.txt", ItemOutcome::Completed),
                ("/work/b.txt", ItemOutcome::Failed("denied".into())),
            ],
        ),
    );

    assert_eq!(
        statuses(cx),
        vec![DeleteStatus::Finished, DeleteStatus::Failed]
    );
    assert!(drawn(cx, "close_deletes_row_0_finished"));
    assert!(drawn(cx, "close_deletes_row_1_failed"));
    assert!(drawn(cx, "close_deletes_confirm"), "the regular button");
    assert!(!drawn(cx, "close_deletes_anyway"));
    assert_eq!(confirm_label(cx), Some("Close window"));
    assert_eq!(phase(cx), Some(ClosePhase::Asking));
    assert!(
        dialog_open(&root, cx),
        "finishing does not answer for the user"
    );
    assert_eq!(window_count(cx), 1);

    click_and_settle(cx, "close_deletes_confirm");
    assert_eq!(window_count(cx), 0, "the button closes the window");
    assert_eq!(phase(cx), None, "the attempt ends with its window");
}

#[gpui::test]
fn close_anyway_stops_the_deletes_and_waits_for_them(cx: &mut gpui::TestAppContext) {
    let (root, cx) = open_window(cx);
    let request = hold(&root, cx, trash(&["/work/a.txt"]));
    close_window(cx);

    click(cx, "close_deletes_anyway");
    assert!(request.cancellation.is_cancelled());
    assert_eq!(phase(cx), Some(ClosePhase::Stopping));
    assert_eq!(statuses(cx), vec![DeleteStatus::Running]);
    assert!(dialog_open(&root, cx), "the delete has not stopped yet");
    assert_eq!(window_count(cx), 1);
    assert_eq!(confirm_label(cx), Some("Stopping…"));
    assert!(drawn(cx, "close_deletes_stopping"));
    assert!(!drawn(cx, "close_deletes_anyway"));

    // The disabled button and a second close change nothing.
    click(cx, "close_deletes_stopping");
    close_window(cx);
    assert_eq!(phase(cx), Some(ClosePhase::Stopping));
    assert_eq!(window_count(cx), 1);

    deliver(
        &root,
        cx,
        result(request.id, &[("/work/a.txt", ItemOutcome::Cancelled)]),
    );
    assert_eq!(window_count(cx), 0, "the close goes on by itself");
}

#[gpui::test]
fn a_cancelled_delete_still_running_is_listed(cx: &mut gpui::TestAppContext) {
    let (root, cx) = open_window(cx);
    let request = hold(&root, cx, trash(&["/work/a.txt"]));
    request.cancellation.cancel();

    close_window(cx);

    assert!(dialog_open(&root, cx));
    assert_eq!(statuses(cx), vec![DeleteStatus::Running]);
    deliver(
        &root,
        cx,
        result(request.id, &[("/work/a.txt", ItemOutcome::Cancelled)]),
    );
    assert_eq!(statuses(cx), vec![DeleteStatus::Stopped]);
    assert!(drawn(cx, "close_deletes_row_0_stopped"));
    assert!(drawn(cx, "close_deletes_confirm"));
}

#[gpui::test]
fn a_delete_that_could_not_be_planned_fails_every_row(cx: &mut gpui::TestAppContext) {
    let (root, cx) = open_window(cx);
    let request = hold(&root, cx, trash(&["/work/a.txt", "/work/b.txt"]));
    close_window(cx);

    // What the engine reports when it refuses the whole request: one item
    // with no path.
    deliver(
        &root,
        cx,
        result(request.id, &[("", ItemOutcome::Failed("refused".into()))]),
    );

    assert_eq!(statuses(cx), vec![DeleteStatus::Failed; 2]);
    assert!(drawn(cx, "close_deletes_row_0_failed"));
    assert!(drawn(cx, "close_deletes_row_1_failed"));
    assert!(drawn(cx, "close_deletes_confirm"));
}

#[gpui::test]
fn a_second_quit_while_the_dialog_is_up_does_not_quit(cx: &mut gpui::TestAppContext) {
    let (root, cx) = open_window(cx);
    expect_restart_on_quit(cx);
    let request = hold(&root, cx, trash(&["/work/a.txt"]));

    quit(cx);
    assert!(dialog_open(&root, cx));
    assert_eq!(action(cx), Some(CloseDeletesAction::QuitApp));
    assert_eq!(confirm_label(cx), Some("Quit anyway"));
    let first = cx.cx.update(|app| close_deletes::record(app).unwrap());

    quit(cx);
    assert!(
        cx.cx.update(|app| close_deletes::record(app)) == Some(first),
        "the same attempt keeps asking"
    );

    // The delete ends; a close waiting for it would go on now.
    deliver(
        &root,
        cx,
        result(request.id, &[("/work/a.txt", ItemOutcome::Completed)]),
    );
    cx.executor()
        .advance_clock(std::time::Duration::from_secs(6));
    cx.run_until_parked();
    assert!(quit_is_pending(cx), "no quit without the button");
    assert!(dialog_open(&root, cx));
    assert_eq!(confirm_label(cx), Some("Quit"));

    click(cx, "close_deletes_confirm");
    assert!(!quit_is_pending(cx), "the button quits");
    assert_eq!(phase(cx), None);
}

#[gpui::test]
fn cancelling_the_dialog_ends_the_attempt_and_a_later_close_asks_again(
    cx: &mut gpui::TestAppContext,
) {
    let (root, cx) = open_window(cx);
    let request = hold(&root, cx, trash(&["/work/a.txt"]));

    close_window(cx);
    click(cx, "close_deletes_cancel");
    assert!(!dialog_open(&root, cx));
    assert_eq!(phase(cx), None);
    assert!(!request.cancellation.is_cancelled(), "the delete goes on");
    assert_eq!(window_count(cx), 1);

    close_window(cx);
    assert!(dialog_open(&root, cx), "asked again");
    cx.simulate_keystrokes("escape");
    cx.run_until_parked();
    draw(cx);
    assert!(!dialog_open(&root, cx), "Escape cancels too");
    assert_eq!(phase(cx), None);
}

#[gpui::test]
fn dismissing_the_quit_dialog_cancels_a_pending_restart(cx: &mut gpui::TestAppContext) {
    let (root, cx) = open_window(cx);
    expect_restart_on_quit(cx);
    hold(&root, cx, trash(&["/work/a.txt"]));
    quit(cx);
    assert!(dialog_open(&root, cx));

    click(cx, "close_deletes_cancel");
    assert!(!quit_is_pending(cx));
    assert_eq!(phase(cx), None);
}

#[gpui::test]
fn another_close_replaces_the_attempt(cx: &mut gpui::TestAppContext) {
    let (root, cx) = open_window(cx);
    expect_restart_on_quit(cx);
    hold(&root, cx, trash(&["/work/a.txt"]));
    quit(cx);
    assert_eq!(action(cx), Some(CloseDeletesAction::QuitApp));

    let window_id = cx.update(|window, _| window.window_handle().window_id());
    close_window(cx);
    assert_eq!(action(cx), Some(CloseDeletesAction::CloseWindow(window_id)));
    assert_eq!(phase(cx), Some(ClosePhase::Asking));
    assert!(dialog_open(&root, cx));
    assert_eq!(confirm_label(cx), Some("Close anyway"));
    assert!(!quit_is_pending(cx), "the quit it replaced is off");
}

/// One repository with a push running, and `completed` to report.
fn pushing_state(completed: Option<OperationResult>) -> Arc<AppState> {
    let mut repo = RepoState::new_opening(
        RepoId(1),
        gitcomet_core::domain::RepoSpec {
            workdir: "/work".into(),
        },
    );
    repo.open = Loadable::Ready(());
    repo.push_in_flight = 1;
    let mut state = AppState {
        repos: vec![repo],
        active_repo: Some(RepoId(1)),
        ..AppState::test_default()
    };
    state.filesystem.completed.extend(completed);
    Arc::new(state)
}

#[gpui::test]
fn dismissing_a_later_guard_of_the_close_ends_the_attempt(cx: &mut gpui::TestAppContext) {
    let (root, cx) = open_window(cx);
    let store = cx.update(|_, app| root.read(app).store.clone());
    store.replace_snapshot_for_test(pushing_state(None));
    assert!(pump_until(&root, cx, |root, _| root.state.repos.len() == 1));
    let request = hold(&root, cx, trash(&["/work/a.txt"]));

    quit(cx);
    click(cx, "close_deletes_anyway");
    assert_eq!(phase(cx), Some(ClosePhase::Stopping));
    store.replace_snapshot_for_test(pushing_state(Some(result(
        request.id,
        &[("/work/a.txt", ItemOutcome::Cancelled)],
    ))));
    assert!(
        pump_until(&root, cx, |root, app| matches!(
            popover_kind(root, app),
            Some(PopoverKind::CloseGuardConfirm(_))
        )),
        "the quit goes on to the running push"
    );
    assert_eq!(
        phase(cx),
        Some(ClosePhase::Approved),
        "the answer is kept while the close is still being asked about"
    );

    click(cx, "close_guard_cancel");
    assert_eq!(phase(cx), None, "the quit was called off");
}

#[gpui::test]
fn a_file_inside_a_deleted_folder_settles_with_the_folder(cx: &mut gpui::TestAppContext) {
    let (root, cx) = open_window(cx);
    let directory = tempfile::tempdir().unwrap();
    let workdir =
        gitcomet_core::path_utils::canonicalize_or_original(directory.path().to_path_buf());
    let folder = workdir.join("folder");
    let inner = folder.join("inner.txt");
    std::fs::create_dir(&folder).unwrap();
    std::fs::write(&inner, "inner").unwrap();
    // A source that fails, so the request as a whole did not succeed.
    let missing = workdir.join("missing.txt");
    let request = Request::new(Operation::DeletePermanently {
        sources: vec![folder.clone(), inner, missing],
        confirmed: true,
    });

    // The close arrives in the update that submits the delete, before any
    // result can.
    let window_id = cx.update(|window, _| window.window_handle().window_id());
    cx.update(|window, app| {
        root.update(app, |root, cx| {
            root.submit_filesystem_operation(request, None, window, cx);
            assert!(root.request_close_deletes(CloseDeletesAction::CloseWindow(window_id), cx));
        })
    });
    assert_eq!(statuses(cx), vec![DeleteStatus::Running; 3]);

    assert!(pump_until(&root, cx, |_, app| {
        close_deletes::record(app).is_some_and(|record| !record.read(app).any_running())
    }));
    assert!(!folder.exists());
    assert_eq!(
        statuses(cx),
        vec![
            DeleteStatus::Finished,
            DeleteStatus::Finished,
            DeleteStatus::Failed
        ],
        "the engine reports the folder only; its file went with it"
    );
}

fn removal(id: u64, path: &str, status: WorktreeRemovalStatus) -> WorktreeRemovalRecord {
    WorktreeRemovalRecord {
        id,
        repo_id: RepoId(1),
        path: path.into(),
        status,
    }
}

/// `state` with these worktree-removal records.
fn with_removals(mut state: AppState, records: Vec<WorktreeRemovalRecord>) -> Arc<AppState> {
    state.worktree_removals.records = records;
    Arc::new(state)
}

/// The window's store holds `state`, and the window has read it.
fn report(root: &Root, cx: &mut gpui::VisualTestContext, state: Arc<AppState>) {
    let store = cx.update(|_, app| root.read(app).store.clone());
    store.replace_snapshot_for_test(Arc::clone(&state));
    cx.update(|_, app| {
        root.update(app, |root, cx| {
            crate::view::test_support::push_test_state(root, state, cx)
        })
    });
    cx.run_until_parked();
}

#[gpui::test]
fn a_running_worktree_removal_is_listed_and_settles_from_its_record(cx: &mut gpui::TestAppContext) {
    let (root, cx) = open_window(cx);
    let running = |id, path| removal(id, path, WorktreeRemovalStatus::Running);
    report(
        &root,
        cx,
        with_removals(
            AppState::test_default(),
            vec![
                running(1, "/work/wt-done"),
                running(2, "/work/wt-refused"),
                running(3, "/work/wt-slow"),
            ],
        ),
    );

    close_window(cx);
    assert!(dialog_open(&root, cx));
    assert_eq!(
        rows(cx),
        vec![
            (
                "Removing worktree /work/wt-done".to_string(),
                DeleteStatus::Running
            ),
            (
                "Removing worktree /work/wt-refused".to_string(),
                DeleteStatus::Running
            ),
            (
                "Removing worktree /work/wt-slow".to_string(),
                DeleteStatus::Running
            ),
        ]
    );
    assert_eq!(confirm_label(cx), Some("Close anyway"));

    // One removal ends, and Git refuses another.
    report(
        &root,
        cx,
        with_removals(
            AppState::test_default(),
            vec![
                removal(1, "/work/wt-done", WorktreeRemovalStatus::Finished),
                removal(2, "/work/wt-refused", WorktreeRemovalStatus::Failed),
                running(3, "/work/wt-slow"),
            ],
        ),
    );
    assert_eq!(
        statuses(cx),
        vec![
            DeleteStatus::Finished,
            DeleteStatus::Failed,
            DeleteStatus::Running
        ]
    );
    assert!(drawn(cx, "close_deletes_row_0_finished"));
    assert!(drawn(cx, "close_deletes_row_1_failed"));
    assert!(drawn(cx, "close_deletes_anyway"), "one still runs");

    // The store drops the records it was told were read; the rows keep
    // what they showed.
    report(
        &root,
        cx,
        with_removals(
            AppState::test_default(),
            vec![removal(3, "/work/wt-slow", WorktreeRemovalStatus::Finished)],
        ),
    );
    assert_eq!(
        statuses(cx),
        vec![
            DeleteStatus::Finished,
            DeleteStatus::Failed,
            DeleteStatus::Finished
        ]
    );
    assert!(dialog_open(&root, cx), "a refused removal is still shown");
    assert!(drawn(cx, "close_deletes_confirm"));
    assert_eq!(confirm_label(cx), Some("Close window"));
    assert_eq!(window_count(cx), 1);
}

#[gpui::test]
fn close_anyway_does_not_wait_for_a_worktree_removal(cx: &mut gpui::TestAppContext) {
    let (root, cx) = open_window(cx);
    report(
        &root,
        cx,
        with_removals(
            AppState::test_default(),
            vec![removal(1, "/work/wt", WorktreeRemovalStatus::Running)],
        ),
    );
    close_window(cx);
    assert!(dialog_open(&root, cx));

    // Git cannot be stopped half way: the close goes on and Git finishes.
    click_and_settle(cx, "close_deletes_anyway");
    assert_eq!(window_count(cx), 0);
}

#[gpui::test]
fn a_quit_lists_the_deletes_of_every_window(cx: &mut gpui::TestAppContext) {
    let open = |cx: &mut gpui::TestAppContext| {
        let (store, events) = AppStore::new_test(Arc::new(TestBackend));
        let window = cx.add_window(|window, cx| GitCometView::new(store, events, None, window, cx));
        let root = window.root(cx).unwrap();
        (
            root,
            gpui::VisualTestContext::from_window(window.into(), cx),
        )
    };
    let (first, mut first_cx) = open(cx);
    let (second, mut second_cx) = open(cx);
    // Each store numbers its own records: both removals are record 1.
    for (root, cx, path) in [
        (&first, &mut first_cx, "/first/wt"),
        (&second, &mut second_cx, "/second/wt"),
    ] {
        report(
            root,
            cx,
            with_removals(
                AppState::test_default(),
                vec![removal(1, path, WorktreeRemovalStatus::Running)],
            ),
        );
        draw(cx);
    }
    hold(&first, &mut first_cx, trash(&["/first/a.txt"]));
    second_cx.update(|window, _| window.activate());

    cx.update(crate::app::quit_app_or_warn);
    cx.run_until_parked();
    draw(&mut first_cx);
    draw(&mut second_cx);

    assert!(dialog_open(&second, &mut second_cx), "in the active window");
    assert!(!dialog_open(&first, &mut first_cx), "one dialog");
    let mut listed = rows(&mut second_cx);
    listed.sort_by(|a, b| a.0.cmp(&b.0));
    assert_eq!(
        listed,
        vec![
            (
                "Moving /first/a.txt to Trash".to_string(),
                DeleteStatus::Running
            ),
            (
                "Removing worktree /first/wt".to_string(),
                DeleteStatus::Running
            ),
            (
                "Removing worktree /second/wt".to_string(),
                DeleteStatus::Running
            ),
        ]
    );

    // The first window's record 1 ends; the second window's still runs.
    report(
        &first,
        &mut first_cx,
        with_removals(
            AppState::test_default(),
            vec![removal(1, "/first/wt", WorktreeRemovalStatus::Finished)],
        ),
    );
    let mut listed = rows(&mut second_cx);
    listed.sort_by(|a, b| a.0.cmp(&b.0));
    assert_eq!(
        listed[1..],
        [
            (
                "Removing worktree /first/wt".to_string(),
                DeleteStatus::Finished
            ),
            (
                "Removing worktree /second/wt".to_string(),
                DeleteStatus::Running
            ),
        ]
    );
}

#[gpui::test]
fn deleting_a_workspace_during_a_delete_asks_first(cx: &mut gpui::TestAppContext) {
    let (root, cx) = open_window(cx);
    let mut workspace = gitcomet_state::session::Workspace::new(Vec::new());
    workspace.custom_name = Some("Alpha".into());
    let workspace_id = workspace.id;
    cx.update(|_, app| {
        crate::workspaces::initialize_for_test(app, vec![workspace.clone()]);
        root.update(app, |root, cx| root.adopt_workspace(workspace, cx));
    });
    // The window registry learns the window's workspace with its next state.
    report(&root, cx, Arc::new(AppState::test_default()));
    draw(cx);
    let window_id = cx.update(|window, _| window.window_handle().window_id());
    let request = hold(&root, cx, trash(&["/work/a.txt"]));

    let delete_workspace = |cx: &mut gpui::VisualTestContext| {
        cx.cx
            .update(|app| crate::app::delete_workspace(app, workspace_id));
        cx.run_until_parked();
        draw(cx);
    };
    delete_workspace(cx);

    assert!(dialog_open(&root, cx));
    assert_eq!(
        action(cx),
        Some(CloseDeletesAction::DeleteWorkspace {
            window_id,
            workspace_id
        })
    );
    assert_eq!(confirm_label(cx), Some("Delete anyway"));
    assert!(
        cx.cx
            .update(|app| crate::workspaces::workspace(app, workspace_id))
            .is_some(),
        "nothing is deleted before the answer"
    );

    deliver(
        &root,
        cx,
        result(request.id, &[("/work/a.txt", ItemOutcome::Completed)]),
    );
    assert_eq!(confirm_label(cx), Some("Delete workspace"));
    click(cx, "close_deletes_confirm");

    assert!(
        cx.cx
            .update(|app| crate::workspaces::workspace(app, workspace_id))
            .is_none()
    );
    assert_eq!(window_count(cx), 1, "the last window returns to Home");
    assert!(!dialog_open(&root, cx));
    assert_eq!(phase(cx), None, "the attempt ends with the workspace");
}

#[gpui::test]
fn quitting_again_after_a_later_guard_was_cancelled_asks_again(cx: &mut gpui::TestAppContext) {
    let (root, cx) = open_window(cx);
    let state = || {
        let mut state = AppState::clone(&pushing_state(None));
        state.worktree_removals.records =
            vec![removal(1, "/work/wt", WorktreeRemovalStatus::Running)];
        Arc::new(state)
    };
    report(&root, cx, state());
    draw(cx);

    quit(cx);
    assert!(dialog_open(&root, cx));
    click(cx, "close_deletes_anyway");
    assert!(
        pump_until(&root, cx, |root, app| matches!(
            popover_kind(root, app),
            Some(PopoverKind::CloseGuardConfirm(_))
        )),
        "the quit goes on to the running push while the removal runs"
    );
    assert_eq!(phase(cx), Some(ClosePhase::Approved));

    click(cx, "close_guard_cancel");
    assert_eq!(phase(cx), None);
    assert!(!dialog_open(&root, cx));

    quit(cx);
    assert!(
        dialog_open(&root, cx),
        "the removal still runs and the earlier answer went with the cancelled quit"
    );
    assert_eq!(phase(cx), Some(ClosePhase::Asking));
}

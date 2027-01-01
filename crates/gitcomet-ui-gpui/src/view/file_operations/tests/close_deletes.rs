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

/// The store reports `result` to this window and has no work left.
fn deliver(root: &Root, cx: &mut gpui::VisualTestContext, result: OperationResult) {
    push_result(root, cx, result);
    drain_store_worker(root, cx);
}

/// The store reports `result` to this window.
fn push_result(root: &Root, cx: &mut gpui::VisualTestContext, result: OperationResult) {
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

/// Wait for the worker first, then let the close retry on GPUI's test clock.
fn finish_store_publication(store: &AppStore, cx: &mut gpui::VisualTestContext) {
    store.barrier_for_test().recv().unwrap();
    cx.run_until_parked();
    cx.executor()
        .advance_clock(std::time::Duration::from_secs(1));
    cx.run_until_parked();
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

/// Each row as its operation label and path, with its status.
fn rows(cx: &mut gpui::VisualTestContext) -> Vec<(String, DeleteStatus)> {
    cx.cx.update(|app| {
        close_deletes::record(app)
            .map(|record| {
                record
                    .read(app)
                    .rows
                    .iter()
                    .map(|row| {
                        let label = row.key.label(row.status);
                        (format!("{label} {}", row.path.display()), row.status)
                    })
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
                "Moving to Trash /work/a.txt".to_string(),
                DeleteStatus::Running
            ),
            (
                "Moving to Trash /work/dir".to_string(),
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

    // The store may still be publishing when the last file delete stops.
    let store = cx.update(|_, app| root.read(app).store.clone());
    let publishing = store.hold_state_for_test();
    push_result(
        &root,
        cx,
        result(request.id, &[("/work/a.txt", ItemOutcome::Cancelled)]),
    );
    assert_eq!(phase(cx), Some(ClosePhase::Approved));
    drop(publishing);
    finish_store_publication(&store, cx);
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
    report(&root, cx, pushing_state(None));
    let request = hold(&root, cx, trash(&["/work/a.txt"]));

    quit(cx);
    click(cx, "close_deletes_anyway");
    assert_eq!(phase(cx), Some(ClosePhase::Stopping));
    report(
        &root,
        cx,
        pushing_state(Some(result(
            request.id,
            &[("/work/a.txt", ItemOutcome::Cancelled)],
        ))),
    );
    finish_store_publication(&store, cx);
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
    let directory = tempfile::tempdir().unwrap();
    let workdir =
        gitcomet_core::path_utils::canonicalize_or_original(directory.path().to_path_buf());
    check_deleted_folder(cx, &workdir);
}

#[cfg(unix)]
#[gpui::test]
fn a_nested_delete_under_a_symlink_settles_with_its_deleted_folder(cx: &mut gpui::TestAppContext) {
    let directory = tempfile::tempdir().unwrap();
    let link = directory.path().join("link");
    let real = directory.path().join("real");
    std::fs::create_dir(&real).unwrap();
    std::os::unix::fs::symlink(&real, &link).unwrap();
    check_deleted_folder(cx, &link);
}

fn check_deleted_folder(cx: &mut gpui::TestAppContext, workdir: &std::path::Path) {
    let (root, cx) = open_window(cx);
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
    // result can. The store takes the delete only after that: a close that
    // finds it busy asks again later.
    let window_id = cx.update(|window, _| window.window_handle().window_id());
    let store = cx.update(|_, app| root.read(app).store.clone());
    let paused = store.pause_worker_for_test();
    cx.update(|window, app| {
        root.update(app, |root, cx| {
            root.submit_filesystem_operation(request, None, window, cx);
            assert!(root.request_close_deletes(CloseDeletesAction::CloseWindow(window_id), cx));
        })
    });
    drop(paused);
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

/// The window's store holds `state` and has no work left, and the window has
/// read it.
fn report(root: &Root, cx: &mut gpui::VisualTestContext, state: Arc<AppState>) {
    let store = cx.update(|_, app| root.read(app).store.clone());
    store.replace_snapshot_for_test(Arc::clone(&state));
    cx.update(|_, app| {
        root.update(app, |root, cx| {
            crate::view::test_support::push_test_state(root, state, cx)
        })
    });
    drain_store_worker(root, cx);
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

fn add_window(cx: &mut gpui::TestAppContext) -> (Root, gpui::VisualTestContext) {
    let (store, events) = AppStore::new_test(Arc::new(TestBackend));
    let window = cx.add_window(|window, cx| GitCometView::new(store, events, None, window, cx));
    let root = window.root(cx).unwrap();
    let mut cx = gpui::VisualTestContext::from_window(window.into(), cx);
    drain_store_worker(&root, &mut cx);
    (root, cx)
}

#[gpui::test]
fn a_replaced_close_cannot_resume_after_its_confirmation(cx: &mut gpui::TestAppContext) {
    let (root, cx) = open_window(cx);
    report(
        &root,
        cx,
        with_removals(
            AppState::test_default(),
            vec![removal(1, "/one", WorktreeRemovalStatus::Running)],
        ),
    );
    close_window(cx);
    let original = cx.cx.update(|app| {
        let original = close_deletes::record(app).unwrap().entity_id();
        close_deletes::confirm(original, app);
        // A quit supersedes the approved window close before its deferred retry.
        crate::app::quit_app_or_warn(app);
        original
    });
    cx.run_until_parked();
    assert_eq!(action(cx), Some(CloseDeletesAction::QuitApp));
    cx.cx.update(|app| close_deletes::confirm(original, app));
    assert_eq!(phase(cx), Some(ClosePhase::Asking));
    assert_eq!(window_count(cx), 1);
}

#[gpui::test]
fn quitting_after_a_late_guard_shuts_down_each_window_once(cx: &mut gpui::TestAppContext) {
    let (first, mut first_cx) = add_window(cx);
    let (_second, mut second_cx) = add_window(cx);
    report(&first, &mut first_cx, pushing_state(None));
    draw(&mut first_cx);
    draw(&mut second_cx);
    first_cx.update(|window, _| window.activate());
    expect_restart_on_quit(&mut first_cx);
    quit(&mut first_cx);
    click_and_settle(&mut first_cx, "close_guard_confirm");
    assert!(!quit_is_pending(&mut first_cx));
}

#[gpui::test]
fn a_quit_rechecks_deletes_started_in_another_window_during_a_later_guard(
    cx: &mut gpui::TestAppContext,
) {
    let (first, mut first_cx) = add_window(cx);
    let (second, mut second_cx) = add_window(cx);
    report(&first, &mut first_cx, pushing_state(None));
    draw(&mut first_cx);
    draw(&mut second_cx);
    first_cx.update(|window, _| window.activate());
    expect_restart_on_quit(&mut first_cx);
    quit(&mut first_cx);
    assert!(drawn(&mut first_cx, "close_guard_confirm"));

    let request = hold(&second, &mut second_cx, trash(&["/second/new.txt"]));
    click_and_settle(&mut first_cx, "close_guard_confirm");
    assert!(
        quit_is_pending(&mut first_cx),
        "the new delete still needs approval"
    );
    draw(&mut first_cx);
    assert!(dialog_open(&first, &mut first_cx));
    assert_eq!(statuses(&mut first_cx), [DeleteStatus::Running]);
    click(&mut first_cx, "close_deletes_cancel");
    assert!(!request.cancellation.is_cancelled());
    assert!(!quit_is_pending(&mut first_cx));
}

#[gpui::test]
fn quitting_waits_for_a_queued_worktree_request_to_reach_the_store(cx: &mut gpui::TestAppContext) {
    let (root, cx) = open_window(cx);
    let store = cx.update(|_, app| root.read(app).store.clone());
    let paused = store.pause_worker_for_test();
    store.dispatch(gitcomet_state::msg::Msg::RemoveWorktree {
        repo_id: RepoId(1),
        path: "/work/queued".into(),
        delete_branch: None,
    });
    expect_restart_on_quit(cx);
    quit(cx);
    assert!(
        quit_is_pending(cx),
        "the worker has not read the request yet"
    );
    drop(paused);
    // Model the worker having accepted it before the UI's next turn.
    store.replace_snapshot_for_test(with_removals(
        AppState::test_default(),
        vec![removal(1, "/work/queued", WorktreeRemovalStatus::Running)],
    ));
    finish_store_publication(&store, cx);
    draw(cx);
    assert!(dialog_open(&root, cx));
    assert_eq!(statuses(cx), [DeleteStatus::Running]);
    click(cx, "close_deletes_cancel");
    assert!(!quit_is_pending(cx));
}

#[gpui::test]
fn quitting_leaves_a_busy_store_to_publish_without_blocking_the_ui(cx: &mut gpui::TestAppContext) {
    let (root, cx) = open_window(cx);
    let store = cx.update(|_, app| root.read(app).store.clone());
    let held = store.hold_state_for_test();
    expect_restart_on_quit(cx);
    cx.cx.update(crate::app::quit_app_or_warn);
    assert!(
        store.try_snapshot().is_none(),
        "quit took a blocking snapshot"
    );
    assert!(quit_is_pending(cx));
    drop(held);
    finish_store_publication(&store, cx);
    assert!(!quit_is_pending(cx));
}

#[gpui::test]
fn a_window_close_supersedes_a_restart_waiting_for_the_store(cx: &mut gpui::TestAppContext) {
    let (root, mut first) = add_window(cx);
    let (other, mut second) = add_window(cx);
    let store = first.update(|_, app| root.read(app).store.clone());
    let paused = store.pause_worker_for_test();
    store.dispatch(gitcomet_state::msg::Msg::RemoveWorktree {
        repo_id: RepoId(1),
        path: "/work/queued".into(),
        delete_branch: None,
    });
    expect_restart_on_quit(&mut first);
    quit(&mut first);
    assert!(quit_is_pending(&mut first));
    hold(&other, &mut second, trash(&["/other"]));
    close_window(&mut second);
    assert!(dialog_open(&other, &mut second));
    assert!(!quit_is_pending(&mut second));
    drop(paused);
    finish_store_publication(&store, &mut second);
    assert!(matches!(
        action(&mut second),
        Some(CloseDeletesAction::CloseWindow(_))
    ));
}

#[gpui::test]
fn quitting_continues_when_the_store_rejects_a_queued_worktree_request(
    cx: &mut gpui::TestAppContext,
) {
    let (root, cx) = open_window(cx);
    let store = cx.update(|_, app| root.read(app).store.clone());
    let paused = store.pause_worker_for_test();
    store.dispatch(gitcomet_state::msg::Msg::ForceRemoveWorktree {
        repo_id: RepoId(99),
        path: "/closed/worktree".into(),
        delete_branch: None,
    });
    expect_restart_on_quit(cx);
    quit(cx);
    assert!(quit_is_pending(cx));
    drop(paused);
    finish_store_publication(&store, cx);
    assert!(!quit_is_pending(cx));
    assert_eq!(phase(cx), None);
}

#[gpui::test]
fn quit_includes_a_removal_the_window_has_not_drawn_yet(cx: &mut gpui::TestAppContext) {
    let (root, cx) = open_window(cx);
    let store = cx.update(|_, app| root.read(app).store.clone());
    store.replace_snapshot_for_test(with_removals(
        AppState::test_default(),
        vec![removal(1, "/work/wt", WorktreeRemovalStatus::Running)],
    ));
    expect_restart_on_quit(cx);
    quit(cx);
    assert!(quit_is_pending(cx));
    assert_eq!(statuses(cx), [DeleteStatus::Running]);
    assert!(dialog_open(&root, cx));
}

#[cfg(not(target_os = "macos"))]
#[gpui::test]
fn closing_now_drops_queued_removals_if_the_other_window_has_gone(cx: &mut gpui::TestAppContext) {
    let ancillary = cx.add_window(|_, _| gpui::Empty);
    let (root, cx) = open_window(cx);
    report(
        &root,
        cx,
        with_removals(
            AppState::test_default(),
            vec![
                removal(1, "/one", WorktreeRemovalStatus::Running),
                removal(2, "/two", WorktreeRemovalStatus::Running),
            ],
        ),
    );
    close_window(cx);
    let drops_queued = |cx: &mut gpui::VisualTestContext| {
        cx.update(|_, app| close_deletes::record(app).unwrap().read(app).ends_app)
    };
    assert!(!drops_queued(cx));
    ancillary
        .update(cx, |_, window, _| window.remove_window())
        .unwrap();
    click_and_settle(cx, "close_deletes_anyway");
    assert_eq!(
        window_count(cx),
        1,
        "the old answer did not approve losing queued work"
    );
    assert!(drops_queued(cx));
    assert_eq!(phase(cx), Some(ClosePhase::Asking));
    click_and_settle(cx, "close_deletes_anyway");
    assert_eq!(window_count(cx), 0);
}

#[gpui::test]
fn quit_still_lists_worktree_removals_after_their_window_closes(cx: &mut gpui::TestAppContext) {
    // Send the update from the test thread, as required by GPUI's scheduler.
    let (changed, events) = smol::channel::bounded(1);
    let (store, _held_events) = AppStore::new_test(Arc::new(TestBackend));
    let window = cx.add_window(|window, cx| GitCometView::new(store, events, None, window, cx));
    let first = window.root(cx).unwrap();
    let mut first_cx = gpui::VisualTestContext::from_window(window.into(), cx);
    let (second, mut second_cx) = add_window(cx);
    let store = first_cx.update(|_, app| Arc::downgrade(&first.read(app).store));
    report(
        &first,
        &mut first_cx,
        with_removals(
            AppState::test_default(),
            vec![removal(1, "/first/wt", WorktreeRemovalStatus::Running)],
        ),
    );
    draw(&mut second_cx);
    close_window(&mut first_cx);
    click_and_settle(&mut first_cx, "close_deletes_anyway");
    assert_eq!(window_count(&mut second_cx), 1);
    drop(first);
    second_cx.update(|window, _| window.activate());
    expect_restart_on_quit(&mut second_cx);
    quit(&mut second_cx);
    assert!(quit_is_pending(&mut second_cx));
    assert!(dialog_open(&second, &mut second_cx));
    assert_eq!(
        rows(&mut second_cx),
        [("Removing worktree /first/wt".into(), DeleteStatus::Running)]
    );
    store
        .upgrade()
        .expect("store follows the removal")
        .replace_snapshot_for_test(with_removals(
            AppState::test_default(),
            vec![removal(1, "/first/wt", WorktreeRemovalStatus::Finished)],
        ));
    changed
        .try_send(gitcomet_state::msg::StoreEvent::StateChanged)
        .unwrap();
    second_cx.run_until_parked();
    assert_eq!(statuses(&mut second_cx), [DeleteStatus::Finished]);
    assert_eq!(confirm_label(&mut second_cx), Some("Quit"));
    assert!(store.upgrade().is_none(), "the finished store is released");
}

#[gpui::test]
fn a_quit_lists_the_deletes_of_every_window(cx: &mut gpui::TestAppContext) {
    let (first, mut first_cx) = add_window(cx);
    let (second, mut second_cx) = add_window(cx);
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
                "Moving to Trash /first/a.txt".to_string(),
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
                "Removed worktree /first/wt".to_string(),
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

fn bounds(cx: &mut gpui::VisualTestContext, selector: &'static str) -> gpui::Bounds<gpui::Pixels> {
    draw(cx);
    cx.debug_bounds(selector)
        .unwrap_or_else(|| panic!("{selector} must be drawn"))
}

#[gpui::test]
fn a_long_path_stays_inside_the_dialog_and_shows_whole_in_its_tooltip(
    cx: &mut gpui::TestAppContext,
) {
    let (root, cx) = open_window(cx);
    let long = format!(
        "/work/{}/final-name.txt",
        ["a-rather-long-folder-name"; 8].join("/")
    );
    let request = hold(&root, cx, trash(&[long.as_str()]));
    close_window(cx);
    // A failed row has the most beside its path: the label and the note.
    deliver(
        &root,
        cx,
        result(
            request.id,
            &[(long.as_str(), ItemOutcome::Failed("denied".into()))],
        ),
    );

    let dialog = bounds(cx, "app_popover");
    let row = bounds(cx, "close_deletes_row_0_failed");
    let path = bounds(cx, "close_deletes_path_0");
    let note = bounds(cx, "close_deletes_note_0");
    assert!(row.left() >= dialog.left() && row.right() <= dialog.right());
    assert!(
        path.size.width > gpui::px(40.0),
        "the path keeps room: {path:?}"
    );
    assert!(
        path.right() <= note.left(),
        "the path gives way to the note"
    );

    cx.simulate_mouse_move(path.center(), None, Modifiers::default());
    crate::view::test_support::wait_for_native_tooltip(cx);
    assert_eq!(
        crate::view::test_support::tooltip_text(cx, &root).map(|text| text.to_string()),
        Some(long),
        "the cut path is readable in full"
    );
}

#[gpui::test]
fn a_short_list_ends_on_the_buttons_right_edge(cx: &mut gpui::TestAppContext) {
    let (root, cx) = open_window(cx);
    let request = hold(&root, cx, trash(&["/work/a.txt", "/work/b.txt"]));
    close_window(cx);
    deliver(
        &root,
        cx,
        result(
            request.id,
            &[
                ("/work/a.txt", ItemOutcome::Failed("denied".into())),
                ("/work/b.txt", ItemOutcome::Completed),
            ],
        ),
    );

    let button = bounds(cx, "close_deletes_confirm");
    let cancel = bounds(cx, "close_deletes_cancel");
    let note = bounds(cx, "close_deletes_note_0");
    let icon_row = bounds(cx, "close_deletes_row_0_failed");
    let near = |a: gpui::Pixels, b: gpui::Pixels| (a - b).abs() < gpui::px(0.5);
    assert!(
        near(note.right(), button.right()),
        "the note ends where the button does: {note:?} {button:?}"
    );
    // The row's own box spans the dialog; its padding insets the content on
    // both sides alike.
    let inset = cancel.left() - icon_row.left();
    assert!(inset > gpui::px(0.0));
    assert!(near(icon_row.right() - button.right(), inset));
}

#[gpui::test]
fn the_keyboard_scrolls_a_long_list(cx: &mut gpui::TestAppContext) {
    let (root, cx) = open_window(cx);
    let paths: Vec<String> = (0..15).map(|ix| format!("/work/file-{ix}.txt")).collect();
    let paths: Vec<&str> = paths.iter().map(String::as_str).collect();
    hold(&root, cx, trash(&paths));
    close_window(cx);

    // Only the rows in view are drawn, so a row scrolled away has no bounds.
    const FIRST: &str = "close_deletes_row_0_running";
    const LAST: &str = "close_deletes_row_14_running";
    let list = bounds(cx, "close_deletes_rows");
    let top = bounds(cx, FIRST).top();
    assert!(!drawn(cx, LAST), "the list is cut");

    cx.simulate_keystrokes("pagedown");
    cx.run_until_parked();
    assert!(!drawn(cx, FIRST), "Page Down scrolls the first row away");

    cx.simulate_keystrokes("home");
    cx.run_until_parked();
    assert_eq!(bounds(cx, FIRST).top(), top);

    cx.simulate_keystrokes("end");
    cx.run_until_parked();
    assert!(!drawn(cx, FIRST));
    assert!(
        bounds(cx, LAST).bottom() <= list.bottom() + gpui::px(0.5),
        "End shows the last row"
    );

    cx.simulate_keystrokes("pageup");
    cx.run_until_parked();
    assert!(!drawn(cx, LAST), "Page Up leaves the end");

    cx.simulate_keystrokes("home");
    cx.run_until_parked();
    assert_eq!(bounds(cx, FIRST).top(), top);
    assert!(dialog_open(&root, cx), "the keys only scroll");
}

#[gpui::test]
fn the_longest_bodies_fit_the_two_lines_the_dialog_keeps(cx: &mut gpui::TestAppContext) {
    gitcomet_ui_kit::test_support::use_real_text_backend(cx);
    let (root, cx) = open_window(cx);
    let removing = |ids: [u64; 2]| {
        with_removals(
            AppState::test_default(),
            ids.map(|id| removal(id, "/work/wt", WorktreeRemovalStatus::Running))
                .to_vec(),
        )
    };
    let body = |cx: &mut gpui::VisualTestContext| {
        cx.cx
            .update(|app| close_deletes::record(app).unwrap().read(app).body())
    };

    // Whether closing the only window ends the app differs by platform; the
    // wording for a close that does is the longest, so it is set here.
    let ends_the_app = |cx: &mut gpui::VisualTestContext| {
        cx.cx.update(|app| {
            close_deletes::record(app)
                .unwrap()
                .update(app, |record, cx| {
                    record.ends_app = true;
                    cx.notify();
                })
        });
        cx.run_until_parked();
    };

    // Removals behind the running one are dropped: the longest wording for
    // removals alone.
    report(&root, cx, removing([1, 2]));
    close_window(cx);
    ends_the_app(cx);
    assert_eq!(
        body(cx),
        "The worktree removal Git is running cannot be stopped. \
         Closing the window drops the ones that have not started."
    );
    let removals_only = bounds(cx, "close_deletes_anyway").top();
    click(cx, "close_deletes_cancel");

    // With file deletes too: the longest wording of all.
    let request = hold(&root, cx, trash(&["/work/a.txt", "/work/b.txt"]));
    close_window(cx);
    ends_the_app(cx);
    assert_eq!(
        body(cx),
        "Closing the window stops the file deletes and drops worktree removals not yet \
         started. The running one cannot be stopped."
    );
    // Two more rows above the buttons, each one row lower.
    let row = bounds(cx, "close_deletes_row_1_running").top()
        - bounds(cx, "close_deletes_row_0_running").top();
    let with_files = bounds(cx, "close_deletes_anyway").top();
    assert!(
        (with_files - (removals_only + row * 2.0)).abs() < gpui::px(0.5),
        "both bodies take the same room: {removals_only:?} {with_files:?} {row:?}"
    );

    // Settled, the body is one short line: nothing may move.
    report(
        &root,
        cx,
        with_removals(
            AppState::test_default(),
            [1, 2]
                .map(|id| removal(id, "/work/wt", WorktreeRemovalStatus::Finished))
                .to_vec(),
        ),
    );
    deliver(
        &root,
        cx,
        result(request.id, &[("", ItemOutcome::Failed("refused".into()))]),
    );
    assert_eq!(body(cx), "2 deletes failed.");
    assert_eq!(bounds(cx, "close_deletes_confirm").top(), with_files);
}

#[gpui::test]
fn a_path_is_drawn_in_the_typeface_of_its_row(cx: &mut gpui::TestAppContext) {
    let (root, cx) = open_window(cx);
    hold(&root, cx, trash(&["/work/typeface.txt"]));
    close_window(cx);
    assert!(drawn(cx, "close_deletes_path_0"));

    // The label and note beside the path inherit the window's UI font.
    let ui_family = cx
        .cx
        .update(|app| crate::font_preferences::current_ui_font(app).family);
    assert_eq!(
        gitcomet_ui_kit::components::shaped_families::of("/work/typeface.txt"),
        Some(ui_family)
    );
}

#[gpui::test]
fn the_buttons_stay_put_as_the_body_changes(cx: &mut gpui::TestAppContext) {
    // Real shaping: the two-sentence body has to wrap for its height to matter.
    gitcomet_ui_kit::test_support::use_real_text_backend(cx);
    let (root, cx) = open_window(cx);
    let removing = |id| {
        with_removals(
            AppState::test_default(),
            vec![removal(id, "/work/wt", WorktreeRemovalStatus::Running)],
        )
    };
    let body_lines = |cx: &mut gpui::VisualTestContext| {
        let body = bounds(cx, "confirm_dialog_body").size.height;
        let row = bounds(cx, "close_deletes_row_0_running").size.height;
        (body / row).round()
    };

    // Asking about a file delete and a removal: two sentences, two lines.
    report(&root, cx, removing(1));
    let request = hold(&root, cx, trash(&["/work/a.txt"]));
    close_window(cx);
    let asking = bounds(cx, "close_deletes_anyway").top();
    assert_eq!(
        cx.cx
            .update(|app| close_deletes::record(app).unwrap().read(app).body()),
        "Closing the window stops the file delete that is still running. \
         The worktree removal cannot be stopped."
    );
    assert!(body_lines(cx) >= 2.0, "the fixture's body wraps");

    // Settled: one short sentence.
    report(
        &root,
        cx,
        with_removals(
            AppState::test_default(),
            vec![removal(1, "/work/wt", WorktreeRemovalStatus::Finished)],
        ),
    );
    deliver(
        &root,
        cx,
        result(
            request.id,
            &[("/work/a.txt", ItemOutcome::Failed("denied".into()))],
        ),
    );
    assert_eq!(
        cx.cx
            .update(|app| close_deletes::record(app).unwrap().read(app).body()),
        "1 delete failed."
    );
    assert_eq!(bounds(cx, "close_deletes_confirm").top(), asking);

    // A new attempt, stopped: the body is one sentence again.
    click(cx, "close_deletes_cancel");
    report(&root, cx, removing(2));
    hold(&root, cx, trash(&["/work/b.txt"]));
    close_window(cx);
    assert_eq!(bounds(cx, "close_deletes_anyway").top(), asking);
    click(cx, "close_deletes_anyway");
    assert_eq!(phase(cx), Some(ClosePhase::Stopping));
    assert_eq!(bounds(cx, "close_deletes_stopping").top(), asking);
}

#[gpui::test]
fn a_delete_of_thousands_of_files_draws_only_the_rows_in_view(cx: &mut gpui::TestAppContext) {
    const FILES: usize = 5_000;
    let (root, cx) = open_window(cx);
    let paths: Vec<String> = (0..FILES)
        .map(|ix| format!("/work/file-{ix}.txt"))
        .collect();
    let sources: Vec<&str> = paths.iter().map(String::as_str).collect();
    let request = hold(&root, cx, trash(&sources));
    close_window(cx);

    assert_eq!(statuses(cx), vec![DeleteStatus::Running; FILES]);
    assert!(drawn(cx, "close_deletes_row_0_running"));
    // Each drawn row is laid out and animates its spinner every frame: the
    // rows below the 200px list must not exist as elements.
    let drawn_rows = (0..FILES)
        .filter(|ix| {
            let selector: &'static str = format!("close_deletes_row_{ix}_running").leak();
            cx.debug_bounds(selector).is_some()
        })
        .count();
    assert!(
        (1..=20).contains(&drawn_rows),
        "{drawn_rows} rows were drawn for a list a few rows tall"
    );

    // Every row settles, drawn or not.
    let items: Vec<(&str, ItemOutcome)> = sources
        .iter()
        .map(|path| (*path, ItemOutcome::Completed))
        .collect();
    deliver(&root, cx, result(request.id, &items));
    let settled = statuses(cx);
    for ix in [0, FILES / 2, FILES - 1] {
        assert_eq!(settled[ix], DeleteStatus::Finished, "row {ix}");
    }
    assert!(drawn(cx, "close_deletes_row_0_finished"));
    assert!(drawn(cx, "close_deletes_confirm"));
}

#[gpui::test]
fn rows_are_one_text_line_and_the_gap_apart(cx: &mut gpui::TestAppContext) {
    // Real shaping: the pitch is a line of the row's own text size.
    gitcomet_ui_kit::test_support::use_real_text_backend(cx);
    let (root, cx) = open_window(cx);
    let request = hold(&root, cx, trash(&["/work/a.txt", "/work/b.txt"]));
    close_window(cx);
    deliver(
        &root,
        cx,
        result(request.id, &[("", ItemOutcome::Failed("refused".into()))]),
    );

    // A row is as tall as its text, and the note is one line of that text;
    // rows are 4px apart, as in the list they were first drawn in. The list
    // lays rows out on whole pixels, hence the half pixel of slack.
    let line = bounds(cx, "close_deletes_note_0").size.height;
    let pitch = bounds(cx, "close_deletes_row_1_failed").top()
        - bounds(cx, "close_deletes_row_0_failed").top();
    assert!(
        (pitch - (line + gpui::px(4.0))).abs() <= gpui::px(0.5),
        "rows are {pitch:?} apart for a {line:?} line"
    );
}

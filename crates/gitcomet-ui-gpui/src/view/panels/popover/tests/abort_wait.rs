//! Aborting a paused operation with an extension's abort hook registered:
//! the confirmation waits for the hook's task, and the abort runs when the
//! confirmation closes itself.

use super::branch::TrackingRepo;
use super::git_flow::{REPO, apply_repo, click, is_open, repo_with};
use super::git_flow_finish::{facts, feature_repo, paused};
use super::*;
use futures::channel::oneshot;
use gitcomet_core::git_flow::record::FlowPause;
use gitcomet_core::services::SequencerState;
use gitcomet_extension_api::{ABORT_HOOK_WAIT, Extension, ExtensionId, Registrar, Registry};
use gitcomet_state::model::{AppState, Loadable, RepoState};
use std::cell::RefCell;
use std::path::PathBuf;

const WAITING_REASON: &str = "Waiting for running work to stop";

thread_local! {
    /// The working copy each abort hook call was for.
    static CALLS: RefCell<Vec<PathBuf>> = const { RefCell::new(Vec::new()) };
    /// Ends the task the last hook call returned.
    static STOPPED: RefCell<Option<oneshot::Sender<()>>> = const { RefCell::new(None) };
    /// How many returned tasks ran to their end.
    static FINISHED: std::cell::Cell<usize> = const { std::cell::Cell::new(0) };
}

/// An extension with work running on every repository: its abort hook
/// returns a task that ends, and counts itself finished, when the test says
/// the work has stopped.
struct RunsWork;

impl Extension for RunsWork {
    fn id(&self) -> ExtensionId {
        ExtensionId::new("com.example.runs-work").unwrap()
    }

    fn register(&self, registrar: &mut Registrar) {
        registrar.abort_hook(
            "stop-work",
            std::rc::Rc::new(|request, cx| {
                CALLS.with_borrow_mut(|calls| calls.push(request.repository.workdir().into()));
                let (stopped, stops) = oneshot::channel();
                STOPPED.set(Some(stopped));
                Some(cx.spawn(async move |_| {
                    let _ = stops.await;
                    FINISHED.set(FINISHED.get() + 1);
                }))
            }),
        );
    }
}

fn hook_calls() -> Vec<PathBuf> {
    CALLS.with_borrow(Clone::clone)
}

fn work_stops(cx: &mut gpui::VisualTestContext) {
    let stopped = STOPPED.take().expect("a hook returned a task");
    let _ = stopped.send(());
    cx.run_until_parked();
}

struct Fixture {
    _temp: tempfile::TempDir,
    workdir: PathBuf,
    tracking: Arc<TrackingRepo>,
    view: gpui::Entity<GitCometView>,
}

fn merging(workdir: PathBuf) -> RepoState {
    let mut repo = repo_with(workdir, &["main"]);
    repo.merge_commit_message = Loadable::Ready(Some("Merge branch 'topic'".to_owned()));
    repo
}

/// A window over a repository `repo` makes, with [`RunsWork`] registered
/// when `hooked`.
fn window(
    cx: &mut gpui::TestAppContext,
    hooked: bool,
    repo: impl FnOnce(PathBuf) -> RepoState,
) -> (Fixture, &mut gpui::VisualTestContext) {
    CALLS.take();
    STOPPED.take();
    FINISHED.take();
    if hooked {
        cx.update(|app| {
            crate::view::extension_host::install(
                Registry::build(vec![Box::new(RunsWork)]).unwrap(),
                app,
            )
        });
    }
    let temp = tempfile::tempdir().unwrap();
    let workdir = temp.path().to_path_buf();
    let tracking = Arc::new(TrackingRepo::new(workdir.clone()));
    let (store, events) = AppStore::new_test(Arc::new(TestBackend));
    let (view, cx) = GitCometView::open_test_window(cx, store, events);
    cx.update(|_, app| crate::view::extension_host::window_opened(&view, app));
    apply_repo(&view, repo(workdir.clone()), cx);
    cx.update(|window, app| {
        view.read(app)
            .store
            .insert_repo_for_test(REPO, tracking.clone());
        let _ = window.draw(app);
    });
    let fixture = Fixture {
        _temp: temp,
        workdir,
        tracking,
        view,
    };
    (fixture, cx)
}

fn open_abort_confirmation(fixture: &Fixture, cx: &mut gpui::VisualTestContext) {
    open_popover(
        fixture,
        PopoverKind::MergeAbortConfirm { repo_id: REPO },
        cx,
    );
}

fn open_popover(fixture: &Fixture, kind: PopoverKind, cx: &mut gpui::VisualTestContext) {
    cx.update(|window, app| {
        fixture.view.update(app, |view, cx| {
            view.popover_host.update(cx, |host, cx| {
                host.open_popover_centered(kind, window, cx);
            });
        });
    });
    cx.run_until_parked();
    crate::view::test_support::redraw(cx);
}

/// What the repository was told to do, once the store has run everything
/// dispatched so far.
fn ran(fixture: &Fixture, cx: &mut gpui::VisualTestContext) -> Vec<String> {
    crate::view::test_support::drain_store_worker(&fixture.view, cx);
    fixture.tracking.actions()
}

/// The repository is told to do exactly `action`. The store hands it to a
/// worker, which can still be about to start once the store itself is idle.
#[track_caller]
fn assert_runs(fixture: &Fixture, action: &str, cx: &mut gpui::VisualTestContext) {
    crate::view::test_support::drain_store_worker(&fixture.view, cx);
    super::branch::wait_until(action, || !fixture.tracking.actions().is_empty());
    assert_eq!(ran(fixture, cx), [action]);
}

fn toasts(
    fixture: &Fixture,
    cx: &mut gpui::VisualTestContext,
) -> Vec<(components::ToastKind, String)> {
    cx.update(|_, app| {
        fixture
            .view
            .read(app)
            .toast_host
            .read(app)
            .toasts_for_tests(app)
    })
}

fn hovered_reason(
    fixture: &Fixture,
    selector: &'static str,
    cx: &mut gpui::VisualTestContext,
) -> Option<String> {
    let button = cx.debug_bounds(selector).expect("the confirm button");
    cx.simulate_mouse_move(button.center(), None, gpui::Modifiers::default());
    crate::view::test_support::wait_for_native_tooltip(cx);
    crate::view::test_support::tooltip_text(cx, &fixture.view).map(|text| text.to_string())
}

#[gpui::test]
fn a_confirmed_abort_runs_at_once_when_no_extension_hooks_it(cx: &mut gpui::TestAppContext) {
    let (fixture, cx) = window(cx, false, merging);
    open_abort_confirmation(&fixture, cx);
    click(cx, "merge_abort_go");

    assert!(!is_open(&fixture.view, cx));
    assert_runs(&fixture, "merge-abort", cx);
}

#[gpui::test]
fn a_confirmed_sequencer_abort_aborts_the_sequencer(cx: &mut gpui::TestAppContext) {
    let (fixture, cx) = window(cx, false, |workdir| {
        let mut repo = repo_with(workdir, &["main"]);
        repo.sequencer_state = Loadable::Ready(SequencerState::CherryPick);
        repo
    });
    open_abort_confirmation(&fixture, cx);
    click(cx, "cherry_pick_abort_go");

    assert_runs(&fixture, "sequencer-abort", cx);
}

#[gpui::test]
fn the_confirmation_waits_for_the_hooks_task_then_aborts_and_closes(cx: &mut gpui::TestAppContext) {
    let (fixture, cx) = window(cx, true, merging);
    open_abort_confirmation(&fixture, cx);
    click(cx, "merge_abort_go");
    crate::view::test_support::redraw(cx);

    assert_eq!(hook_calls(), std::slice::from_ref(&fixture.workdir));
    assert!(is_open(&fixture.view, cx), "open while the work stops");
    assert_eq!(
        hovered_reason(&fixture, "merge_abort_go", cx).as_deref(),
        Some(WAITING_REASON)
    );
    click(cx, "merge_abort_go");
    assert_eq!(hook_calls().len(), 1, "the waiting button confirms nothing");
    assert!(ran(&fixture, cx).is_empty(), "no abort beside running work");

    work_stops(cx);
    assert!(!is_open(&fixture.view, cx));
    assert_runs(&fixture, "merge-abort", cx);
}

#[gpui::test]
fn the_abort_runs_once_the_wait_bound_passes_though_the_work_has_not_stopped(
    cx: &mut gpui::TestAppContext,
) {
    let (fixture, cx) = window(cx, true, merging);
    open_abort_confirmation(&fixture, cx);
    click(cx, "merge_abort_go");

    cx.executor()
        .advance_clock(ABORT_HOOK_WAIT - std::time::Duration::from_millis(1));
    cx.run_until_parked();
    assert!(ran(&fixture, cx).is_empty());

    cx.executor()
        .advance_clock(std::time::Duration::from_millis(1));
    cx.run_until_parked();
    assert!(!is_open(&fixture.view, cx));
    assert_runs(&fixture, "merge-abort", cx);
}

#[gpui::test]
fn a_hooks_task_runs_to_its_end_after_the_wait_bound_gave_up_on_it(cx: &mut gpui::TestAppContext) {
    let (fixture, cx) = window(cx, true, merging);
    open_abort_confirmation(&fixture, cx);
    click(cx, "merge_abort_go");
    cx.executor().advance_clock(ABORT_HOOK_WAIT);
    cx.run_until_parked();
    assert_runs(&fixture, "merge-abort", cx);
    assert_eq!(FINISHED.get(), 0);

    work_stops(cx);
    assert_eq!(FINISHED.get(), 1, "the stop is not cut off halfway");
}

#[gpui::test]
fn a_hooks_task_runs_to_its_end_after_the_confirmation_is_cancelled(cx: &mut gpui::TestAppContext) {
    let (fixture, cx) = window(cx, true, merging);
    open_abort_confirmation(&fixture, cx);
    click(cx, "merge_abort_go");
    click(cx, "merge_abort_cancel");
    assert_eq!(FINISHED.get(), 0);

    work_stops(cx);
    assert_eq!(FINISHED.get(), 1, "the stop is not cut off halfway");
    assert!(ran(&fixture, cx).is_empty());
}

#[gpui::test]
fn cancelling_the_waiting_confirmation_cancels_the_abort_and_a_new_one_asks_again(
    cx: &mut gpui::TestAppContext,
) {
    let (fixture, cx) = window(cx, true, merging);
    open_abort_confirmation(&fixture, cx);
    click(cx, "merge_abort_go");
    click(cx, "merge_abort_cancel");
    assert!(!is_open(&fixture.view, cx));

    work_stops(cx);
    cx.executor().advance_clock(ABORT_HOOK_WAIT);
    cx.run_until_parked();
    assert!(
        ran(&fixture, cx).is_empty(),
        "the cancelled abort never runs"
    );
    assert!(toasts(&fixture, cx).is_empty(), "the user's own dismissal");

    open_abort_confirmation(&fixture, cx);
    assert_eq!(
        hovered_reason(&fixture, "merge_abort_go", cx),
        None,
        "a confirmation opened anew does not wait"
    );
    click(cx, "merge_abort_go");
    assert_eq!(hook_calls().len(), 2);
    work_stops(cx);
    assert_runs(&fixture, "merge-abort", cx);
}

#[gpui::test]
fn opening_the_command_palette_dismisses_the_waiting_confirmation(cx: &mut gpui::TestAppContext) {
    let (fixture, cx) = window(cx, true, merging);
    open_abort_confirmation(&fixture, cx);
    click(cx, "merge_abort_go");

    cx.update(|window, app| {
        fixture
            .view
            .update(app, |view, cx| view.open_command_palette(window, cx));
    });
    cx.run_until_parked();
    assert!(!is_open(&fixture.view, cx));

    work_stops(cx);
    assert!(ran(&fixture, cx).is_empty());
}

#[gpui::test]
fn the_palette_leaves_a_confirmation_that_does_not_wait_open(cx: &mut gpui::TestAppContext) {
    let (fixture, cx) = window(cx, true, merging);
    open_abort_confirmation(&fixture, cx);

    cx.update(|window, app| {
        fixture
            .view
            .update(app, |view, cx| view.open_command_palette(window, cx));
    });
    cx.run_until_parked();
    assert!(is_open(&fixture.view, cx));
}

#[gpui::test]
fn closing_the_repository_dismisses_its_waiting_confirmation(cx: &mut gpui::TestAppContext) {
    let (fixture, cx) = window(cx, true, merging);
    open_abort_confirmation(&fixture, cx);
    click(cx, "merge_abort_go");

    let closed = Arc::new(AppState::test_default());
    cx.update(|window, app| {
        fixture.view.update(app, |view, cx| {
            view.store.replace_snapshot_for_test(Arc::clone(&closed));
            crate::view::test_support::push_test_state(view, closed, cx);
        });
        let _ = window.draw(app);
    });
    cx.run_until_parked();
    assert!(!is_open(&fixture.view, cx));

    work_stops(cx);
    assert!(ran(&fixture, cx).is_empty());
}

#[gpui::test]
fn a_prompt_that_displaces_the_waiting_confirmation_says_the_abort_did_not_run(
    cx: &mut gpui::TestAppContext,
) {
    let (fixture, cx) = window(cx, true, merging);
    open_abort_confirmation(&fixture, cx);
    click(cx, "merge_abort_go");

    open_popover(
        &fixture,
        PopoverKind::PullReconcilePrompt { repo_id: REPO },
        cx,
    );
    work_stops(cx);
    assert!(ran(&fixture, cx).is_empty());
    assert_eq!(
        toasts(&fixture, cx),
        [(
            components::ToastKind::Warning,
            "The abort did not run: another prompt opened before running work had stopped. \
             Abort again to run it."
                .to_owned()
        )]
    );
}

/// A window whose Git Flow finish paused at `pause`, with a merge in
/// progress, and Git Flow's Abort confirmed.
fn git_flow_abort_confirmed(
    cx: &mut gpui::TestAppContext,
    pause: FlowPause,
) -> (Fixture, &mut gpui::VisualTestContext) {
    let (fixture, cx) = window(cx, true, |workdir| {
        let mut repo = feature_repo(workdir, facts(true, true), None);
        repo.git_flow = paused(Some(pause));
        repo.merge_commit_message = Loadable::Ready(Some("Merge branch 'topic'".to_owned()));
        repo
    });
    open_popover(
        &fixture,
        PopoverKind::git_flow(REPO, GitFlowPopoverKind::AbortConfirm),
        cx,
    );
    click(cx, "git_flow_abort_go");
    (fixture, cx)
}

#[gpui::test]
fn a_git_flow_abort_waits_for_the_hooks_while_git_flow_holds_the_merge(
    cx: &mut gpui::TestAppContext,
) {
    let (fixture, cx) = git_flow_abort_confirmed(cx, FlowPause::Merge);
    assert_eq!(hook_calls(), std::slice::from_ref(&fixture.workdir));
    assert!(is_open(&fixture.view, cx));

    work_stops(cx);
    assert!(!is_open(&fixture.view, cx));
}

#[gpui::test]
fn a_git_flow_abort_beside_the_users_own_merge_runs_no_hook(cx: &mut gpui::TestAppContext) {
    let (fixture, cx) = git_flow_abort_confirmed(cx, FlowPause::Push);
    assert!(hook_calls().is_empty());
    assert!(!is_open(&fixture.view, cx));
}

//! The External window placement: the diff in a window of its own.

use super::*;
use crate::view::panes::main::MainPaneContent;

fn windows(cx: &mut gpui::VisualTestContext) -> Vec<gpui::AnyWindowHandle> {
    cx.cx.update(|app| app.windows())
}

/// The window's own context, drawn.
fn drawn(
    window: gpui::AnyWindowHandle,
    cx: &mut gpui::VisualTestContext,
) -> gpui::VisualTestContext {
    let mut external = gpui::VisualTestContext::from_window(window, cx);
    for _ in 0..2 {
        external.update(|window, app| {
            let _ = window.draw(app);
        });
        external.run_until_parked();
    }
    external
}

impl NavigationFixture {
    fn external_window(&self, cx: &mut gpui::VisualTestContext) -> Option<gpui::AnyWindowHandle> {
        sync_view_with_store(cx, &self.root);
        cx.update(|_, app| {
            self.root
                .read(app)
                .main_pane
                .read(app)
                .external_diff_window()
        })
    }

    /// Commit `index`'s diff, opened with the External window placement.
    fn open_external(
        &self,
        cx: &mut gpui::VisualTestContext,
        index: usize,
    ) -> gpui::AnyWindowHandle {
        self.place_diff(cx, DiffPlacement::ExternalWindow);
        self.select_diff(cx, index);
        self.external_window(cx).expect("the diff's window opens")
    }

    fn wait_for_closed_diff(&self, cx: &mut gpui::VisualTestContext, what: &str) {
        wait_for_store(cx, &self.root, what, || self.shown_diff().is_none());
        assert_eq!(self.external_window(cx), None, "{what}: the window closed");
    }

    fn placement(&self, cx: &mut gpui::VisualTestContext) -> DiffPlacement {
        cx.update(|_, app| self.root.read(app).main_pane.read(app).diff_placement(app))
    }

    fn diff_width(&self, cx: &mut gpui::VisualTestContext) -> Pixels {
        cx.update(|_, app| {
            self.root
                .read(app)
                .diff_renderer
                .read(app)
                .main_pane_content_width()
        })
    }
}

/// The diff opens in a window of its own once there is one to show, and
/// History keeps the main window.
#[gpui::test]
fn the_diff_opens_in_its_own_window_and_history_stays(cx: &mut gpui::TestAppContext) {
    let (fixture, cx) = mount_navigation(cx, false, 6);
    let before = windows(cx).len();
    fixture.place_diff(cx, DiffPlacement::ExternalWindow);
    assert_eq!(fixture.external_window(cx), None, "no diff, no window");

    fixture.select_diff(cx, 0);
    let window = fixture.external_window(cx).expect("the window opens");
    assert_eq!(windows(cx).len(), before + 1);
    assert_eq!(fixture.content(cx), MainPaneContent::History);
    assert!(
        fixture.drawn(cx, "diff_placement").is_none(),
        "the diff left the main window"
    );
    let mut external = drawn(window, cx);
    assert!(
        external.debug_bounds("diff_placement").is_some(),
        "the diff draws in its window"
    );
}

/// Another diff, and a commit clicked in History, keep the one window.
#[gpui::test]
fn the_window_stays_while_the_diff_changes(cx: &mut gpui::TestAppContext) {
    let (fixture, cx) = mount_navigation(cx, false, 6);
    let window = fixture.open_external(cx, 0);
    let count = windows(cx).len();

    fixture.select_diff(cx, 1);
    assert_eq!(fixture.external_window(cx), Some(window));

    fixture.click(cx, "history_row_2");
    fixture.assert_commit(cx, 2);
    assert!(
        fixture.shown_diff().is_some(),
        "selecting a commit keeps the diff open"
    );
    assert_eq!(fixture.external_window(cx), Some(window));
    assert_eq!(windows(cx).len(), count);
}

/// The diff's ×, Escape, the window's own close and a diff closed from
/// elsewhere each close the window and the diff. The placement stays, so
/// the next diff opens a window again.
#[gpui::test]
fn every_way_of_closing_closes_the_diff_and_its_window(cx: &mut gpui::TestAppContext) {
    let (fixture, cx) = mount_navigation(cx, false, 6);
    let count = windows(cx).len();

    let window = fixture.open_external(cx, 0);
    let mut external = drawn(window, cx);
    let close = external.debug_bounds("diff_close").expect("close button");
    external.simulate_click(close.center(), gpui::Modifiers::default());
    fixture.wait_for_closed_diff(cx, "the close button");
    assert_eq!(windows(cx).len(), count);
    assert_eq!(fixture.placement(cx), DiffPlacement::ExternalWindow);

    let window = fixture.open_external(cx, 1);
    let mut external = drawn(window, cx);
    external.update(|window, app| {
        let focus = fixture
            .root
            .read(app)
            .diff_renderer
            .read(app)
            .diff_panel_focus_handle
            .clone();
        window.focus(&focus, app);
    });
    external.simulate_keystrokes("escape");
    fixture.wait_for_closed_diff(cx, "Escape");

    let window = fixture.open_external(cx, 2);
    let mut external = drawn(window, cx);
    external.update(|window, _| window.remove_window());
    fixture.wait_for_closed_diff(cx, "the window's own close");

    fixture.open_external(cx, 3);
    fixture
        .store
        .dispatch(Msg::ClearDiffSelection { repo_id: RepoId(1) });
    fixture.wait_for_closed_diff(cx, "a diff closed from elsewhere");
    assert_eq!(windows(cx).len(), count);
}

/// Switching to a repository with no open diff closes the window and keeps
/// the first repository's diff, which opens a window again on the way back.
#[gpui::test]
fn a_repository_without_a_diff_closes_the_window(cx: &mut gpui::TestAppContext) {
    let (fixture, cx) = mount_navigation(cx, false, 6);
    fixture.open_external(cx, 0);

    let activate = |cx: &mut gpui::VisualTestContext, repo: RepoId| {
        let mut state = (*fixture.store.snapshot()).clone();
        if state.repos.len() == 1 {
            let mut second = state.repos[0].clone();
            second.id = RepoId(2);
            second.diff_state.diff_target = None;
            state.repos.push(second);
        }
        state.active_repo = Some(repo);
        fixture
            .store
            .replace_snapshot_for_test(Arc::new(state.clone()));
        set_history_view_state_for_tests(cx, &fixture.root, Arc::new(state));
    };

    activate(cx, RepoId(2));
    assert_eq!(fixture.external_window(cx), None);
    assert!(
        fixture.shown_diff().is_some(),
        "the first repository keeps its diff"
    );

    activate(cx, RepoId(1));
    assert!(fixture.external_window(cx).is_some());
}

/// The window closes with the main window and closes no diff on the way.
#[gpui::test]
fn the_window_closes_with_the_main_window(cx: &mut gpui::TestAppContext) {
    let (fixture, cx) = mount_navigation(cx, false, 6);
    fixture.open_external(cx, 0);
    cx.update(|window, _| window.remove_window());
    cx.run_until_parked();
    assert!(windows(cx).is_empty());
    assert!(
        fixture.shown_diff().is_some(),
        "closing the app's window is not closing the diff"
    );
}

/// A window gate closes the window without closing the diff, and lifting
/// it opens the window again.
#[gpui::test]
fn a_window_gate_closes_the_window_until_it_lifts(cx: &mut gpui::TestAppContext) {
    let (fixture, cx) = mount_navigation(cx, false, 6);
    fixture.open_external(cx, 0);
    let block = |cx: &mut gpui::VisualTestContext, blocked: bool| {
        cx.update(|_, app| {
            let main = fixture.root.read(app).main_pane.clone();
            main.update(app, |main, cx| main.set_external_diff_blocked(blocked, cx));
        });
    };

    block(cx, true);
    assert_eq!(fixture.external_window(cx), None);
    assert!(fixture.shown_diff().is_some(), "the diff stays open");

    block(cx, false);
    assert!(fixture.external_window(cx).is_some());
}

/// The diff is as wide as its window, whichever window draws last, and
/// takes the main pane's width again when it returns.
#[gpui::test]
fn the_diff_takes_its_window_width(cx: &mut gpui::TestAppContext) {
    let (fixture, cx) = mount_navigation(cx, false, 6);
    let history_width = |cx: &mut gpui::VisualTestContext| {
        fixture.drawn(cx, "history_row_0").map(|row| row.size.width)
    };
    let in_main = history_width(cx);
    let window = fixture.open_external(cx, 0);
    let mut external = drawn(window, cx);
    let viewport = external.update(|window, _| window.viewport_size().width);
    assert_eq!(fixture.diff_width(cx), viewport);

    external.simulate_resize(gpui::size(px(700.0), px(500.0)));
    let mut external = drawn(window, cx);
    let resized = external.update(|window, _| window.viewport_size().width);
    assert_eq!(resized, px(700.0));
    assert_eq!(fixture.diff_width(cx), resized);

    // The main window draws after the diff's window and changes nothing.
    assert_eq!(history_width(cx), in_main, "History keeps its own width");
    assert_eq!(fixture.diff_width(cx), resized);

    fixture.place_diff(cx, DiffPlacement::FullScreen);
    assert_eq!(fixture.external_window(cx), None);
    let main_viewport = cx.update(|window, _| window.viewport_size().width);
    assert!(
        fixture.diff_width(cx) < main_viewport,
        "back in the main pane, beside the side panes"
    );
}

/// A diff key pressed in the main window does not reach the diff in its
/// own window.
#[gpui::test]
fn a_diff_key_in_the_main_window_leaves_the_external_diff_alone(cx: &mut gpui::TestAppContext) {
    let (fixture, cx) = mount_navigation(cx, false, 6);
    let key = gpui::Keystroke::parse("escape").expect("keystroke");
    let pressed_outside = |cx: &mut gpui::VisualTestContext| {
        cx.update(|window, app| {
            let diff = fixture.root.read(app).diff_renderer.clone();
            diff.update(app, |diff, cx| {
                diff.handle_diff_shortcut_from_outside(&key, window, cx)
            })
        })
    };

    fixture.open_external(cx, 0);
    assert!(!pressed_outside(cx));
    assert!(fixture.shown_diff().is_some(), "Escape closed nothing");

    fixture.place_diff(cx, DiffPlacement::FullScreen);
    assert!(
        pressed_outside(cx),
        "in the main pane the key is the diff's"
    );
}

/// Revealing a commit selects it in History and leaves the diff's window.
#[gpui::test]
fn reveal_keeps_the_external_diff(cx: &mut gpui::TestAppContext) {
    let (fixture, cx) = mount_navigation(cx, false, 6);
    let window = fixture.open_external(cx, 0);
    let commit = fixture.commits[3].id.clone();
    cx.update(|_, app| {
        let main = fixture.root.read(app).main_pane.clone();
        main.update(app, |main, cx| {
            main.reveal_history_commit(RepoId(1), commit, None, cx)
        });
    });
    fixture.assert_commit(cx, 3);
    assert!(fixture.shown_diff().is_some(), "the diff stays open");
    assert_eq!(fixture.external_window(cx), Some(window));
}

/// Going back to the graph focuses History and leaves the diff's window.
#[gpui::test]
fn going_to_the_graph_keeps_the_external_diff(cx: &mut gpui::TestAppContext) {
    use crate::view::review_navigation::ReviewNavigation;

    let (fixture, cx) = mount_navigation(cx, false, 6);
    let window = fixture.open_external(cx, 0);
    fixture.navigate(cx, ReviewNavigation::Graph);
    assert_eq!(fixture.focused_stop(cx), MainStop::History);
    assert!(fixture.shown_diff().is_some(), "the diff stays open");
    assert_eq!(fixture.external_window(cx), Some(window));
}

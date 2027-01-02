//! The External window placement: the diff in a window of its own.

use super::*;
use crate::view::panes::main::MainPaneContent;

mod keys;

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

fn open_panel_position(
    handle: gpui::AnyWindowHandle,
    cx: &mut gpui::VisualTestContext,
) -> gpui::VisualTestContext {
    let mut external = drawn(handle, cx);
    for selector in ["diff_action_menu", "context_menu_panel_position"] {
        let button = external.debug_bounds(selector).unwrap().center();
        external.simulate_click(button, gpui::Modifiers::default());
        external = drawn(handle, cx);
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
        cx.update(|_, app| self.diff.read(app).main_pane_content_width())
    }
}

#[gpui::test]
fn the_placement_menu_can_detach_and_reattach_the_diff(cx: &mut gpui::TestAppContext) {
    let (fixture, cx) = mount_navigation(cx, false, 6);
    fixture.open_diff_of(cx, 0);
    fixture.choose_panel_position(cx, "context_menu_external_window");
    let handle = fixture.external_window(cx).expect("detached diff");
    let mut external = open_panel_position(handle, cx);
    let split = external
        .debug_bounds("context_menu_split_below")
        .expect("menu in the diff window");
    assert!(fixture.drawn(cx, "context_menu_split_below").is_none());
    assert!(external.update(|_, app| crate::view::tooltip::tooltips_suppressed_by_overlay(app)));
    assert!(!cx.update(|_, app| crate::view::tooltip::tooltips_suppressed_by_overlay(app)));
    external.simulate_click(split.center(), gpui::Modifiers::default());
    assert_eq!(fixture.external_window(cx), None);
    assert_eq!(fixture.placement(cx), DiffPlacement::SplitBelow);
    assert!(fixture.drawn(cx, "main_split_diff").is_some());
}

#[gpui::test]
fn a_side_diff_can_detach_and_return_to_any_canvas_placement(cx: &mut gpui::TestAppContext) {
    let (fixture, cx) = mount_navigation(cx, false, 6);
    cx.simulate_resize(gpui::size(px(1770.), px(900.)));
    fixture.open_diff_of(cx, 0);
    let target = fixture.shown_diff();
    let full_width = fixture.diff_width(cx);
    fixture.choose_panel_position(cx, "context_menu_split_right");
    let side = "side_panel_history_diff";
    let side_width = cx.debug_bounds(side).unwrap().size.width;
    assert!(side_width < full_width);
    fixture.choose_panel_position(cx, "context_menu_external_window");
    let handle = fixture.external_window(cx).unwrap();
    assert!(cx.debug_bounds(side).is_none());
    let mut external = open_panel_position(handle, cx);
    let edge = external.debug_bounds("context_menu_left_edge").unwrap();
    external.simulate_click(edge.center(), gpui::Modifiers::default());
    assert_eq!(fixture.external_window(cx), None);
    let edge_width = cx.debug_bounds(side).unwrap().size.width;
    assert_eq!(
        edge_width,
        cx.debug_bounds("repository_canvas").unwrap().size.width
    );
    assert_eq!(fixture.diff_width(cx), edge_width);
    for command in [
        "context_menu_split_above",
        "context_menu_split_below",
        "context_menu_full_screen",
    ] {
        fixture.choose_panel_position(cx, command);
        assert!(cx.debug_bounds(side).is_none());
        assert_eq!(fixture.diff_width(cx), full_width);
        assert_eq!(fixture.shown_diff(), target);
    }
}

#[gpui::test]
fn canvas_tooltips_follow_the_diff_to_its_window_and_back(cx: &mut gpui::TestAppContext) {
    let (fixture, cx) = mount_navigation(cx, false, 6);
    let handle = fixture.open_external(cx, 0);
    let mut external = drawn(handle, cx);
    let hover = |window: &mut gpui::VisualTestContext, row| {
        window.simulate_mouse_move(
            gpui::point(px(100.0), px(100.0)),
            None,
            gpui::Modifiers::default(),
        );
        window.update(|_, app| {
            fixture.diff.update(app, |pane, cx| {
                pane.update_blame_annot_hover(
                    Some((row, crate::view::rows::AnnotArea::Message)),
                    Some("Commit message".into()),
                    cx,
                )
            });
        });
        window.run_until_parked();
        window.update(|window, app| {
            let _ = window.draw(app);
        });
    };
    hover(&mut external, 0);
    assert!(external.debug_bounds("tooltip_content").is_some());
    assert!(fixture.drawn(cx, "tooltip_content").is_none());
    fixture.place_diff(cx, DiffPlacement::SplitBelow);
    hover(cx, 1);
    assert!(cx.debug_bounds("tooltip_content").is_some());
}

#[gpui::test]
fn the_detached_settings_menu_toggles_the_current_diff_preference(cx: &mut gpui::TestAppContext) {
    let (fixture, cx) = mount_navigation(cx, false, 6);
    let handle = fixture.open_external(cx, 0);
    let mut external = drawn(handle, cx);
    let diff = &fixture.diff;
    external.update(|window, app| {
        diff.update(app, |pane, cx| {
            pane.open_popover_at(
                PopoverKind::DiffMenu,
                gpui::point(px(60.0), px(60.0)),
                window,
                cx,
            )
        });
    });
    let initial = cx.update(|_, app| diff.read(app).diff_word_wrap);
    cx.update(|_, app| {
        fixture
            .root
            .update(app, |root, cx| root.set_diff_word_wrap(!initial, cx))
    });
    let mut external = drawn(handle, cx);
    let item = external
        .debug_bounds("context_menu_word_wrap")
        .expect("word wrap option");
    external.simulate_click(item.center(), gpui::Modifiers::default());
    external.run_until_parked();
    assert_eq!(cx.update(|_, app| diff.read(app).diff_word_wrap), initial);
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
        fixture.drawn(cx, "diff_action_menu").is_none(),
        "the diff left the main window"
    );
    let mut external = drawn(window, cx);
    assert!(
        external.debug_bounds("diff_action_menu").is_some(),
        "the diff draws in its window"
    );
}

#[gpui::test]
fn reopening_the_diff_restores_its_frame(cx: &mut gpui::TestAppContext) {
    let (fixture, cx) = mount_navigation(cx, false, 6);
    let first = fixture.open_external(cx, 0);
    let mut external = drawn(first, cx);
    let initial =
        external.update(|window, app| crate::app::capture_window_placement(window, app, None));
    assert_eq!(
        cx.update(|_, app| fixture
            .root
            .read(app)
            .current_workspace_layout(app)
            .external_diff_window),
        Some(initial),
        "the first normal frame is available even if the first resize maximizes the window"
    );
    let frame = Bounds::new(
        gpui::point(px(65.0), px(42.0)),
        gpui::size(px(740.0), px(420.0)),
    );
    external.cx.test_window(first).simulate_move(frame.origin);
    external.simulate_resize(frame.size);
    external.run_until_parked();
    external.update(|window, _| window.remove_window());
    fixture.wait_for_closed_diff(cx, "closing the moved diff");
    let second = fixture.open_external(cx, 1);
    assert_eq!(drawn(second, cx).update(|window, _| window.bounds()), frame);
}

/// With no saved frame the window opens over the main window, which may be
/// on another display than the primary one, and stays on its display.
#[gpui::test]
fn a_first_window_opens_over_the_main_window(cx: &mut gpui::TestAppContext) {
    let (fixture, cx) = mount_navigation(cx, false, 6);
    let main = cx.update(|window, _| window.window_handle());
    let place_main = |cx: &mut gpui::VisualTestContext, frame: Bounds<Pixels>| {
        cx.cx.test_window(main).simulate_move(frame.origin);
        cx.simulate_resize(frame.size);
        cx.run_until_parked();
        cx.update(|window, _| window.bounds())
    };
    let main_frame = place_main(
        cx,
        Bounds::new(
            gpui::point(px(900.0), px(300.0)),
            gpui::size(px(800.0), px(600.0)),
        ),
    );
    let window = fixture.open_external(cx, 0);
    let opened = drawn(window, cx).update(|window, _| window.bounds());
    assert_eq!(
        opened.center(),
        main_frame.center(),
        "centred over the main window"
    );

    // Near the display's corner it moves just far enough to stay on it.
    let close = drawn(window, cx)
        .debug_bounds("diff_close")
        .unwrap()
        .center();
    drawn(window, cx).simulate_click(close, gpui::Modifiers::default());
    fixture.wait_for_closed_diff(cx, "the close button");
    cx.update(|_, app| {
        let main = fixture.root.read(app).main_pane.clone();
        main.update(app, |main, _| {
            main.forget_external_diff_placement_for_test()
        });
    });
    place_main(
        cx,
        Bounds::new(
            gpui::point(px(1500.0), px(700.0)),
            gpui::size(px(400.0), px(300.0)),
        ),
    );
    let window = fixture.open_external(cx, 1);
    let opened = drawn(window, cx).update(|window, _| window.bounds());
    let display = cx.update(|window, app| window.display(app).unwrap().visible_bounds());
    assert!(
        opened.right() <= display.right() && opened.bottom() <= display.bottom(),
        "{opened:?} stays on {display:?}"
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

/// The diff's ×, the window's own close and a diff closed from elsewhere
/// each close the window and the diff. The placement stays, so the next
/// diff opens a window again. Escape is not one of them: see
/// `keys::escape_in_the_diff_window_returns_the_keyboard_to_the_files`.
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

/// The window's own close opens no other window while the store clears the
/// diff. Releasing the closed window's view notified the renderer, which
/// still drew the diff with no window, and a new window opened and closed.
#[gpui::test]
fn closing_the_window_opens_no_other(cx: &mut gpui::TestAppContext) {
    let (fixture, cx) = mount_navigation(cx, false, 6);
    let window = fixture.open_external(cx, 0);
    let mut external = drawn(window, cx);
    let opened = std::rc::Rc::new(std::cell::Cell::new(0));
    let _watch = cx.update(|_, app| {
        let opened = opened.clone();
        app.observe_new::<crate::view::pop_out::PopOutView>(move |_, _, _| {
            opened.set(opened.get() + 1)
        })
    });

    external.update(|window, _| window.remove_window());
    fixture.wait_for_closed_diff(cx, "the window's own close");
    assert_eq!(opened.get(), 0, "no window opens on the way to closing");
}

/// The window has the title bar of every other window, above the diff: a
/// strip to move it by and, off macOS, the window controls.
#[gpui::test]
fn the_window_has_the_title_bar_of_every_other_window(cx: &mut gpui::TestAppContext) {
    let (fixture, cx) = mount_navigation(cx, false, 6);
    let mut external = drawn(fixture.open_external(cx, 0), cx);
    let bar = external
        .debug_bounds("titlebar_drag")
        .expect("a title bar to move the window by");
    let diff = external.debug_bounds("diff_action_menu").expect("the diff");
    assert!(diff.top() >= bar.bottom(), "the diff draws below the bar");
    if cfg!(target_os = "macos") {
        return;
    }
    for control in ["titlebar_win_min", "titlebar_win_max", "titlebar_win_close"] {
        assert!(external.debug_bounds(control).is_some(), "{control}");
    }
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

#[gpui::test]
fn the_diff_takes_its_own_content_width(cx: &mut gpui::TestAppContext) {
    let (fixture, cx) = mount_navigation(cx, false, 6);
    let history_width = |cx: &mut gpui::VisualTestContext| {
        fixture.drawn(cx, "history_row_0").map(|row| row.size.width)
    };
    let in_main = history_width(cx);
    let window = fixture.open_external(cx, 0);
    let mut external = drawn(window, cx);
    let body = external.debug_bounds("diff_body_container").unwrap();
    assert_eq!(fixture.diff_width(cx), body.size.width);

    external.simulate_resize(gpui::size(px(360.0), px(500.0)));
    let mut external = drawn(window, cx);
    let resized = external
        .debug_bounds("diff_body_container")
        .unwrap()
        .size
        .width;
    assert!(resized < body.size.width);
    assert_eq!(fixture.diff_width(cx), resized);
    for (button, mode) in [
        ("diff_inline", crate::view::DiffViewMode::Inline),
        ("diff_split", crate::view::DiffViewMode::Split),
    ] {
        let bounds = external.debug_bounds(button).unwrap();
        let header = external.debug_bounds("diff_file_header").unwrap();
        assert!(bounds.left() >= header.left() && bounds.right() <= header.right());
        external.simulate_click(bounds.center(), gpui::Modifiers::default());
        assert_eq!(
            external.update(|_, app| fixture.diff.read(app).diff_view),
            mode
        );
    }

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
            fixture.diff.update(app, |diff, cx| {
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
    fixture.navigate(cx, ReviewNavigation::Graph { close_diff: true });
    assert_eq!(fixture.focused_stop(cx), MainStop::History);
    assert!(fixture.shown_diff().is_some(), "the diff stays open");
    assert_eq!(fixture.external_window(cx), Some(window));
}

/// File history from the diff's own menu opens in the main window's sidebar,
/// which comes forward with the keys.
#[gpui::test]
fn file_history_from_the_external_diff_menu_opens_in_the_main_window(
    cx: &mut gpui::TestAppContext,
) {
    let (fixture, cx) = mount_navigation(cx, false, 6);
    let handle = fixture.open_external(cx, 0);
    let mut external = drawn(handle, cx);
    external.update(|window, app| {
        fixture.diff.update(app, |pane, cx| {
            pane.open_popover_at(
                PopoverKind::DiffEditorMenu {
                    context_actions: Vec::new(),
                    repo_id: Some(RepoId(1)),
                    area: DiffArea::Unstaged,
                    path: Some(PathBuf::from("a.rs")),
                    hunk_patch: None,
                    hunks_count: 0,
                    lines_patch: None,
                    discard_lines_patch: None,
                    lines_count: 0,
                    copy_text: None,
                    copy_target: None,
                },
                gpui::point(px(60.0), px(60.0)),
                window,
                cx,
            )
        });
    });
    let mut external = drawn(handle, cx);
    external.update(|window, _| window.activate());
    assert_eq!(cx.cx.update(|app| app.active_window()), Some(handle));
    let item = external
        .debug_bounds("context_menu_file_history")
        .expect("File history entry");
    external.simulate_click(item.center(), gpui::Modifiers::default());
    external.run_until_parked();
    cx.run_until_parked();

    let pane = cx.update(|_, app| {
        let sidebar = fixture.root.read(app).sidebar_pane.read(app);
        assert!(sidebar.file_history_selected, "History tab selected");
        sidebar.file_history_pane().expect("file history").clone()
    });
    let (target, filter) = cx.update(|_, app| {
        let pane = pane.read(app);
        (pane.target(), pane.filter_input().read(app).focus_handle())
    });
    assert_eq!(
        target,
        Some((
            RepoId(1),
            gitcomet_core::domain::HistorySubject::File("a.rs".into())
        ))
    );
    assert_eq!(
        cx.cx.update(|app| app.active_window()),
        Some(cx.update(|window, _| window.window_handle())),
        "the main window comes forward"
    );
    cx.update(|window, _| {
        assert!(
            filter.is_focused(window),
            "the main window's filter has the keys"
        )
    });
}

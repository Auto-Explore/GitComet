use super::{MainStop, mount_navigation, sync_view_with_store, wait_for_store};
use gpui::{MouseButton, VisualTestContext, point, px, size};

fn horizontal_order(cx: &mut VisualTestContext, expected: &[&'static str]) {
    let mut previous = px(0.);
    for selector in expected {
        let bounds = cx
            .debug_bounds(selector)
            .unwrap_or_else(|| panic!("missing {selector}"));
        let (left, right) = if *selector == DIVIDER {
            (bounds.center().x, bounds.center().x)
        } else {
            (bounds.left(), bounds.right())
        };
        assert!(
            left >= previous && bounds.size.width > px(0.),
            "{selector} {bounds:?} after {previous:?}"
        );
        previous = right;
    }
}

fn drag(cx: &mut VisualTestContext, selector: &'static str, delta: f32) {
    let origin = cx.debug_bounds(selector).unwrap().center();
    let button = MouseButton::Left;
    let end = point(origin.x + px(delta), origin.y);
    cx.simulate_mouse_down(origin, button, Default::default());
    cx.simulate_mouse_move(
        point(origin.x + px(delta / 2.), origin.y),
        Some(button),
        Default::default(),
    );
    cx.simulate_mouse_move(end, Some(button), Default::default());
    cx.simulate_mouse_up(end, button, Default::default());
    cx.run_until_parked();
}

const PANEL: &str = "side_panel_history_diff";
const DIVIDER: &str = "side_panel_divider_history_diff";
const MAIN: &str = "repository_canvas";
const SIDEBAR: &str = "sidebar_pane";
const DETAILS: &str = "details_pane";

#[gpui::test]
fn the_placement_menu_moves_one_diff_across_the_four_locations(cx: &mut gpui::TestAppContext) {
    let (fixture, cx) = mount_navigation(cx, false, 6);
    cx.simulate_resize(size(px(1880.), px(900.)));
    fixture.open_diff_of(cx, 0);
    let target = fixture.shown_diff().unwrap();
    for (command, order) in [
        (
            "context_menu_split_left",
            [SIDEBAR, PANEL, DIVIDER, MAIN, DETAILS],
        ),
        (
            "context_menu_split_right",
            [SIDEBAR, MAIN, DIVIDER, PANEL, DETAILS],
        ),
        (
            "context_menu_left_edge",
            [PANEL, DIVIDER, SIDEBAR, MAIN, DETAILS],
        ),
        (
            "context_menu_right_edge",
            [SIDEBAR, MAIN, DETAILS, DIVIDER, PANEL],
        ),
    ] {
        fixture.click(cx, "diff_placement");
        fixture.click(cx, command);
        horizontal_order(cx, &order);
        assert_eq!(fixture.shown_diff().as_ref(), Some(&target));
        assert!(cx.debug_bounds("history_row_2").is_some());
        let shown = cx.debug_bounds(PANEL).unwrap().size.width;
        assert_eq!(
            cx.update(|_, app| fixture.diff.read(app).main_pane_content_width()),
            shown
        );
    }
    fixture.click(cx, "diff_close");
    wait_for_store(cx, &fixture.root, "diff closed", || {
        fixture.shown_diff().is_none()
    });
    assert!(cx.debug_bounds(PANEL).is_none());
    assert!(cx.debug_bounds(DIVIDER).is_none());
}

#[gpui::test]
fn edge_resize_handles_straddle_a_single_visible_border(cx: &mut gpui::TestAppContext) {
    use crate::kit::test_support::{color_close, painted_fills_inside};

    let (fixture, cx) = mount_navigation(cx, false, 6);
    cx.simulate_resize(size(px(1880.), px(900.)));
    fixture.open_diff_of(cx, 0);
    let border = cx.update(|_, app| fixture.root.read(app).theme.colors.stroke.default);
    for (command, left) in [
        ("context_menu_left_edge", true),
        ("context_menu_right_edge", false),
    ] {
        fixture.click(cx, "diff_placement");
        fixture.click(cx, command);
        let panel = cx.debug_bounds(PANEL).unwrap();
        let handle = cx.debug_bounds(DIVIDER).unwrap();
        let boundary = if left {
            assert_eq!(panel.right(), cx.debug_bounds(SIDEBAR).unwrap().left());
            panel.right()
        } else {
            assert_eq!(
                panel.left(),
                cx.debug_bounds(DETAILS).unwrap().right() + px(1.)
            );
            panel.left()
        };
        assert_eq!(handle.center().x, boundary);
        assert!(handle.size.width >= px(6.));
        let lines = painted_fills_inside(cx, DIVIDER)
            .into_iter()
            .filter(|&fill| color_close(fill, border))
            .count();
        assert_eq!(lines, usize::from(left), "{command}");
    }
}

#[gpui::test]
fn canvas_splits_stop_above_the_bottom_panel_and_edges_run_alongside_it(
    cx: &mut gpui::TestAppContext,
) {
    let (fixture, cx) = mount_navigation(cx, false, 6);
    cx.simulate_resize(size(px(1880.), px(900.)));
    fixture.open_diff_of(cx, 0);
    cx.update(|_, app| {
        fixture
            .root
            .update(app, |view, cx| view.open_reflog_panel_for_active_repo(cx))
    });
    sync_view_with_store(cx, &fixture.root);
    for (command, edge) in [
        ("context_menu_split_left", false),
        ("context_menu_left_edge", true),
        ("context_menu_split_right", false),
        ("context_menu_right_edge", true),
    ] {
        fixture.click(cx, "diff_placement");
        fixture.click(cx, command);
        let panel = cx.debug_bounds(PANEL).unwrap();
        let main = cx.debug_bounds(MAIN).unwrap();
        let details = cx.debug_bounds(DETAILS).unwrap();
        assert!(main.bottom() < details.bottom());
        assert_eq!(
            cx.debug_bounds(DIVIDER).unwrap().size.height,
            panel.size.height
        );
        if edge {
            assert!(panel.top() <= details.top());
            assert!(panel.bottom() >= details.bottom());
        } else {
            assert_eq!(panel.top(), main.top());
            assert_eq!(panel.bottom(), main.bottom());
        }
    }
}

#[gpui::test]
fn dragging_each_location_keeps_the_menus_and_restores_its_own_width(
    cx: &mut gpui::TestAppContext,
) {
    let (fixture, cx) = mount_navigation(cx, false, 6);
    let wide = size(px(1900.), px(900.));
    cx.simulate_resize(wide);
    fixture.open_diff_of(cx, 0);
    let width =
        |cx: &mut VisualTestContext, selector| cx.debug_bounds(selector).unwrap().size.width;
    let sidebar = width(cx, SIDEBAR);
    let details = width(cx, DETAILS);
    let mut saved = Vec::new();
    for (key, delta) in [
        ("context_menu_split_left", 50.),
        ("context_menu_split_right", -100.),
        ("context_menu_left_edge", 150.),
        ("context_menu_right_edge", -200.),
    ] {
        fixture.click(cx, "diff_placement");
        fixture.click(cx, key);
        let before = width(cx, PANEL);
        let center = width(cx, MAIN);
        drag(cx, DIVIDER, delta);
        let after = width(cx, PANEL);
        assert!(
            (after - before - px(delta.abs())).abs() <= px(1.),
            "{key} {before:?} -> {after:?}"
        );
        assert!((center - width(cx, MAIN) - px(delta.abs())).abs() <= px(1.));
        assert_eq!(width(cx, SIDEBAR), sidebar);
        assert_eq!(width(cx, DETAILS), details);
        saved.push((key, after));
    }
    cx.simulate_resize(size(px(1020.), px(900.)));
    sync_view_with_store(cx, &fixture.root);
    assert!(width(cx, PANEL) < saved[3].1);
    assert!(width(cx, MAIN) > px(0.));
    cx.simulate_resize(wide);
    sync_view_with_store(cx, &fixture.root);
    assert_eq!(width(cx, SIDEBAR), sidebar);
    assert_eq!(width(cx, DETAILS), details);
    for (key, expected) in saved {
        fixture.click(cx, "diff_placement");
        fixture.click(cx, key);
        assert!((width(cx, PANEL) - expected).abs() <= px(1.), "{key}");
    }
}

#[gpui::test]
fn a_resized_edge_scales_and_both_menu_dividers_still_reach_the_canvas(
    cx: &mut gpui::TestAppContext,
) {
    use gitcomet_state::session::SidePanelPlacement;
    let (fixture, cx) = mount_navigation(cx, false, 6);
    cx.simulate_resize(size(px(2300.), px(900.)));
    fixture.open_diff_of(cx, 0);
    for (command, placement, selector, handle, delta) in [
        (
            "context_menu_left_edge",
            SidePanelPlacement::LeftEdge,
            SIDEBAR,
            "pane_resize_sidebar",
            40.,
        ),
        (
            "context_menu_right_edge",
            SidePanelPlacement::RightEdge,
            DETAILS,
            "pane_resize_details",
            -40.,
        ),
    ] {
        fixture.click(cx, "diff_placement");
        fixture.click(cx, command);
        let width =
            |cx: &mut VisualTestContext, selector| cx.debug_bounds(selector).unwrap().size.width;
        let automatic = width(cx, PANEL);
        let boundary = cx.debug_bounds(handle).unwrap().center();
        drag(cx, handle, delta);
        assert_eq!(
            cx.debug_bounds(handle).unwrap().center().x,
            boundary.x + px(delta)
        );
        assert_eq!(width(cx, PANEL), automatic);
        drag(cx, DIVIDER, if placement.is_left() { -250. } else { 250. });
        let saved = width(cx, PANEL);
        let original = width(cx, selector);
        let canvas = width(cx, MAIN);
        drag(cx, handle, delta);
        assert_eq!(width(cx, selector), original + px(delta.abs()));
        assert_eq!(width(cx, PANEL), saved);
        assert_eq!(width(cx, MAIN), canvas - px(delta.abs()));
        for percent in [125, 100] {
            cx.update(|window, app| {
                fixture.root.update(app, |view, cx| {
                    view.apply_ui_scale_percent(percent, window, cx)
                });
            });
            sync_view_with_store(cx, &fixture.root);
            assert!((width(cx, PANEL) - saved * (percent as f32 / 100.)).abs() <= px(1.));
            let display = cx.update(|_, app| fixture.root.read(app).current_workspace_layout(app));
            let panel = &display.side_panels["history_diff"];
            assert_eq!(panel.placement, Some(placement));
            let design_width = panel.width(placement).unwrap();
            assert!((px(design_width as f32) - saved).abs() <= px(1.));
        }
    }
}

#[gpui::test]
fn oversized_menu_drags_stop_before_resizing_an_edge_panel(cx: &mut gpui::TestAppContext) {
    let (fixture, cx) = mount_navigation(cx, false, 6);
    cx.simulate_resize(size(px(1900.), px(900.)));
    fixture.open_diff_of(cx, 0);
    fixture.click(cx, "diff_placement");
    fixture.click(cx, "context_menu_left_edge");
    drag(cx, DIVIDER, 100.);
    let original = cx.debug_bounds(PANEL).unwrap();
    drag(cx, "pane_resize_sidebar", 430.);
    assert_eq!(cx.debug_bounds(PANEL).unwrap(), original);
    assert!(cx.debug_bounds(MAIN).unwrap().size.width >= px(280.));
}

#[gpui::test]
fn collapsed_sidebar_sections_stay_inside_the_window_after_a_wide_left_edge(
    cx: &mut gpui::TestAppContext,
) {
    let (fixture, cx) = mount_navigation(cx, false, 6);
    let window = size(px(1280.), px(900.));
    cx.simulate_resize(window);
    fixture.open_diff_of(cx, 0);
    fixture.click(cx, "diff_placement");
    fixture.click(cx, "context_menu_left_edge");
    cx.update(|_, app| {
        fixture.root.update(app, |view, cx| {
            view.set_sidebar_collapsed(true, cx);
            view.set_details_collapsed(true, cx);
        })
    });
    crate::view::tests::finish_pane_transitions(cx, &fixture.root);
    drag(cx, DIVIDER, 430.);
    cx.update(|_, app| {
        fixture.root.update(app, |view, cx| {
            view.open_sidebar_collapsed_popover(crate::view::CollapsedSidebarSection::Files, cx);
        })
    });
    sync_view_with_store(cx, &fixture.root);
    let popover = cx.debug_bounds("collapsed_sidebar_popover").unwrap();
    assert!(popover.left() > cx.debug_bounds(SIDEBAR).unwrap().right());
    assert!(popover.right() <= window.width, "{popover:?}");
    let outside = cx.debug_bounds(PANEL).unwrap().center();
    cx.simulate_click(outside, gpui::Modifiers::default());
    cx.run_until_parked();
    assert!(cx.update(|_, app| fixture.root.read(app).sidebar_collapsed_popover.is_none()));
}

#[gpui::test]
fn dragging_the_graph_in_a_narrow_canvas_keeps_the_handle_under_the_pointer(
    cx: &mut gpui::TestAppContext,
) {
    let (fixture, cx) = mount_navigation(cx, false, 6);
    cx.simulate_resize(size(px(1800.), px(900.)));
    fixture.open_diff_of(cx, 0);
    fixture.click(cx, "diff_placement");
    fixture.click(cx, "context_menu_split_right");
    let available = cx.update(|_, app| fixture.history.read(app).history_content_width);
    drag(cx, DIVIDER, f32::from(px(320.) - available));
    assert!(cx.debug_bounds("history_ref_header_cell").is_none());
    let origin = cx
        .debug_bounds("history_col_resize_graph")
        .unwrap()
        .center();
    let end = point(origin.x - px(35.), origin.y);
    cx.simulate_mouse_down(origin, MouseButton::Left, Default::default());
    cx.simulate_mouse_move(
        point(origin.x - px(8.), origin.y),
        Some(MouseButton::Left),
        Default::default(),
    );
    cx.simulate_mouse_move(end, Some(MouseButton::Left), Default::default());
    cx.run_until_parked();
    assert_eq!(
        cx.debug_bounds("history_col_resize_graph")
            .unwrap()
            .center(),
        end
    );
    cx.simulate_mouse_up(end, MouseButton::Left, Default::default());
}

#[gpui::test]
fn returning_from_an_edge_keeps_the_toolbar_in_the_visible_header(cx: &mut gpui::TestAppContext) {
    use crate::view::DiffPlacement;

    let (fixture, cx) = mount_navigation(cx, false, 6);
    cx.simulate_resize(size(px(1280.), px(900.)));
    fixture.open_diff_of(cx, 0);
    fixture.click(cx, "diff_placement");
    fixture.click(cx, "context_menu_right_edge");
    for placement in [
        DiffPlacement::FullScreen,
        DiffPlacement::SplitAbove,
        DiffPlacement::SplitBelow,
    ] {
        fixture.place_diff(cx, placement);
        let header = cx.debug_bounds("diff_file_header").unwrap();
        let placement_button = cx.debug_bounds("diff_placement").unwrap();
        for button in ["diff_edit", "diff_annotate", "diff_inline", "diff_split"] {
            let bounds = cx.debug_bounds(button).unwrap();
            assert!(bounds.left() >= header.left() && bounds.right() <= header.right());
            assert!(
                bounds.top() >= placement_button.bottom(),
                "{button} {bounds:?} should be below {placement_button:?} in {placement:?}"
            );
        }
    }
}

#[gpui::test]
fn the_diff_toolbar_keeps_both_view_buttons_clickable_while_resizing(
    cx: &mut gpui::TestAppContext,
) {
    use crate::view::DiffViewMode;

    let (fixture, cx) = mount_navigation(cx, false, 6);
    fixture.open_diff_of(cx, 0);
    fixture.click(cx, "diff_placement");
    fixture.click(cx, "context_menu_split_left");
    for width in [1280., 1170., 1480., 1660., 1920.] {
        cx.simulate_resize(size(px(width), px(900.)));
        sync_view_with_store(cx, &fixture.root);
        let panel = cx.debug_bounds(PANEL).unwrap();
        for (button, mode) in [
            ("diff_inline", DiffViewMode::Inline),
            ("diff_split", DiffViewMode::Split),
        ] {
            let bounds = cx.debug_bounds(button).unwrap();
            assert!(
                bounds.left() >= panel.left() && bounds.right() <= panel.right(),
                "{button} {bounds:?} outside {panel:?}"
            );
            fixture.click(cx, button);
            assert_eq!(
                cx.update(|_, app| fixture.diff.read(app).diff_view),
                mode,
                "{button} at {width}"
            );
        }
        let title = cx.debug_bounds("diff_title_text").unwrap();
        assert!(
            title.size.width > px(12.),
            "no space for the file name at {width}"
        );
        fixture.click(cx, "diff_search_toggle");
        let search = cx.debug_bounds("diff_search_overlay").unwrap();
        assert!(search.top() >= cx.debug_bounds("diff_file_header").unwrap().bottom());
        fixture.click(cx, "diff_search_toggle");
    }
}

#[gpui::test]
fn narrow_panels_keep_the_diff_controls_and_commit_messages_reachable(
    cx: &mut gpui::TestAppContext,
) {
    let (fixture, cx) = mount_navigation(cx, false, 6);
    cx.simulate_resize(size(px(1280.), px(900.)));
    fixture.open_diff_of(cx, 0);
    fixture.click(cx, "diff_placement");
    fixture.click(cx, "context_menu_split_left");
    let panel = cx.debug_bounds(PANEL).unwrap();
    for selector in ["diff_placement", "diff_action_menu", "diff_close"] {
        let control = cx.debug_bounds(selector).unwrap();
        assert!(
            control.left() >= panel.left() && control.right() <= panel.right(),
            "{selector} {control:?} outside {panel:?}"
        );
    }
    assert!(cx.debug_bounds("history_ref_header_cell").is_none());
    fixture.click(cx, "history_row_2");
    fixture.assert_commit(cx, 2);
    assert!(fixture.shown_diff().is_some());
    fixture.click(cx, "diff_placement");
    fixture.click(cx, "context_menu_right_edge");
    horizontal_order(cx, &[SIDEBAR, MAIN, DETAILS, DIVIDER, PANEL]);
    cx.simulate_resize(size(px(1920.), px(900.)));
    sync_view_with_store(cx, &fixture.root);
    assert!(cx.debug_bounds("history_ref_header_cell").is_some());
}

#[gpui::test]
fn focus_cycles_into_each_horizontal_split_in_visual_order(cx: &mut gpui::TestAppContext) {
    let (fixture, cx) = mount_navigation(cx, false, 6);
    fixture.open_diff_of(cx, 0);
    for (key, forward) in [
        ("context_menu_split_left", "shift-f6"),
        ("context_menu_split_right", "f6"),
    ] {
        fixture.click(cx, "diff_placement");
        fixture.click(cx, key);
        fixture.focus_stop(cx, MainStop::History);
        cx.simulate_keystrokes(forward);
        cx.run_until_parked();
        assert_eq!(fixture.focused_stop(cx), MainStop::Diff);
    }
}

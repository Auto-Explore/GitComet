use super::{MainStop, mount_navigation, sync_view_with_store};
use gpui::{MouseButton, VisualTestContext, point, px, size};

fn horizontal_order(cx: &mut VisualTestContext, expected: &[&'static str]) {
    let mut previous = px(0.);
    for selector in expected {
        let bounds = cx
            .debug_bounds(selector)
            .unwrap_or_else(|| panic!("missing {selector}"));
        assert!(
            bounds.left() >= previous && bounds.size.width > px(0.),
            "{selector} {bounds:?} after {previous:?}"
        );
        previous = bounds.right();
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
    sync_view_with_store(cx, &fixture.root);
    assert!(cx.debug_bounds(PANEL).is_none());
    assert!(cx.debug_bounds(DIVIDER).is_none());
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

use super::*;
use crate::view::test_support::{diff_renderer, marker_tick_centers};
use gitcomet_ui_kit::test_support::{TestWindows as _, VisualTestContext};
use gpui::{Modifiers, MouseButton, TestAppContext, point};

const LEFT: &str = "diff_split_left_scrollbar";
const RIGHT: &str = "diff_split_right_scrollbar";
const SHARED: &str = "diff_scrollbar";

fn sparse<'a>(
    cx: &'a mut TestAppContext,
    name: &str,
) -> (
    gpui::Entity<super::super::GitCometView>,
    &'a mut VisualTestContext,
) {
    let (store, events) = AppStore::new_test(Arc::new(TestBackend));
    let (view, cx) =
        cx.open_view(|window, cx| super::super::GitCometView::new(store, events, None, window, cx));
    let old = (0..7000)
        .map(|ix| format!("line {ix}\n"))
        .collect::<String>();
    let mut new = old.clone();
    let mut patch =
        String::from("diff --git a/file.txt b/file.txt\n--- a/file.txt\n+++ b/file.txt\n");
    for ix in [5, 120, 3500, 6800] {
        let line = ix + 1;
        new = new.replace(&format!("line {ix}\n"), &format!("changed {ix}\n"));
        patch.push_str(&format!(
            "@@ -{line} +{line} @@\n-line {ix}\n+changed {ix}\n"
        ));
    }
    push_regular_diff_content_mode_state(
        cx,
        &view,
        gitcomet_state::model::RepoId(1234),
        name,
        "file.txt".into(),
        patch,
        old,
        new,
    );
    let pane = diff_renderer(cx, &view);
    cx.update(|window, app| {
        window.activate_window();
        pane.update(app, |pane, cx| {
            pane.set_diff_view_mode(DiffViewMode::Split, cx)
        });
    });
    set_diff_scroll_sync_for_test(cx, &view, DiffScrollSync::None);
    wait_for_main_pane_condition(
        cx,
        &view,
        "four edit blocks",
        |pane| pane.marker_spans().is_some_and(|spans| spans.len() == 4),
        |pane| pane.marker_spans().map(|spans| spans.to_vec()),
    );
    draw_and_drain_test_window(cx);
    (view, cx)
}

#[gpui::test]
fn independent_maps_scroll_one_pane_and_reveal_changes_in_both(cx: &mut TestAppContext) {
    let (view, cx) = sparse(cx, "independent_maps");
    let pane = diff_renderer(cx, &view);
    let left = debug_selector_bounds(cx, LEFT);
    let right = debug_selector_bounds(cx, RIGHT);
    assert_eq!((left.size.width, right.size.width), (px(20.), px(20.)));
    assert!(cx.debug_bounds(SHARED).is_none());
    let ticks = marker_tick_centers(cx, LEFT);
    assert_eq!(ticks.len(), 2);
    assert_eq!(marker_tick_centers(cx, RIGHT).len(), 2);
    let before = diff_scroll_offset_y(cx, &view);
    cx.simulate_click(
        point(right.left() + px(10.), right.center().y),
        Modifiers::default(),
    );
    draw_and_drain_test_window(cx);
    assert_eq!(diff_scroll_offset_y(cx, &view), before);
    assert!(diff_split_right_scroll_offset_y(cx, &view) < before);
    cx.simulate_click(ticks[1], Modifiers::default());
    draw_and_drain_test_window(cx);
    assert_eq!(
        diff_scroll_offset_y(cx, &view),
        diff_split_right_scroll_offset_y(cx, &view)
    );
    cx.update(|_, app| assert_eq!(pane.read(app).diff_selection_anchor, Some(120)));
    cx.simulate_click(
        point(right.left() + px(15.), right.bottom() - px(6.)),
        Modifiers::default(),
    );
    draw_and_drain_test_window(cx);
    assert_eq!(
        diff_scroll_offset_y(cx, &view),
        diff_split_right_scroll_offset_y(cx, &view)
    );
    assert!(diff_scroll_offset_y(cx, &view) < -50_000.);
    cx.update(|_, app| {
        let pane = pane.read(app);
        assert_eq!(pane.diff_selection_anchor, Some(3500));
        assert_eq!(pane.live_focused_change_block().unwrap().rows, 3500..3501);
    });
    set_diff_scroll_sync_for_test(cx, &view, DiffScrollSync::Vertical);
    assert!(cx.debug_bounds(LEFT).is_none());
    assert!(cx.debug_bounds(RIGHT).is_none());
    let bar = debug_selector_bounds(cx, SHARED);
    assert_eq!(bar.size.width, px(20.));
    assert_eq!(bar.right(), right.right());
    cx.simulate_click(
        point(bar.left() + px(15.), bar.top() + px(6.)),
        Modifiers::default(),
    );
    draw_and_drain_test_window(cx);
    cx.update(|_, app| assert_eq!(pane.read(app).diff_selection_anchor, Some(120)));
    assert_eq!(
        diff_scroll_offset_y(cx, &view),
        diff_split_right_scroll_offset_y(cx, &view)
    );
}

#[gpui::test]
fn rewrapping_cancels_an_empty_map_press(cx: &mut TestAppContext) {
    let (view, cx) = sparse(cx, "rewrap_pressed_map");
    let pane = diff_renderer(cx, &view);
    let bar = debug_selector_bounds(cx, RIGHT);
    let blank = point(bar.left() + px(10.), bar.center().y);
    cx.simulate_mouse_down(blank, MouseButton::Left, Modifiers::default());
    cx.update(|_, app| pane.update(app, |pane, cx| pane.set_diff_word_wrap(true, cx)));
    draw_and_drain_test_window(cx);
    let after_wrap = diff_split_right_scroll_offset_y(cx, &view);
    cx.simulate_mouse_up(blank, MouseButton::Left, Modifiers::default());
    draw_and_drain_test_window(cx);
    assert_eq!(diff_split_right_scroll_offset_y(cx, &view), after_wrap);
}

#[gpui::test]
fn warmed_source_maps_are_allocation_free(cx: &mut TestAppContext) {
    crate::perf_alloc::in_allocation_test_process(
        concat!(module_path!(), "::warmed_source_maps_are_allocation_free"),
        || {
            let (view, cx) = sparse(cx, "map_allocations");
            let pane = diff_renderer(cx, &view);
            cx.update(|_, app| {
                pane.update(app, |pane, cx| {
                    pane.scroll_diff_to_item_strict(3500, gpui::ScrollStrategy::Center);
                    cx.notify();
                })
            });
            draw_and_drain_test_window(cx);
            cx.update(|_, app| pane.read(app).assert_source_map_allocations());
        },
    );
}

#[gpui::test]
fn hiding_the_map_stops_an_independent_drag_and_returns_its_width(cx: &mut TestAppContext) {
    let (view, cx) = sparse(cx, "drag_independent_map");
    let pane = diff_renderer(cx, &view);
    let bar = debug_selector_bounds(cx, RIGHT);
    let start = point(bar.left() + px(10.), bar.top() + px(24.));
    let edge = point(start.x, bar.bottom());
    let left = diff_scroll_offset_y(cx, &view);
    cx.simulate_mouse_down(start, MouseButton::Left, Modifiers::default());
    cx.simulate_mouse_move(edge, Some(MouseButton::Left), Modifiers::default());
    draw_and_drain_test_window(cx);
    let moved = diff_split_right_scroll_offset_y(cx, &view);
    assert!(moved < left);
    let frame = |cx: &mut VisualTestContext| {
        cx.advance_clock(std::time::Duration::from_millis(32));
        cx.update(|window, app| window.run_next_frame_callbacks(app));
        cx.run_until_parked();
    };
    frame(cx);
    let held = diff_split_right_scroll_offset_y(cx, &view);
    assert!(held < moved);
    assert_eq!(diff_scroll_offset_y(cx, &view), left);
    cx.update(|_, app| gitcomet_ui_kit::globals::set(app, crate::session_ui::ShowMarkerMap(false)));
    draw_and_drain_test_window(cx);
    frame(cx);
    assert_eq!(diff_split_right_scroll_offset_y(cx, &view), held);
    assert_eq!(debug_selector_bounds(cx, RIGHT).size.width, px(16.));
    assert_eq!(debug_selector_bounds(cx, LEFT).size.width, px(16.));
    cx.update(|_, app| assert!(pane.read(app).marker_spans().is_none()));
    cx.simulate_mouse_up(edge, MouseButton::Left, Modifiers::default());
    cx.update(|_, app| {
        gitcomet_ui_kit::globals::set(app, crate::session_ui::ShowMarkerMap(true));
        pane.update(app, |pane, cx| {
            pane.set_diff_view_mode(DiffViewMode::Inline, cx)
        });
    });
    draw_and_drain_test_window(cx);
    draw_and_drain_test_window(cx);
    assert_eq!(debug_selector_bounds(cx, SHARED).size.width, px(20.));
    assert!(!marker_tick_centers(cx, SHARED).is_empty());
}

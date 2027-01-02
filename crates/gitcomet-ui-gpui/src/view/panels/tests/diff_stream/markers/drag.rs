use super::*;
use gitcomet_ui_kit::test_support::VisualTestContext;
use gpui::{MouseButton, Pixels, Point};
use std::time::Duration;

fn activate(cx: &mut VisualTestContext) {
    cx.update(|window, _| window.activate_window());
    cx.run_until_parked();
}

fn advance_frame(cx: &mut VisualTestContext) {
    cx.advance_clock(Duration::from_millis(32));
    cx.update(|window, app| window.run_next_frame_callbacks(app));
    cx.run_until_parked();
}

fn drag_to(cx: &mut VisualTestContext, point: Point<Pixels>) {
    cx.simulate_mouse_move(point, Some(MouseButton::Left), Modifiers::default());
    draw_and_drain_test_window(cx);
}

#[gpui::test]
fn holding_the_minimap_frame_at_either_edge_scrolls_until_release(cx: &mut TestAppContext) {
    let (view, cx) = sparse(cx);
    let center = tick_location(cx, 0.5);
    let bar = cx.debug_bounds("diff_stream_scrollbar").unwrap();
    let top = |cx: &mut VisualTestContext| stream_scroll(cx, &view).0;
    // Halfway into the edge zone: the frame's travel ends at the track's
    // end, and the zone is 24px or a quarter of that travel.
    let near = {
        let (start, span) = map_window(cx, &view);
        let track = bar.size.height - px(24.);
        let frame = track * (bar.size.height / span);
        let frame_top = track * ((top(cx) - start) / span);
        let zone = px(24.).min((track - frame) * 0.25);
        point(
            center.x,
            center.y + (track - frame - zone * 0.5) - frame_top,
        )
    };
    cx.simulate_mouse_down(center, MouseButton::Left, Modifiers::default());

    drag_to(cx, near);
    let near = top(cx);
    advance_frame(cx);
    let first = top(cx);
    assert!(first > near, "held near bottom {near:?} -> {first:?}");
    advance_frame(cx);
    let second = top(cx);
    assert!(second > first, "another frame with no mouse event");

    let bottom = point(center.x, bar.bottom() + px(20.));
    drag_to(cx, bottom);
    let before = top(cx);
    advance_frame(cx);
    let after = top(cx);
    assert!(after - before > first - near, "faster at the edge");

    drag_to(cx, center);
    let middle = top(cx);
    assert!(middle < after);
    advance_frame(cx);
    assert_eq!(top(cx), middle);

    let upper = point(center.x, bar.top() + px(12.));
    drag_to(cx, upper);
    let previous = top(cx);
    advance_frame(cx);
    let last = top(cx);
    assert!(last < previous, "held at the top");
    cx.simulate_mouse_up(upper, MouseButton::Left, Modifiers::default());
    draw_and_drain_test_window(cx);
    advance_frame(cx);
    assert_eq!(top(cx), last, "no snap back or extra step after release");
}

fn check_drag_cancellation(
    cx: &mut TestAppContext,
    cancel: impl FnOnce(&mut VisualTestContext, Point<Pixels>),
) {
    let (view, cx) = sparse(cx);
    let center = tick_location(cx, 0.5);
    let edge = tick_location(cx, 1.);
    cx.simulate_mouse_down(center, MouseButton::Left, Modifiers::default());
    drag_to(cx, edge);
    let initial = stream_scroll(cx, &view).0;
    advance_frame(cx);
    let held = stream_scroll(cx, &view).0;
    assert!(held > initial);
    cancel(cx, edge);
    advance_frame(cx);
    assert_eq!(stream_scroll(cx, &view).0, held);
    activate(cx);
    advance_frame(cx);
    assert_eq!(stream_scroll(cx, &view).0, held);
}

#[gpui::test]
fn losing_the_mouse_button_stops_a_held_drag(cx: &mut TestAppContext) {
    check_drag_cancellation(cx, |cx, edge| {
        cx.simulate_mouse_move(edge, None, Modifiers::default())
    });
}

#[gpui::test]
fn losing_window_focus_stops_a_held_drag(cx: &mut TestAppContext) {
    check_drag_cancellation(cx, |cx, _| cx.deactivate_window());
}

#[gpui::test]
fn losing_window_focus_cancels_a_drag_paused_in_the_middle(cx: &mut TestAppContext) {
    let (view, cx) = sparse(cx);
    let center = tick_location(cx, 0.5);
    let edge = tick_location(cx, 1.);
    cx.simulate_mouse_down(center, MouseButton::Left, Modifiers::default());
    drag_to(cx, edge);
    advance_frame(cx);
    drag_to(cx, center);
    let middle = stream_scroll(cx, &view).0;
    cx.deactivate_window();
    activate(cx);
    drag_to(cx, edge);
    advance_frame(cx);
    assert_eq!(stream_scroll(cx, &view).0, middle);
}

#[gpui::test]
fn holding_near_either_edge_reaches_the_last_and_first_row_of_a_short_map(cx: &mut TestAppContext) {
    let (view, cx) = viewport::files(cx, 1);
    load_edit(cx, &view, "dir/0000.txt", 120, 4);
    activate(cx);
    wait_until(cx, "file taller than viewport", |cx| {
        stream_scroll(cx, &view).1[1] > px(2000.)
    });
    let bar = cx.debug_bounds("diff_stream_scrollbar").unwrap();
    let total = stream_scroll(cx, &view).1[1];
    let max = total - bar.size.height;
    let distance = (bar.size.height - px(24.)) * (max / total) - px(8.);
    for (from, delta, limit) in [
        (bar.top() + px(16.), distance, max),
        (bar.bottom() - px(16.), -distance, px(0.)),
    ] {
        let grab = point(bar.left() + px(10.), from);
        let near = point(grab.x, grab.y + delta);
        cx.simulate_mouse_down(grab, MouseButton::Left, Modifiers::default());
        drag_to(cx, near);
        let at = stream_scroll(cx, &view).0;
        assert!(at > px(0.) && at < max);
        advance_frame(cx);
        advance_frame(cx);
        assert_eq!(stream_scroll(cx, &view).0, limit);
        cx.simulate_mouse_up(near, MouseButton::Left, Modifiers::default());
        advance_frame(cx);
        assert_eq!(stream_scroll(cx, &view).0, limit);
    }
}

fn drag_from_top_to_bottom(cx: &mut VisualTestContext) -> Point<Pixels> {
    let bar = cx.debug_bounds("diff_stream_scrollbar").unwrap();
    let grab = point(bar.left() + px(10.), bar.top() + px(16.));
    let edge = point(grab.x, bar.bottom() - px(1.));
    cx.simulate_mouse_down(grab, MouseButton::Left, Modifiers::default());
    drag_to(cx, edge);
    edge
}

#[gpui::test]
fn resizing_a_file_above_the_drag_keeps_the_viewport_on_the_same_rows(cx: &mut TestAppContext) {
    let (view, cx) = viewport::files(cx, 2);
    // Line counts as long as the files make the map as long as its frame
    // allows, so the drag reaches past the first file.
    let paths = ["dir/0000.txt".to_string(), "dir/0001.txt".to_string()];
    apply_state(
        cx,
        &view,
        previews::counted_stream(&paths, FileStatusKind::Modified, 4800),
    );
    load_edit(cx, &view, "dir/0000.txt", 180, 4);
    load_edit(cx, &view, "dir/0001.txt", 4800, 1000);
    activate(cx);
    wait_until(cx, "both files measured", |cx| {
        let (_, tops) = stream_scroll(cx, &view);
        tops[1] > px(3000.) && tops[2] > px(80_000.)
    });
    let edge = drag_from_top_to_bottom(cx);
    advance_frame(cx);
    for lines in [40, 180] {
        let (before, previous) = stream_scroll(cx, &view);
        assert!(before > previous[1]);
        load_edit(cx, &view, "dir/0000.txt", lines, 4);
        wait_until(cx, "preceding file resized", |cx| {
            (stream_scroll(cx, &view).1[1] - previous[1]).abs() > px(2000.)
        });
        let (top, now) = stream_scroll(cx, &view);
        assert!(((top - now[1]) - (before - previous[1])).abs() < px(1.));
        advance_frame(cx);
        let step = stream_scroll(cx, &view).0 - top;
        assert!(step > px(0.) && step < cx.debug_bounds("diff_stream").unwrap().size.height);
    }
    let top = stream_scroll(cx, &view).0;
    cx.simulate_mouse_up(edge, MouseButton::Left, Modifiers::default());
    advance_frame(cx);
    assert_eq!(stream_scroll(cx, &view).0, top);
}

#[gpui::test]
fn holding_the_frame_loads_files_beyond_the_original_map(cx: &mut TestAppContext) {
    let dir = tempfile::tempdir().unwrap();
    let paths = (0..20)
        .map(|ix| format!("file_{ix:02}.txt"))
        .collect::<Vec<_>>();
    let old = (0..90).map(|i| format!("line {i}\n")).collect::<String>();
    let (view, cx) = changed_files(cx, dir.path(), &paths, &old, |_| {
        old.replace("line 6\n", "edited\n")
    });
    activate(cx);
    wait_for_stream(cx, &view, "first three files ready", |cx| {
        painted_markers(cx).len() == 3
    });
    let stream = cx.update(|_, app| view.read(app).main_pane.read(app).diff_stream.clone());
    let loaded =
        |cx: &mut VisualTestContext| cx.update(|_, app| stream.read(app).loaded_sections());
    assert_eq!(loaded(cx).len(), 3);
    let (start, tops) = stream_scroll(cx, &view);
    assert_eq!(start, px(0.));
    let map_end = cx
        .update(|_, app| stream.read(app).map_window())
        .map(|(start, span)| start + span)
        .unwrap();
    let edge = drag_from_top_to_bottom(cx);
    assert!(stream_scroll(cx, &view).0 < map_end);
    advance_frame(cx);
    wait_for_stream(cx, &view, "new files measured during the drag", |cx| {
        let (_, now) = stream_scroll(cx, &view);
        now[5] - now[4] == tops[1]
    });
    for _ in 0..10 {
        advance_frame(cx);
        assert!(loaded(cx).len() <= 6);
    }
    let (top, now) = stream_scroll(cx, &view);
    assert!(top > now[3], "still within the initial map at {top:?}");
    let live = loaded(cx);
    assert!(live.iter().all(|&(ix, _)| ix > 0));
    assert!(live.iter().any(|&(ix, _)| ix == 4));
    cx.simulate_mouse_up(edge, MouseButton::Left, Modifiers::default());
    advance_frame(cx);
    assert_eq!(stream_scroll(cx, &view).0, top);
}

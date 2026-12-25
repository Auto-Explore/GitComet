use super::*;

/// 300 lines with conflicts at 40, 140 and 240, where Local has 30 lines more.
pub(super) fn long(cx: &mut TestAppContext) -> Merging<'_> {
    let text = |name: &str, extra: usize| {
        numbered(300, |at| {
            (at % 100 == 40).then(|| format!("{name} {at}\n").repeat(extra + 1))
        })
    };
    Merging::open(cx, &text("base", 0), &text("local", 30), &text("remote", 0))
}

#[gpui::test]
fn the_panes_show_the_same_place_whichever_is_scrolled(cx: &mut TestAppContext) {
    let mut merging = long(cx);
    for pane in [Pane::Local, Pane::Result, Pane::Remote] {
        merging.go_to_top();
        let at = merging.find(pane.id()).center();
        merging.wheel(at, 100.0);
        assert_eq!(merging.scroll_top(pane), 2000.0);
        // Line 120 is unchanged and comes after 30 more lines in Local.
        let local = merging.line(Pane::Local, 150).y;
        let result = merging.line(Pane::Result, 120).y;
        let remote = merging.line(Pane::Remote, 120).y;
        assert!(
            (local - result).abs() < px(2.0),
            "{pane:?}: {local:?} {result:?}"
        );
        assert!(
            (remote - result).abs() < px(2.0),
            "{pane:?}: {remote:?} {result:?}"
        );
    }
}

/// A touchpad moves by parts of a pixel when the fingers are slow.
#[gpui::test]
fn a_slow_scroll_adds_up(cx: &mut TestAppContext) {
    let mut merging = long(cx);
    for sync in [DiffScrollSync::Both, DiffScrollSync::None] {
        merging.scroll_as(sync);
        for pane in [Pane::Local, Pane::Result, Pane::Remote] {
            merging.go_to_top();
            let at = merging.find(pane.id()).center();
            for _ in 0..50 {
                merging.wheel(at, 0.01);
            }
            let top = merging.scroll_top(pane);
            assert!((top - 10.0).abs() < 0.1, "{sync:?} {pane:?}: {top}");
        }
    }
}

#[gpui::test]
fn every_pane_reaches_its_end(cx: &mut TestAppContext) {
    let mut merging = long(cx);
    let at = merging.find(Pane::Remote.id()).center();
    merging.wheel(at, 10_000.0);
    for pane in [Pane::Local, Pane::Result, Pane::Remote] {
        let (top, max) = merging.read(|view, _| {
            let scroll = &view.panes[pane.index()].scroll;
            (-scroll.offset().y, scroll.max_offset().y)
        });
        assert!(
            (top - max).abs() < px(1.0),
            "{pane:?} is at {top:?} of {max:?}"
        );
    }
}

#[gpui::test]
fn a_wheel_between_the_panes_scrolls_them(cx: &mut TestAppContext) {
    let mut merging = long(cx);
    merging.go_to_top();
    let at = merging.find("merge_gutter_local").center();
    merging.wheel(at, 20.0);
    assert_eq!(merging.scroll_top(Pane::Result), 400.0);
    assert!(merging.scroll_top(Pane::Local) > 300.0);
}

#[gpui::test]
fn a_side_stays_under_the_pointer_when_its_button_is_pressed(cx: &mut TestAppContext) {
    let mut merging = long(cx);
    merging.update(|view, cx| view.show_change(1, cx));
    let button = merging.find("merge_take_local_1");
    let before = merging.scroll_top(Pane::Local);
    merging.click("merge_take_local_1");
    assert_eq!(merging.scroll_top(Pane::Local), before);
    assert_eq!(merging.find("merge_undo_local_1").top(), button.top());
    // The result has the 31 lines now, level with those of Local.
    let (local, result) = (
        merging.line(Pane::Local, 170),
        merging.line(Pane::Result, 140),
    );
    assert!((local.y - result.y).abs() < px(2.0));
}

#[gpui::test]
fn a_change_is_shown_with_lines_around_it(cx: &mut TestAppContext) {
    let mut merging = long(cx);
    merging.update(|view, cx| view.step(MergeStep::NextConflict, cx));
    assert_eq!(merging.read(|view, _| view.selected()), Some(1));
    let body = merging.find(Pane::Result.id());
    let conflict = merging.line(Pane::Result, 140).y;
    assert!(conflict > body.top() + px(100.0) && conflict < body.bottom() - px(100.0));

    // What is on screen already does not move.
    let top = merging.scroll_top(Pane::Result);
    merging.update(|view, cx| view.show_change(1, cx));
    assert_eq!(merging.scroll_top(Pane::Result), top);

    merging.update(|view, cx| view.step(MergeStep::NextConflict, cx));
    assert_eq!(merging.read(|view, _| view.selected()), Some(2));
    assert!(!merging.read(|view, _| view.can_step(MergeStep::NextConflict)));
    merging.update(|view, cx| view.step(MergeStep::PreviousConflict, cx));
    assert_eq!(merging.scroll_top(Pane::Result), top);
}

#[gpui::test]
fn the_buttons_of_a_long_change_stay_in_view(cx: &mut TestAppContext) {
    let mut merging = long(cx);
    merging.go_to_top();
    let at = merging.find(Pane::Local.id()).center();
    // Ten lines into the 31 of Local's side.
    merging.wheel(at, 50.0);
    let body = merging.find(Pane::Local.id());
    let button = merging.find("merge_take_local_0");
    assert!((button.top() - body.top()).abs() < px(2.0));
    assert!(button.right() < merging.find(Pane::Result.id()).left());
}

#[gpui::test]
fn the_other_panes_follow_the_caret(cx: &mut TestAppContext) {
    let mut merging = long(cx);
    merging.go_to_top();
    let at = merging.line(Pane::Result, 0);
    merging.cx.simulate_click(at, Modifiers::default());
    merging.keys("secondary-end");
    let (local, result) = (
        merging.line(Pane::Local, 389),
        merging.line(Pane::Result, 299),
    );
    assert!((local.y - result.y).abs() < px(2.0));
}

#[gpui::test]
fn the_marker_map_leads_to_every_change(cx: &mut TestAppContext) {
    let mut merging = long(cx);
    let map = merging.find("merge_map");
    let (tops, height) = merging.read(|view, _| {
        let tops: Vec<_> = view.marks.edits.iter().map(|edit| edit.top).collect();
        assert_eq!(view.marks.conflicts, [0, 1, 2]);
        let scroll = &view.panes[Pane::Result.index()].scroll;
        (tops, scroll.max_offset().y + scroll.bounds().size.height)
    });
    merging.go_to_top();
    // The whole file is between the dots at the ends of the map.
    let track = map.size.height - px(2.0 * 12.0);
    let y = map.top() + px(12.0) + track * (tops[2] / height);
    merging
        .cx
        .simulate_click(point(map.center().x, y), Modifiers::default());
    merging.draw();
    assert_eq!(merging.read(|view, _| view.selected()), Some(2));
    let conflict = merging.line(Pane::Result, 240);
    assert!(merging.find(Pane::Result.id()).contains(&conflict));
}

#[gpui::test]
fn the_marker_map_forgets_a_decided_conflict(cx: &mut TestAppContext) {
    let mut merging = long(cx);
    let marks = |merging: &mut Merging| {
        merging.read(|view, _| (view.marks.conflicts.clone(), view.marks.edits[1].top))
    };
    let (open, before) = marks(&mut merging);
    assert_eq!(open, [0, 1, 2]);
    merging.click("merge_take_local_0");
    // The next one moves down with the lines that came in above it.
    let (open, after) = marks(&mut merging);
    assert_eq!(open, [0, 1, 2]);
    let line_height = merging.read(|view, cx| view.line_height(cx));
    assert_eq!(after - before, line_height * 30.0);
    merging.click("merge_ignore_remote_0");
    assert_eq!(marks(&mut merging).0, [1, 2]);
}

#[gpui::test]
fn painting_the_marker_map_allocates_nothing(cx: &mut TestAppContext) {
    crate::perf_alloc::in_allocation_test_process(
        concat!(
            module_path!(),
            "::painting_the_marker_map_allocates_nothing"
        ),
        || {
            let text = |name: &str| {
                numbered(5_000, |at| {
                    (at % 100 == 40).then(|| format!("{name} {at}\n"))
                })
            };
            let mut merging = Merging::open(cx, &text("base"), &text("local"), &text("remote"));
            merging.update(|view, cx| view.show_change(25, cx));
            merging.read(|view, _| view.map.clone().assert_allocations(view, |_| ()));
        },
    );
}

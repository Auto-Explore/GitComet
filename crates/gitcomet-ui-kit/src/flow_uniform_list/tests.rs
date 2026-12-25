use super::*;
use crate::test_support::TestWindows as _;
use gpui::{Context, Render, ScrollHandle, TestAppContext, div, prelude::*};

#[test]
fn rows_in_clip_hold_every_row_the_clip_overlaps() {
    let pitch = px(20.);
    // The list starts 100px below the clip's top, so its first rows show.
    assert_eq!(rows_in_clip(px(100.), px(0.), px(300.), pitch, 1000), 0..10);
    // A clip ending mid-row still builds that row.
    assert_eq!(rows_in_clip(px(0.), px(0.), px(30.), pitch, 1000), 0..2);
    // Scrolled 4000px past the list's top.
    assert_eq!(
        rows_in_clip(px(-4000.), px(0.), px(300.), pitch, 1000),
        200..215
    );
    // The clip runs past the last row.
    assert_eq!(
        rows_in_clip(px(-19_900.), px(0.), px(300.), pitch, 1000),
        995..1000
    );
}

#[test]
fn a_list_outside_its_clip_builds_no_rows() {
    let pitch = px(20.);
    assert!(rows_in_clip(px(400.), px(0.), px(300.), pitch, 1000).is_empty());
    assert!(rows_in_clip(px(-30_000.), px(0.), px(300.), pitch, 1000).is_empty());
    assert!(rows_in_clip(px(0.), px(0.), px(300.), pitch, 0).is_empty());
    assert!(rows_in_clip(px(0.), px(50.), px(50.), pitch, 1000).is_empty());
}

const ROWS: usize = 10_000;
const PITCH: f32 = 20.;

struct Nested {
    outer: ScrollHandle,
    rows: UniformListScrollHandle,
    built: Vec<Range<usize>>,
}

impl Render for Nested {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        div()
            .id("outer")
            .h(px(300.))
            .overflow_y_scroll()
            .track_scroll(&self.outer)
            .child(flow_uniform_list(
                "rows",
                ROWS,
                px(PITCH),
                &self.rows,
                cx.processor(|this, range: Range<usize>, _, _| {
                    this.built.push(range.clone());
                    range.map(|_| div().h(px(PITCH))).collect()
                }),
            ))
    }
}

#[gpui::test]
fn a_list_inside_a_scroller_builds_only_the_rows_it_shows(cx: &mut TestAppContext) {
    let outer = ScrollHandle::new();
    let (view, cx) = cx.open_view(|_, _| Nested {
        outer: outer.clone(),
        rows: UniformListScrollHandle::new(),
        built: Vec::new(),
    });
    // Every frame drawn after scrolling to `offset` built exactly `expected`.
    let mut assert_built_after = |offset: f32, expected: Range<usize>| {
        view.update(cx, |nested, _| nested.built.clear());
        outer.set_offset(point(px(0.), px(-offset)));
        cx.update(|window, _| window.refresh());
        cx.run_until_parked();
        let built = view.read_with(cx, |nested, _| nested.built.clone());
        assert!(
            !built.is_empty() && built.iter().all(|range| *range == expected),
            "at {offset}px: built {built:?}, expected {expected:?}"
        );
    };

    assert_built_after(0., 0..15);
    assert_built_after(4000., 200..215);
    assert_eq!(
        outer.max_offset().y,
        px(ROWS as f32 * PITCH - 300.),
        "the list lays out at its full height"
    );
}

//! The marker map beside a merge.

use super::*;
use crate::view::test_support::marker_tick_centers;
use gpui::{Bounds, Pixels, point};

/// Two changes of one side among three conflicts.
fn changed() -> Conflicted {
    Conflicted::long(
        "a.txt",
        400,
        &[
            (3, ("line 3", "from local", "line 3")),
            (36, ("base", "local", "remote")),
            (200, ("base", "local", "remote")),
            (300, ("line 300", "line 300", "from remote")),
            (380, ("base", "local", "remote")),
        ],
    )
}

impl Opened<'_> {
    fn map(&mut self) -> Bounds<Pixels> {
        self.cx.debug_bounds("merge_map").expect("a marker map")
    }

    /// Click the dot at an end of the map.
    fn click_end(&mut self, is_lower: bool) {
        let map = self.map();
        let y = if is_lower {
            map.bottom() - px(6.0)
        } else {
            map.top() + px(6.0)
        };
        let at = point(map.left() + px(15.0), y);
        self.cx.simulate_click(at, Modifiers::default());
        self.draw();
    }
}

#[gpui::test]
fn the_map_beside_a_merge_leads_to_its_changes(cx: &mut TestAppContext) {
    let mut opened = Opened::new(cx, &changed());
    assert_eq!(opened.map().size.width, px(20.0));
    let ticks = marker_tick_centers(opened.cx, "merge_map");
    assert_eq!(ticks.len(), 5, "one for every change: {ticks:?}");

    opened.cx.simulate_click(ticks[2], Modifiers::default());
    opened.draw();
    assert_eq!(opened.progress().selected, Some(1));
    assert!(opened.cx.debug_bounds("merge_take_local_2").is_some());
    // This one is applied already, so there is no conflict to select.
    let ticks = marker_tick_centers(opened.cx, "merge_map");
    opened.cx.simulate_click(ticks[3], Modifiers::default());
    opened.draw();
    assert_eq!(opened.progress().selected, None);
    assert!(opened.cx.debug_bounds("merge_undo_remote_3").is_some());
}

#[gpui::test]
fn the_ends_of_the_map_lead_to_the_nearest_open_conflict(cx: &mut TestAppContext) {
    // Too long for all of it to be on the map.
    let conflict = ("base", "local", "remote");
    let file = Conflicted::long(
        "a.txt",
        5_000,
        &[(36, conflict), (2_500, conflict), (4_900, conflict)],
    );
    let mut opened = Opened::new(cx, &file);
    assert_eq!(opened.progress().selected, Some(0));
    opened.click_end(true);
    assert_eq!(opened.progress().selected, Some(1));
    opened.click_end(true);
    assert_eq!(opened.progress().selected, Some(2));
    // One that is decided is passed by.
    opened.click_end(false);
    assert_eq!(opened.progress().selected, Some(1));
    opened.pick(1, MergeAction::TakeOnly(MergeSide::Local));
    assert_eq!(opened.progress().selected, Some(2));
    opened.click_end(false);
    assert_eq!(opened.progress().selected, Some(0));
}

#[gpui::test]
fn a_scrollbar_takes_the_place_of_the_map(cx: &mut TestAppContext) {
    let mut opened = Opened::new(cx, &changed());
    let with_map = opened.map();
    opened.cx.update(|_, app| {
        gitcomet_ui_kit::globals::set(app, crate::session_ui::ShowMarkerMap(false));
    });
    opened.draw();
    let scrollbar = opened.map();
    assert_eq!(scrollbar.right(), with_map.right());
    assert!(scrollbar.size.width < with_map.size.width);
    assert!(marker_tick_centers(opened.cx, "merge_map").is_empty());
}

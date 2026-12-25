//! The panes scroll together the way the settings say, and each on its own
//! otherwise.

use super::scrolling::long;
use super::wrapping::plain;
use super::*;
use crate::view::components::Scrollbar;

const PANES: [Pane; 3] = [Pane::Local, Pane::Result, Pane::Remote];

impl Merging<'_> {
    pub(super) fn scroll_as(&mut self, scroll_sync: DiffScrollSync) {
        self.show_as(|display| display.scroll_sync = scroll_sync);
    }

    fn offset(&mut self, pane: Pane) -> Point<Pixels> {
        self.read(|view, _| view.panes[pane.index()].scroll.offset())
    }

    fn turn_sideways(&mut self, at: Point<Pixels>, by: Pixels) {
        self.cx.simulate_event(gpui::ScrollWheelEvent {
            position: at,
            delta: gpui::ScrollDelta::Pixels(point(-by, px(0.0))),
            ..Default::default()
        });
        self.draw();
    }

    /// Put another line at the top of every pane.
    fn scatter(&mut self, lines: [usize; 3]) {
        for (pane, line) in PANES.into_iter().zip(lines) {
            self.scroll_to(pane, line);
        }
    }

    /// Fails when a pane does not have this line at its top.
    fn check_scattered(&mut self, lines: [usize; 3], when: &str) {
        for (pane, line) in PANES.into_iter().zip(lines) {
            let top = self.text_area(pane).top();
            let first = self.read(|view, _| {
                let lines = view.placement.lines(pane).unwrap();
                view.window_y(pane, lines.line_top(line))
            });
            assert!((first - top).abs() <= px(1.0), "{when}: {pane:?} moved");
        }
    }
}

#[gpui::test]
fn the_settings_say_which_way_the_panes_scroll_together(cx: &mut TestAppContext) {
    let text = |name: &str| {
        numbered(200, |at| {
            let name = if at == 100 { name } else { "line" };
            Some(format!("{name} {at} {}\n", "word ".repeat(80)))
        })
    };
    let mut merging = Merging::open(cx, &text("base"), &text("local"), &text("remote"));
    for sync in [
        DiffScrollSync::Both,
        DiffScrollSync::Vertical,
        DiffScrollSync::Horizontal,
        DiffScrollSync::None,
    ] {
        merging.scroll_as(sync);
        for (index, pane) in PANES.into_iter().enumerate() {
            merging.go_to_top();
            let at = merging.find(pane.id()).center();
            merging.wheel(at, 20.0);
            merging.turn_sideways(at, px(150.0));
            assert_eq!(merging.offset(pane), point(px(-150.0), px(-400.0)));
            let other = merging.offset(PANES[(index + 1) % 3]);
            let expected = point(
                if sync.includes_horizontal() {
                    px(-150.0)
                } else {
                    px(0.0)
                },
                if sync.includes_vertical() {
                    px(-400.0)
                } else {
                    px(0.0)
                },
            );
            assert_eq!(other, expected, "{sync:?} {pane:?}");
        }
    }

    // They come together again once the settings say so.
    merging.scatter([0, 60, 120]);
    merging.scroll_as(DiffScrollSync::Both);
    merging.check_scattered([120; 3], "together");
}

#[gpui::test]
fn a_shown_change_is_level_in_panes_that_scroll_apart(cx: &mut TestAppContext) {
    let mut merging = long(cx);
    let places = [DiffScrollSync::Both, DiffScrollSync::None].map(|sync| {
        merging.scroll_as(sync);
        merging.go_to_top();
        let local = merging.find(Pane::Local.id()).center();
        merging.wheel(local, 10_000.0);
        merging.update(|view, cx| view.show_change(1, cx));
        PANES.map(|pane| merging.offset(pane))
    });
    assert_eq!(places[1], places[0]);

    // What was in view in some of them only comes along too.
    let local = merging.find(Pane::Local.id()).center();
    merging.wheel(local, 10_000.0);
    merging.update(|view, cx| view.pick(1, MergeAction::TakeOnly(REMOTE), cx));
    assert_eq!(merging.selected(), Some(2));
    for (pane, line) in PANES.into_iter().zip([300, 240, 240]) {
        assert!(merging.is_seen(pane, line), "{pane:?}");
    }
}

#[gpui::test]
fn a_decision_moves_no_pane_that_scrolls_apart(cx: &mut TestAppContext) {
    let mut merging = long(cx);
    merging.show_as(|display| {
        display.scroll_sync = DiffScrollSync::None;
        display.auto_advance = false;
    });
    // Local has 30 lines more in every conflict.
    let scattered = [160, 60, 200];
    merging.scatter(scattered);
    merging.click("merge_take_local_1");
    assert!(merging.result().contains("local 140"));
    merging.check_scattered(scattered, "taken");
    merging.click_line(61);
    merging.typing("typed\n");
    merging.check_scattered(scattered, "typed");
}

#[gpui::test]
fn panes_that_scroll_apart_keep_their_lines_when_all_are_placed_anew(cx: &mut TestAppContext) {
    let mut merging = plain(cx);
    // The conflicts are in the lines 30 and 60.
    let scattered = [10, 33, 50];
    merging.scroll_as(DiffScrollSync::None);
    merging.scatter(scattered);
    merging.show_as(|display| display.word_wrap = true);
    merging.check_scattered(scattered, "wrapped");
    merging.check_places();
    merging.show_as(|display| display.word_wrap = false);
    merging.check_scattered(scattered, "not wrapped");

    // One that was not on screen starts where the result is.
    let scattered = [10, 50, 30];
    merging.scatter(scattered);
    merging.show_base_pane(true);
    assert!(merging.is_seen(Pane::Base, 57));
    merging.check_scattered(scattered, "with the base");
}

#[gpui::test]
fn a_selected_conflict_stays_in_place_beside_panes_that_scroll_apart(cx: &mut TestAppContext) {
    let mut merging = plain(cx);
    merging.scroll_as(DiffScrollSync::None);
    merging.update(|view, cx| view.show_change(0, cx));
    merging.scatter([50, 15, 0]);
    let conflict = |merging: &mut Merging| {
        merging.read(|view, _| {
            let lines = view.placement.change(Pane::Result, 0).unwrap();
            view.window_y(Pane::Result, lines.start)
        })
    };
    let before = conflict(&mut merging);
    merging.show_as(|display| display.word_wrap = true);
    assert!((conflict(&mut merging) - before).abs() <= px(1.0));
    for (pane, line) in [(Pane::Local, 50), (Pane::Remote, 0)] {
        let top = merging.text_area(pane).top();
        let first = merging.read(|view, _| {
            let lines = view.placement.lines(pane).unwrap();
            view.window_y(pane, lines.line_top(line))
        });
        assert!((first - top).abs() <= px(1.0), "{pane:?}");
    }
}

#[gpui::test]
fn panes_that_scroll_apart_have_a_scrollbar_each(cx: &mut TestAppContext) {
    let mut merging = long(cx);
    let gutter = Scrollbar::gutter();
    let left = |merging: &mut Merging| merging.find("merge_gutter_local").left();
    assert_eq!(
        left(&mut merging),
        merging.text_area(Pane::Local).right(),
        "the map is the only one"
    );

    merging.scroll_as(DiffScrollSync::None);
    merging.show_base_pane(true);
    assert_eq!(
        left(&mut merging),
        merging.text_area(Pane::Local).right() + gutter
    );
    let (button, between) = (
        merging.find("merge_take_local_0"),
        merging.find("merge_gutter_local"),
    );
    assert!(between.left() <= button.left() && button.right() <= between.right());

    for layout in [COLUMNS, STACKED] {
        merging.arrange(layout);
        for pane in Pane::ALL {
            merging.go_to_top();
            let area = merging.text_area(pane);
            let bar = point(area.right() + gutter / 2.0, area.top() + px(12.0));
            merging.wheel(bar, 10.0);
            assert_eq!(merging.scroll_top(pane), 200.0, "{layout:?} {pane:?}");
            merging.go_to_top();
            merging.drag(bar, point(bar.x, area.bottom()));
            let max = merging.read(|view, _| view.panes[pane.index()].scroll.max_offset().y);
            let top = px(merging.scroll_top(pane));
            assert!(top > max * 0.9, "{layout:?} {pane:?}: {top:?} of {max:?}");
            for other in Pane::ALL.into_iter().filter(|other| *other != pane) {
                assert_eq!(merging.scroll_top(other), 0.0, "{pane:?} moved {other:?}");
            }
        }
    }

    // One text has the map beside it.
    merging.arrange(CARDS);
    let (area, map) = (
        merging.text_area(Pane::Result),
        merging.find("merge_map").left(),
    );
    assert_eq!(area.right(), map);
}

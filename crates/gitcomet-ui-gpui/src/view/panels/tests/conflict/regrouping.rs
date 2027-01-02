//! Splitting, joining and aligning from the menu of a conflict, and with keys.

use super::*;
use crate::view::panes::diff::merge::Pane;
use gpui::{point, px};
use std::ops::Range;

const SPLIT: &str = "context_menu_split_selection_into_own_conflict";
const JOIN_BELOW: &str = "context_menu_join_with_next";
const ALIGN: &str = "context_menu_align_selected_lines";
const CLEAR: &str = "context_menu_clear_manual_alignments";
/// The line that says how aligning goes on.
const HINT: &str = "merge_aligning";

/// A conflict of three lines and one further down.
fn conflicted() -> Conflicted {
    let same = |line| (line, line, line);
    let mut file = Conflicted::from_lines(
        "a.txt",
        [
            same("start"),
            (
                "base",
                "local 1\nlocal 2\nlocal 3",
                "remote 1\nremote 2\nremote 3",
            ),
            same("one"),
            same("two"),
            same("three"),
            same("four"),
            ("base", "local", "remote"),
        ],
    );
    file.path = "a.txt".into();
    file
}

impl Opened<'_> {
    fn is_there(&mut self, selector: &'static str) -> bool {
        self.cx.debug_bounds(selector).is_some()
    }

    /// Select a line on the card of the first conflict, and return where it is.
    fn select(&mut self, card: &'static str, line: usize) -> Point<Pixels> {
        let area = self.cx.debug_bounds(card).expect("the text of the card");
        let y = area.top() + area.size.height * (line as f32 + 0.5) / 3.0;
        let (from, to) = (area.left() + px(1.0), area.right() - px(20.0));
        let (left, none) = (MouseButton::Left, Modifiers::default());
        self.cx.simulate_mouse_down(point(from, y), left, none);
        self.cx.simulate_mouse_move(point(to, y), Some(left), none);
        self.cx.simulate_mouse_up(point(to, y), left, none);
        self.draw();
        point(from + px(10.0), y)
    }

    /// The lines of every change in Local and in Remote.
    fn lines(&mut self) -> Vec<[Range<usize>; 2]> {
        self.read(|pane, cx| {
            let merge = pane.merge_view().unwrap().read(cx);
            let changes = merge.document().unwrap().changes().iter();
            changes
                .map(|change| [change.local.clone(), change.remote.clone()])
                .collect()
        })
    }

    fn has_alignments(&mut self) -> bool {
        self.read(|pane, cx| pane.merge_view().unwrap().read(cx).has_alignments())
    }
}

fn narrow(cx: &mut TestAppContext) -> Opened<'_> {
    let mut opened = Opened::new(cx, &conflicted());
    opened.resize(1000.0);
    assert_eq!(opened.lines(), [[1..4, 1..4], [8..9, 8..9]]);
    opened
}

#[gpui::test]
fn the_menu_splits_and_joins_conflicts(cx: &mut TestAppContext) {
    let mut opened = narrow(cx);
    let line = opened.select("merge_card_local_0", 1);
    opened.right_click(line);
    opened.click(SPLIT);
    assert!(!opened.is_there(SPLIT), "the menu closes");
    assert_eq!(
        opened.lines(),
        [[1..2, 1..2], [2..3, 2..3], [3..4, 3..4], [8..9, 8..9]]
    );
    assert_eq!(opened.progress().selected, Some(1));
    assert_eq!(opened.progress().open, [0, 1, 2, 3]);

    let title = opened.cx.debug_bounds("merge_card_title_1").unwrap();
    opened.right_click(title.center());
    // Nothing of this conflict is selected, so this does nothing.
    opened.click(SPLIT);
    assert_eq!(opened.lines().len(), 4);
    opened.click(JOIN_BELOW);
    assert_eq!(opened.lines(), [[1..2, 1..2], [2..4, 2..4], [8..9, 8..9]]);
    opened.focus_result();
    opened.keys("ctrl-z ctrl-z");
    assert_eq!(opened.lines(), [[1..4, 1..4], [8..9, 8..9]]);
}

#[gpui::test]
fn the_menu_aligns_lines(cx: &mut TestAppContext) {
    let mut opened = narrow(cx);
    let line = opened.select("merge_card_local_0", 0);
    opened.right_click(line);
    assert!(!opened.is_there(CLEAR), "there is nothing to clear");
    opened.click(ALIGN);
    assert!(opened.is_there(HINT));
    let line = opened.select("merge_card_remote_0", 2);
    opened.right_click(line);
    opened.click("context_menu_align_with_line_2_of_local");
    assert!(!opened.is_there(HINT));
    assert!(opened.lines().contains(&[1..2, 3..4]));

    let title = opened.cx.debug_bounds("merge_result").unwrap();
    opened.right_click(point(title.center().x, title.bottom() - px(30.0)));
    opened.click(CLEAR);
    opened.draw();
    assert_eq!(opened.lines(), [[1..4, 1..4], [8..9, 8..9]]);
}

#[gpui::test]
fn lines_are_aligned_with_keys(cx: &mut TestAppContext) {
    let mut opened = narrow(cx);
    // Escape leaves it, before anything else is closed.
    opened.select("merge_card_local_0", 0);
    opened.keys("ctrl-y");
    assert!(opened.is_there(HINT));
    opened.keys("escape");
    assert!(!opened.is_there(HINT));
    assert_eq!(opened.progress().open, [0, 1], "it still is the same file");

    // Without a selection it says what to do, wherever the keyboard is.
    for in_result in [false, true] {
        if in_result {
            opened.focus_result();
        } else {
            focus_diff_panel(opened.cx, &opened.view);
        }
        opened.keys("ctrl-y");
        assert!(opened.is_there(HINT), "in the result: {in_result}");
        opened.keys("escape");
        assert!(!opened.is_there(HINT), "in the result: {in_result}");
    }

    opened.select("merge_card_local_0", 0);
    opened.keys("ctrl-y");
    opened.select("merge_card_remote_0", 2);
    opened.keys("ctrl-y");
    opened.draw();
    assert!(opened.has_alignments());
    assert!(opened.lines().contains(&[1..2, 3..4]));
    // Typing in the result does not keep the keys from working.
    opened.focus_result();
    opened.keys("ctrl-shift-y");
    opened.draw();
    assert!(!opened.has_alignments());
    assert_eq!(opened.lines(), [[1..4, 1..4], [8..9, 8..9]]);
}

#[gpui::test]
fn resetting_the_markers_takes_back_what_was_aligned(cx: &mut TestAppContext) {
    let mut opened = narrow(cx);
    opened.select("merge_card_local_0", 0);
    opened.keys("ctrl-y");
    opened.select("merge_card_remote_0", 2);
    opened.keys("ctrl-y");
    opened.draw();
    assert!(opened.has_alignments());
    opened.cx.update(|window, app| {
        let renderer = opened.renderer.clone();
        renderer.update(app, |pane, cx| pane.restart_merge(cx));
        window.refresh();
    });
    opened.draw();
    assert!(!opened.has_alignments());
    assert_eq!(opened.lines(), [[1..4, 1..4], [8..9, 8..9]]);
    let result = opened.read(|pane, cx| {
        let merge = pane.merge_view().unwrap().read(cx);
        merge.input(Pane::Result).read(cx).text().to_string()
    });
    assert!(result.starts_with("start\nbase\none\n"), "{result}");
}

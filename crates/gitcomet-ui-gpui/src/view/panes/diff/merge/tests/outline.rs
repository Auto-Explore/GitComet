//! The list of conflicts, and what the marker map says about its marks.

use super::*;
use crate::view::test_support::marker_tick_centers;

impl Merging<'_> {
    /// The list as "line: text", with a check mark where nothing is left to
    /// decide.
    fn listed(&mut self, with_decided: bool) -> Vec<String> {
        self.read(|view, cx| {
            let conflicts = view.list_conflicts(with_decided, cx);
            let lines = conflicts.into_iter().map(|conflict| {
                assert!(view.document().unwrap().change(conflict.change).is_some());
                let text = conflict.text.unwrap_or_else(|| "(blank)".into());
                let check = if conflict.is_open { "" } else { " ✓" };
                format!("{}: {text}{check}", conflict.line)
            });
            lines.collect()
        })
    }

    /// Move the pointer, and read what the map says there.
    fn label_at(&mut self, at: Point<Pixels>) -> Option<String> {
        self.cx.simulate_mouse_move(at, None, Modifiers::default());
        self.draw();
        let label = self.read(|view, cx| {
            let mark = view.pointed_mark?;
            view.change_label(mark.change, cx)
        });
        let is_shown = self.bounds("merge_mark_label").is_some();
        assert_eq!(is_shown, label.is_some());
        label.map(|label| label.to_string())
    }
}

#[gpui::test]
fn conflicts_are_listed_by_their_first_line_in_the_result(cx: &mut TestAppContext) {
    let mut merging = Merging::open(
        cx,
        "start\n    base(1)\nmiddle\nsame\nend\nfoo\n",
        "start\n    local(1)\nlocal(2)\nmiddle\nadded here\nsame\nend\nbar\n",
        "start\n    remote(1)\nmiddle\nadded there\nsame\nend\nfoo\n",
    );
    // Nobody has to decide the last change. The one before it has no base text,
    // so it is known by that of Local.
    assert_eq!(merging.listed(false), ["2: base(1)", "4: added here"]);

    merging.update(|view, cx| view.pick(0, MergeAction::TakeOnly(LOCAL), cx));
    assert_eq!(
        merging.listed(false),
        ["5: added here"],
        "a line further down"
    );
    assert_eq!(merging.listed(true), ["2: local(1) ✓", "5: added here"]);

    // Without the lines, a decided one is known by what it could have been.
    merging.update(|view, cx| view.pick(1, MergeAction::TakeBase, cx));
    assert_eq!(merging.listed(false), Vec::<String>::new());
    assert_eq!(merging.listed(true), ["2: local(1) ✓", "5: added here ✓"]);

    // What is typed is what it says now.
    let typed = merging.read(|view, _| view.revision());
    let at = merging.line(Pane::Result, 1);
    merging.cx.simulate_click(at, Modifiers::default());
    merging.keys("home shift-end");
    merging.typing("mine(1)");
    assert_eq!(merging.listed(true), ["2: mine(1) ✓", "5: added here ✓"]);
    let now = merging.read(|view, _| view.revision());
    assert_ne!(typed, now, "a list of before is known to be old");
}

#[gpui::test]
fn a_listed_line_is_short_and_has_no_control_characters(cx: &mut TestAppContext) {
    let long = "é".repeat(5_000);
    let mut merging = Merging::open(
        cx,
        &format!("\n\n\tlet\tbase = 1;\nmiddle\n{long} base\nend\n \n"),
        &format!("\n\n\tlet\tlocal = 1;\nmiddle\n{long} local\nend\n\t\n"),
        &format!("\n\n\tlet\tremote = 1;\nmiddle\n{long} remote\nend\n\n"),
    );
    let listed = merging.listed(false);
    assert_eq!(listed[0], "3: let base = 1;");
    assert!(listed[1].starts_with("5: ééé"));
    assert!(listed[1].len() < 300, "{} bytes", listed[1].len());
    assert_eq!(listed[2], "7: (blank)");
}

#[gpui::test]
fn a_mark_on_the_map_says_what_it_is(cx: &mut TestAppContext) {
    let line = |own: &'static str| {
        move |at| match at {
            30 | 250 => Some(format!("{own} {at}\n")),
            150 if own == "remote" => Some("more\nlines\n".into()),
            _ => None,
        }
    };
    let mut merging = Merging::open(
        cx,
        &numbered(300, line("base")),
        &numbered(300, line("local")),
        &numbered(300, line("remote")),
    );
    let marks = marker_tick_centers(merging.cx, "merge_map");
    assert_eq!(marks.len(), 3, "{marks:?}");
    let first = "Conflict 1 of 2, line 31";
    assert_eq!(merging.label_at(marks[0]).as_deref(), Some(first));
    let second = "Change 2 of 3, line 151";
    assert_eq!(merging.label_at(marks[1]).as_deref(), Some(second));
    // A line more than before the change above it.
    let third = "Conflict 2 of 2, line 252";
    assert_eq!(merging.label_at(marks[2]).as_deref(), Some(third));

    // It is beside its mark.
    let (label, map) = (merging.find("merge_mark_label"), merging.find("merge_map"));
    assert!(label.right() <= map.left());
    assert!((label.center().y - marks[2].y).abs() <= px(1.0));

    let between = (marks[0] + marks[1]) / 2.0;
    assert_eq!(merging.label_at(between), None, "there is no mark");
    assert!(merging.label_at(marks[1]).is_some());
    let beside = merging.line(Pane::Result, 0);
    assert_eq!(merging.label_at(beside), None, "the pointer left the map");
}

/// The dots at the ends of the map lead beyond it. Their labels stay inside
/// the view, whose edge would cut them off.
#[gpui::test]
fn the_labels_at_the_ends_of_the_map_are_whole(cx: &mut TestAppContext) {
    let line =
        |own: &'static str| move |at| (at == 1 || at == 9_990).then(|| format!("{own} {at}\n"));
    let mut merging = Merging::open(
        cx,
        &numbered(10_000, line("base")),
        &numbered(10_000, line("local")),
        &numbered(10_000, line("remote")),
    );
    let middle = merging.line(Pane::Result, 5);
    merging.wheel(middle, 5_000.0);
    let map = merging.find("merge_map");
    let (left, inset) = (map.right() - px(4.0), px(3.0));
    for (dot, label) in [
        (point(left, map.top() + inset), "Conflict 1 of 2, line 2"),
        (
            point(left, map.bottom() - inset),
            "Conflict 2 of 2, line 9991",
        ),
    ] {
        assert_eq!(merging.label_at(dot).as_deref(), Some(label));
        let label = merging.find("merge_mark_label");
        assert!(label.top() >= map.top() && label.bottom() <= map.bottom());
    }
}

/// The map may say something else after the text changed under the pointer,
/// and a press is about to move it.
#[gpui::test]
fn the_label_goes_away_when_the_map_changes(cx: &mut TestAppContext) {
    let line = |own: &'static str| move |at| (at == 30 || at == 250).then(|| format!("{own}\n"));
    let mut merging = Merging::open(
        cx,
        &numbered(300, line("base")),
        &numbered(300, line("local")),
        &numbered(300, line("remote")),
    );
    let marks = marker_tick_centers(merging.cx, "merge_map");
    assert!(merging.label_at(marks[0]).is_some());
    merging.update(|view, cx| view.pick(0, MergeAction::TakeOnly(LOCAL), cx));
    assert!(merging.bounds("merge_mark_label").is_none());

    assert!(merging.label_at(marks[1]).is_some());
    merging.cx.simulate_click(marks[1], Modifiers::default());
    merging.draw();
    assert_eq!(merging.read(|view, _| view.selected()), Some(1));
    assert!(merging.bounds("merge_mark_label").is_none());
}

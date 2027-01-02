//! Splitting a conflict by what is selected, and joining several.

use super::layout::sixty;
use super::*;

/// Three lines that both sides changed, which are one conflict.
fn three(name: &str) -> String {
    format!("start\n{name} 1\n{name} 2\n{name} 3\nend\n")
}

fn one_conflict(cx: &mut TestAppContext) -> Merging<'_> {
    Merging::open(cx, &three("base"), &three("local"), &three("remote"))
}

impl Merging<'_> {
    fn conflicts(&mut self) -> usize {
        self.read(|view, _| view.document().unwrap().conflict_count())
    }

    /// Split a conflict where the menu would offer to.
    fn split(&mut self, conflict: usize) {
        assert_eq!(self.split_unavailable(conflict), None);
        self.update(|view, cx| view.split(conflict, cx));
    }

    fn split_unavailable(&mut self, conflict: usize) -> Option<&'static str> {
        self.read(|view, cx| view.split_unavailable(conflict, cx))
    }

    fn join(&mut self, change: usize, is_below: bool) {
        self.update(|view, cx| {
            let changes = view.with_neighbour(change, is_below).expect("a conflict");
            view.join(changes, cx);
        });
    }
}

#[gpui::test]
fn selected_lines_become_a_conflict_of_their_own(cx: &mut TestAppContext) {
    let mut merging = one_conflict(cx);
    merging.show_base_pane(true);
    for pane in Pane::ALL {
        merging.select(pane, 2..3);
        merging.split(0);
        assert_eq!(merging.conflicts(), 3, "{pane:?}");
        assert_eq!(merging.selected(), Some(1), "the one with the lines");
        assert_eq!(merging.result(), three("base"));

        merging.click("merge_take_remote_1");
        let split = three("base").replace("base 2", "remote 2");
        assert_eq!(merging.result(), split);
        // The split is a step of its own.
        merging.click_line(4);
        merging.keys("ctrl-z");
        assert_eq!(merging.conflicts(), 3);
        merging.keys("ctrl-z");
        assert_eq!(merging.conflicts(), 1);
        merging.keys("ctrl-shift-z ctrl-shift-z");
        assert_eq!((merging.conflicts(), merging.result()), (3, split));
        merging.keys("ctrl-z ctrl-z");
    }
}

#[gpui::test]
fn lines_of_a_side_that_was_taken_can_be_split_in_the_result(cx: &mut TestAppContext) {
    let mut merging = one_conflict(cx);
    merging.click("merge_take_local_0");
    merging.click("merge_take_remote_0");
    assert_eq!(merging.result().lines().count(), 8);
    // The first line of Remote, which is below those of Local.
    merging.select(Pane::Result, 4..5);
    merging.split(0);
    assert_eq!(merging.selected(), Some(0));
    assert_eq!(merging.conflicts(), 2);
    merging.click("merge_undo_local_0");
    assert_eq!(
        merging.result(),
        "start\nremote 1\nlocal 2\nlocal 3\nremote 2\nremote 3\nend\n"
    );
}

#[gpui::test]
fn the_reason_why_nothing_can_be_split_is_told(cx: &mut TestAppContext) {
    let mut merging = one_conflict(cx);
    let select = Some("Select some lines of this conflict first, but not all of them.");
    assert_eq!(merging.split_unavailable(0), select, "nothing is selected");
    merging.select(Pane::Local, 1..4);
    assert_eq!(merging.split_unavailable(0), select, "all of it is");
    merging.select(Pane::Local, 4..5);
    assert_eq!(merging.split_unavailable(0), select, "other lines are");
    merging.select(Pane::Local, 0..2);
    assert_eq!(merging.split_unavailable(0), None);

    merging.click_line(2);
    merging.typing("x");
    merging.select(Pane::Local, 1..2);
    let typed = Some("The text of this conflict was typed or merged. Unresolve it first.");
    assert_eq!(merging.split_unavailable(0), typed);
    // The menu may be open while the text changes.
    let before = merging.result();
    merging.update(|view, cx| view.split(0, cx));
    assert_eq!((merging.conflicts(), merging.result()), (1, before));
}

#[gpui::test]
fn only_what_is_on_screen_is_selected(cx: &mut TestAppContext) {
    let mut merging = one_conflict(cx);
    let selected = |merging: &mut Merging| merging.read(|view, cx| view.selected_lines(cx));
    assert_eq!(selected(&mut merging), None);
    merging.select(Pane::Local, 1..2);
    assert_eq!(selected(&mut merging), Some((Pane::Local, 1..2)));
    merging.arrange(CARDS);
    assert_eq!(selected(&mut merging), None, "the pane is hidden");
    merging.arrange(COLUMNS);

    // The card with the base has its lines, and splits by them.
    merging.update(|view, cx| {
        view.decide(0, MergeAction::TakeOnly(LOCAL), cx);
        view.toggle_base_of(0, cx);
    });
    let area = merging.find("merge_base_card_text");
    let y = area.top() + px(22.0) * 1.5;
    let (from, to) = (area.left() + px(1.0), area.right() - px(20.0));
    merging.drag(point(from, y), point(to, y));
    assert_eq!(selected(&mut merging), Some((Pane::Base, 2..3)));
    merging.split(0);
    assert_eq!((merging.conflicts(), merging.selected()), (3, Some(1)));
}

#[gpui::test]
fn the_end_of_a_selection_does_not_count_a_line_it_only_touches(cx: &mut TestAppContext) {
    let mut merging = one_conflict(cx);
    let (start, end) = (merging.line(Pane::Local, 1), merging.line(Pane::Local, 2));
    let left = |at: Point<Pixels>| point(at.x - px(3.0), at.y);
    merging.drag(left(start), left(end));
    let lines = merging.read(|view, cx| view.selected_lines(cx));
    assert_eq!(lines, Some((Pane::Local, 1..2)));
    assert_eq!(
        merging.read(|view, cx| view.selected_text(Pane::Local, cx)),
        Some("local 1\n".to_string())
    );
}

#[gpui::test]
fn conflicts_are_joined_with_what_is_between_them(cx: &mut TestAppContext) {
    // A conflict in line 5 and one in line 40, and a change of Local in line 20.
    let mut merging = sixty(cx);
    let before = merging.result();
    merging.update(|view, cx| view.pick(0, MergeAction::TakeOnly(REMOTE), cx));
    let neighbours = |merging: &mut Merging, change| {
        merging.read(|view, _| [false, true].map(|is_below| view.with_neighbour(change, is_below)))
    };
    assert_eq!(neighbours(&mut merging, 0), [None, Some(0..3)]);
    assert_eq!(neighbours(&mut merging, 1), [Some(0..2), Some(1..3)]);
    assert_eq!(neighbours(&mut merging, 2), [Some(0..3), None]);

    merging.join(2, false);
    assert_eq!((merging.conflicts(), merging.open_conflicts()), (1, 1));
    assert_eq!(merging.selected(), Some(0));
    // An undecided conflict reads like the base.
    let base = before.replace("own 20\n", "line 20\n");
    assert_ne!(base, before);
    assert_eq!(merging.result(), base);
    merging.click("merge_take_local_0");
    let result = merging.result();
    for line in ["local 5\n", "own 20\n", "local 40\n"] {
        assert!(result.contains(line), "{result}");
    }

    merging.go_to_top();
    merging.click_line(0);
    merging.keys("ctrl-z ctrl-z ctrl-z");
    assert_eq!((merging.open_conflicts(), merging.result()), (2, before));
}

#[gpui::test]
fn what_is_shown_of_other_changes_stays_with_them(cx: &mut TestAppContext) {
    let text = |name: &str| format!("{}same\n{name} 5\nlast\n", three(name));
    let mut merging = Merging::open(cx, &text("base"), &text("local"), &text("remote")).narrow();
    let editor = |merging: &mut Merging, change| {
        merging.read(|view, _| {
            let excerpt = view.excerpts.get(&(change, REMOTE.into()));
            excerpt.map(|excerpt| excerpt.input.entity_id())
        })
    };
    let (first, last) = (editor(&mut merging, 0), editor(&mut merging, 1));
    assert!(first.is_some() && last.is_some());
    merging.update(|view, cx| view.toggle_base_of(1, cx));
    assert!(merging.read(|view, _| view.shows_base_of(1)));

    // Select in the text on the card: the lines there are not those of the file.
    let area = merging.find("merge_card_remote_0");
    let line = |line: f32| area.top() + px(22.0) * line + px(11.0);
    let left = area.left() + px(1.0);
    merging.drag(
        point(left, line(1.0)),
        point(area.right() - px(20.0), line(2.0)),
    );
    let lines = merging.read(|view, cx| view.selected_lines(cx));
    assert_eq!(lines, Some((Pane::Remote, 2..4)));
    merging.split(0);
    assert_eq!((merging.conflicts(), merging.selected()), (3, Some(1)));
    assert_eq!(editor(&mut merging, 2), last, "it still is the same text");
    assert!(merging.read(|view, _| view.shows_base_of(2)));
    assert!(!merging.read(|view, _| view.shows_base_of(1)));
    assert_eq!(merging.on_card(0, REMOTE).as_deref(), Some("remote 1"));
    assert_eq!(
        merging.on_card(1, REMOTE).as_deref(),
        Some("remote 2\nremote 3")
    );
    merging.click("merge_take_remote_1");
    assert!(
        merging
            .result()
            .contains("base 1\nremote 2\nremote 3\nend\n")
    );
}

#[gpui::test]
fn undoing_a_split_leaves_the_selected_conflict(cx: &mut TestAppContext) {
    let text = |name: &str| format!("{}same\n{name} 5\nlast\n", three(name));
    let mut merging = Merging::open(cx, &text("base"), &text("local"), &text("remote"));
    merging.select(Pane::Local, 2..3);
    merging.split(0);
    merging.click_line(6);
    assert_eq!(merging.selected(), Some(3));
    merging.keys("ctrl-z");
    assert_eq!((merging.conflicts(), merging.selected()), (2, Some(1)));
    merging.keys("ctrl-shift-z");
    assert_eq!((merging.conflicts(), merging.selected()), (4, Some(3)));
}

#[gpui::test]
fn the_card_with_a_base_goes_when_its_lines_become_others(cx: &mut TestAppContext) {
    let mut merging = one_conflict(cx);
    merging.update(|view, cx| {
        view.decide(0, MergeAction::TakeOnly(LOCAL), cx);
        view.show_change(0, cx);
        view.toggle_base_of(0, cx);
    });
    assert!(merging.bounds("merge_base_card").is_some());
    merging.click("merge_base_card_text");
    merging.select(Pane::Local, 2..3);
    merging.split(0);
    assert_eq!(merging.bounds("merge_base_card"), None);
    assert!(!merging.read(|view, _| view.shows_base_of(0)));
}

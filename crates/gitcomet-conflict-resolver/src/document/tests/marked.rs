//! Finding a place in the merge that takes the place of another one.

use super::*;

/// A merge of the marks in a file, and the same with what the inputs say.
struct Reopened {
    before: Editing,
    now: Editing,
    marked: MarkedConflicts,
}

impl Reopened {
    /// Open `text` as it is, do something with it, and open the outcome with
    /// the changes of `merge`.
    fn new(text: &str, merge: &Editing, edit: impl FnOnce(&mut Editing)) -> Self {
        let mut before = Editing::from_markers(text);
        edit(&mut before);
        let (document, fresh) = &merge.fresh;
        let text = before.with_markers();
        let (document, result, marked) = document.adopt_from(Some(&before.document), fresh, &text);
        Self {
            before,
            now: Editing::from((document, result)),
            marked,
        }
    }

    fn change(&self, index: usize) -> Option<usize> {
        self.marked
            .change(&self.before.document, &self.now.document, index)
    }

    fn place(&self, offset: usize) -> Option<usize> {
        self.marked.place(&self.before.document, offset)
    }

    /// The text below every place outside of the conflicts, in both merges.
    fn check(&self) {
        let (before, now) = (self.before.text(), self.now.text());
        for offset in 0..=before.len() {
            let own = &self.before.document;
            let place = self.place(offset);
            let changes = own.changes_in_result(offset..offset);
            let is_within = changes.clone().any(|index| {
                let range = own.result_range(index).unwrap();
                own.is_open_conflict(index) && range.start < offset
            });
            assert_eq!(place.is_none(), is_within, "{offset}");
            let Some(place) = place else { continue };
            let above = own.open_conflicts_before(changes.start);
            let end = own.open_conflict(above);
            let end = end.map_or(before.len(), |index| own.result_range(index).unwrap().start);
            let rest = &before[offset..end];
            assert!(now[place..].starts_with(rest), "{offset}: {rest:?}");
        }
    }
}

/// Git marks what is close together as one conflict.
const MARKED: &str = "top\n<<<<<<< ours\nl1\nsame\nl2\n=======\nr1\nsame\nr2\n>>>>>>> theirs\n\
                      a\nb\nc\nlocal\nd\n<<<<<<< ours\nl3\n=======\nr3\n>>>>>>> theirs\n\
                      x\n<<<<<<< ours\n=======\nr4\n>>>>>>> theirs\nend\n";

/// Two conflicts, a line that local added, and two more conflicts.
fn merge() -> Editing {
    Editing::new(
        "top\nb1\nsame\nb2\na\nb\nc\nd\nb3\nx\nb4\nend\n",
        "top\nl1\nsame\nl2\na\nb\nc\nlocal\nd\nl3\nx\nend\n",
        "top\nr1\nsame\nr2\na\nb\nc\nd\nr3\nx\nr4\nend\n",
    )
}

#[test]
fn a_place_has_the_same_text_in_another_merge_of_the_file() {
    let merge = merge();
    let reopened = Reopened::new(MARKED, &merge, |_| {});
    assert_eq!(reopened.before.document.changes().len(), 3);
    assert_eq!(reopened.now.document.changes().len(), 5);
    assert_eq!(reopened.now.text(), merge.text());
    reopened.check();
    let became = [Some(0), Some(3), Some(4)];
    assert_eq!([0, 1, 2].map(|index| reopened.change(index)), became);
    assert_eq!(reopened.change(3), None);

    // Also when something was typed or decided in between.
    for action in [
        MergeAction::TakeOnly(REMOTE),
        MergeAction::TakeOnly(LOCAL),
        MergeAction::TakeBase,
    ] {
        for decided in 0..3 {
            let reopened = Reopened::new(MARKED, &merge, |before| {
                before.type_after("b\n", "typed\n");
                before.act(decided, action.clone());
                before.type_after("en", "typed");
            });
            assert!(reopened.now.text().contains("typed\nc\nlocal\n"));
            reopened.check();
            let found = [0, 1, 2].map(|index| reopened.change(index));
            assert_eq!(found, became, "{decided} {action:?}");
        }
    }
}

/// Git takes lines that are next to each other for one conflict.
#[test]
fn a_conflict_is_found_among_what_is_marked_with_it() {
    let merge = Editing::new("top\na\nb\nend\n", "top\nA\nl\nend\n", "top\na\nr\nend\n");
    let text = "top\n<<<<<<< ours\nA\nl\n=======\na\nr\n>>>>>>> theirs\nend\n";
    let origins = [ChangeOrigin::Local, ChangeOrigin::Conflict];
    assert_eq!(merge.origins(), origins);
    let undecided = Reopened::new(text, &merge, |_| {});
    let decided = Reopened::new(text, &merge, |before| {
        before.act(0, MergeAction::TakeOnly(LOCAL));
    });
    for reopened in [undecided, decided] {
        assert_eq!(reopened.now.origins(), origins);
        assert_eq!(reopened.change(0), Some(1));
        reopened.check();
    }

    // There may be nothing to decide.
    let merge = Editing::new("top\na\nend\n", "top\nA\nend\n", "top\na\nend\n");
    let text = "top\n<<<<<<< ours\nA\n=======\na\n>>>>>>> theirs\nend\n";
    let reopened = Reopened::new(text, &merge, |_| {});
    assert_eq!(reopened.now.document.open_conflict_count(), 0);
    assert_eq!(reopened.change(0), Some(0));
}

const BEGUN: [(MergeAction, (SideState, SideState)); 4] = [
    (
        MergeAction::Take(LOCAL),
        (SideState::Applied, SideState::Open),
    ),
    (
        MergeAction::Take(REMOTE),
        (SideState::Open, SideState::Applied),
    ),
    (
        MergeAction::Ignore(LOCAL),
        (SideState::Ignored, SideState::Open),
    ),
    (
        MergeAction::Ignore(REMOTE),
        (SideState::Open, SideState::Ignored),
    ),
];

/// Markers say nothing of that.
#[test]
fn a_decision_about_one_side_of_a_conflict_goes_along() {
    let merge = merge();
    let undecided = (SideState::Open, SideState::Open);
    for (action, sides) in BEGUN {
        for begun in 0..3 {
            let mut reopened = Reopened::new(MARKED, &merge, |before| {
                before.act(begun, action.clone());
            });
            reopened.check();
            let now = [0, 1, 2].map(|index| reopened.change(index).unwrap());
            for (index, now) in now.into_iter().enumerate() {
                let expected = if index == begun { sides } else { undecided };
                assert_eq!(reopened.now.sides(now), expected, "{index} {action:?}");
            }

            // The rest of the decision has the same outcome as before.
            let open = if sides.0 == SideState::Open {
                LOCAL
            } else {
                REMOTE
            };
            reopened.before.act(begun, MergeAction::Take(open));
            reopened.now.act(now[begun], MergeAction::Take(open));
            let text = |editing: &Editing| {
                let open: Vec<_> = editing.document.open_changes().collect();
                editing.text_for(LOCAL, open)
            };
            let [before, now] = [&reopened.before, &reopened.now].map(text);
            assert_eq!(now, before, "{begun} {action:?}");
        }
    }
}

/// The merge that takes over has other conflicts there. Somebody saw this one.
#[test]
fn a_conflict_that_is_half_decided_keeps_its_lines() {
    let merge = Editing::new("top\na\nb\nend\n", "top\nA\nl\nend\n", "top\na\nr\nend\n");
    let text = "top\n<<<<<<< ours\nA\nl\n=======\na\nr\n>>>>>>> theirs\nend\n";
    let mut reopened = Reopened::new(text, &merge, |before| {
        before.act(0, MergeAction::Take(REMOTE));
    });
    assert_eq!(reopened.now.origins(), [ChangeOrigin::Conflict]);
    assert_eq!(reopened.now.text(), "top\na\nr\nend\n");
    reopened.now.act(0, MergeAction::Ignore(LOCAL));
    assert_eq!(reopened.now.text(), "top\na\nr\nend\n");
    assert_eq!(reopened.now.document.open_conflict_count(), 0);
}

/// The sides of a file can take a while, and it can be read more than once
/// until they are there.
#[test]
fn a_file_without_its_sides_keeps_the_same_decisions() {
    for (action, sides) in BEGUN {
        let mut before = Editing::from_markers(MARKED);
        before.act(1, action);
        let text = before.with_markers();
        let now = Editing::from(before.document.reopened(None, &text));
        assert_eq!(now.text(), before.text());
        assert_eq!(now.sides(1), sides);
        // It says so of the text that it wrote, and of no other.
        let other = Editing::from(before.document.reopened(None, "nothing\n"));
        assert_eq!(other.text(), "nothing\n");
        let fewer = text.replacen("<<<<<<<", "-------", 1);
        let fewer = Editing::from(before.document.reopened(None, &fewer));
        assert_eq!(fewer.document.open_conflict_count(), 2);
        assert_eq!(fewer.sides(1), (SideState::Open, SideState::Open));
    }
}

/// The text of a side can have markers, too.
#[test]
fn a_conflict_is_found_below_markers_that_are_text() {
    let lines = "<<<<<<< ours\na\n=======\nb\n>>>>>>> theirs\n";
    let text = |x: &str| format!("{lines}middle\n{x}end\n");
    let merge = Editing::new(&text("x\n"), &text("l\n"), &text("r\n"));
    let file = text("<<<<<<< ours\nl\n=======\nr\n>>>>>>> theirs\n");
    let reopened = Reopened::new(&file, &merge, |_| {});
    assert_eq!(reopened.before.document.open_conflict_count(), 2);
    assert_eq!(reopened.now.text(), merge.text());
    assert_eq!([0, 1].map(|index| reopened.change(index)), [None, Some(0)]);
    let within = |editing: &Editing| editing.text().find("iddle").unwrap();
    let place = reopened.place(within(&reopened.before));
    assert_eq!(place, Some(within(&reopened.now)));
}

/// Its text can be longer than what the file has for it.
#[test]
fn a_place_within_a_conflict_is_nowhere() {
    let base = format!("top\n{}end\n", "a line of the base\n".repeat(3));
    let before = Editing::new(&base, "top\nend\n", "top\nr\nend\n");
    let style = MarkerStyle::default();
    let file = before.document.text_with_markers(&before.result, &style);
    let (_, _, marked) = before.document.adopt(&before.fresh.1, &file);
    let conflict = before.document.result_range(0).unwrap();
    for offset in 0..=before.result.len() {
        let place = marked.place(&before.document, offset);
        let is_within = conflict.start < offset && offset < conflict.end;
        assert_eq!(place.is_none(), is_within, "{offset}");
    }
}

/// Only what `before` says is in the file.
#[test]
fn nothing_is_found_in_a_merge_of_another_text() {
    let merge = merge();
    let mut reopened = Reopened::new(MARKED, &merge, |_| {});
    assert_eq!(reopened.place(0), Some(0));
    reopened.before.act(0, MergeAction::TakeOnly(LOCAL));
    assert_eq!(reopened.place(0), None);
}

#[test]
fn a_line_that_became_part_of_a_conflict_has_no_place() {
    let merge = Editing::new("top\nb\nend\n", "top\nnew\nl\nend\n", "top\nr\nend\n");
    let text = "top\nnew\n<<<<<<< ours\nl\n=======\nr\n>>>>>>> theirs\nend\n";
    let reopened = Reopened::new(text, &merge, |_| {});
    assert_eq!(reopened.before.text(), "top\nnew\nend\n");
    assert_eq!(reopened.now.text(), "top\nb\nend\n");
    let places = [3, 4, 5, 9].map(|offset| reopened.place(offset));
    assert_eq!(places, [Some(3), Some(4), None, Some(7)]);
}

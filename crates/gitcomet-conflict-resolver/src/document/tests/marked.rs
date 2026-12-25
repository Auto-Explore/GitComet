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
        let (document, result, marked) = MergeDocument::from_markers(text);
        assert_eq!(marked, MarkedConflicts::all_of(&document));
        let mut before = Editing::from((document, result));
        edit(&mut before);
        let (document, fresh) = &merge.fresh;
        let (document, result, marked) = document.adopt(fresh, &before.with_markers());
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
        self.marked
            .place(&self.before.document, &self.now.document, offset)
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

#[test]
fn nothing_is_found_beside_a_conflict_that_became_no_change() {
    let merge = merge();
    let (before, ..) = MergeDocument::from_markers(&merge.with_markers());
    let now = &merge.document;
    // The second and the third conflict are one, and nobody knows the others.
    let marked = MarkedConflicts::new([(1..3, 1..4)].into_iter());
    let place = |offset| marked.place(&before, now, offset);
    let below = |index| place(before.result_range(index).unwrap().end);
    assert_eq!(place(0), Some(0));
    let end = now.result_range(3).unwrap().end;
    assert_eq!([0, 1, 2, 3].map(below), [None, None, Some(end), None]);
    let within = |index| place(before.result_range(index).unwrap().start + 1);
    assert_eq!([0, 1, 2, 3].map(within), [None; 4]);
    let became = [0, 1, 2, 3].map(|index| marked.change(&before, now, index));
    assert_eq!(became, [None, Some(1), Some(1), None]);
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

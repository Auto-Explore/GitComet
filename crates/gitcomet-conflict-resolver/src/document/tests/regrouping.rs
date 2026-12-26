use super::*;
use ChangeOrigin::{Conflict, Local, Remote};
use SideState::{Applied, Ignored, Open};

/// Three lines that both sides changed, which are one conflict.
fn conflict() -> Editing {
    Editing::new(
        "a\nb1\nb2\nb3\nz\n",
        "a\nl1\nl2\nl3\nz\n",
        "a\nr1\nr2\nr3\nz\n",
    )
}

/// The lines of every change, by base, local and remote.
fn lines(editing: &Editing) -> Vec<[Range<usize>; 3]> {
    let changes = editing.document.changes().iter();
    changes
        .map(|change| MergeInput::ALL.map(|input| change.lines(input).clone()))
        .collect()
}

#[test]
fn some_lines_of_a_conflict_become_one_of_their_own() {
    for input in MergeInput::ALL {
        let mut editing = conflict();
        assert_eq!(editing.split(0, input, 2..3), Some(1));
        assert_eq!(editing.origins(), [Conflict; 3]);
        let one = |line: usize| [(); 3].map(|()| line..line + 1);
        assert_eq!(lines(&editing), [one(1), one(2), one(3)]);
        assert_eq!(editing.document.open_conflict_count(), 3);
        assert_eq!(editing.text(), "a\nb1\nb2\nb3\nz\n");

        editing.act(1, MergeAction::TakeOnly(LOCAL));
        assert_eq!(editing.text(), "a\nb1\nl2\nb3\nz\n");
        editing.act(2, MergeAction::TakeBoth { first: REMOTE });
        assert_eq!(editing.text(), "a\nb1\nl2\nr3\nl3\nz\n");
    }
}

#[test]
fn lines_at_an_edge_of_a_conflict_leave_one_other_part() {
    let mut editing = conflict();
    assert_eq!(editing.split(0, MergeInput::Local, 0..2), Some(0));
    assert_eq!(lines(&editing)[1], [2..4, 2..4, 2..4]);
    // What was marked can go beyond the conflict.
    assert_eq!(editing.split(1, MergeInput::Remote, 3..9), Some(2));
    assert_eq!(editing.document.changes().len(), 3);
}

#[test]
fn a_part_takes_the_lines_beside_it_along() {
    // Local has more lines there, and remote fewer.
    let mut editing = Editing::new("a\nb1\nb2\nz\n", "a\nl1\nl2\nl3\nl4\nz\n", "a\nr1\nz\n");
    assert_eq!(lines(&editing), [[1..3, 1..5, 1..2]]);
    assert_eq!(editing.split(0, MergeInput::Local, 2..4), Some(1));
    assert_eq!(
        lines(&editing),
        [[1..2, 1..2, 1..2], [2..3, 2..4, 2..2], [3..3, 4..5, 2..2]]
    );
    // Only local has the last line, so nobody has to choose.
    assert_eq!(editing.origins(), [Conflict, Conflict, Local]);
    assert_eq!(editing.sides(2), (Applied, Ignored));
    assert_eq!(editing.text(), "a\nb1\nb2\nl4\nz\n");
    assert_eq!(
        editing.document.decision(2).unwrap().rule,
        Some(AutosolveRule::OnlyOursChanged)
    );
}

#[test]
fn the_parts_keep_what_was_decided() {
    let mut editing = conflict();
    editing.act(0, MergeAction::TakeOnly(LOCAL));
    editing.split(0, MergeInput::Local, 2..3);
    assert_eq!(editing.text(), "a\nl1\nl2\nl3\nz\n");
    assert_eq!(editing.sides(1), (Applied, Ignored));
    assert_eq!(editing.document.open_conflict_count(), 0);

    let mut editing = conflict();
    editing.act(0, MergeAction::Take(REMOTE));
    editing.split(0, MergeInput::Local, 2..3);
    assert_eq!(editing.text(), "a\nr1\nr2\nr3\nz\n");
    assert_eq!(editing.sides(2), (Open, Applied));
    assert_eq!(editing.document.open_conflict_count(), 3);

    // Each part has both of its texts beside each other.
    let mut editing = conflict();
    editing.act(0, MergeAction::TakeBoth { first: REMOTE });
    editing.split(0, MergeInput::Local, 1..2);
    assert_eq!(editing.text(), "a\nr1\nl1\nr2\nr3\nl2\nl3\nz\n");
}

#[test]
fn a_part_only_one_side_changed_follows_the_decision() {
    // Remote left the second line as it was.
    let tied = || Editing::new("a\nb1\nb2\nz\n", "a\nl1\nl2\nl3\nz\n", "a\nr1\nb2\nz\n");
    for (action, text, sides) in [
        (
            MergeAction::TakeOnly(LOCAL),
            "l1\nl2\nl3\n",
            (Applied, Ignored),
        ),
        (
            MergeAction::TakeOnly(REMOTE),
            "r1\nb2\n",
            (Ignored, Ignored),
        ),
        (MergeAction::TakeBase, "b1\nb2\n", (Ignored, Ignored)),
        // Nobody decided about local yet, whose change nothing speaks against.
        (
            MergeAction::Take(REMOTE),
            "r1\nl2\nl3\n",
            (Applied, Ignored),
        ),
    ] {
        let mut editing = tied();
        assert_eq!(editing.origins(), [Conflict]);
        editing.act(0, action);
        editing.split(0, MergeInput::Local, 2..4);
        assert_eq!(editing.origins(), [Conflict, Local]);
        assert_eq!(editing.text(), format!("a\n{text}z\n"));
        assert_eq!(editing.sides(1), sides);
    }
}

#[test]
fn a_conflict_is_split_only_where_its_parts_are_known() {
    let mut editing = conflict();
    for lines in [1..4, 0..5, 0..1, 4..5, 2..2] {
        assert_eq!(editing.split(0, MergeInput::Local, lines), None);
    }
    assert_eq!(editing.split(1, MergeInput::Local, 2..3), None);
    editing.replace("b2", "typed");
    assert_eq!(editing.split(0, MergeInput::Local, 2..3), None);

    // One side changed all of these lines.
    let mut one_side = Editing::new("a\nb1\nb2\nz\n", "a\nl1\nl2\nz\n", "a\nb1\nb2\nz\n");
    assert_eq!(one_side.origins(), [Local]);
    assert_eq!(one_side.split(0, MergeInput::Local, 1..2), None);
}

#[test]
fn a_conflict_without_a_base_can_be_split() {
    let mut editing = Editing::with_base(None, "a\nl1\nl2\nz\n", "a\nr1\nr2\nz\n");
    assert_eq!(editing.split(0, MergeInput::Remote, 2..3), Some(1));
    assert_eq!(lines(&editing), [[0..0, 1..2, 1..2], [0..0, 2..3, 2..3]]);
    assert_eq!(editing.split(0, MergeInput::Base, 0..1), None);
    editing.act(1, MergeAction::TakeOnly(REMOTE));
    assert_eq!(editing.text(), "a\nr2\nz\n");
}

#[test]
fn a_part_knows_whether_only_whitespace_differs_in_it() {
    let mut editing = Editing::new(
        "a\nb1\nb2\nz\n",
        "a\nl1\n  b2\n\tnew\nz\n",
        "a\nr1\nb2  \nz\n",
    );
    editing.split(0, MergeInput::Local, 2..3);
    let whitespace: Vec<_> = editing
        .document
        .changes()
        .iter()
        .map(|change| change.whitespace_only)
        .collect();
    assert_eq!(whitespace, [false, true, false]);
}

#[test]
fn a_file_without_a_final_newline_keeps_its_end() {
    let mut editing = Editing::new("b1\nb2", "l1\nl2", "r1\nr2");
    editing.split(0, MergeInput::Local, 0..1);
    assert_eq!(editing.text(), "b1\nb2");
    editing.act(0, MergeAction::TakeOnly(LOCAL));
    editing.act(1, MergeAction::TakeOnly(REMOTE));
    assert_eq!(editing.text(), "l1\nr2");
    editing.join(0..2);
    assert_eq!(editing.text(), "b1\nb2");
}

#[test]
fn conflicts_and_what_is_between_them_become_one() {
    let mut editing = Editing::new(
        "a\nb1\nsame\nb2\nsame\nb3\nz\n",
        "a\nl1\nsame\nl2\nsame\nl3\nz\n",
        "a\nr1\nsame\nb2\nsame\nr3\nz\n",
    );
    assert_eq!(editing.origins(), [Conflict, Local, Conflict]);
    editing.act(0, MergeAction::TakeOnly(REMOTE));
    editing.join(0..3);
    assert_eq!(lines(&editing), [[1..6, 1..6, 1..6]]);
    assert_eq!(editing.origins(), [Conflict]);
    // Nothing is decided about the new one.
    assert_eq!(editing.sides(0), (Open, Open));
    assert_eq!(editing.text(), "a\nb1\nsame\nb2\nsame\nb3\nz\n");
    editing.act(0, MergeAction::TakeOnly(REMOTE));
    assert_eq!(editing.text(), "a\nr1\nsame\nb2\nsame\nr3\nz\n");
}

#[test]
fn a_change_joins_the_conflict_beside_it() {
    let mut editing = Editing::new(
        "a\nb1\nsame\nb2\nz\n",
        "a\nb1\nsame\nl2\nz\n",
        "a\nr1\nsame\nr2\nz\n",
    );
    assert_eq!(editing.origins(), [Remote, Conflict]);
    assert_eq!(editing.text(), "a\nr1\nsame\nb2\nz\n");
    editing.join(0..2);
    assert_eq!(editing.text(), "a\nb1\nsame\nb2\nz\n");
    editing.act(0, MergeAction::TakeOnly(LOCAL));
    assert_eq!(editing.text(), "a\nb1\nsame\nl2\nz\n");
}

#[test]
fn one_change_has_nothing_to_join() {
    let mut editing = conflict();
    for changes in [0..0, 0..1, 0..2, 1..3] {
        assert_eq!(editing.document.join(changes, &editing.result), None);
    }
    assert_eq!(editing.origins(), [Conflict]);
}

#[test]
fn joining_the_parts_of_a_conflict_gives_the_conflict() {
    let mut editing = conflict();
    let before = (editing.document.changes().to_vec(), editing.text());
    editing.split(0, MergeInput::Local, 2..3);
    editing.join(0..3);
    assert_eq!(
        (editing.document.changes().to_vec(), editing.text()),
        before
    );
}

#[test]
fn an_earlier_state_brings_the_changes_back() {
    let mut editing = conflict();
    editing.act(0, MergeAction::TakeOnly(LOCAL));
    let (state, result) = (editing.document.state().clone(), editing.result.clone());
    editing.split(0, MergeInput::Local, 2..3);
    editing.act(1, MergeAction::TakeOnly(REMOTE));
    editing.join(1..3);
    editing.document.restore(state);
    editing.result = result;
    editing.check();
    assert_eq!(editing.origins(), [Conflict]);
}

#[test]
fn a_change_is_found_among_others_of_the_same_lines() {
    let editing = Editing::new(
        "a\nb1\nb2\nb3\nm\nc\nz\n",
        "a\nl1\nl2\nl3\nm\nL\nz\n",
        "a\nr1\nr2\nr3\nm\nR\nz\n",
    );
    let before = editing.document.changes().to_vec();
    let mut split = editing.restart();
    split.split(0, MergeInput::Local, 2..3);
    assert_eq!(split.document.changes().len(), 4);
    let of = |editing: &Editing, change| editing.document.change_from(change);
    assert_eq!(of(&split, &before[0]), 0);
    assert_eq!(of(&split, &before[1]), 3);
    for (index, change) in split.document.changes().iter().enumerate() {
        // Every part was in the whole.
        assert_eq!(of(&editing, change), usize::from(index == 3));
    }

    let mut joined = editing.restart();
    joined.join(0..2);
    assert_eq!(of(&joined, &before[0]), 0);
    assert_eq!(of(&joined, &before[1]), 0);

    // Without a change there it is the next one, if there is one.
    let first = Editing::new(
        "a\nb1\nb2\nb3\nm\nc\nz\n",
        "a\nb1\nb2\nb3\nm\nL\nz\n",
        "a\nb1\nb2\nb3\nm\nR\nz\n",
    );
    assert_eq!(of(&first, &before[0]), 0);
    let none = Editing::new("a\n", "a\n", "a\n");
    assert_eq!(of(&none, &before[0]), 0);
}

#[test]
fn lines_of_the_result_are_those_of_an_input() {
    use MergeInput::{Base, Local, Remote};
    // Local has two lines there, and remote three.
    let changed = || Editing::new("a\nb1\nz\n", "a\nl1\nl2\nz\n", "a\nr1\nr2\nr3\nz\n");
    let of = |editing: &Editing, lines: Range<usize>| {
        let document = &editing.document;
        document.input_of_result_lines(0, &lines, &editing.result)
    };
    let editing = changed();
    assert_eq!(of(&editing, 1..2), Some((Base, 1..2)));
    // Lines above and below belong to every input.
    assert_eq!(of(&editing, 0..3), Some((Base, 1..2)));
    assert_eq!(of(&editing, 0..1), None);
    assert_eq!(of(&editing, 2..3), None);

    let mut editing = changed();
    editing.act(0, MergeAction::TakeOnly(REMOTE));
    assert_eq!(of(&editing, 2..4), Some((Remote, 2..4)));

    let mut editing = changed();
    editing.act(0, MergeAction::TakeBoth { first: REMOTE });
    assert_eq!(editing.text(), "a\nr1\nr2\nr3\nl1\nl2\nz\n");
    assert_eq!(of(&editing, 2..4), Some((Remote, 2..4)));
    assert_eq!(of(&editing, 5..7), Some((Local, 2..3)));
    // From both.
    assert_eq!(of(&editing, 3..5), None);

    editing.type_after("r1", "!");
    assert_eq!(of(&editing, 5..6), None);
}

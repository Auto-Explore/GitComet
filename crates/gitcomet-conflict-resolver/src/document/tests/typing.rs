use super::*;

fn conflict() -> Editing {
    Editing::new(
        "one\ntwo\nbase 1\nbase 2\nthree\nfour\n",
        "one\ntwo\nlocal\nthree\nfour\n",
        "one\ntwo\nremote\nthree\nfour\n",
    )
}

fn is_edited(editing: &Editing) -> bool {
    editing.document.decision(0).unwrap().edited
}

#[test]
fn typing_beside_a_conflict_moves_it() {
    let mut editing = conflict();
    editing.replace("one", "one and a half\nnew line");
    editing.replace("four", "4");
    // Enter at the end of the line above, and typing on the line below.
    editing.type_after("two", "\n");
    editing.type_after("base 2\n", "!");
    assert_eq!(editing.change_text(0), "base 1\nbase 2\n");
    assert!(!is_edited(&editing));
    assert_eq!(editing.document.open_conflict_count(), 1);
    editing.act(0, MergeAction::TakeOnly(LOCAL));
    assert_eq!(
        editing.text(),
        "one and a half\nnew line\ntwo\n\nlocal\n!three\n4\n"
    );
}

#[test]
fn typing_in_a_conflict_decides_it() {
    for (old, new) in [
        ("base 1", "xbase 1"),
        ("base 1", "base 1.5"),
        ("base 2\n", "base 2!\n"),
        ("base 2", "base 2\nand more"),
        ("base 1\n", ""),
        ("1\nbase", ""),
    ] {
        let mut editing = conflict();
        editing.replace(old, new);
        assert!(is_edited(&editing), "{old:?} to {new:?}");
        assert_eq!(editing.document.open_conflict_count(), 0);
        let expected = "base 1\nbase 2\n".replacen(old, new, 1);
        assert_eq!(editing.change_text(0), expected);
        // Undo brings the base text back, and nothing around it changes.
        editing.act(0, MergeAction::Undo(REMOTE));
        assert_eq!(editing.text(), conflict().text());
        assert_eq!(editing.document.open_conflict_count(), 1);
    }
}

#[test]
fn a_side_can_be_added_below_a_typed_text() {
    let mut editing = conflict();
    editing.replace("base 1", "typed");
    editing.act(0, MergeAction::Take(REMOTE));
    assert_eq!(editing.change_text(0), "typed\nbase 2\nremote\n");
    assert!(is_edited(&editing));
    // Leaving a side out says nothing about a typed text.
    editing.act(0, MergeAction::Ignore(LOCAL));
    assert_eq!(editing.change_text(0), "typed\nbase 2\nremote\n");
    editing.act(0, MergeAction::TakeOnly(LOCAL));
    assert_eq!(editing.change_text(0), "local\n");
    assert!(!is_edited(&editing));
}

#[test]
fn joining_its_first_line_with_the_one_above_decides_a_conflict() {
    let mut editing = conflict();
    editing.replace("two\nbase", "twobase");
    assert!(is_edited(&editing));
    assert_eq!(editing.change_text(0), "base 1\nbase 2\n");
    // Its lines are its own again as soon as a side gives the text.
    editing.act(0, MergeAction::TakeOnly(LOCAL));
    assert_eq!(editing.text(), "one\ntwo\nlocal\nthree\nfour\n");
}

#[test]
fn an_edit_across_a_conflict_replaces_its_text() {
    let mut editing = conflict();
    editing.replace("two\nbase 1\nbase 2\nthree\n", "all new\n");
    assert!(is_edited(&editing));
    assert_eq!(editing.change_text(0), "");
    assert_eq!(editing.text(), "one\nall new\nfour\n");
    editing.act(0, MergeAction::TakeOnly(LOCAL));
    assert_eq!(editing.document.open_conflict_count(), 0);

    let mut editing = conflict();
    let everything = editing.text();
    editing.replace(&everything, "");
    assert_eq!(editing.document.open_conflict_count(), 0);
}

#[test]
fn lines_pasted_at_a_conflict_without_text_are_its_text() {
    let added = || Editing::new("a\nz\n", "a\nlocal\nz\n", "a\nremote\nz\n");
    let mut editing = added();
    editing.type_at(2..2, "pasted 1\npasted 2\n");
    assert_eq!(editing.change_text(0), "pasted 1\npasted 2\n");
    assert_eq!(editing.document.open_conflict_count(), 0);

    // Text typed there is on the line below, and so is a blank line.
    for typed in ["x", "\n"] {
        let mut editing = added();
        editing.type_at(2..2, typed);
        assert_eq!(editing.change_text(0), "");
        assert_eq!(editing.document.open_conflict_count(), 1);
        editing.act(0, MergeAction::TakeOnly(LOCAL));
        assert_eq!(editing.text(), format!("a\nlocal\n{typed}z\n"));
    }
}

#[test]
fn only_one_of_two_conflicts_at_a_place_takes_what_is_pasted() {
    // The second one is without text too, or a side is in it already.
    for second in ["", "r2\n"] {
        let mut editing = Editing::with_base(None, "a\nl1\nl2\nz\n", "a\nr1\nr2\nz\n");
        editing.split(0, MergeInput::Remote, 2..3);
        if !second.is_empty() {
            editing.act(1, MergeAction::Take(REMOTE));
        }
        assert_eq!(editing.text(), format!("a\n{second}z\n"));
        let before = editing.document.decision(1);
        editing.type_at(2..2, "chosen\n");
        assert_eq!(editing.change_text(0), "chosen\n");
        assert!(is_edited(&editing));
        // Nobody said anything about the second one, so it keeps its markers.
        assert_eq!(editing.change_text(1), second);
        assert_eq!(editing.document.decision(1), before);
        assert_eq!(editing.document.open_conflict_count(), 1);
        let saved = editing.with_markers();
        assert!(saved.starts_with("a\nchosen\n<<<<<<<"), "{saved}");
        editing.act(1, MergeAction::TakeOnly(REMOTE));
        assert_eq!(editing.text(), "a\nchosen\nr2\nz\n");
    }
}

#[test]
fn a_change_without_text_stays_between_lines() {
    let mut editing = Editing::new("a\nb\nc\nd\n", "a\nb\nd\n", "a\nb\nc\nd\n");
    assert_eq!(editing.text(), "a\nb\nd\n");
    // Backspace at the start of the line below joins it with the one above.
    editing.replace("b\nd", "bd");
    assert_eq!(
        editing.document.result_lines(0, &editing.result),
        Some(1..1)
    );
    editing.act(0, MergeAction::Undo(LOCAL));
    assert_eq!(editing.text(), "a\nc\nbd\n");
}

#[test]
fn a_side_starts_on_its_own_line_where_lines_were_joined() {
    // Local removed "c", and the line above it is a change itself.
    let mut editing = Editing::new("a\nb\nc\nd\n", "a\nlocal\nd\n", "a\nremote\nc\nd\n");
    editing.act(0, MergeAction::TakeOnly(LOCAL));
    editing.replace("local\nd", "locald");
    editing.act(0, MergeAction::Undo(LOCAL));
    assert_eq!(editing.text(), "a\nb\nc\nd\n");
}

#[test]
fn typing_at_the_end_of_a_last_line_without_newline_is_part_of_it() {
    let mut editing = Editing::new("a\nb", "a\nlocal", "a\nremote");
    let end = editing.result.len();
    editing.type_at(end..end, "!");
    assert_eq!(editing.change_text(0), "b!");
    assert!(is_edited(&editing));
}

#[test]
fn an_earlier_state_is_restored_with_its_text() {
    let mut editing = conflict();
    let (state, text) = (editing.document.state().clone(), editing.text());
    editing.act(0, MergeAction::TakeOnly(LOCAL));
    editing.replace("local", "typed");
    editing.restore(state, text);
    assert_eq!(editing.document.open_conflict_count(), 1);
    editing.act(0, MergeAction::TakeOnly(REMOTE));
    assert_eq!(editing.change_text(0), "remote\n");
}

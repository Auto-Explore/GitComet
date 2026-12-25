use super::*;

#[test]
fn an_edit_between_two_texts_leaves_what_they_share() {
    for (before, after, range, text) in [
        ("a\nb\nc\n", "a\nX\nc\n", 2..3, "X"),
        ("same\n", "same\n", 0..0, ""),
        ("a\n", "a\na\n", 2..2, "a\n"),
        // They start with the same byte.
        ("é", "è", 0..2, "è"),
    ] {
        let edit = MergeEdit::between(&Rope::from(before), after.to_string());
        let mut result = before.to_string();
        result.replace_range(edit.range.clone(), &edit.text);
        assert_eq!(result, after);
        assert_eq!(edit.range.len(), range.len(), "{before:?} {after:?}");
        assert_eq!(edit.text, text, "{before:?} {after:?}");
    }
}
use SideState::{Applied, Ignored, Open};

fn conflict() -> Editing {
    Editing::new("a\nbase\nz\n", "a\nlocal\nz\n", "a\nremote\nz\n")
}

#[test]
fn an_undecided_conflict_shows_the_base_text() {
    let editing = conflict();
    assert_eq!(editing.text(), "a\nbase\nz\n");
    assert_eq!(editing.origins(), [ChangeOrigin::Conflict]);
    assert_eq!(editing.sides(0), (Open, Open));
    assert_eq!(editing.document.open_conflict_count(), 1);
    assert_eq!(
        editing.document.result_lines(0, &editing.result),
        Some(1..2)
    );
}

#[test]
fn without_a_base_an_undecided_conflict_shows_nothing() {
    let editing = Editing::with_base(None, "a\nlocal\nz\n", "a\nremote\nz\n");
    assert_eq!(editing.text(), "a\nz\n");
    assert_eq!(editing.document.open_conflict_count(), 1);
    assert_eq!(
        editing.document.result_lines(0, &editing.result),
        Some(1..1)
    );
}

#[test]
fn both_sides_are_added_in_the_order_they_are_taken() {
    let mut editing = conflict();
    editing.act(0, MergeAction::Take(REMOTE));
    assert_eq!(editing.text(), "a\nremote\nz\n");
    assert_eq!(editing.document.open_conflict_count(), 1);

    editing.act(0, MergeAction::Take(LOCAL));
    assert_eq!(editing.text(), "a\nremote\nlocal\nz\n");
    assert_eq!(editing.document.open_conflict_count(), 0);

    editing.act(0, MergeAction::Undo(REMOTE));
    assert_eq!(editing.text(), "a\nlocal\nz\n");
    assert_eq!(editing.sides(0), (Applied, Open));
    editing.act(0, MergeAction::Take(REMOTE));
    assert_eq!(editing.text(), "a\nlocal\nremote\nz\n");
}

#[test]
fn a_conflict_is_decided_once_both_sides_are_handled() {
    let mut editing = conflict();
    editing.act(0, MergeAction::Ignore(LOCAL));
    assert_eq!(editing.text(), "a\nbase\nz\n");
    assert_eq!(editing.document.open_conflict_count(), 1);
    editing.act(0, MergeAction::Ignore(REMOTE));
    assert_eq!(editing.text(), "a\nbase\nz\n");
    assert_eq!(editing.document.open_conflict_count(), 0);

    editing.act(0, MergeAction::Undo(REMOTE));
    assert_eq!(editing.document.open_conflict_count(), 1);
    editing.act(0, MergeAction::Take(REMOTE));
    assert_eq!(editing.text(), "a\nremote\nz\n");
    assert_eq!(editing.document.open_conflict_count(), 0);
}

#[test]
fn one_step_takes_a_side_both_sides_or_the_base() {
    let mut editing = conflict();
    for (action, text, sides) in [
        (MergeAction::TakeOnly(LOCAL), "local\n", (Applied, Ignored)),
        (
            MergeAction::TakeOnly(REMOTE),
            "remote\n",
            (Ignored, Applied),
        ),
        (
            MergeAction::TakeBoth { first: REMOTE },
            "remote\nlocal\n",
            (Applied, Applied),
        ),
        (
            MergeAction::TakeBoth { first: LOCAL },
            "local\nremote\n",
            (Applied, Applied),
        ),
        (MergeAction::TakeBase, "base\n", (Ignored, Ignored)),
    ] {
        editing.act(0, action);
        assert_eq!(editing.change_text(0), text);
        assert_eq!(editing.sides(0), sides);
        assert_eq!(editing.document.open_conflict_count(), 0);
    }

    editing.act(0, MergeAction::TakeOnly(REMOTE));
    editing.act(0, MergeAction::Reopen);
    assert_eq!(editing.change_text(0), "base\n");
    assert_eq!(editing.sides(0), (Open, Open));
}

#[test]
fn an_action_that_changes_nothing_makes_no_edit() {
    let mut editing = conflict();
    let nothing = |editing: &mut Editing, action| {
        assert_eq!(editing.document.decide(0, action, &editing.result), None);
    };
    nothing(&mut editing, MergeAction::Undo(LOCAL));
    nothing(&mut editing, MergeAction::Reopen);
    editing.act(0, MergeAction::Take(LOCAL));
    nothing(&mut editing, MergeAction::Take(LOCAL));
    editing.act(0, MergeAction::TakeBase);
    nothing(&mut editing, MergeAction::TakeBase);
}

#[test]
fn a_change_of_one_side_is_applied_and_can_be_undone() {
    let mut editing = Editing::new("a\nb\nc\n", "a\nlocal\nc\n", "a\nb\nremote\n");
    assert_eq!(
        editing.origins(),
        [ChangeOrigin::Local, ChangeOrigin::Remote]
    );
    assert_eq!(editing.text(), "a\nlocal\nremote\n");
    assert_eq!(editing.document.applied_change_count(), 2);
    let rule = |editing: &Editing, index| editing.document.decision(index).unwrap().rule;
    assert_eq!(rule(&editing, 0), Some(AutosolveRule::OnlyOursChanged));
    assert_eq!(rule(&editing, 1), Some(AutosolveRule::OnlyTheirsChanged));

    editing.act(0, MergeAction::Undo(LOCAL));
    assert_eq!(editing.text(), "a\nb\nremote\n");
    assert_eq!(editing.document.applied_change_count(), 1);
    // Nobody disagrees about it, so it does not keep the file from being saved.
    assert_eq!(editing.document.open_conflict_count(), 0);
    assert!(editing.document.open_changes().eq([0]));

    editing.act(0, MergeAction::Take(LOCAL));
    assert_eq!(editing.text(), "a\nlocal\nremote\n");
    assert_eq!(rule(&editing, 0), None);
    // The other side still has the base text there.
    editing.act(0, MergeAction::TakeOnly(REMOTE));
    assert_eq!(editing.text(), "a\nb\nremote\n");
    assert_eq!(editing.sides(0), (Ignored, Ignored));
}

#[test]
fn taking_a_side_of_a_conflict_leaves_nothing_of_the_other() {
    // The planner decides the lines only one side has on its own.
    let mut editing = Editing::new(
        "a\nx\ny\nz\n",
        "a\nlocal\nz\n",
        "a\nremote 1\nremote 2\nremote 3\nz\n",
    );
    assert_eq!(editing.origins(), [ChangeOrigin::Conflict]);
    assert_eq!(editing.text(), "a\nx\ny\nz\n");
    editing.act(0, MergeAction::TakeOnly(LOCAL));
    assert_eq!(editing.text(), "a\nlocal\nz\n");
    editing.act(0, MergeAction::TakeOnly(REMOTE));
    assert_eq!(editing.text(), "a\nremote 1\nremote 2\nremote 3\nz\n");
}

#[test]
fn a_line_only_one_side_changed_is_applied_right_below_a_conflict() {
    let mut editing = Editing::new(
        "a\ndelay 1000\nretries 3\nprogress off\nz\n",
        "a\ndelay 1500\nretries 3\nprogress on\nz\n",
        "a\ndelay 2000\nretries 5\nprogress off\nz\n",
    );
    assert_eq!(
        editing.origins(),
        [
            ChangeOrigin::Conflict,
            ChangeOrigin::Remote,
            ChangeOrigin::Local
        ]
    );
    assert_eq!(editing.text(), "a\ndelay 1000\nretries 5\nprogress on\nz\n");
    editing.act(0, MergeAction::TakeOnly(LOCAL));
    editing.act(1, MergeAction::Undo(REMOTE));
    assert_eq!(editing.text(), "a\ndelay 1500\nretries 3\nprogress on\nz\n");
}

#[test]
fn a_line_removed_right_below_paired_ones_is_a_change_of_its_own() {
    let mut editing = Editing::new(
        "a\nx\ny\nw\nz\n",
        "a\nlocal x\ny\nz\n",
        "a\nremote x\nremote y\nw\nz\n",
    );
    assert_eq!(
        editing.origins(),
        [
            ChangeOrigin::Conflict,
            ChangeOrigin::Remote,
            ChangeOrigin::Local
        ]
    );
    assert_eq!(editing.text(), "a\nx\nremote y\nz\n");
    editing.act(2, MergeAction::Undo(LOCAL));
    assert_eq!(editing.text(), "a\nx\nremote y\nw\nz\n");
}

#[test]
fn what_both_sides_agree_on_is_a_change_of_its_own() {
    let mut editing = Editing::new(
        "a\nx\ny\nz\n",
        "a\nsame\nlocal\nz\n",
        "a\nsame\nremote\nz\n",
    );
    assert_eq!(
        editing.origins(),
        [ChangeOrigin::Both, ChangeOrigin::Conflict]
    );
    assert_eq!(editing.text(), "a\nsame\ny\nz\n");
    assert_eq!(editing.sides(0), (Applied, Applied));
    // Either side undoes it for both.
    editing.act(0, MergeAction::Undo(LOCAL));
    assert_eq!(editing.sides(0), (Open, Open));
    assert_eq!(editing.text(), "a\nx\ny\nz\n");
    editing.act(0, MergeAction::Take(REMOTE));
    assert_eq!(editing.text(), "a\nsame\ny\nz\n");
    assert_eq!(editing.document.open_conflict_count(), 1);
}

#[test]
fn a_line_only_remote_changed_is_not_part_of_one_both_changed_alike() {
    let mut editing = Editing::new("a\nx\ny\nz\n", "a\nsame\ny\nz\n", "a\nsame\nremote\nz\n");
    assert_eq!(
        editing.origins(),
        [ChangeOrigin::Both, ChangeOrigin::Remote]
    );
    editing.act(1, MergeAction::Undo(REMOTE));
    assert_eq!(editing.text(), "a\nsame\ny\nz\n");
}

#[test]
fn a_change_knows_what_it_did_to_the_base() {
    let editing = Editing::new(
        "a\nb\nc\nd\ne\nf\n",
        "a\nb\nnew\nc\nd\ne\nf\n",
        "a\nchanged\nc\nd\nf\n",
    );
    let kinds: Vec<_> = editing
        .document
        .changes()
        .iter()
        .map(MergeChange::kind)
        .collect();
    assert_eq!(
        kinds,
        [ChangeKind::Modified, ChangeKind::Added, ChangeKind::Removed]
    );
}

#[test]
fn several_changes_are_decided_in_one_edit() {
    let mut editing = Editing::new(
        "1\na\n2\nb\n3\nc\n4\n",
        "1\nla\n2\nlb\n3\nlc\n4\n",
        "1\nra\n2\nrb\n3\nrc\n4\n",
    );
    editing.act(1, MergeAction::TakeBoth { first: LOCAL });
    let actions = [
        (0, MergeAction::TakeOnly(REMOTE)),
        (2, MergeAction::TakeOnly(REMOTE)),
    ];
    let edit = editing
        .document
        .decide_all(actions, &editing.result)
        .unwrap();
    editing.result.replace(edit.range, &edit.text);
    editing.check();
    assert_eq!(editing.text(), "1\nra\n2\nlb\nrb\n3\nrc\n4\n");
    assert_eq!(editing.document.open_conflict_count(), 0);
}

#[test]
fn the_final_newline_follows_the_side_that_gives_the_last_line() {
    let mut editing = Editing::new("a\nb", "a\nlocal", "a\nremote\n");
    assert_eq!(editing.text(), "a\nb");
    for (action, text) in [
        (MergeAction::TakeOnly(LOCAL), "a\nlocal"),
        (MergeAction::TakeOnly(REMOTE), "a\nremote\n"),
        (MergeAction::TakeBoth { first: LOCAL }, "a\nlocal\nremote\n"),
        (MergeAction::TakeBoth { first: REMOTE }, "a\nremote\nlocal"),
        (MergeAction::TakeBase, "a\nb"),
    ] {
        editing.act(0, action);
        assert_eq!(editing.text(), text);
    }
}

#[test]
fn a_removed_last_line_takes_the_newline_above_with_it() {
    let mut editing = Editing::new("a\nb", "a", "a\nremote");
    assert_eq!(editing.text(), "a\nb");
    editing.act(0, MergeAction::TakeOnly(LOCAL));
    assert_eq!(editing.text(), "a");
    // And a text below it needs one again.
    editing.act(0, MergeAction::Take(REMOTE));
    assert_eq!(editing.text(), "a\nremote");
    editing.act(0, MergeAction::Undo(REMOTE));
    assert_eq!(editing.text(), "a");
    editing.act(0, MergeAction::Undo(LOCAL));
    assert_eq!(editing.text(), "a\nb");
}

#[test]
fn line_endings_follow_the_file() {
    let mut editing = Editing::new(
        "a\r\nbase\r\nz\r\n",
        "a\r\nlocal\r\nz\r\n",
        "a\r\nremote\nz\r\n",
    );
    editing.act(0, MergeAction::TakeBoth { first: LOCAL });
    assert_eq!(editing.text(), "a\r\nlocal\r\nremote\r\nz\r\n");
}

#[test]
fn a_written_text_is_decided_and_undone_as_a_whole() {
    let mut editing = conflict();
    let rule = AutosolveRule::SubchunkFullyMerged;
    editing.act(
        0,
        MergeAction::Write {
            text: "merged".into(),
            rule: Some(rule),
        },
    );
    assert_eq!(editing.text(), "a\nmerged\nz\n");
    let decision = editing.document.decision(0).unwrap();
    assert!(decision.edited && decision.is_resolved());
    assert_eq!(decision.rule, Some(rule));
    editing.act(0, MergeAction::Undo(LOCAL));
    assert_eq!(editing.text(), "a\nbase\nz\n");
    assert_eq!(editing.sides(0), (Open, Open));
}

#[test]
fn undecided_conflicts_are_counted_in_order() {
    let mut editing = Editing::new(
        "1\na\n2\nb\n3\nc\n4\nd\n5\n",
        "1\nla\n2\nlb\n3\nlc\n4\nld\n5\n",
        "1\nra\n2\nb\n3\nrc\n4\nrd\n5\n",
    );
    let document = |editing: &Editing| editing.document.clone();
    assert_eq!(document(&editing).conflict_count(), 3);
    assert_eq!(document(&editing).next_open_conflict(None), Some(0));
    assert_eq!(document(&editing).next_open_conflict(Some(0)), Some(2));
    assert_eq!(document(&editing).previous_open_conflict(3), Some(2));

    editing.act(2, MergeAction::TakeBase);
    let decided = document(&editing);
    assert_eq!(decided.open_conflict_count(), 2);
    assert_eq!(decided.next_open_conflict(Some(0)), Some(3));
    assert_eq!(decided.open_conflicts_before(3), 1);
    assert_eq!(decided.previous_open_conflict(3), Some(0));
    assert_eq!(decided.previous_open_conflict(0), None);
    assert_eq!(decided.next_open_conflict(Some(3)), None);
    // Decided conflicts can still be visited.
    assert_eq!(decided.next_conflict(Some(0)), Some(2));
    assert_eq!(decided.previous_conflict(2), Some(0));
    assert_eq!(decided.conflicts_before(2), 1);
    assert_eq!(decided.conflict(1), Some(2));
    assert_eq!(decided.conflict(3), None);
}

#[test]
fn changes_are_found_by_where_they_are() {
    let editing = Editing::new(
        "1\na\n2\nb\n3\nc\n4\n",
        "1\nlocal\n2\nb\n3\n4\n",
        "1\na\n2\nremote\nmore\n3\nc\n4\n",
    );
    let document = &editing.document;
    assert_eq!(editing.text(), "1\nlocal\n2\nremote\nmore\n3\n4\n");
    let at = |text: &str| {
        let start = editing.text().find(text).unwrap();
        document.changes_in_result(start..start + text.len())
    };
    assert_eq!(at("local\n"), 0..1);
    assert_eq!(at("1\n"), 0..0);
    assert_eq!(at("remote\n"), 1..2);
    assert_eq!(at("more\n"), 1..2);
    assert_eq!(at("local\n2\nremote\n"), 0..2);
    // A removed line is found by the lines beside it.
    assert_eq!(at("3\n"), 2..3);
    assert_eq!(at("4\n"), 2..3);
    assert_eq!(document.changes_in_result(0..editing.result.len()), 0..3);

    let lines = |input, lines: Range<usize>| document.changes_in_lines(input, &lines);
    assert_eq!(lines(MergeInput::Local, 0..1), 0..0);
    assert_eq!(lines(MergeInput::Local, 1..2), 0..1);
    assert_eq!(lines(MergeInput::Remote, 4..5), 1..2);
    assert_eq!(lines(MergeInput::Local, 4..5), 2..3);
    assert_eq!(lines(MergeInput::Local, 0..6), 0..3);
}

use super::*;
use SideState::{Applied, Ignored, Open};
use gitcomet_core::merge::ManualAlignmentList;

const BASE: &str = "top\n1\nbase 1\n2\n3\nbase 2\n4\n5\nbase 3\n6\nbottom\n";
const OURS: &str = "top\n1\nlocal 1\n2\n3\nlocal 2\n4\n5\nlocal 3\n6\nbottom\n";
const THEIRS: &str = "top\n1\nremote 1\n2\n3\nremote 2\n4\n5\nbase 3\n6\nnew\nbottom\n";

fn fresh() -> Editing {
    Editing::new(BASE, OURS, THEIRS)
}

fn states(editing: &Editing) -> Vec<(SideState, SideState)> {
    (0..editing.document.changes().len())
        .map(|index| editing.sides(index))
        .collect()
}

/// The text of every change.
fn texts(editing: &Editing) -> Vec<String> {
    (0..editing.document.changes().len())
        .map(|index| editing.change_text(index))
        .collect()
}

fn decisions(editing: &Editing) -> Vec<ChangeDecision> {
    (0..editing.document.changes().len())
        .filter_map(|index| editing.document.decision(index))
        .collect()
}

/// A marked conflict that says what the base has.
fn marked(ours: &str, base: &str, theirs: &str) -> String {
    format!("<<<<<<< ours\n{ours}||||||| base\n{base}=======\n{theirs}>>>>>>> theirs\n")
}

#[test]
fn a_file_as_git_wrote_it_opens_undecided() {
    let options = MergeOptions::default();
    let plan = build_merge_plan_with_optional_base(Some(BASE), OURS, THEIRS, &options);
    for style in [
        ConflictStyle::Merge,
        ConflictStyle::Diff3,
        ConflictStyle::Zdiff3,
    ] {
        let options = MergeOptions {
            style,
            ..options.clone()
        };
        let written = render_merge_plan(&plan, &options).output;
        assert!(written.contains("<<<<<<<"));
        let adopted = fresh().adopt(&written);
        assert_eq!(adopted.text(), fresh().text(), "{style:?}");
        assert_eq!(states(&adopted), states(&fresh()));
    }
}

#[test]
fn a_file_saved_early_keeps_its_decisions() {
    let mut editing = fresh();
    editing.act(0, MergeAction::TakeBoth { first: REMOTE });
    editing.act(2, MergeAction::TakeBase);
    let saved = editing.with_markers();
    assert_eq!(
        saved,
        "top\n1\nremote 1\nlocal 1\n2\n3\n<<<<<<< ours\nlocal 2\n||||||| base\nbase 2\n=======\n\
         remote 2\n>>>>>>> theirs\n4\n5\nbase 3\n6\nnew\nbottom\n"
    );
    let adopted = fresh().adopt(&saved);
    assert_eq!(adopted.text(), editing.text());
    assert_eq!(states(&adopted), states(&editing));
    assert_eq!(adopted.document.open_conflict(0), Some(1));
}

#[test]
fn a_side_taken_in_another_tool_is_recognized() {
    let adopted = fresh().adopt(OURS);
    assert_eq!(adopted.text(), OURS);
    assert_eq!(
        states(&adopted),
        [
            (Applied, Ignored),
            (Applied, Ignored),
            (Applied, Ignored),
            // The line only the remote side added is not there.
            (Ignored, Ignored),
        ]
    );
    let adopted = fresh().adopt(THEIRS);
    assert_eq!(adopted.text(), THEIRS);
    assert_eq!(
        states(&adopted),
        [
            (Ignored, Applied),
            (Ignored, Applied),
            (Ignored, Ignored),
            (Ignored, Applied),
        ]
    );
}

#[test]
fn a_text_typed_in_another_tool_is_kept() {
    let markers = fresh().with_markers();
    let first = markers.find("<<<<<<<").unwrap()..markers.find("2\n3").unwrap();
    let typed = markers
        .replacen(&markers[first], "typed 1\ntyped 2\n", 1)
        .replacen("top\n", "a new top\n", 1);
    let adopted = fresh().adopt(&typed);
    assert_eq!(adopted.change_text(0), "typed 1\ntyped 2\n");
    assert!(adopted.document.decision(0).unwrap().edited);
    assert_eq!(adopted.sides(1), (Open, Open));
    assert_eq!(
        adopted.text(),
        "a new top\n1\ntyped 1\ntyped 2\n2\n3\nbase 2\n4\n5\nlocal 3\n6\nnew\nbottom\n"
    );
}

#[test]
fn a_text_typed_between_markers_is_not_lost() {
    let markers = fresh().with_markers();
    // In place of a line, and beside one of either side.
    for (line, typed) in [
        ("remote 1\n", "remote 1, fixed\n"),
        ("local 1\n", "typed\nlocal 1\n"),
        ("remote 1\n", "typed\nremote 1\n"),
    ] {
        let file = markers.replacen(line, typed, 1);
        let adopted = fresh().adopt(&file);
        assert!(adopted.change_text(0).starts_with("<<<<<<< ours\n"));
        assert!(adopted.change_text(0).contains(typed));
        assert!(adopted.document.decision(0).unwrap().edited);
        assert_eq!(adopted.sides(1), (Open, Open));
        assert_eq!(adopted.with_markers(), file);
    }
}

#[test]
fn a_new_line_beside_a_change_is_not_part_of_it() {
    let mut editing = fresh();
    editing.act(0, MergeAction::TakeOnly(LOCAL));
    editing.act(1, MergeAction::TakeOnly(LOCAL));
    editing.replace("local 1\n", "above\nlocal 1\nbelow\n");
    let adopted = fresh().adopt(&editing.text());
    assert_eq!(adopted.text(), editing.text());
    assert_eq!(adopted.change_text(0), "local 1\n");
    assert_eq!(adopted.sides(0), (Applied, Ignored));
}

#[test]
fn a_new_line_beside_a_line_that_repeats_is_not_part_of_a_change() {
    let fresh = Editing::new("b\na\n", "a\n", "a\na\n");
    let adopted = fresh.adopt("a\ntyped\na\n");
    assert_eq!(adopted.document.changes(), fresh.document.changes());
    assert_eq!(adopted.sides(0), (Ignored, Applied));
    assert_eq!(adopted.change_text(0), "a\n");
}

#[test]
fn lines_put_together_from_both_sides_are_one_text() {
    let fresh = Editing::new("top\nb\nend\n", "top\nl\nb\nend\n", "top\nr\nend\n");
    let adopted = fresh.adopt("top\nl\nr\nend\n");
    assert_eq!(adopted.document.changes(), fresh.document.changes());
    assert_eq!(adopted.change_text(0), "l\nr\n");
    assert!(adopted.document.decision(0).unwrap().edited);
}

#[test]
fn a_conflict_at_the_end_of_a_file_without_newline_opens_undecided() {
    let fresh = Editing::new("a\nb", "a\nlocal", "a\nremote");
    let adopted = fresh.adopt("a\n<<<<<<< ours\nlocal\n=======\nremote\n>>>>>>> theirs\n");
    assert_eq!(adopted.text(), "a\nb");
    assert_eq!(adopted.document.open_conflict_count(), 1);
    let adopted = fresh.adopt("a\nremote");
    assert_eq!(adopted.sides(0), (Ignored, Applied));
}

/// Two conflicts with one line between them, which another tool may mark as a
/// single one.
fn close_together() -> Editing {
    Editing::new(
        "top\nb1\nsame\nb2\nend\n",
        "top\nl1\nsame\nl2\nend\n",
        "top\nr1\nsame\nr2\nend\n",
    )
}

const MARKED_AS_ONE: &str = "top\n<<<<<<< ours\nl1\nsame\nl2\n=======\nr1\nsame\nr2\n\
                             >>>>>>> theirs\nend\n";

#[test]
fn conflicts_that_another_tool_marked_as_one_open_undecided() {
    let fresh = close_together();
    assert_eq!(fresh.origins(), [ChangeOrigin::Conflict; 2]);
    let adopted = fresh.adopt(MARKED_AS_ONE);
    assert_eq!(adopted.text(), fresh.text());
    assert_eq!(states(&adopted), [(Open, Open); 2]);

    // The same when something else in the file was typed already.
    let typed = MARKED_AS_ONE.replacen("top\n", "typed\n", 1);
    let adopted = fresh.adopt(&typed);
    assert_eq!(adopted.text(), "typed\nb1\nsame\nb2\nend\n");
    assert_eq!(states(&adopted), [(Open, Open); 2]);
}

#[test]
fn lines_marked_together_with_a_conflict_are_applied() {
    let fresh = Editing::new(
        "top\ndelay 1000\nretries 3\nprogress off\nend\n",
        "top\ndelay 1500\nretries 3\nprogress on\nend\n",
        "top\ndelay 2000\nretries 5\nprogress off\nend\n",
    );
    // Git takes neighbouring lines for one conflict.
    let written = "top\n<<<<<<< ours\ndelay 1500\nretries 3\nprogress on\n=======\n\
                   delay 2000\nretries 5\nprogress off\n>>>>>>> theirs\nend\n";
    let adopted = fresh.adopt(written);
    assert_eq!(adopted.text(), fresh.text());
    assert_eq!(states(&adopted), states(&fresh));
    assert_eq!(adopted.sides(0), (Open, Open));

    let saved = adopted.with_markers();
    assert_eq!(
        saved,
        "top\n<<<<<<< ours\ndelay 1500\n||||||| base\ndelay 1000\n=======\ndelay 2000\n\
         >>>>>>> theirs\nretries 5\nprogress on\nend\n"
    );
    assert_eq!(states(&fresh.adopt(&saved)), states(&fresh));
}

#[test]
fn a_text_typed_into_conflicts_marked_as_one_is_kept_once() {
    let typed = MARKED_AS_ONE.replacen("l2\n", "l2 typed\n", 1);
    let adopted = close_together().adopt(&typed);
    assert_eq!(adopted.text(), typed);
    assert_eq!(adopted.document.open_conflict_count(), 0);
}

/// What Git writes for the merge below. It takes neighbouring lines for one
/// conflict, and moves what both sides have in common out of it.
const WRITTEN: &str = "\
top
<<<<<<< ours
port 1
debug on
||||||| base
port 0
debug off
=======
port 2
debug off
>>>>>>> theirs
name
a
b
local
c
remote
d
<<<<<<< ours
l
||||||| base
x
=======
r
>>>>>>> theirs
last
";

fn as_written() -> Editing {
    Editing::new(
        "top\nport 0\ndebug off\na\nb\nc\nd\nx\nlast\n",
        "top\nport 1\ndebug on\nname\na\nb\nlocal\nc\nd\nl\nlast\n",
        "top\nport 2\ndebug off\nname\na\nb\nc\nremote\nd\nr\nlast\n",
    )
}

#[test]
fn a_line_typed_outside_of_the_marks_changes_nothing_else() {
    let fresh = as_written();
    let count = fresh.document.changes().len();
    assert_eq!(count, 5);
    for place in places_outside_of_marks(WRITTEN) {
        let mut file = WRITTEN.to_string();
        file.insert_str(place, "typed\n");
        let adopted = fresh.adopt(&file);
        assert_eq!(texts(&adopted), texts(&fresh), "{place}");
        assert_eq!(states(&adopted), states(&fresh), "{place}");
        let as_marked = Editing::from_markers(&file).document;
        for side in MergeSide::ALL {
            // The line is where it was in the file, whatever the changes say.
            let conflicts = adopted.document.open_conflicts().map(|(index, _)| index);
            let decided = adopted.text_for(side, conflicts);
            assert_eq!(decided, **as_marked.inputs().side(side).text(), "{place}");
            let decided = adopted.text_for(side, 0..count);
            let own = fresh.document.inputs().side(side).text();
            assert_eq!(decided.replacen("typed\n", "", 1), **own, "{place}");
            assert_eq!(decided.len(), own.len() + "typed\n".len());
        }
    }
}

#[test]
fn a_conflict_decided_in_another_tool_leaves_the_others_open() {
    let fresh = as_written();
    let conflicts = [
        (
            0,
            marked(
                "port 1\ndebug on\n",
                "port 0\ndebug off\n",
                "port 2\ndebug off\n",
            ),
        ),
        (4, marked("l\n", "x\n", "r\n")),
    ];
    for (index, mark) in conflicts {
        assert!(WRITTEN.contains(&mark));
        for action in [
            MergeAction::TakeOnly(LOCAL),
            MergeAction::TakeOnly(REMOTE),
            MergeAction::TakeBoth { first: LOCAL },
            MergeAction::TakeBoth { first: REMOTE },
            MergeAction::TakeBase,
        ] {
            let mut decided = fresh.restart();
            decided.act(index, action);
            let text = decided.change_text(index);
            let adopted = fresh.adopt(&WRITTEN.replacen(&mark, &text, 1));
            assert_eq!(texts(&adopted), texts(&decided));
            assert_eq!(decisions(&adopted), decisions(&decided));
        }
        let adopted = fresh.adopt(&WRITTEN.replacen(&mark, "typed\n", 1));
        assert_eq!(adopted.change_text(index), "typed\n");
        assert!(adopted.document.decision(index).unwrap().edited);
        assert_eq!(adopted.document.open_conflict_count(), 1);
    }
}

#[test]
fn a_side_without_lines_can_be_taken_or_typed_over() {
    let fresh = Editing::new("top\nb\nend\n", "top\nend\n", "top\nr\nend\n");
    let adopted = fresh.adopt("top\nend\n");
    assert_eq!(adopted.sides(0), (Applied, Ignored));
    assert!(!adopted.document.decision(0).unwrap().edited);
    let adopted = fresh.adopt("top\ntyped\nend\n");
    assert_eq!(adopted.change_text(0), "typed\n");
    assert!(adopted.document.decision(0).unwrap().edited);

    // Where nobody has to decide, it is a new line.
    let fresh = Editing::new("top\nb\nend\n", "top\nend\n", "top\nend\n");
    let adopted = fresh.adopt("top\ntyped\nend\n");
    assert_eq!(adopted.change_text(0), "");
    assert_eq!(decisions(&adopted), decisions(&fresh));
}

#[test]
fn conflicts_that_say_the_same_are_told_apart() {
    let fresh = Editing::new(
        "a\nx\nb\nx\nc\nx\nd\n",
        "a\nl\nb\nl\nc\nl\nd\n",
        "a\nr\nb\nr\nc\nr\nd\n",
    );
    // Every one can be open, or decided for a side.
    let ways = [
        (marked("l\n", "x\n", "r\n"), (Open, Open)),
        ("l\n".to_string(), (Applied, Ignored)),
        ("r\n".to_string(), (Ignored, Applied)),
    ];
    for first in &ways {
        for second in &ways {
            for third in &ways {
                let file = format!("a\n{}b\n{}c\n{}d\n", first.0, second.0, third.0);
                let adopted = fresh.adopt(&file);
                assert_eq!(states(&adopted), [first.1, second.1, third.1]);
                assert_eq!(adopted.with_markers(), file);
            }
        }
    }
}

/// The conflicts of this merge and those of the file can be about other lines.
#[test]
fn conflicts_are_as_marked_where_something_else_was_edited() {
    let mark = marked("l\n", "b\n", "r\n");
    let fresh = Editing::new("top\nb\nend\n", "top\nnew\nl\nend\n", "top\nr\nend\n");
    assert_eq!(fresh.origins(), [ChangeOrigin::Conflict]);
    let untouched = fresh.adopt(&format!("top\nnew\n{mark}end\n"));
    assert_eq!(untouched.document.changes(), fresh.document.changes());
    assert_eq!(states(&untouched), [(Open, Open)]);

    let file = format!("top\nnew and edited\n{mark}end\n");
    let adopted = fresh.adopt(&file);
    assert_eq!(
        adopted.origins(),
        [ChangeOrigin::Local, ChangeOrigin::Conflict]
    );
    assert_eq!(states(&adopted), [(Ignored, Ignored), (Open, Open)]);
    assert_eq!(adopted.text(), "top\nnew and edited\nb\nend\n");
    assert_eq!(adopted.with_markers(), file);
    // What the comparison found is still known, and what it was told.
    assert_eq!(adopted.document.compared(), fresh.document.changes());
    let alignment = fresh.document.alignment_of(&[Some(1..2), Some(1..2), None]);
    let mut alignments = ManualAlignmentList::new();
    assert!(alignments.insert(alignment));
    let (aligned, text) = fresh.document.compared_with(alignments.clone()).unwrap();
    let (adopted, ..) = aligned.adopt(&text, &file);
    assert_eq!(adopted.compared(), aligned.changes());
    assert_eq!(*adopted.alignments(), alignments);
}

#[test]
fn a_line_typed_among_those_of_a_conflict_is_not_lost() {
    let fresh = Editing::new("c\n", "b\nc\n", "r\n");
    assert_eq!(fresh.origins(), [ChangeOrigin::Conflict]);
    let file = format!("{}typed\nc\n", marked("b\n", "", "r\n"));
    let adopted = fresh.adopt(&file);
    assert_eq!(adopted.text(), "typed\nc\n");
    assert_eq!(adopted.with_markers(), file);
}

#[test]
fn a_line_deleted_beside_a_conflict_stays_deleted() {
    let fresh = Editing::new(
        "d\nb\nb\nb\nb\na\n",
        " d\nb\nb\n b\nb\na\n",
        "d\nb\n b\n b\nb\na\n",
    );
    let mark = marked("b\n b\n", "b\nb\n", " b\n b\n");
    let adopted = fresh.adopt(&format!(" d\ntyped\n{mark}b\n"));
    assert_eq!(adopted.text(), " d\ntyped\nb\nb\nb\n");
    assert_eq!(adopted.document.open_conflict_count(), 1);
}

/// It can be there more than once.
#[test]
fn the_base_of_a_marked_conflict_is_found() {
    let fresh = Editing::new("a\na\n", "a\n a\n", "b\n");
    assert_eq!(fresh.origins(), [ChangeOrigin::Conflict]);
    let without_base = "<<<<<<< ours\n a\n=======\n>>>>>>> theirs\n";
    for mark in [marked(" a\n", "a\n", ""), without_base.to_string()] {
        let adopted = fresh.adopt(&format!("b\n{mark}"));
        assert_eq!(adopted.text(), "b\na\n");
        assert_eq!(states(&adopted), [(Ignored, Applied), (Open, Open)]);
        assert_eq!(adopted.document.change(1).unwrap().base, 1..2);
    }
    // The file says it where the lines beside do not.
    let fresh = Editing::new("a\nb\n", " b\n", "r\n");
    let adopted = fresh.adopt(&format!("a\n{}", marked(" b\n", "b\n", "")));
    assert_eq!(adopted.text(), "a\nb\n");
    assert_eq!(states(&adopted), [(Ignored, Ignored), (Open, Open)]);
}

/// Even when only one side changed something there.
#[test]
fn what_is_marked_beside_something_edited_is_undecided() {
    let fresh = Editing::new("top\nb\nend\n", "top\nnew\nl\nend\n", "top\nb\nend\n");
    assert_eq!(fresh.origins(), [ChangeOrigin::Local]);
    let file = format!("top\nnew and edited\n{}end\n", marked("l\n", "b\n", "b\n"));
    let adopted = fresh.adopt(&file);
    assert_eq!(states(&adopted), [(Ignored, Ignored), (Open, Open)]);
    assert_eq!(adopted.with_markers(), file);
    assert!(!adopted.document.change(1).unwrap().whitespace_only);

    // It is known when that is only whitespace.
    let fresh = Editing::new("top\nb\nend\n", "top\nnew\n b\nend\n", "top\nb \nend\n");
    let file = format!(
        "top\nnew and edited\n{}end\n",
        marked(" b\n", "b\n", "b \n")
    );
    let adopted = fresh.adopt(&file);
    assert_eq!(states(&adopted), [(Ignored, Ignored), (Open, Open)]);
    assert!(adopted.document.change(1).unwrap().whitespace_only);
}

/// A side can have lines there that the other one replaced.
#[test]
fn a_file_without_lines_that_this_merge_replaces_is_as_written() {
    let fresh = Editing::new("d\na\na\n", "b\nd\nZ\n", "a\nY\nd\na\n");
    assert_eq!(fresh.document.open_conflict_count(), 0);
    let adopted = fresh.adopt(&format!("b\nd\nZ\n{}", marked("", "a\n", "Y\nd\na\n")));
    assert_eq!(adopted.text(), fresh.text());
    assert_eq!(decisions(&adopted), decisions(&fresh));
}

#[test]
fn what_is_between_marked_conflicts_stays_apart() {
    let fresh = Editing::new(
        "1\n2\n3\n4\n5\n6\n7\nend\n",
        "l1\n2\nl3\n4\n5\n6\nl7\nend\n",
        "r1\n2\n3\n4\nr5\n6\nr7\nend\n",
    );
    let first = marked("l1\n", "1\n", "r1\n");
    let last = marked("l7\n", "7\n", "r7\n");
    // Somebody deleted the lines beside the conflicts.
    for between in ["l3\n4\nr5\n", "l3\nr5\n"] {
        let file = format!("{first}{between}{last}end\n");
        let adopted = fresh.adopt(&file);
        assert_eq!(adopted.document.changes(), fresh.document.changes());
        assert_eq!(states(&adopted), states(&fresh));
        assert_eq!(texts(&adopted), ["1\n", "l3\n", "r5\n", "7\n"]);
        assert_eq!(adopted.with_markers(), file);
    }
    // Or typed something into one.
    let file = format!("{first}2\nl3\n4\nr5\n6\n{last}end\n").replacen("l1", "typed", 1);
    let adopted = fresh.adopt(&file);
    assert_eq!(adopted.text(), file.replacen(&last, "7\n", 1));
    assert_eq!(states(&adopted)[1..], states(&fresh)[1..]);
}

#[test]
fn a_mark_that_says_nothing_of_the_sides_is_no_conflict() {
    let fresh = Editing::new("top\nx\nend\n", "top\nz\nend\n", "top\nz\nend\n");
    assert_eq!(fresh.origins(), [ChangeOrigin::Both]);
    // Git moves the line out of the conflict, and leaves this.
    let file = format!("top\nz\n{}end\n", marked("", "x\n", ""));
    let adopted = fresh.adopt(&file);
    assert_eq!(adopted.text(), fresh.text());
    assert_eq!(states(&adopted), [(Applied, Applied)]);
    let adopted = fresh.adopt(&file.replacen("top\n", "top\ntyped\n", 1));
    assert_eq!(adopted.text(), "top\ntyped\nz\nend\n");
    assert_eq!(states(&adopted), [(Applied, Applied)]);
    let adopted = fresh.adopt(&file.replacen("z\n", "z and more\n", 1));
    assert_eq!(adopted.text(), "top\nz and more\nend\n");
    assert_eq!(adopted.document.open_conflict_count(), 0);
}

#[test]
fn a_line_that_both_sides_removed_can_be_back() {
    let fresh = Editing::new("a\nold\nb\nx\nc\n", "a\nb\nl\nc\n", "a\nb\nr\nc\n");
    assert_eq!(states(&fresh), [(Applied, Applied), (Open, Open)]);
    let file = format!("a\nold\nb\n{}c\n", marked("l\n", "x\n", "r\n"));
    let adopted = fresh.adopt(&file);
    assert_eq!(states(&adopted), [(Ignored, Ignored), (Open, Open)]);
    assert_eq!(adopted.with_markers(), file);
}

/// Such as a file that tells how Git marks conflicts.
#[test]
fn markers_that_a_side_has_are_text() {
    let lines = "<<<<<<< ours\na\n=======\nb\n>>>>>>> theirs\n";
    // Away from a conflict, and right beside one.
    for between in ["middle\n", ""] {
        let merge = |x: &str| format!("top\n{lines}{between}{x}end\n");
        let fresh = Editing::new(&merge("x\n"), &merge("l\n"), &merge("r\n"));
        let mark = marked("l\n", "x\n", "r\n");
        let adopted = fresh.adopt(&merge(&mark));
        assert_eq!(adopted.text(), fresh.text());
        assert_eq!(adopted.document.changes(), fresh.document.changes());
        assert_eq!(states(&adopted), [(Open, Open)]);
        // It stays text when somebody edits it, also what is beside the markers.
        for (line, typed) in [("a\n", "typed\n"), (" theirs\n", " typed\n")] {
            let file = merge(&mark).replacen(line, typed, 1);
            let adopted = fresh.adopt(&file);
            assert_eq!(adopted.text(), fresh.text().replacen(line, typed, 1));
            assert_eq!(adopted.document.open_conflict_count(), 1);
            assert_eq!(adopted.with_markers(), file);
        }
    }
}

/// The sides can have changes there like anywhere else.
#[test]
fn changes_between_markers_that_are_text_are_applied() {
    let text = |a: &str, b: &str| format!("<<<<<<< ours\n{a}=======\n{b}>>>>>>> theirs\nend\n");
    let fresh = Editing::new(
        &text("a\n", "b\n"),
        &text("a\n", "b\n"),
        &text("a\n", "r\n"),
    );
    let adopted = fresh.adopt(&text("a\n", "r\n"));
    assert_eq!(adopted.text(), fresh.text());
    assert_eq!(decisions(&adopted), decisions(&fresh));

    let fresh = Editing::new(
        &text("a\n", "b\n"),
        &text("l\n", "b\n"),
        &text("a\n", "r\n"),
    );
    let adopted = fresh.adopt(&text("l\n", "r\n"));
    assert_eq!(adopted.text(), fresh.text());
    assert_eq!(adopted.document.open_conflict_count(), 0);

    // A line that only ends like a marker opens nothing.
    let text = |x: &str| format!("a <<<<<<< ours\nl\n=======\nr\n>>>>>>> theirs\nb\n{x}end\n");
    let fresh = Editing::new(&text("x\n"), &text("l\n"), &text("r\n"));
    let file = text("<<<<<<< ours\nl\n=======\nr\n>>>>>>> theirs\n");
    let adopted = fresh.adopt(&file);
    assert_eq!(adopted.text(), fresh.text());
    assert_eq!(states(&adopted), [(Open, Open)]);
}

#[test]
fn a_file_that_has_nothing_of_the_merge_is_kept() {
    for text in ["", "something\nelse\n", "something else"] {
        let adopted = as_written().adopt(text);
        assert_eq!(adopted.text(), text);
        assert_eq!(adopted.document.open_conflict_count(), 0);
        assert_eq!(adopted.with_markers(), text);
    }
}

#[test]
fn an_empty_line_at_the_end_is_not_lost() {
    let fresh = Editing::new("a\n\nb\n", "a\n\nl", "a\n\nr\nb");
    assert_eq!(fresh.text(), "a\n\nb");
    let adopted = fresh.adopt(&format!("a\n\n{}", marked("l\n", "", "r\n")));
    assert_eq!(adopted.text(), "a\n\n");
    assert_eq!(adopted.text_for(LOCAL, [0]), "a\n\nl");
}

/// A merge with more than one common ancestor merges those first. What is in
/// conflict there is in the base as Git marks it, with longer markers.
#[test]
fn a_conflict_that_the_base_has_is_no_conflict_of_the_merge() {
    let within = "<<<<<<<<< Temporary merge branch 1\ny says\n||||||||| 0669142\nbase\n\
                  =========\nx says\n>>>>>>>>> Temporary merge branch 2\n";
    let base = format!("top\none\n{within}two\nbottom\n");
    let fresh = Editing::new(
        &base,
        "top\none\nmerged in m1\ntwo\nbottom\n",
        "top\none\nmerged in m2\ntwo\nbottom\n",
    );
    let file = format!(
        "top\none\n{}two\nbottom\n",
        marked("merged in m1\n", within, "merged in m2\n")
    );
    let adopted = fresh.adopt(&file);
    assert_eq!(states(&adopted), [(Open, Open)]);
    assert_eq!(adopted.text(), base);
}

/// Two files that got the same name are merged one by one first. Git leaves the
/// conflicts of that in the sides, with longer markers, and there is no base.
#[test]
fn conflicts_that_the_sides_have_are_no_conflicts_of_the_merge() {
    let side = |name: &str| {
        format!(
            "same\n<<<<<<<< HEAD:c.txt\nl {name}\n||||||||| 1f2e3d4:{name}.txt\nbase\n\
             ========\nr {name}\n>>>>>>>> branch:c.txt\n"
        )
    };
    let (local, remote) = (side("a"), side("b"));
    let fresh = Editing::with_base(None, &local, &remote);
    let count = fresh.document.open_conflict_count();
    assert!(count > 0);
    let [own_local, own_remote] = [&local, &remote].map(|text| text.replacen("same\n", "", 1));
    let file = format!("same\n<<<<<<< HEAD\n{own_local}=======\n{own_remote}>>>>>>> branch\n");
    let adopted = fresh.adopt(&file);
    assert_eq!(adopted.document.open_conflict_count(), count);
    assert_eq!(adopted.text(), fresh.text());
    for (side, text) in [(LOCAL, &local), (REMOTE, &remote)] {
        let conflicts = adopted.document.open_conflicts().map(|(index, _)| index);
        assert_eq!(adopted.text_for(side, conflicts), *text);
    }
}

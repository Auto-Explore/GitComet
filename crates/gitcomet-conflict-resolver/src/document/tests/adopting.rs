use super::*;
use SideState::{Applied, Ignored, Open};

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
    let markers = fresh()
        .with_markers()
        .replacen("remote 1", "remote 1, fixed", 1);
    let adopted = fresh().adopt(&markers);
    assert!(adopted.text().contains("remote 1, fixed"));
    assert!(adopted.change_text(0).starts_with("<<<<<<< ours\n"));
    assert!(adopted.document.decision(0).unwrap().edited);
    assert_eq!(adopted.sides(1), (Open, Open));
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

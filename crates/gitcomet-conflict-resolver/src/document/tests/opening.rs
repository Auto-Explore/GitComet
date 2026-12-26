//! Documents made from what the loader has: the file with its markers first,
//! the planned session once the stages are read.

use super::*;
use SideState::{Applied, Ignored, Open};
use gitcomet_core::conflict_session::{ConflictPayload, ConflictSession};
use gitcomet_core::domain::FileConflictKind;

const MARKED: &str = "top\n<<<<<<< ours\nlocal 1\nlocal 2\n||||||| base\nbase\n=======\n\
                      remote\n>>>>>>> theirs\nmiddle\n<<<<<<< ours\n||||||| base\nold\n\
                      =======\nnew\n>>>>>>> theirs\n";

fn session(base: &str, local: &str, remote: &str) -> ConflictSession {
    let payload = |text: &str| ConflictPayload::Text(text.into());
    ConflictSession::from_stage_inputs(
        "file.txt".into(),
        FileConflictKind::BothModified,
        payload(base),
        payload(local),
        payload(remote),
    )
}

#[test]
fn markers_say_what_the_inputs_are_until_those_are_loaded() {
    let editing = Editing::from(MergeDocument::from_markers(MARKED));
    assert_eq!(editing.text(), "top\nbase\nmiddle\nold\n");
    assert_eq!(editing.origins(), [ChangeOrigin::Conflict; 2]);
    assert_eq!(editing.document.open_conflict_count(), 2);
    let inputs = editing.document.inputs();
    let text = |input| inputs.text(input).unwrap().text().to_string();
    assert_eq!(text(MergeInput::Base), "top\nbase\nmiddle\nold\n");
    assert_eq!(text(MergeInput::Local), "top\nlocal 1\nlocal 2\nmiddle\n");
    assert_eq!(text(MergeInput::Remote), "top\nremote\nmiddle\nnew\n");
    assert_eq!(editing.with_markers(), MARKED);
}

#[test]
fn a_conflict_marked_without_its_base_shows_no_text() {
    let marked = "top\r\n<<<<<<< ours\r\nlocal\r\n=======\r\nremote\r\n>>>>>>> theirs\r\n";
    let mut editing = Editing::from(MergeDocument::from_markers(marked));
    assert!(editing.document.inputs().text(MergeInput::Base).is_none());
    assert_eq!(editing.text(), "top\r\n");
    assert_eq!(editing.with_markers(), marked);
    editing.act(0, MergeAction::Take(REMOTE));
    assert_eq!(editing.text(), "top\r\nremote\r\n");
}

#[test]
fn a_text_without_markers_has_no_changes() {
    for text in ["", "\n", "a", "a\nb\n"] {
        let editing = Editing::from(MergeDocument::from_markers(text));
        assert_eq!(editing.text(), text);
        assert!(editing.document.changes().is_empty());
    }
}

#[test]
fn a_change_can_be_only_about_whitespace_or_case() {
    let editing = Editing::new(
        "one  two\n1\nThree\n2\n3\nfour\n4\nFive\n5\nsix\n",
        "one two\n1\nthree\n2\n\n3\n Four\n4\nFive\n5\n  SIX\n",
        "one  two\n1\nThree\n2\n3\nfour\n4\nfive\n5\nsix 6\n",
    );
    let changed = |whitespace, case| {
        let ignored = IgnoredDifferences { whitespace, case };
        let changes = 0..editing.document.changes().len();
        changes
            .filter(|&index| editing.document.changes_only(index, ignored))
            .collect::<Vec<_>>()
    };
    assert_eq!(editing.origins().len(), 6);
    assert!(changed(false, false).is_empty());
    // A space that is gone, and a new line without text.
    assert_eq!(changed(true, false), [0, 2]);
    // One side changed "Three" and the other one "Five".
    assert_eq!(changed(false, true), [1, 4]);
    // Remote says something else in the last line.
    assert_eq!(changed(true, true), [0, 1, 2, 3, 4]);
}

#[test]
fn a_session_opens_with_the_base_text_in_its_conflicts() {
    let session = session(
        "a\nx y\nc\nd\ne\n",
        "a\nx  y\nc\nd\ne\n",
        "a\n x y\nc\nd\nz\n",
    );
    let (document, text, _) = MergeDocument::from_session(&session, None).unwrap();
    assert_eq!(text, "a\nx y\nc\nd\nz\n");
    assert_eq!(document.open_conflict_count(), 1);
    assert!(document.change(0).unwrap().whitespace_only);
}

#[test]
fn a_session_opens_with_the_text_its_file_has() {
    let session = session(
        "a\nb\nc\nd\ne\n",
        "a\nlocal\nc\nd\ne\n",
        "a\nremote\nc\nd\nz\n",
    );
    let open =
        |text: &str| Editing::from(MergeDocument::from_session(&session, Some(text)).unwrap());

    let solved = open("a\nlocal\nc\nadded\nd\nz\n");
    assert_eq!(solved.text(), "a\nlocal\nc\nadded\nd\nz\n");
    assert_eq!(solved.sides(0), (Applied, Ignored));

    // The stages have LF, and Git checks the file out with CRLF.
    let marked =
        "a\r\n<<<<<<< ours\r\nlocal\r\n=======\r\nremote\r\n>>>>>>> theirs\r\nc\r\nd\r\nz\r\n";
    let mut marked = open(marked);
    assert_eq!(marked.text(), "a\r\nb\r\nc\r\nd\r\nz\r\n");
    assert_eq!(marked.sides(0), (Open, Open));
    marked.act(0, MergeAction::TakeOnly(REMOTE));
    assert_eq!(marked.text(), "a\r\nremote\r\nc\r\nd\r\nz\r\n");
}

#[test]
fn a_merge_that_starts_anew_has_the_line_endings_of_its_file() {
    let mut own = session("a\nb\nc\n", "a\nlocal\nc\n", "a\nremote\nc\n");
    let text = |session: &ConflictSession| MergeDocument::from_session(session, None).unwrap().1;
    assert_eq!(text(&own), "a\nb\nc\n");
    own.current = Some(ConflictPayload::Text("a\r\nlocal\r\nc\r\n".into()));
    assert_eq!(text(&own), "a\r\nb\r\nc\r\n");

    // Without one, or with an empty one, the local side tells.
    for (local, others, ending) in [("\n", "\r\n", "\n"), ("\r\n", "\n", "\r\n")] {
        let side = |line: &str, ending: &str| format!("a{ending}{line}{ending}c{ending}");
        let mut own = session(
            &side("b", others),
            &side("local", local),
            &side("remote", others),
        );
        assert_eq!(text(&own), side("b", ending));
        own.current = Some(ConflictPayload::Text("".into()));
        assert_eq!(text(&own), side("b", ending));
    }
}

#[test]
fn a_session_without_a_plan_has_no_document() {
    let session = ConflictSession::from_stage_inputs_with_current(
        "file.txt".into(),
        FileConflictKind::BothModified,
        ConflictPayload::Absent,
        ConflictPayload::Absent,
        ConflictPayload::Absent,
        Some(ConflictPayload::Text(MARKED.into())),
    );
    assert!(MergeDocument::from_session(&session, Some(MARKED)).is_none());
}

#[test]
fn a_merge_starts_over_with_the_line_endings_of_its_file() {
    let session = session("a\nb\nc\nd\n", "a\nlocal\nc\nd\n", "a\nremote\nc\nz\n");
    let mut editing = Editing::from(
        MergeDocument::from_session(&session, Some("a\r\nmine\r\nc\r\nd\r\n")).unwrap(),
    );
    assert!(editing.document.decision(0).unwrap().edited);
    editing.type_after("a", "!");
    let (document, text) = editing.document.restarted(&session).unwrap();
    assert_eq!(text, "a\r\nb\r\nc\r\nz\r\n");
    assert_eq!(document.open_conflict_count(), 1);
    assert_eq!(document.inputs(), editing.document.inputs());
}

#[test]
fn the_markers_of_a_file_keep_their_style() {
    let style = |text: &str| MarkerStyle::of(text).unwrap();
    assert_eq!(MarkerStyle::of("a\nb\n"), None);
    assert_eq!(style(MARKED), with_base());
    let marked = "top\n<<<<<<<<< HEAD\nlocal\n=========\nremote\n>>>>>>>>> feature/x (1)\n";
    let found = style(marked);
    assert_eq!(
        found,
        MarkerStyle {
            local: "HEAD".to_string(),
            remote: "feature/x (1)".to_string(),
            base: None,
            size: 9,
        }
    );
    assert_eq!(
        style("<<<<<<<\nlocal\n|||||||\n=======\n>>>>>>>\n"),
        with_base()
    );

    let session = session("top\nbase\n", "top\nlocal\n", "top\nremote\n");
    let (document, text, _) = MergeDocument::from_session(&session, Some(marked)).unwrap();
    let saved = document.text_with_markers(&Rope::from_text(&text), &found);
    assert_eq!(saved, marked);
}

#[test]
fn markers_in_the_text_itself_are_found_wherever_it_is_cut() {
    let conflict = "<<<<<<< a\nlocal\n=======\nremote\n>>>>>>> b\n";
    // The rope keeps its text in pieces, and a marker may start in any of them.
    for before in 0..300 {
        let above = format!("{}\n", "x".repeat(before));
        let has_markers = |text: String| has_conflict_markers(&Rope::from(text.as_str()));
        assert!(has_markers(format!("{above}{conflict}z\n")), "{before}");
        assert!(!has_markers(format!("{above} {conflict}")), "{before}");
        // A heading in Markdown looks like the marker in the middle.
        assert!(!has_markers(format!("{above}<<<<<<< a\ntitle\n=======\n")));
    }
    assert!(!has_conflict_markers(&Rope::from("")));
}

#[test]
fn only_a_conflict_with_all_of_its_markers_counts() {
    let has_markers = |text: &str| has_conflict_markers(&Rope::from(text));
    for text in [
        "a\r\n<<<<<<< HEAD\r\nours\r\n=======\r\ntheirs\r\n>>>>>>> branch\r\n",
        "<<<<<<< HEAD\nours\n||||||| base\nbase\n=======\ntheirs\n>>>>>>> branch\n",
        "let shifted = value <<<<<<< 2;\n<<<<<<< HEAD\n=======\n>>>>>>> branch\n",
        "<<<<<<< HEAD\nours\n<<<<<<< HEAD\nours\n=======\ntheirs\n>>>>>>> branch\n",
    ] {
        assert!(has_markers(text), "{text}");
    }
    for text in [
        "a\nb\n",
        "<<<<<<< HEAD\nours\n",
        "<<<<<<< HEAD\nours\n>>>>>>> branch\n",
        "=======\n>>>>>>> branch\n<<<<<<< HEAD\nours\n",
        "let shifted = value <<<<<<< 2;\n=======\n>>>>>>> branch\n",
        "Markdown heading\n=======\nbody\n",
    ] {
        assert!(!has_markers(text), "{text}");
    }
}

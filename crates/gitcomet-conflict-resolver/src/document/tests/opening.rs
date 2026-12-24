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
fn a_session_opens_with_what_was_decided_for_it() {
    let mut session = session(
        "a\nx y\nc\nd\ne\n",
        "a\nx  y\nc\nd\ne\n",
        "a\n x y\nc\nd\nz\n",
    );
    let (document, text) = MergeDocument::from_session(&session, None).unwrap();
    assert_eq!(text, "a\nx y\nc\nd\nz\n");
    assert_eq!(document.open_conflict_count(), 1);
    assert!(document.change(0).unwrap().whitespace_only);

    assert_eq!(session.auto_resolve_safe_with_options(true), 1);
    session.sync_merge_plan_from_regions();
    let (document, text) = MergeDocument::from_session(&session, None).unwrap();
    assert_eq!(text, "a\nx  y\nc\nd\nz\n");
    assert_eq!(document.open_conflict_count(), 0);
    let decision = document.decision(0).unwrap();
    assert_eq!((decision.local, decision.remote), (Applied, Ignored));
    assert_eq!(decision.rule, Some(AutosolveRule::WhitespaceOnly));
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
fn a_session_without_a_plan_has_no_document() {
    let payload = || ConflictPayload::Absent;
    let session = ConflictSession::from_merged_shared_text(
        "file.txt".into(),
        FileConflictKind::BothModified,
        payload(),
        payload(),
        payload(),
        MARKED.into(),
    );
    assert!(MergeDocument::from_session(&session, Some(MARKED)).is_none());
}

//! The words that Difftastic marks in a merge.

use super::*;
use crate::view::conflict_resolver::document::{MergeInput, MergeInputs};
use crate::view::panes::diff::merge::difftastic::{Work, compare};
use gitcomet_core::diff_engine::DiffEngineFallback;
use gitcomet_core::services::CancellationToken;

const BASE: &str = "fn area(width: u32, height: u32) -> u32 {\n    width * height\n}\n";
/// Other lines, and the same syntax but for one more factor.
const OURS: &str = "\
fn area(
    width: u32,
    height: u32
) -> u32 {
    width * height * 3
}
";
const THEIRS: &str = "fn area(width: u32, height: u32) -> u32 {\n    width + height\n}\n";

impl Merging<'_> {
    fn mark_with(&mut self, engine: DiffEngine) {
        self.show_as(|display| display.engine = engine);
    }

    /// What is marked in the lines of a pane, but for the lines without a mark.
    fn marked_words(&mut self, pane: Pane) -> Vec<(u32, Vec<String>)> {
        let lines = self.text(pane).lines().count() as u32;
        let words = (0..lines).map(|line| (line, self.tinted(pane, line)));
        words.filter(|(_, words)| !words.is_empty()).collect()
    }

    fn why_not(&mut self) -> Option<String> {
        let reason = self.read(|view, _| view.difftastic_fallback());
        reason.map(|reason| reason.to_string())
    }
}

fn marks(lines: &[(u32, &str)]) -> Vec<(u32, Vec<String>)> {
    let line = |&(line, words): &(u32, &str)| (line, vec![words.to_string()]);
    lines.iter().map(line).collect()
}

#[gpui::test]
fn only_new_syntax_is_marked(cx: &mut TestAppContext) {
    let mut merging = Merging::open(cx, BASE, OURS, THEIRS);
    merging.show_as(|display| display.base_pane = true);
    let by_line = Pane::ALL.map(|pane| merging.marked_words(pane));
    assert!(by_line[Pane::Local.index()].len() > 1, "{by_line:?}");

    merging.mark_with(DiffEngine::Difftastic);
    assert_eq!(merging.marked_words(Pane::Local), marks(&[(4, "* 3")]));
    assert_eq!(merging.marked_words(Pane::Remote), marks(&[(1, "+")]));
    // What Remote took away. Local took nothing away.
    assert_eq!(merging.marked_words(Pane::Base), marks(&[(1, "*")]));
    assert_eq!(merging.why_not(), None);

    merging.mark_with(DiffEngine::LineByLine);
    assert_eq!(Pane::ALL.map(|pane| merging.marked_words(pane)), by_line);
}

#[gpui::test]
fn the_result_is_marked_like_the_sides_it_is_made_of(cx: &mut TestAppContext) {
    let base = "one(1);\nsame();\ntwo(1, 2);\n";
    let local = "one(\n  1);\nsame();\ntwo(1, 2, 3);\n";
    let remote = "one(1);\nsame();\ntwo(4, 2);\n";
    let mut merging = Merging::open(cx, base, local, remote);
    merging.mark_with(DiffEngine::Difftastic);
    let in_result = |merging: &mut Merging| merging.marked_words(Pane::Result);
    // The change of Local is there already, and only moved a word.
    assert_eq!(merging.result(), local.replace("two(1, 2, 3)", "two(1, 2)"));
    assert_eq!(in_result(&mut merging), []);

    let both = MergeAction::TakeBoth { first: REMOTE };
    merging.update(|view, cx| view.decide(1, both, cx));
    let taken = "one(\n  1);\nsame();\ntwo(4, 2);\ntwo(1, 2, 3);\n";
    assert_eq!(merging.result(), taken);
    assert_eq!(in_result(&mut merging), marks(&[(3, "4"), (4, ", 3")]));

    // Nobody compared what somebody typed.
    merging.click_line(4);
    merging.keys("end");
    merging.typing(" // three");
    assert_ne!(in_result(&mut merging), marks(&[(3, "4"), (4, ", 3")]));
    assert!(!in_result(&mut merging).is_empty());
}

#[gpui::test]
fn the_sides_are_compared_where_there_is_no_base(cx: &mut TestAppContext) {
    let local = "call(one,\n    two, 1);\n";
    let document = merge(None, local, "call(one, two, 2);\n");
    let mut merging = Merging::open_document(cx, document);
    merging.mark_with(DiffEngine::Difftastic);
    assert_eq!(merging.marked_words(Pane::Local), marks(&[(1, "1")]));
    assert_eq!(merging.marked_words(Pane::Remote), marks(&[(0, "2")]));
    assert_eq!(merging.marked_words(Pane::Result), []);
}

/// Everything about them is new against the base.
#[gpui::test]
fn lines_that_both_sides_added_are_compared_word_by_word(cx: &mut TestAppContext) {
    let added = |line: &str| format!("one();\n{line}two();\n");
    let (local, remote) = (added("same(1);\n"), added("same(2);\n"));
    let mut merging = Merging::open(cx, &added(""), &local, &remote);
    merging.mark_with(DiffEngine::Difftastic);
    assert_eq!(merging.marked_words(Pane::Local), marks(&[(1, "1")]));
    assert_eq!(merging.marked_words(Pane::Remote), marks(&[(1, "2")]));
}

#[gpui::test]
fn the_line_diff_marks_what_difftastic_cannot_compare(cx: &mut TestAppContext) {
    let document = || merge(Some(BASE), OURS, THEIRS);
    let mut merging = Merging::open_in(cx, document(), "area.txt");
    let by_line = Pane::ALL.map(|pane| merging.marked_words(pane));
    merging.mark_with(DiffEngine::Difftastic);
    assert_eq!(Pane::ALL.map(|pane| merging.marked_words(pane)), by_line);
    let reason = "Line by line · Language is not supported by Difftastic";
    assert_eq!(merging.why_not().as_deref(), Some(reason));

    // Another merge is compared anew, here with a side that is no Rust.
    let (document, result) = merge(Some(BASE), OURS, "fn area( {{ +\n");
    merging.update(|view, cx| view.open(prepared((document, result)), Path::new("area.rs"), cx));
    assert_eq!(merging.marked_words(Pane::Local), marks(&[(4, "* 3")]));
    let reason = "Line by line in Remote · Difftastic could not parse this file";
    assert_eq!(merging.why_not().as_deref(), Some(reason));
    merging.mark_with(DiffEngine::LineByLine);
    assert_eq!(merging.why_not(), None);
}

/// It says which side it is about when the other one was compared.
#[gpui::test]
fn every_reason_is_said_once(cx: &mut TestAppContext) {
    let broken = "fn area( {{ +\n";
    let long = "a();\n".repeat(200_001);
    let mut merging = Merging::open(cx, BASE, OURS, broken);
    merging.mark_with(DiffEngine::Difftastic);
    let (unparsed, limit) = (
        "Difftastic could not parse this file",
        DiffEngineFallback::ByteLimit.label(),
    );
    for (base, local, remote, expected) in [
        (
            Some(BASE),
            broken,
            OURS,
            format!("Line by line in Local · {unparsed}"),
        ),
        (
            Some(BASE),
            broken,
            broken,
            format!("Line by line · {unparsed}"),
        ),
        (
            Some(BASE),
            broken,
            &long,
            format!("Line by line · {unparsed} · {limit}"),
        ),
        (None, OURS, broken, format!("Line by line · {unparsed}")),
    ] {
        let (document, result) = merge(base, local, remote);
        merging
            .update(|view, cx| view.open(prepared((document, result)), Path::new("merge.rs"), cx));
        assert_eq!(merging.why_not(), Some(expected));
    }
}

#[gpui::test]
fn the_same_texts_are_compared_once(cx: &mut TestAppContext) {
    let mut merging = Merging::open(cx, BASE, OURS, THEIRS);
    merging.mark_with(DiffEngine::Difftastic);
    let compared = |merging: &mut Merging| {
        merging.read(|view, _| {
            let changes = view
                .difftastic
                .changes
                .of(MergeInput::Local, MergeInput::Base);
            changes.map(std::ptr::from_ref)
        })
    };
    let before = compared(&mut merging);
    assert!(before.is_some());
    merging.show_as(|display| display.width = px(900.0));
    let (document, result) = merge(Some(BASE), OURS, THEIRS);
    merging
        .update(|view, cx| view.replace(prepared((document, result)), Path::new("merge.rs"), cx));
    assert_eq!(compared(&mut merging), before);
}

#[test]
fn nothing_is_compared_that_is_too_long_or_that_nobody_waits_for() {
    let long = "a();\n".repeat(200_001);
    let inputs = MergeInputs::new(Some("a();\n".into()), long.into(), "b();\n".into(), "\n");
    let token = CancellationToken::new();
    let compare = |new| {
        let pair = (MergeInput::Base, new);
        compare(Path::new("a.rs"), &inputs, pair, &token)
    };
    let verdict = compare(MergeInput::Local);
    assert_eq!(verdict, Some(Err(DiffEngineFallback::ByteLimit)));
    assert!(matches!(compare(MergeInput::Remote), Some(Ok(_))));

    drop(Work {
        cancellation: token.clone(),
        _task: gpui::Task::ready(()),
    });
    assert_eq!(compare(MergeInput::Remote), None);
}

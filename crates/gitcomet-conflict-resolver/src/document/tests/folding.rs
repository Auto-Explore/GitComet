//! Folding the unchanged lines, the same ones in every text.

use super::*;

/// A line with its number, which every text has at the same place but for the
/// lines in `changed`.
fn numbered(count: usize, changed: &[(usize, &str)]) -> String {
    (1..=count)
        .map(|line| {
            let own = changed.iter().find(|(at, _)| *at == line);
            own.map_or_else(|| format!("line {line}\n"), |(_, text)| text.to_string())
        })
        .collect()
}

/// Local changes line 10, and both sides line 60, of a hundred. The remote
/// side also adds two lines above line 30.
fn merge() -> Editing {
    Editing::new(
        &numbered(100, &[]),
        &numbered(100, &[(10, "own\n"), (60, "local\n")]),
        &numbered(100, &[(30, "a\nb\nline 30\n"), (60, "remote\n")]),
    )
}

struct Folding {
    editing: Editing,
    folds: Folds,
}

impl Folding {
    fn new(editing: Editing) -> Self {
        let folds = Folds::default();
        let mut folding = Self { editing, folds };
        folding.update();
        folding
    }

    /// Fold anew, without knowing where the folds are by now.
    fn update(&mut self) {
        self.follow(|_| None);
    }

    fn follow(&mut self, moved: impl Fn(usize) -> Option<usize>) {
        let Editing {
            document, result, ..
        } = &self.editing;
        let own = document.all_result_lines(result);
        self.folds.update(document, result, &own, moved);
    }

    /// What every fold hides in the result, by its first and its last line.
    fn hidden(&self) -> Vec<(String, String)> {
        let line = |line: usize| {
            let text = self.editing.result.line_text(line as u32);
            text.trim_end().to_string()
        };
        let folds = self.folds.iter();
        folds
            .map(|fold| {
                let lines = fold.lines(&self.editing.document, None);
                (line(lines.start), line(lines.end - 1))
            })
            .collect()
    }

    #[track_caller]
    fn assert_hidden(&self, expected: &[(usize, usize)]) {
        let name = |line: &usize| format!("line {line}");
        let expected: Vec<_> = expected
            .iter()
            .map(|(first, last)| (name(first), name(last)))
            .collect();
        assert_eq!(self.hidden(), expected);
    }
}

#[test]
fn three_lines_stay_beside_every_change() {
    let folding = Folding::new(merge());
    folding.assert_hidden(&[(1, 6), (14, 26), (33, 56), (64, 100)]);

    let document = &folding.editing.document;
    let lines = |index: usize| {
        let fold = &folding.folds[index];
        let of = |input| fold.lines(document, input);
        [
            of(Some(MergeInput::Base)),
            of(Some(MergeInput::Local)),
            of(Some(MergeInput::Remote)),
            of(None),
        ]
    };
    assert_eq!(lines(1), [13..26, 13..26, 13..26, 13..26]);
    // Remote and the result have two lines more above it.
    assert_eq!(lines(2), [32..56, 32..56, 34..58, 34..58]);
    let above: Vec<_> = folding.folds.iter().map(Fold::changes_above).collect();
    assert_eq!(above, [0, 1, 2, 3]);
}

#[test]
fn a_fold_hides_two_lines_at_least() {
    for (between, hides) in [(7, false), (8, true)] {
        let second = 2 + between;
        let changed = |text: &'static str| {
            let changed = [(1, text), (second, text)];
            numbered(second, &changed)
        };
        let editing = Editing::new(&numbered(second, &[]), &changed("own\n"), &changed("new\n"));
        assert_eq!(editing.document.changes().len(), 2);
        let folding = Folding::new(editing);
        assert_eq!(!folding.folds.is_empty(), hides, "{between} lines between");
    }
}

#[test]
fn a_merge_without_a_change_is_not_folded() {
    let text = numbered(100, &[]);
    assert!(
        Folding::new(Editing::new(&text, &text, &text))
            .folds
            .is_empty()
    );
}

#[test]
fn a_merge_without_a_base_is_folded_too() {
    let editing = Editing::with_base(
        None,
        &numbered(40, &[(20, "local\n")]),
        &numbered(40, &[(20, "remote\n")]),
    );
    Folding::new(editing).assert_hidden(&[(1, 16), (24, 40)]);
}

#[test]
fn line_endings_make_no_difference() {
    for windows in 0..8 {
        let text = |index: usize, text: &str| {
            let text = numbered(40, &[(20, text)]);
            match windows >> index & 1 {
                0 => text,
                _ => text.replace('\n', "\r\n"),
            }
        };
        let [base, local, remote] = [text(0, "base\n"), text(1, "local\n"), text(2, "remote\n")];
        let folding = Folding::new(Editing::new(&base, &local, &remote));
        folding.assert_hidden(&[(1, 16), (24, 40)]);
    }
}

#[test]
fn a_fold_opens_a_part_at_a_time() {
    let mut folding = Folding::new(merge());
    let is_short: Vec<_> = folding.folds.iter().map(Fold::is_short).collect();
    assert_eq!(is_short, [true, true, false, false]);
    folding.folds.open_edge(3, FoldEdge::Top);
    folding.update();
    folding.assert_hidden(&[(1, 6), (14, 26), (33, 56), (84, 100)]);

    folding.folds.open_edge(2, FoldEdge::Bottom);
    folding.update();
    folding.assert_hidden(&[(1, 6), (14, 26), (33, 36), (84, 100)]);
    assert!(folding.folds.iter().all(Fold::is_short));

    folding.folds.open(1);
    folding.folds.open_edge(3, FoldEdge::Bottom);
    folding.update();
    folding.assert_hidden(&[(1, 6), (33, 36)]);

    folding.folds.clear();
    folding.update();
    folding.assert_hidden(&[(1, 6), (14, 26), (33, 56), (64, 100)]);

    // What is left above lines that are in view already.
    folding.folds.open_edge(3, FoldEdge::Bottom);
    folding.update();
    folding.assert_hidden(&[(1, 6), (14, 26), (33, 56), (64, 80)]);
    folding.folds.open(3);
    folding.update();
    folding.assert_hidden(&[(1, 6), (14, 26), (33, 56)]);
}

#[test]
fn a_line_is_shown_with_those_around_it() {
    let mut folding = Folding::new(merge());
    let document = folding.editing.document.clone();
    // Line 80 of the base is two lines further down in Remote.
    let opened = folding
        .folds
        .open_line(&document, Some(MergeInput::Remote), 81);
    assert!(opened);
    folding.update();
    folding.assert_hidden(&[(1, 6), (14, 26), (33, 56), (64, 76), (84, 100)]);

    let is_hidden = |folding: &mut Folding, line| folding.folds.open_line(&document, None, line);
    assert!(
        !is_hidden(&mut folding, 81),
        "it is in view between two folds"
    );
    assert!(!is_hidden(&mut folding, 9), "a change is always in view");
    assert!(is_hidden(&mut folding, 0));
    folding.update();
    folding.assert_hidden(&[(5, 6), (14, 26), (33, 56), (64, 76), (84, 100)]);
}

#[test]
fn text_that_was_typed_stays_in_view() {
    let mut folding = Folding::new(merge());
    folding.editing.type_after("line 12\n", "typed\n");
    folding.update();
    folding.assert_hidden(&[(1, 6), (14, 26), (33, 56), (64, 100)]);

    folding.editing.type_after("line 56\n", "typed\n");
    folding.update();
    folding.assert_hidden(&[(1, 6), (14, 26), (33, 56), (64, 100)]);

    folding.editing.type_after("line 80\n", "typed\n");
    folding.update();
    folding.assert_hidden(&[(1, 6), (14, 26), (33, 56)]);
    folding.editing.replace("line 80\ntyped\n", "line 80\n");
    folding.update();
    folding.assert_hidden(&[(1, 6), (14, 26), (33, 56)]);
}

/// The first line that a fold would hide is gone, but the change above it ends
/// with the same text.
#[test]
fn a_line_of_a_change_is_never_hidden() {
    let texts = ["base\n", "line 14\n", "remote\n"].map(|own| numbered(40, &[(10, own)]));
    let [base, local, remote] = texts;
    let mut editing = Editing::new(&base, &local, &remote);
    editing.act(0, MergeAction::TakeOnly(LOCAL));
    let above = "line 11\nline 12\nline 13\nline 14\n";
    editing.replace(&("line 14\n".to_string() + above), "line 14\n");
    assert!(editing.text().contains("line 9\nline 14\nline 15\n"));
    Folding::new(editing).assert_hidden(&[(1, 6)]);
}

#[test]
fn a_fold_is_followed_when_text_is_typed_on_both_sides() {
    let mut folding = Folding::new(merge());
    folding.editing.type_after("line 62\n", "above\n");
    folding.follow(|index| Some([0, 13, 34, 66][index]));
    folding.editing.type_after("line 100\n", "below\n");
    folding.follow(|index| Some([0, 13, 34, 66][index]));
    folding.assert_hidden(&[(1, 6), (14, 26), (33, 56), (64, 100)]);

    // The part of it that is still hidden is where it was.
    folding.folds.open_edge(3, FoldEdge::Bottom);
    folding.follow(|index| Some([0, 13, 34, 66][index]));
    folding.assert_hidden(&[(1, 6), (14, 26), (33, 56), (64, 80)]);
}

#[test]
fn a_decision_moves_the_folds_below_it() {
    let mut folding = Folding::new(merge());
    folding
        .editing
        .act(2, MergeAction::TakeBoth { first: LOCAL });
    folding.update();
    folding.assert_hidden(&[(1, 6), (14, 26), (33, 56), (64, 100)]);
    folding.editing.act(1, MergeAction::Ignore(REMOTE));
    folding.update();
    folding.assert_hidden(&[(1, 6), (14, 26), (33, 56), (64, 100)]);
    assert_eq!(
        folding.folds[2].lines(&folding.editing.document, None),
        32..56
    );
}

//! Putting lines beside each other by hand.

use super::*;

/// A line of Remote that belongs to one of Local further up, which the
/// comparison cannot know, and a conflict below that is left alone.
const BASE: &str = "start\none\ntwo\nthree\nsame\nfoo\nend\n";
const OURS: &str = "start\nlocal 1\nlocal 2\nlocal 3\nsame\nmine\nend\n";
const THEIRS: &str = "start\nremote 1\nremote 2\nremote 3\nsame\nyours\nend\n";

impl Merging<'_> {
    fn hint(&mut self) -> Option<String> {
        self.read(|view, _| Some(view.aligning_hint()?.to_string()))
    }

    fn align(&mut self) {
        self.update(|view, cx| view.align(cx));
        self.cx.run_until_parked();
        self.draw();
    }

    /// Put lines of two texts beside each other.
    fn align_lines(&mut self, first: (Pane, Range<usize>), second: (Pane, Range<usize>)) {
        for (pane, lines) in [first, second] {
            self.select(pane, lines);
            self.align();
        }
    }

    /// The lines of every change in Local and in Remote.
    fn lines(&mut self) -> Vec<[Range<usize>; 2]> {
        self.read(|view, _| {
            let changes = view.document().unwrap().changes().iter();
            changes
                .map(|change| [change.local.clone(), change.remote.clone()])
                .collect()
        })
    }

    /// Where the dashed frames around marked lines are.
    fn frames(&mut self) -> Vec<Bounds<Pixels>> {
        self.cx.update(|window, _| {
            let scale = window.scale_factor();
            let quads = window.painted_quads().into_iter();
            let mut frames: Vec<_> = quads
                .filter(|quad| matches!(quad.border_style, gpui::BorderStyle::Dashed))
                .map(|quad| quad.bounds.map(|length| px(length.0 / scale)))
                .collect();
            // Each side of a frame is painted on its own.
            frames.dedup();
            frames
        })
    }
}

#[gpui::test]
fn marked_lines_of_two_texts_are_compared_with_each_other(cx: &mut TestAppContext) {
    let mut merging = Merging::open(cx, BASE, OURS, THEIRS);
    assert_eq!(merging.lines(), [[1..4, 1..4], [5..6, 5..6]]);
    assert_eq!(merging.bounds("merge_aligning"), None);
    assert!(!merging.read(|view, _| view.has_alignments()));

    merging.select(Pane::Local, 1..2);
    merging.align();
    assert!(merging.bounds("merge_aligning").is_some());
    let key = crate::kit::components::secondary_shortcut("Y");
    assert_eq!(
        merging.hint(),
        Some(format!(
            "Marked line 2 of Local. Select the matching lines in Base or Remote, then press {key}."
        ))
    );
    merging.select(Pane::Remote, 2..4);
    merging.align();
    assert_eq!(merging.bounds("merge_aligning"), None, "it is done");
    assert!(merging.read(|view, _| view.has_alignments()));
    let lines = merging.lines();
    assert!(lines.contains(&[1..2, 2..4]), "{lines:?}");
    assert_eq!(lines.last(), Some(&[5..6, 5..6]));
    let aligned = lines.iter().position(|lines| *lines == [1..2, 2..4]);
    assert_eq!(merging.selected(), aligned, "the change with the lines");

    merging.update(|view, cx| view.clear_alignments(cx));
    assert_eq!(merging.lines(), [[1..4, 1..4], [5..6, 5..6]]);
    assert!(!merging.read(|view, _| view.has_alignments()));
    assert_eq!(merging.bounds("merge_aligning"), None);
}

#[gpui::test]
fn aligning_leaves_everything_else_and_is_one_step(cx: &mut TestAppContext) {
    let mut merging = Merging::open(cx, BASE, OURS, THEIRS);
    merging.update(|view, cx| {
        view.decide(1, MergeAction::TakeOnly(REMOTE), cx);
    });
    merging.click_line(4);
    merging.typing("typed ");
    let before = merging.result();
    assert!(before.contains("yours\n") && before.contains("typed "));
    merging.align_lines((Pane::Remote, 3..4), (Pane::Local, 1..2));
    let result = merging.result();
    assert!(
        result.contains("yours\n") && result.contains("typed "),
        "{result}"
    );
    let lines = merging.lines();
    assert!(lines.contains(&[1..2, 3..4]), "{lines:?}");

    merging.click_line(4);
    merging.keys("ctrl-z");
    assert_eq!(merging.result(), before);
    assert_eq!(merging.lines(), [[1..4, 1..4], [5..6, 5..6]]);
    assert!(!merging.read(|view, _| view.has_alignments()));
    merging.keys("ctrl-shift-z");
    assert_eq!((merging.lines(), merging.result()), (lines, result));
    assert!(merging.read(|view, _| view.has_alignments()));
}

#[gpui::test]
fn clearing_the_alignments_leaves_the_selected_change(cx: &mut TestAppContext) {
    let mut merging = Merging::open(cx, BASE, OURS, THEIRS);
    merging.align_lines((Pane::Local, 1..2), (Pane::Remote, 2..4));
    let last = merging.lines().len() - 1;
    assert!(last > 1);
    merging.update(|view, cx| view.show_change(last, cx));
    merging.update(|view, cx| view.clear_alignments(cx));
    assert_eq!((merging.lines().len(), merging.selected()), (2, Some(1)));

    // Only the alignment from before kept these from being beside each other.
    merging.align_lines((Pane::Local, 1..2), (Pane::Remote, 3..4));
    merging.align_lines((Pane::Local, 1..4), (Pane::Remote, 1..4));
    assert_eq!((merging.lines().len(), merging.hint()), (2, None));
    assert!(merging.read(|view, _| view.has_alignments()));
    merging.update(|view, cx| view.clear_alignments(cx));
    assert_eq!(merging.hint(), None);
    assert!(!merging.read(|view, _| view.has_alignments()));
}

#[gpui::test]
fn the_label_says_what_aligning_does_next(cx: &mut TestAppContext) {
    let mut merging = Merging::open(cx, BASE, OURS, THEIRS);
    let labels = |merging: &mut Merging| {
        let label = |pane| merging.read(|view, _| view.align_label(pane));
        [Pane::Local, Pane::Result, Pane::Remote].map(label)
    };
    let select = || Some("Align selected lines…".to_string());
    assert_eq!(labels(&mut merging), [select(), None, select()]);
    merging.select(Pane::Remote, 1..3);
    merging.align();
    let with = Some("Align with lines 2–3 of Remote".to_string());
    assert_eq!(labels(&mut merging), [with, None, select()]);
}

#[gpui::test]
fn another_mark_in_the_same_text_takes_the_place_of_the_first(cx: &mut TestAppContext) {
    let mut merging = Merging::open(cx, BASE, OURS, THEIRS);
    let marked = |merging: &mut Merging| {
        merging.read(|view, _| view.marked_lines(MergeInput::Local).cloned())
    };
    merging.select(Pane::Local, 1..2);
    merging.align();
    merging.select(Pane::Local, 2..4);
    merging.align();
    assert_eq!(marked(&mut merging), Some(2..4));
    // The result is no input, so nothing in it can be marked.
    merging.select(Pane::Result, 1..2);
    merging.align();
    assert_eq!(marked(&mut merging), Some(2..4));
    assert_eq!(merging.lines().len(), 2);
}

#[gpui::test]
fn aligning_can_be_left(cx: &mut TestAppContext) {
    let mut merging = Merging::open(cx, BASE, OURS, THEIRS);
    assert!(!merging.update(|view, cx| view.stop_aligning(cx)));
    merging.align();
    let hint = merging.hint().unwrap();
    assert!(
        hint.starts_with("Select lines in Local, Base or Remote,"),
        "{hint}"
    );
    merging.click("merge_aligning_stop");
    assert_eq!(merging.hint(), None);

    merging.select(Pane::Local, 1..2);
    merging.align();
    assert!(merging.update(|view, cx| view.stop_aligning(cx)));
    assert_eq!(merging.bounds("merge_aligning"), None);
    // The next lines are the first ones again.
    merging.select(Pane::Remote, 2..3);
    merging.align();
    assert!(
        merging
            .hint()
            .unwrap()
            .starts_with("Marked line 3 of Remote.")
    );
    assert_eq!(merging.lines().len(), 2);
}

#[gpui::test]
fn lines_that_are_beside_each_other_already_say_so(cx: &mut TestAppContext) {
    let mut merging = Merging::open(cx, BASE, OURS, THEIRS);
    let before = merging.read(|view, _| view.revision);
    merging.align_lines((Pane::Local, 0..1), (Pane::Remote, 0..1));
    assert_eq!(
        merging.hint().as_deref(),
        Some(super::super::align::ALIGNED_ALREADY)
    );
    assert!(!merging.read(|view, _| view.has_alignments()));
    assert_eq!(
        merging.read(|view, _| view.revision),
        before,
        "nothing changed"
    );
    merging.click("merge_aligning_stop");
    assert_eq!(merging.hint(), None);
}

#[gpui::test]
fn a_merge_without_a_base_does_not_name_it(cx: &mut TestAppContext) {
    let mut merging = Merging::open_document(cx, merge(None, OURS, THEIRS));
    merging.align();
    let hint = merging.hint().unwrap();
    assert!(
        hint.starts_with("Select lines in Local or Remote,"),
        "{hint}"
    );
    merging.select(Pane::Local, 1..3);
    merging.align();
    let hint = merging.hint().unwrap();
    let expected = "Marked lines 2–3 of Local. Select the matching lines in Remote, then press";
    assert!(hint.starts_with(expected), "{hint}");
    merging.select(Pane::Remote, 3..4);
    merging.align();
    assert!(merging.lines().contains(&[1..3, 3..4]));
}

#[gpui::test]
fn marked_lines_have_a_frame(cx: &mut TestAppContext) {
    let mut merging = Merging::open(cx, BASE, OURS, THEIRS);
    assert_eq!(merging.frames(), []);
    merging.select(Pane::Local, 1..3);
    merging.align();
    let [frame] = merging.frames()[..] else {
        panic!("{:?}", merging.frames());
    };
    let area = merging.text_area(Pane::Local);
    let (first, second) = (merging.line(Pane::Local, 1), merging.line(Pane::Local, 2));
    assert!(frame.contains(&first) && frame.contains(&second));
    let outside = [merging.line(Pane::Local, 0), merging.line(Pane::Local, 3)];
    assert!(!outside.iter().any(|at| frame.contains(at)));
    assert!(frame.right() <= area.right() + px(1.0));
    merging.update(|view, cx| view.stop_aligning(cx));
    assert_eq!(merging.frames(), []);
}

#[gpui::test]
fn lines_are_marked_on_cards_too(cx: &mut TestAppContext) {
    let mut merging = Merging::open(cx, BASE, OURS, THEIRS).narrow();
    let line = |merging: &mut Merging, card: &str, line: usize| {
        let area = merging.find(card);
        let y = area.top() + px(22.0) * line as f32 + px(11.0);
        (
            point(area.left() + px(1.0), y),
            point(area.right() - px(20.0), y),
        )
    };
    let (start, end) = line(&mut merging, "merge_card_local_0", 1);
    merging.drag(start, end);
    merging.align();
    assert!(
        merging
            .hint()
            .unwrap()
            .starts_with("Marked line 3 of Local.")
    );
    let mark = merging.find("merge_marked_excerpt");
    assert!(
        mark.contains(&end) && mark.size.height <= px(23.0),
        "{mark:?}"
    );

    let (start, end) = line(&mut merging, "merge_card_remote_0", 0);
    merging.drag(start, end);
    merging.align();
    let lines = merging.lines();
    assert!(lines.contains(&[2..3, 1..2]), "{lines:?}");
    assert_eq!(merging.bounds("merge_marked_excerpt"), None);
}

#[gpui::test]
fn another_merge_has_no_marks(cx: &mut TestAppContext) {
    let mut merging = Merging::open(cx, BASE, OURS, THEIRS);
    merging.select(Pane::Local, 1..2);
    merging.align();
    let (document, result) = merge(Some("a\n"), "b\n", "c\n");
    merging.update(|view, cx| view.open(prepared((document, result)), Path::new("merge.txt"), cx));
    assert_eq!(merging.hint(), None);

    // Starting over takes back what was aligned as well.
    let (document, result) = merge(Some(BASE), OURS, THEIRS);
    merging.update(|view, cx| {
        view.open(
            prepared((document.clone(), result.clone())),
            Path::new("merge.txt"),
            cx,
        )
    });
    merging.align_lines((Pane::Local, 1..2), (Pane::Remote, 2..4));
    assert!(merging.read(|view, _| view.has_alignments()));
    merging.select(Pane::Local, 1..2);
    merging.align();
    merging.update(|view, cx| view.start_over(document, result, cx));
    assert!(!merging.read(|view, _| view.has_alignments()));
    assert_eq!(merging.hint(), None);
    assert_eq!(merging.lines(), [[1..4, 1..4], [5..6, 5..6]]);
}

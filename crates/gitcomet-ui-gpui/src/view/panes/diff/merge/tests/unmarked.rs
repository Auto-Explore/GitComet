//! Changes that only do what the options leave out.

use super::*;

const NOTHING: IgnoredDifferences = IgnoredDifferences {
    whitespace: false,
    case: false,
};
const WHITESPACE: IgnoredDifferences = IgnoredDifferences {
    whitespace: true,
    case: false,
};
const CASE: IgnoredDifferences = IgnoredDifferences {
    whitespace: false,
    case: true,
};
const BOTH: IgnoredDifferences = IgnoredDifferences {
    whitespace: true,
    case: true,
};

/// The changes of [`spaced`]: a line, and what the base, Local and Remote say
/// there.
const CHANGES: [(usize, [&str; 3]); 6] = [
    (1, ["one(a, b)", "one(a,  b)", "one(a, b)"]),
    (5, ["two(1)", "two(1)", "two(2)"]),
    (9, ["three(x, y)", "three( x, y)", "three(x,  y)"]),
    (13, ["let Four", "let four", "let Four"]),
    (17, ["five(a, b)", "five( a, c)", "five(a, d)"]),
    (21, ["six", "six", "    six"]),
];

fn spaced(cx: &mut TestAppContext) -> Merging<'_> {
    let [base, local, remote] = [0, 1, 2].map(|text| {
        numbered(24, |at| {
            let change = CHANGES.iter().find(|(line, _)| *line == at);
            change.map(|(_, texts)| format!("{}\n", texts[text]))
        })
    });
    Merging::open(cx, &base, &local, &remote)
}

impl Merging<'_> {
    fn ignore(&mut self, ignored: IgnoredDifferences) {
        self.show_as(|display| display.ignored = ignored);
    }

    /// The changes with a button beside them. They have a mark in the pane of
    /// their side and on the map too, and the others have none.
    fn marked(&mut self) -> Vec<usize> {
        let marked: Vec<_> = (0..CHANGES.len())
            .filter(|index| {
                ["undo_local", "undo_remote", "take_local", "take_remote"]
                    .iter()
                    .any(|button| self.bounds(&format!("merge_{button}_{index}")).is_some())
            })
            .collect();
        let (in_panes, on_map) = self.read(|view, _| {
            let has_mark = |index: &usize| {
                let marks = Pane::ALL.map(|pane| view.mark(pane, *index));
                marks.into_iter().flatten().next().is_some()
            };
            let on_map = view.marks.edits.iter().map(|edit| edit.first);
            let in_panes = (0..CHANGES.len()).filter(has_mark);
            (in_panes.collect::<Vec<_>>(), on_map.collect::<Vec<_>>())
        });
        assert_eq!((&in_panes, &on_map), (&marked, &marked));
        marked
    }

    /// The words that stand out in a line of a pane.
    pub(super) fn tinted(&mut self, pane: Pane, line: u32) -> Vec<String> {
        self.update(|view, cx| {
            view.input(pane).clone().update(cx, |input, _| {
                let text = input.text_snapshot().rope();
                let bytes = text.line_range(line);
                let mut words: Vec<Range<usize>> = Vec::new();
                for (run, style) in input.debug_effective_highlights_for_range(bytes.clone()) {
                    let run = run.start.max(bytes.start)..run.end.min(bytes.end);
                    if style.background_color.is_none() || run.is_empty() {
                        continue;
                    }
                    match words.last_mut() {
                        Some(last) if last.end == run.start => last.end = run.end,
                        _ => words.push(run),
                    }
                }
                let words = words.into_iter().map(|word| text.text_for_range(word));
                words.collect()
            })
        })
    }
}

#[gpui::test]
fn a_change_has_no_mark_when_it_does_not_count(cx: &mut TestAppContext) {
    let mut merging = spaced(cx);
    let texts = Pane::ALL.map(|pane| merging.text(pane));
    assert_eq!(merging.marked(), [0, 1, 2, 3, 4, 5]);
    merging.ignore(WHITESPACE);
    // A conflict needs a decision, whatever it is about.
    assert_eq!(merging.marked(), [1, 2, 3, 4]);
    merging.ignore(CASE);
    assert_eq!(merging.marked(), [0, 1, 2, 4, 5]);
    merging.ignore(BOTH);
    assert_eq!(merging.marked(), [1, 2, 4]);
    assert_eq!(Pane::ALL.map(|pane| merging.text(pane)), texts);

    // The decision can be taken back.
    merging.click_with("merge_take_local_2", Modifiers::secondary_key());
    assert_eq!(merging.marked(), [1, 2, 4]);

    merging.ignore(NOTHING);
    assert_eq!(merging.marked(), [0, 1, 2, 3, 4, 5]);

    merging.reopen_as(|display| display.ignored = WHITESPACE);
    let marked = merging.read(|view, _| {
        let changes = 0..CHANGES.len();
        changes
            .filter(|&index| view.is_marked(index))
            .collect::<Vec<_>>()
    });
    assert_eq!(marked, [1, 2, 3, 4], "a file that opens like this");
}

#[gpui::test]
fn only_words_that_count_stand_out(cx: &mut TestAppContext) {
    let mut merging = spaced(cx);
    let words = |merging: &mut Merging| {
        [
            merging.tinted(Pane::Local, 1),
            merging.tinted(Pane::Result, 1),
            merging.tinted(Pane::Result, 13),
            merging.tinted(Pane::Local, 17),
            merging.tinted(Pane::Remote, 21),
        ]
    };
    let space = || vec![" ".to_string()];
    let word = |word: &str| vec![word.to_string()];
    let with_space = [
        vec!["  ".to_string()],
        vec!["  ".to_string()],
        word("four"),
        [space(), word("c")].concat(),
        vec!["    ".to_string()],
    ];
    assert_eq!(words(&mut merging), with_space);
    merging.ignore(WHITESPACE);
    let without = [vec![], vec![], word("four"), word("c"), vec![]];
    assert_eq!(words(&mut merging), without);
    merging.ignore(CASE);
    let mut without = with_space;
    without[2].clear();
    assert_eq!(words(&mut merging), without);
}

#[gpui::test]
fn nothing_is_done_with_a_change_without_a_mark(cx: &mut TestAppContext) {
    let mut merging = spaced(cx);
    merging.click_line(1);
    merging.click("merge_base_0");
    merging.find("merge_base_card");
    merging.ignore(WHITESPACE);
    assert_eq!(merging.selected(), None);
    assert_eq!(merging.bounds("merge_base_card"), None);

    let asked = merging.asked_for();
    for pane in [Pane::Local, Pane::Result] {
        let at = merging.line(pane, 1);
        merging.cx.simulate_click(at, Modifiers::default());
        merging.right_click(at);
        assert_eq!(asked.borrow_mut().pop(), Some(Asked::Menu(pane, None)));
        assert_eq!(merging.selected(), None);
    }
    for (step, change) in [(MergeStep::FirstChange, 1), (MergeStep::LastChange, 4)] {
        merging.update(|view, cx| view.step(step, cx));
        assert_eq!(merging.selected(), Some(change));
    }

    // Typed text gets no mark there, as beside every change.
    merging.click_line(1);
    merging.keys("end");
    merging.typing(" + 1");
    assert!(merging.result().contains("one(a,  b) + 1\n"));
    assert_eq!(merging.marked(), [1, 2, 3, 4]);
    assert_eq!(merging.tinted(Pane::Result, 1), [""; 0]);
    merging.ignore(NOTHING);
    assert_eq!(merging.marked(), [0, 1, 2, 3, 4, 5]);
}

#[gpui::test]
fn one_column_has_no_button_on_such_a_change(cx: &mut TestAppContext) {
    let mut merging = spaced(cx);
    merging.arrange(CARDS);
    let buttons = |merging: &mut Merging| {
        let decided = [0, 1, 3].map(|change| format!("merge_undo_{change}"));
        decided.map(|button| merging.bounds(&button).is_some())
    };
    assert_eq!(buttons(&mut merging), [true; 3]);
    merging.ignore(WHITESPACE);
    assert_eq!(buttons(&mut merging), [false, true, true]);
}

#[gpui::test]
fn the_marks_are_those_of_the_file_that_is_open(cx: &mut TestAppContext) {
    let mut merging = spaced(cx);
    merging.ignore(WHITESPACE);
    let base = numbered(24, |_| None);
    let local = numbered(24, |at| match at {
        5 => Some("fn five() {}\n".to_string()),
        9 => Some("line  9\n".to_string()),
        _ => None,
    });
    let (document, result) = merge(Some(&base), &local, &base);
    merging.update(|view, cx| view.open(prepared((document, result)), Path::new("merge.txt"), cx));
    assert_eq!(merging.marked(), [0]);
}

#[gpui::test]
fn a_change_that_was_taken_back_has_its_mark_until_it_is_decided(cx: &mut TestAppContext) {
    let mut merging = spaced(cx);
    merging.click("merge_undo_local_0");
    merging.ignore(WHITESPACE);
    assert_eq!(merging.marked(), [0, 1, 2, 3, 4]);
    assert_eq!(merging.selected(), Some(0));
    merging.click("merge_take_local_0");
    assert_eq!(merging.marked(), [1, 2, 3, 4]);
    assert_eq!(merging.selected(), None);
    assert!(merging.result().contains("one(a,  b)\n"));
}

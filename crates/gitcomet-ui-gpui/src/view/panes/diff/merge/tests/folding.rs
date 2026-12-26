//! Folding the lines that no side changed, in every pane at once.

use super::super::folds::fold_background;
use super::layout::sixty;
use super::*;

/// The panes that every merge has.
const PANES: [Pane; 3] = [Pane::Local, Pane::Result, Pane::Remote];

/// Changes in the lines 5, 20 and 40 of sixty, counted from 0.
fn folded(cx: &mut TestAppContext) -> Merging<'_> {
    let mut merging = sixty(cx);
    merging.collapse(true);
    merging
}

/// What [`folded`] hides.
const HIDDEN: [Range<usize>; 4] = [0..2, 9..17, 24..37, 44..60];

/// Conflicts in the lines 100 and 200 of 300. Local has ten lines more in the
/// first one.
fn long(cx: &mut TestAppContext) -> Merging<'_> {
    let text = |name: &str, extra: usize| {
        numbered(300, |at| match at {
            100 => Some(format!("{name} {at}\n").repeat(1 + extra)),
            200 => Some(format!("{name} {at}\n")),
            _ => None,
        })
    };
    let (base, local, remote) = (text("base", 0), text("local", 10), text("remote", 0));
    let mut merging = Merging::open(cx, &base, &local, &remote);
    merging.collapse(true);
    merging
}

impl Merging<'_> {
    fn collapse(&mut self, collapse: bool) {
        self.show_as(|display| display.collapse_unchanged = collapse);
    }

    /// The lines that every fold hides in the result.
    fn hidden(&mut self) -> Vec<Range<usize>> {
        self.hidden_in(Pane::Result)
    }

    /// The lines that the folds hide in a pane, by the model and on screen.
    fn hidden_in(&mut self, pane: Pane) -> Vec<Range<usize>> {
        self.read(|view, cx| {
            let document = view.document().unwrap();
            let input = view.input(pane).read(cx);
            let folds = view.folds.iter().enumerate();
            let lines = folds.map(|(index, fold)| {
                let lines = fold.lines(document, pane.input());
                let gap = input.row_gap(view.fold_gap(pane, index).unwrap()).unwrap();
                assert_eq!(gap.line..gap.line + gap.hidden, lines);
                lines
            });
            lines.collect()
        })
    }

    /// The number beside every line of a pane.
    fn numbers(&mut self, pane: Pane) -> Vec<String> {
        let view = self.view.clone();
        self.cx.update(|window, app| {
            view.update(app, |view, cx| {
                let lines = view.placement.lines(pane).unwrap();
                let (count, all) = (lines.line_count(), px(0.0)..lines.height());
                let numbers = view.numbers(cx);
                let numbers = numbers.shape(lines, count, 0, &all, Point::default(), window, cx);
                let texts = numbers.into_iter();
                texts.map(|(_, number)| number.text.to_string()).collect()
            })
        })
    }

    fn press_fold(&mut self, pane: Pane, fold: usize) {
        self.click(&format!("{}_{fold}", pane.fold_id()));
    }

    /// Scroll to a fold.
    fn show_fold(&mut self, fold: usize) {
        self.update(|view, cx| {
            let row = view.placement.fold(Pane::Result, fold).unwrap();
            let above = (row.start - px(300.0)).max(px(0.0));
            let scroll = &view.panes[Pane::Result.index()].scroll;
            scroll.set_offset(point(px(0.0), -above));
            cx.notify();
        });
    }

    /// Which arrows a fold has in a pane.
    fn arrows(&mut self, pane: Pane, fold: usize) -> Vec<&'static str> {
        self.show_fold(fold);
        self.find(&format!("{}_{fold}", pane.fold_id()));
        let ends = ["top", "bottom"].into_iter();
        ends.filter(|end| {
            self.bounds(&format!("{}_{fold}_{end}", pane.fold_id()))
                .is_some()
        })
        .collect()
    }

    fn press_arrow(&mut self, pane: Pane, fold: usize, end: &str) {
        self.show_fold(fold);
        self.click(&format!("{}_{fold}_{end}", pane.fold_id()));
    }

    /// Take back every step.
    fn undo_all(&mut self) {
        let view = self.view.clone();
        for _ in 0..20 {
            self.cx
                .update(|window, app| view.update(app, |view, cx| view.undo(window, cx)));
        }
        self.draw();
    }
}

#[gpui::test]
fn every_pane_hides_the_same_lines(cx: &mut TestAppContext) {
    let mut merging = folded(cx);
    let shown = [3..=9, 18..=24, 38..=44, 61..=61];
    let shown: Vec<_> = shown
        .into_iter()
        .flatten()
        .map(|it| it.to_string())
        .collect();
    for pane in PANES {
        assert_eq!(merging.hidden_in(pane), HIDDEN, "{pane:?}");
        assert_eq!(merging.numbers(pane), shown, "{pane:?}");
        for (fold, hidden) in HIDDEN.into_iter().enumerate() {
            // It stands between the lines that are left.
            let row = merging.find(&format!("{}_{fold}", pane.fold_id()));
            let below = merging.line(pane, hidden.end).y;
            assert_eq!(row.size.height, px(22.0));
            assert_eq!(below - row.center().y, px(22.0), "{pane:?} {fold}");
            let area = merging.text_area(pane);
            assert!(row.left() < area.left() && row.right() == area.right());
        }
    }

    merging.collapse(false);
    for pane in PANES {
        assert_eq!(merging.numbers(pane).len(), 61);
        assert_eq!(merging.bounds(&format!("{}_0", pane.fold_id())), None);
    }
    merging.reopen_as(|display| display.collapse_unchanged = true);
    assert_eq!(merging.hidden(), HIDDEN, "a file that opens like this");
}

/// The conflict in the way of a fold is the same height everywhere, so the row
/// of a fold runs through the window, below the numbers and between the panes.
#[gpui::test]
fn a_fold_is_one_row_across_the_window(cx: &mut TestAppContext) {
    let mut merging = folded(cx);
    let row = merging.find("merge_fold_result_1");
    let across = merging.find("merge_fold_local_1").left()..row.right();
    let across = across.start..merging.find("merge_fold_remote_1").right();
    let color = fold_background(merging.read(|view, _| view.theme));
    let mut parts = merging.cx.update(|window, _| {
        let scale = window.scale_factor();
        let quads = window.painted_quads().into_iter();
        let quads = quads.filter(|quad| quad.background == gpui::Background::from(color));
        let quads = quads.map(|quad| quad.bounds.map(|length| px(length.0 / scale)));
        let quads = quads.filter(|quad| quad.top() == row.top());
        quads.collect::<Vec<_>>()
    });
    parts.sort_by(|a, b| a.left().partial_cmp(&b.left()).unwrap());
    assert_eq!(parts.len(), 5, "three panes with two gaps between them");
    assert_eq!(parts[0].left()..parts[4].right(), across);
    for pair in parts.windows(2) {
        assert!((pair[1].left() - pair[0].right()).abs() <= px(1.0));
        assert_eq!(pair[0].bottom(), row.bottom());
    }
}

#[gpui::test]
fn a_press_shows_the_lines_in_every_pane(cx: &mut TestAppContext) {
    let mut merging = folded(cx);
    merging.press_fold(Pane::Remote, 1);
    let left = [0..2, 24..37, 44..60];
    for pane in PANES {
        assert_eq!(merging.hidden_in(pane), left, "{pane:?}");
        assert!(merging.numbers(pane).contains(&"10".to_string()));
    }

    // They stay in view, whatever else happens.
    merging.click("merge_take_local_0");
    merging.arrange(STACKED);
    assert_eq!(merging.hidden(), left);
    let texts = [Pane::Base, Pane::Local, Pane::Remote].map(|pane| merging.text(pane));
    merging.update(|view, cx| {
        let (document, result) = merge(Some(&texts[0]), &texts[1], &texts[2]);
        view.replace(prepared((document, result)), Path::new("merge.txt"), cx);
    });
    assert_eq!(merging.hidden(), left, "the same file is read again");

    merging.collapse(false);
    merging.collapse(true);
    assert_eq!(merging.hidden(), HIDDEN);
    merging.arrange(COLUMNS);
    merging.press_fold(Pane::Result, 3);
    merging.update(|view, cx| {
        let (document, result) = merge(Some(&texts[0]), &texts[2], &texts[1]);
        view.replace(prepared((document, result)), Path::new("merge.txt"), cx);
    });
    assert_eq!(merging.hidden(), HIDDEN, "another merge");
}

#[gpui::test]
fn the_arrows_show_some_more_lines(cx: &mut TestAppContext) {
    let mut merging = long(cx);
    assert_eq!(merging.hidden(), [0..97, 104..197, 204..300]);
    assert_eq!(merging.hidden_in(Pane::Local)[1], 114..207);
    // Nothing is beyond the first fold and the last one.
    for (fold, arrows) in [
        (0, vec!["bottom"]),
        (1, vec!["top", "bottom"]),
        (2, vec!["top"]),
    ] {
        for pane in PANES {
            assert_eq!(merging.arrows(pane, fold), arrows, "{pane:?} {fold}");
        }
    }

    merging.press_arrow(Pane::Local, 1, "top");
    assert_eq!(merging.hidden(), [0..97, 124..197, 204..300]);
    merging.press_arrow(Pane::Remote, 1, "bottom");
    assert_eq!(merging.hidden(), [0..97, 124..177, 204..300]);
    assert_eq!(merging.hidden_in(Pane::Local)[1], 134..187);
    merging.press_arrow(Pane::Result, 0, "bottom");
    assert_eq!(merging.hidden(), [0..77, 124..177, 204..300]);

    for _ in 0..2 {
        merging.press_arrow(Pane::Result, 1, "bottom");
    }
    // So few are left that one press shows them all.
    assert_eq!(merging.hidden()[1], 124..137);
    for pane in PANES {
        assert_eq!(merging.arrows(pane, 1), Vec::<&str>::new());
    }
}

#[gpui::test]
fn what_is_above_a_fold_stays_when_it_opens(cx: &mut TestAppContext) {
    // Conflicts in the lines 40, 140 and 240, where Local has 30 lines more.
    let text = |name: &str, extra: usize| {
        numbered(300, |at| {
            (at % 100 == 40).then(|| format!("{name} {at}\n").repeat(extra + 1))
        })
    };
    let (base, local, remote) = (text("base", 0), text("local", 30), text("remote", 0));
    let mut merging = Merging::open(cx, &base, &local, &remote);
    for (pane, extra) in [(Pane::Local, 30), (Pane::Result, 0), (Pane::Remote, 0)] {
        for fold in [1, 3] {
            merging.collapse(false);
            merging.collapse(true);
            // One in the middle of the view, and one at the end of the file.
            let at = merging.find(Pane::Local.id()).center();
            merging.go_to_top();
            merging.wheel(at, if fold == 1 { 20.0 } else { 1_000.0 });
            let above = fold * (100 + extra) - 57;
            let before = merging.line(pane, above);
            assert!(merging.is_seen(pane, above), "{pane:?} {fold}");
            merging.press_fold(pane, fold);
            assert_eq!(merging.hidden().len(), 3);
            assert_eq!(merging.line(pane, above), before, "{pane:?} {fold}");
        }
    }
}

#[gpui::test]
fn a_fold_follows_what_is_typed_beside_it(cx: &mut TestAppContext) {
    let mut merging = folded(cx);
    let untouched = merging.result();
    // Below the line above it, and above the one below it.
    merging.click_line(8);
    merging.keys("end enter");
    merging.typing("typed");
    merging.keys("down home");
    merging.typing("and typed\n");
    let result = merging.result();
    assert!(result.contains("line 8\ntyped\nline 9\n"), "{result}");
    assert!(result.contains("line 16\nand typed\nline 17\n"), "{result}");
    assert_eq!(merging.hidden(), [0..2, 10..18, 26..39, 46..62]);
    assert_eq!(merging.hidden_in(Pane::Local), HIDDEN);

    merging.undo_all();
    assert_eq!(merging.result(), untouched);
    assert_eq!(merging.hidden(), HIDDEN);
}

/// Nobody has to look for what is no longer the text of both sides.
#[gpui::test]
fn text_in_place_of_hidden_lines_is_in_view(cx: &mut TestAppContext) {
    let mut merging = folded(cx);
    let untouched = merging.result();
    merging.click_line(8);
    merging.keys("home shift-down shift-down");
    merging.typing("x");
    assert!(merging.result().contains("line 7\nxline 18\n"));
    let left = [0..2, 24..37, 44..60];
    assert_eq!(merging.hidden_in(Pane::Local), left);
    assert_eq!(merging.hidden(), [0..2, 14..27, 34..50]);
    merging.undo_all();
    assert_eq!(merging.result(), untouched);
    assert_eq!(merging.hidden(), left);

    // Text comes back into lines that were folded since.
    merging.click_line(12);
    merging.typing("x");
    merging.keys("ctrl-z");
    assert_eq!(merging.result(), untouched);
    merging.collapse(false);
    merging.collapse(true);
    assert_eq!(merging.hidden(), HIDDEN);
    merging.keys("ctrl-shift-z");
    assert_ne!(merging.result(), untouched);
    assert_eq!(merging.hidden(), left);
}

#[gpui::test]
fn the_folds_follow_decisions_and_the_changes(cx: &mut TestAppContext) {
    let mut merging = folded(cx);
    merging.click("merge_take_local_0");
    merging.click("merge_take_remote_0");
    assert!(merging.result().contains("local 5\nremote 5\nline 6\n"));
    assert_eq!(merging.hidden(), [0..2, 10..18, 25..38, 45..61]);
    assert_eq!(merging.hidden_in(Pane::Remote), HIDDEN);

    merging.update(|view, cx| view.join(0..2, cx));
    assert_eq!(merging.hidden_in(Pane::Remote), [0..2, 24..37, 44..60]);
    merging.undo_all();
    assert_eq!(merging.hidden(), HIDDEN);
}

#[gpui::test]
fn a_match_in_a_fold_is_shown_with_lines_around_it(cx: &mut TestAppContext) {
    let mut merging = long(cx);
    merging.go_to("line 150", 0);
    let left = [0..97, 104..147, 154..197, 204..300];
    assert_eq!(merging.hidden(), left);
    assert!(merging.is_seen(Pane::Result, 150));
    assert_eq!(merging.hidden_in(Pane::Local)[2], 164..207);
    // One that is in view already changes nothing.
    merging.go_to("line 152", 0);
    assert_eq!(merging.hidden(), left);
}

#[gpui::test]
fn one_column_is_folded_too(cx: &mut TestAppContext) {
    let mut merging = folded(cx).narrow();
    assert_eq!(merging.hidden(), HIDDEN);
    let (card, row) = (
        merging.find("merge_card_0"),
        merging.find("merge_fold_result_1"),
    );
    // The lines 6 to 8 are between them.
    let between = row.top() - card.bottom();
    assert!(between >= px(66.0) && between < px(88.0), "{between:?}");
    assert_eq!(merging.bounds("merge_fold_local_1"), None);

    merging.click("merge_take_both_0");
    assert_eq!(merging.hidden(), [0..2, 10..18, 25..38, 45..61]);
    merging.press_fold(Pane::Result, 1);
    assert_eq!(merging.hidden(), [0..2, 25..38, 45..61]);
}

#[gpui::test]
fn the_pane_of_the_base_is_folded_with_the_others(cx: &mut TestAppContext) {
    let mut merging = folded(cx);
    merging.show_base_pane(true);
    assert_eq!(merging.hidden_in(Pane::Base), HIDDEN);
    merging.press_fold(Pane::Base, 0);
    assert_eq!(merging.hidden_in(Pane::Base), HIDDEN[1..]);
    assert_eq!(merging.hidden(), HIDDEN[1..]);
}

#[gpui::test]
fn folding_keeps_the_place(cx: &mut TestAppContext) {
    let mut merging = long(cx);
    for change in [1, 0] {
        merging.collapse(false);
        merging.update(|view, cx| view.show_change(change, cx));
        for collapse in [true, false, true] {
            merging.collapse(collapse);
            for (pane, extra) in [(Pane::Local, 10), (Pane::Result, 0), (Pane::Remote, 0)] {
                let line = 100 + change * (100 + extra);
                assert!(merging.is_seen(pane, line), "{pane:?} {change}");
            }
        }
    }
}

#[gpui::test]
fn away_from_the_changes_folding_keeps_the_first_line(cx: &mut TestAppContext) {
    let text = |name: &str| {
        numbered(1_000, |at| {
            (at % 100 == 50).then(|| format!("{name} {at}\n"))
        })
    };
    let mut merging = Merging::open(cx, &text("base"), &text("local"), &text("remote"));
    merging.go_to_top();
    let result = merging.find("merge_result").center();
    merging.wheel(result, 22.0 * 520.0 / 20.0);
    assert_eq!(merging.scroll_top(Pane::Result), 22.0 * 520.0);
    merging.collapse(true);
    let top = merging.text_area(Pane::Result).top();
    let row = merging.find("merge_fold_result_5");
    assert!((row.top() - top).abs() <= px(1.0), "{row:?} {top:?}");
    merging.collapse(false);
    let first = merging.line(Pane::Result, 454).y - px(11.0);
    assert!((first - top).abs() <= px(1.0), "{first:?} {top:?}");
}

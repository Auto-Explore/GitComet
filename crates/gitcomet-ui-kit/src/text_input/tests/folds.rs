//! The caret, the selection and edits at lines that are hidden.

use super::*;
use crate::RowGap;

const LINES: &str = "one\ntwo\nthree\nfour\nfive\nsix";
/// "three" and "four".
const MIDDLE: Range<usize> = 2..4;

/// An editor with `text`, whose lines in `folds` are hidden.
fn folded<'a>(
    cx: &'a mut gpui::TestAppContext,
    text: &str,
    folds: impl IntoIterator<Item = Range<usize>>,
) -> (Entity<TextInput>, &'a mut gpui::VisualTestContext) {
    let (input, cx) = multiline_input(cx);
    cx.update(|_, app| {
        input.update(app, |input, cx| {
            input.set_text(text.to_string(), cx);
            input.set_row_gaps(folds.into_iter().map(fold).collect(), cx);
        });
    });
    (input, cx)
}

fn fold(lines: Range<usize>) -> RowGap {
    RowGap::fold(lines, px(30.0))
}

fn offset(input: &TextInput, (line, column): (usize, usize)) -> usize {
    input.content.snapshot().line_range(line).start + column
}

fn place(input: &TextInput, offset: usize) -> (usize, usize) {
    let content = input.content.snapshot();
    let line = content.row_for_offset(offset);
    (line, offset - content.line_range(line).start)
}

type Key = fn(&mut TextInput, &mut Window, &mut Context<TextInput>);
/// Its name, where it is pressed and where it leads to.
type Move = (&'static str, (usize, usize), Key, (usize, usize));

#[gpui::test]
fn the_caret_goes_past_a_fold(cx: &mut gpui::TestAppContext) {
    let (input, cx) = folded(cx, LINES, [MIDDLE]);
    let keys: [Move; 6] = [
        ("right", (1, 3), |i, w, cx| i.right(&Right, w, cx), (4, 0)),
        ("left", (4, 0), |i, w, cx| i.left(&Left, w, cx), (1, 3)),
        (
            "a word right",
            (1, 3),
            |i, w, cx| i.word_right(&WordRight, w, cx),
            (4, 0),
        ),
        (
            "a word left",
            (4, 0),
            |i, w, cx| i.word_left(&WordLeft, w, cx),
            (1, 3),
        ),
        (
            "within a line",
            (4, 1),
            |i, w, cx| i.left(&Left, w, cx),
            (4, 0),
        ),
        (
            "to the end",
            (1, 0),
            |i, w, cx| i.document_end(&DocumentEnd, w, cx),
            (5, 3),
        ),
    ];
    cx.update(|window, app| {
        input.update(app, |input, cx| {
            for (key, from, press, to) in keys {
                input.set_caret(offset(input, from), cx);
                press(input, window, cx);
                assert_eq!(place(input, input.cursor_offset()), to, "{key}");
            }
        });
    });
}

#[gpui::test]
fn the_caret_stays_between_the_folds_at_both_ends(cx: &mut gpui::TestAppContext) {
    let (input, cx) = folded(cx, LINES, [0..1, 1..2, 4..6]);
    cx.update(|window, app| {
        input.update(app, |input, cx| {
            let place = |input: &TextInput| place(input, input.cursor_offset());
            input.document_home(&DocumentHome, window, cx);
            assert_eq!(place(input), (2, 0));
            input.left(&Left, window, cx);
            assert_eq!(place(input), (2, 0));
            input.document_end(&DocumentEnd, window, cx);
            assert_eq!(place(input), (3, 4));
            input.right(&Right, window, cx);
            assert_eq!(place(input), (3, 4));

            // All of it, and typing replaces what nobody sees too.
            input.select_all_text(window, cx);
            assert_eq!(input.selected_text().as_deref(), Some(LINES));
            input.replace_text_in_range(None, "new", window, cx);
            assert_eq!(input.text(), "new");
            assert!(input.row_gaps.is_empty());
        });
    });
}

#[gpui::test]
fn a_selection_takes_all_of_a_fold(cx: &mut gpui::TestAppContext) {
    let (input, cx) = folded(cx, LINES, [MIDDLE]);
    cx.update(|window, app| {
        input.update(app, |input, cx| {
            input.set_caret(offset(input, (1, 3)), cx);
            input.select_right(&SelectRight, window, cx);
            assert_eq!(input.selected_text().as_deref(), Some("\nthree\nfour\n"));
            input.select_left(&SelectLeft, window, cx);
            assert!(input.selected_range().is_empty());

            input.set_caret(offset(input, (4, 0)), cx);
            input.select_word_left(&SelectWordLeft, window, cx);
            assert_eq!(input.selected_text().as_deref(), Some("\nthree\nfour\n"));
            input.replace_text_in_range(None, " ", window, cx);
            assert_eq!(input.text(), "one\ntwo five\nsix");
            assert!(input.row_gaps.is_empty());

            input.undo(&Undo, window, cx);
            assert_eq!(input.text(), LINES);
        });
    });
}

#[gpui::test]
fn no_key_deletes_what_a_fold_hides(cx: &mut gpui::TestAppContext) {
    let keys: [(&str, (usize, usize), Key); 6] = [
        ("backspace", (4, 0), |i, w, cx| {
            i.backspace(&Backspace, w, cx)
        }),
        ("the word before", (4, 0), |i, w, cx| {
            i.delete_word_left(&DeleteWordLeft, w, cx)
        }),
        ("up to the line's start", (4, 0), |i, w, cx| {
            i.delete_to_line_start(&DeleteToLineStart, w, cx)
        }),
        ("delete", (1, 3), |i, w, cx| i.delete(&Delete, w, cx)),
        ("the word after", (1, 3), |i, w, cx| {
            i.delete_word_right(&DeleteWordRight, w, cx)
        }),
        ("up to the line's end", (1, 3), |i, w, cx| {
            i.delete_to_line_end(&DeleteToLineEnd, w, cx)
        }),
    ];
    // Between the shown lines of the second text a key finds only blank ones.
    for text in [LINES, "one\ntwo\n\n\nfive\nsix"] {
        let (input, cx) = folded(cx, text, [MIDDLE]);
        cx.update(|window, app| {
            input.update(app, |input, cx| {
                for (key, from, press) in &keys {
                    input.set_caret(offset(input, *from), cx);
                    press(input, window, cx);
                    assert_eq!(input.text(), text, "{key}");
                    assert_eq!(place(input, input.cursor_offset()), *from, "{key}");
                    assert!(input.selected_range().is_empty(), "{key}");
                }
                input.set_caret(offset(input, (4, 1)), cx);
                input.backspace(&Backspace, window, cx);
                assert_eq!(input.text(), text.replace("five", "ive"));
                assert!(input.row_gaps.iter().eq([fold(MIDDLE)]));
            });
        });
    }
}

#[gpui::test]
fn text_is_typed_beside_a_fold_and_not_into_it(cx: &mut gpui::TestAppContext) {
    let (input, cx) = folded(cx, LINES, [MIDDLE]);
    cx.update(|window, app| {
        input.update(app, |input, cx| {
            let hidden = offset(input, (2, 0))..offset(input, (4, 0));
            for range in [
                hidden.start..hidden.start,
                hidden.start + 1..hidden.start + 2,
                hidden.start - 1..hidden.start,
                hidden.end - 1..hidden.end,
            ] {
                input.replace_text_in_range(Some(range.clone()), "x", window, cx);
                assert_eq!(input.text(), LINES, "{range:?}");
                input.replace_and_mark_text_in_range(Some(range.clone()), "x", None, window, cx);
                assert_eq!(input.text(), LINES, "{range:?}");
            }
            for at in [hidden.end, hidden.start - 1] {
                input.replace_text_in_range(Some(at..at), "x\ny", window, cx);
            }
            assert_eq!(input.text(), "one\ntwox\ny\nthree\nfour\nx\nyfive\nsix");
            assert!(input.row_gaps.iter().eq([fold(3..5)]));

            // Its owner may, and then they are in view.
            let hidden = offset(input, (3, 0))..offset(input, (4, 4));
            input.replace_utf8_range(hidden, "3\n4", cx);
            assert_eq!(input.text(), "one\ntwox\ny\n3\n4\nx\nyfive\nsix");
            assert!(input.row_gaps.is_empty());
            assert_eq!(place(input, input.cursor_offset()), (4, 1));
        });
    });
}

#[gpui::test]
fn a_fold_over_the_caret_sends_it_away(cx: &mut gpui::TestAppContext) {
    let (input, cx) = folded(cx, LINES, []);
    cx.update(|window, app| {
        input.update(app, |input, cx| {
            for (from, to, hidden, expected) in [
                ((2, 1), (2, 1), 2..4, ((4, 0), (4, 0))),
                ((5, 1), (5, 1), 4..6, ((3, 4), (3, 4))),
                ((0, 1), (2, 1), 2..4, ((0, 1), (1, 3))),
                ((3, 1), (5, 1), 2..4, ((4, 0), (5, 1))),
                ((2, 1), (3, 1), 2..4, ((4, 0), (4, 0))),
                // Nothing of it is left out.
                ((1, 1), (4, 1), 2..4, ((1, 1), (4, 1))),
            ] {
                input.set_row_gaps(Vec::new(), cx);
                let selected = offset(input, from)..offset(input, to);
                input.set_selected_range(selected, false, window, cx);
                input.set_row_gaps(vec![fold(hidden.clone())], cx);
                let Range { start, end } = input.selected_range();
                assert_eq!(
                    (place(input, start), place(input, end)),
                    expected,
                    "{from:?}..{to:?} with {hidden:?} hidden"
                );
            }

            // Undo brings back where the caret was, which is hidden by now.
            input.set_row_gaps(Vec::new(), cx);
            input.set_caret(offset(input, (3, 0)), cx);
            let last = offset(input, (5, 0))..offset(input, (5, 3));
            input.replace_utf8_range(last, "6", cx);
            input.set_row_gaps(vec![fold(MIDDLE)], cx);
            input.undo(&Undo, window, cx);
            assert_eq!(input.text(), LINES);
            assert!(input.row_gaps.iter().eq([fold(MIDDLE)]));
            assert_eq!(place(input, input.cursor_offset()), (4, 0));

            // The lines that it changes are in view.
            input.set_row_gaps(Vec::new(), cx);
            input.set_caret(offset(input, (3, 0)), cx);
            input.replace_text_in_range(None, "x", window, cx);
            input.set_row_gaps(vec![fold(MIDDLE)], cx);
            input.undo(&Undo, window, cx);
            assert_eq!(input.text(), LINES);
            assert!(input.row_gaps.is_empty());
            assert_eq!(place(input, input.cursor_offset()), (3, 0));
        });
    });
}

use super::*;
use crate::test_support::VisualTestContext;
fn wrapping_input(
    cx: &mut gpui::TestAppContext,
    column: usize,
) -> (Entity<TextInput>, &mut VisualTestContext) {
    let (input, cx) = multiline_input(cx);
    cx.update(|_, app| {
        input.update(app, |input, cx| {
            input.set_line_ending("\n");
            input.set_hard_wrap_column(Some(column), cx);
        })
    });
    (input, cx)
}

fn type_text(input: &mut TextInput, text: &str, window: &mut Window, cx: &mut Context<TextInput>) {
    for ch in text.chars() {
        input.replace_text_in_range(None, ch.encode_utf8(&mut [0; 4]), window, cx);
    }
}

#[gpui::test]
fn typing_past_the_wrap_column_breaks_the_line(cx: &mut gpui::TestAppContext) {
    let (input, cx) = wrapping_input(cx, 9);
    cx.update(|window, app| {
        input.update(app, |input, cx| {
            type_text(input, "aaaa bbbb", window, cx);
            assert_eq!(input.text(), "aaaa bbbb");
            type_text(input, "c", window, cx);
            assert_eq!(input.text(), "aaaa\nbbbbc");
            assert_eq!(input.cursor_offset(), input.text().len());
        });
    });
}

#[gpui::test]
fn the_wrap_column_breaks_nothing_without_a_column(cx: &mut gpui::TestAppContext) {
    let (input, cx) = multiline_input(cx);
    cx.update(|window, app| {
        input.update(app, |input, cx| {
            type_text(input, "aaaa bbbbc", window, cx);
            assert_eq!(input.text(), "aaaa bbbbc");
        });
    });
}

#[gpui::test]
fn one_undo_takes_back_the_character_and_its_line_break(cx: &mut gpui::TestAppContext) {
    let (input, cx) = wrapping_input(cx, 9);
    cx.update(|window, app| {
        input.update(app, |input, cx| {
            type_text(input, "aaaa bbbbc", window, cx);
            input.undo(&Undo, window, cx);
            assert_eq!(input.text(), "aaaa bbbb");
        });
    });
}

#[gpui::test]
fn a_typed_line_break_keeps_the_line_indentation(cx: &mut gpui::TestAppContext) {
    let (input, cx) = wrapping_input(cx, 9);
    cx.update(|window, app| {
        input.update(app, |input, cx| {
            type_text(input, "  aa bbbbc", window, cx);
            assert_eq!(input.text(), "  aa\n  bbbbc");
        });
    });
}

#[gpui::test]
fn pasted_text_past_the_wrap_column_stays_as_pasted(cx: &mut gpui::TestAppContext) {
    let (input, cx) = wrapping_input(cx, 9);
    cx.update(|window, app| {
        crate::clipboard::write_text(
            app,
            "bbbbcccc".into(),
            crate::clipboard::CopySource::Extension,
        );
        input.update(app, |input, cx| {
            type_text(input, "aaaa ", window, cx);
            input.paste(&Paste, window, cx);
            assert_eq!(input.text(), "aaaa bbbbcccc");
            type_text(input, " d", window, cx);
            assert_eq!(input.text(), "aaaa bbbbcccc\nd");
        });
    });
}

#[gpui::test]
fn composing_and_programmatic_edits_never_wrap(cx: &mut gpui::TestAppContext) {
    let (input, cx) = wrapping_input(cx, 9);
    cx.update(|window, app| {
        input.update(app, |input, cx| {
            input.set_text("aaaa bbbb", cx);
            input.replace_utf8_range(9..9, "c", cx);
            assert_eq!(input.text(), "aaaa bbbbc");
            input.replace_and_mark_text_in_range(None, "d", None, window, cx);
            assert_eq!(input.text(), "aaaa bbbbcd");
        });
    });
}

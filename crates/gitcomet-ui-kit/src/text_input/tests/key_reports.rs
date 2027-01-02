use super::*;
use crate::test_support::VisualTestContext;

fn single_line_input(cx: &mut gpui::TestAppContext) -> (Entity<TextInput>, &mut VisualTestContext) {
    cx.open_view(|window, cx| {
        window.activate_window();
        let input = TextInput::new(TextInputOptions::default(), cx);
        window.focus(&input.focus_handle, cx);
        input
    })
}

#[gpui::test]
fn backspace_at_the_start_is_reported(cx: &mut gpui::TestAppContext) {
    let (input, cx) = multiline_input(cx);
    cx.update(|window, app| {
        input.update(app, |input, cx| {
            input.set_text("ab", cx);
            input.move_to(1, cx);
            input.backspace(&Backspace, window, cx);
            assert_eq!(input.text(), "b");
            assert!(!input.take_backspace_at_start_pressed());

            input.backspace(&Backspace, window, cx);
            assert_eq!(input.text(), "b");
            assert!(input.take_backspace_at_start_pressed());
            assert!(!input.take_backspace_at_start_pressed());
        });
    });
}

#[gpui::test]
fn backspace_over_a_selection_at_the_start_is_not_reported(cx: &mut gpui::TestAppContext) {
    let (input, cx) = multiline_input(cx);
    cx.update(|window, app| {
        input.update(app, |input, cx| {
            input.set_text("ab", cx);
            input.move_to(0, cx);
            input.select_to(1, window, cx);
            input.backspace(&Backspace, window, cx);
            assert_eq!(input.text(), "b");
            assert!(!input.take_backspace_at_start_pressed());
        });
    });
}

#[gpui::test]
fn a_single_line_paste_reports_the_lines_after_the_first(cx: &mut gpui::TestAppContext) {
    let (input, cx) = single_line_input(cx);
    cx.update(|window, app| {
        crate::clipboard::write_text(
            app,
            "Fix parser\r\n\r\nHandle CRLF".into(),
            crate::clipboard::CopySource::Extension,
        );
        input.update(app, |input, cx| {
            input.set_reports_paste_overflow(true);
            input.paste(&Paste, window, cx);
            assert_eq!(input.text(), "Fix parser");
            assert_eq!(
                input.take_paste_overflow().as_deref(),
                Some("\nHandle CRLF")
            );
            assert_eq!(input.take_paste_overflow(), None);
        });
    });
}

#[gpui::test]
fn a_single_line_paste_joins_lines_unless_overflow_is_reported(cx: &mut gpui::TestAppContext) {
    let (input, cx) = single_line_input(cx);
    cx.update(|window, app| {
        crate::clipboard::write_text(
            app,
            "Fix parser\nHandle CRLF".into(),
            crate::clipboard::CopySource::Extension,
        );
        input.update(app, |input, cx| {
            input.paste(&Paste, window, cx);
            assert_eq!(input.text(), "Fix parser Handle CRLF");
            assert_eq!(input.take_paste_overflow(), None);
        });
    });
}

#[gpui::test]
fn up_on_the_first_row_is_reported(cx: &mut gpui::TestAppContext) {
    let (input, cx) = multiline_input(cx);
    cx.update(|_, app| {
        input.update(app, |input, cx| {
            input.set_text("one\ntwo", cx);
            input.move_to(5, cx);
        })
    });
    crate::test_support::redraw(cx);
    cx.update(|window, app| {
        input.update(app, |input, cx| {
            input.up(&Up, window, cx);
            assert_eq!(input.cursor_offset(), 1);
            assert!(!input.take_arrow_up_at_top_pressed());
            input.up(&Up, window, cx);
            assert!(input.take_arrow_up_at_top_pressed());
        });
    });
}

#[gpui::test]
fn a_single_line_paste_of_one_line_with_its_newline_reports_no_overflow(
    cx: &mut gpui::TestAppContext,
) {
    let (input, cx) = single_line_input(cx);
    cx.update(|window, app| {
        crate::clipboard::write_text(
            app,
            "Fix parser\n".into(),
            crate::clipboard::CopySource::Extension,
        );
        input.update(app, |input, cx| {
            input.set_reports_paste_overflow(true);
            input.paste(&Paste, window, cx);
            assert_eq!(input.text(), "Fix parser");
            assert_eq!(input.take_paste_overflow(), None);
        });
    });
}

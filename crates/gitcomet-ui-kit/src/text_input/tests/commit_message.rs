use super::*;
use crate::test_support::VisualTestContext;
use crate::test_support::refresh_and_draw;

fn editor(cx: &mut gpui::TestAppContext) -> (Entity<TextInput>, &mut VisualTestContext) {
    cx.open_view(|window, cx| {
        window.activate_window();
        let mut input = TextInput::commit_message(TextInputChrome::None, cx);
        input.set_scrollable(ScrollHandle::new(), 140.0, cx);
        window.focus(&input.focus_handle(), cx);
        input
    })
}

#[gpui::test]
fn multiline_paste_preserves_the_summary_suffix_and_undo_restores_the_selection(
    cx: &mut gpui::TestAppContext,
) {
    let (input, cx) = editor(cx);
    for (before, selected, pasted, expected) in [
        ("parser\n", 0..0, "Fix \n\nDetails", "Fix parser\n\nDetails"),
        ("parser", 0..0, "Fix\n\nDetails", "Fixparser\n\nDetails"),
        (
            "Old parser\nKept",
            0..3,
            "Fix\r\n\r\nDetails",
            "Fix parser\n\nDetails\nKept",
        ),
        ("Fix λ解析", 4..6, "β\nDetails", "Fix β解析\n\nDetails"),
        ("Old\nBody", 0..8, "Fix\n\nDetails", "Fix\n\nDetails"),
        (
            "Fix\nKept",
            4..4,
            "More\n\nDetails",
            "Fix\n\nMore\n\nDetailsKept",
        ),
    ] {
        cx.update(|window, app| {
            crate::clipboard::write_text(
                app,
                pasted.into(),
                crate::clipboard::CopySource::Extension,
            );
            input.update(app, |input, cx| {
                input.set_text(before, cx);
                input.set_selected_range(selected.clone(), false, window, cx);
                input.paste(&Paste, window, cx);
                assert_eq!(input.commit_message_text(), expected);
                assert!(input.text()[..input.cursor_offset()].ends_with("Details"));
                input.undo(&Undo, window, cx);
                assert_eq!(input.text(), before);
                assert_eq!(input.selection.range, selected);
                input.redo(&Redo, window, cx);
                assert_eq!(input.commit_message_text(), expected);
            });
        });
    }
}

#[gpui::test]
fn pasting_a_selection_through_the_divider_preserves_the_description(
    cx: &mut gpui::TestAppContext,
) {
    let (input, cx) = editor(cx);
    cx.update(|window, app| {
        input.update(app, |input, cx| {
            input.set_text("Fix\nBody", cx);
            input.set_selected_range(0..4, false, window, cx);
            input.copy(&Copy, window, cx);
            input.paste(&Paste, window, cx);
            assert_eq!(input.commit_message_text(), "Fix\n\nBody");
            assert_eq!(input.cursor_offset(), 4);
        });
    });
}

#[gpui::test]
fn enter_with_a_summary_selection_navigates_without_deleting_text(cx: &mut gpui::TestAppContext) {
    let (input, cx) = editor(cx);
    cx.update(|window, app| {
        input.update(app, |input, cx| {
            input.set_text("Fix parser\nBody", cx);
            input.set_selected_range(0..3, false, window, cx);
            input.enter(&Enter, window, cx);
            assert_eq!(input.commit_message_text(), "Fix parser\n\nBody");
            assert_eq!(input.selected_range(), 11..11);
        });
    });
}

#[gpui::test]
fn context_menu_paste_in_an_empty_description_keeps_the_summary(cx: &mut gpui::TestAppContext) {
    let (input, cx) = editor(cx);
    cx.update(|_, app| {
        crate::clipboard::write_text(
            app,
            "Details".into(),
            crate::clipboard::CopySource::Extension,
        );
        input.update(app, |input, cx| input.set_text("Fix", cx));
    });
    refresh_and_draw(cx);
    let description = cx
        .debug_bounds("scrollable_text_input_field")
        .unwrap()
        .center();
    cx.simulate_mouse_down(description, MouseButton::Right, gpui::Modifiers::default());
    cx.simulate_mouse_up(description, MouseButton::Right, gpui::Modifiers::default());
    refresh_and_draw(cx);
    let paste = cx.debug_bounds("text_input_context_paste").unwrap();
    cx.simulate_click(paste.center(), gpui::Modifiers::default());
    cx.update(|_, app| assert_eq!(input.read(app).commit_message_text(), "Fix\n\nDetails"));
}

#[gpui::test]
fn a_settled_commit_box_reveals_the_caret_on_the_first_frame(cx: &mut gpui::TestAppContext) {
    crate::test_support::use_real_text_backend(cx);
    let (input, cx) = editor(cx);
    for (message, should_scroll) in [
        (format!("Fix\n{}", "Details\n".repeat(30)), true),
        ("Fix parser ".repeat(200), true),
        ("Fix".to_owned(), false),
    ] {
        input.update(cx, |input, cx| {
            input.set_text(message.clone(), cx);
            input.set_cursor_offset(0, cx);
        });
        for _ in 0..4 {
            refresh_and_draw(cx);
        }
        cx.update(|window, app| {
            let scroll = input
                .read(app)
                .interaction
                .vertical_scroll_handle
                .clone()
                .unwrap();
            assert_eq!(scroll.offset().y, px(0.0));
            input.update(app, |input, cx| input.set_cursor_offset(message.len(), cx));
            let _ = window.draw(app);
            if should_scroll {
                assert!(
                    scroll.offset().y < px(0.0),
                    "the caret should scroll immediately"
                );
            } else {
                assert!(!input.read(app).interaction.pending_cursor_autoscroll);
            }
        });
    }
}

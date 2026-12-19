use super::*;

struct Host {
    editor: Entity<CommitMessageEditor>,
}

impl Render for Host {
    fn render(&mut self, _: &mut Window, _: &mut gpui::Context<Self>) -> impl IntoElement {
        div().size_full().child(self.editor.clone())
    }
}

fn editor(
    cx: &mut gpui::TestAppContext,
) -> (Entity<CommitMessageEditor>, &mut gpui::VisualTestContext) {
    let (host, cx) = cx.add_window_view(|window, cx| {
        window.activate();
        let editor = cx.new(|cx| {
            CommitMessageEditor::new(
                CommitMessageLayout::Card,
                ScrollHandle::new(),
                200.0,
                window,
                cx,
            )
        });
        Host { editor }
    });
    cx.update(|_, app| crate::app::bind_text_input_keys_for_test(app));
    let editor = cx.update(|_, app| host.read(app).editor.clone());
    (editor, cx)
}

fn focus_summary(editor: &Entity<CommitMessageEditor>, cx: &mut gpui::VisualTestContext) {
    cx.update(|window, app| {
        let focus = editor.read(app).focus_handle(app);
        window.focus(&focus, app);
        let _ = window.draw(app);
    });
}

fn body_focused(editor: &Entity<CommitMessageEditor>, cx: &mut gpui::VisualTestContext) -> bool {
    cx.update(|window, app| {
        editor
            .read(app)
            .body_input()
            .read(app)
            .focus_handle()
            .is_focused(window)
    })
}

fn summary_focused(editor: &Entity<CommitMessageEditor>, cx: &mut gpui::VisualTestContext) -> bool {
    cx.update(|window, app| {
        editor
            .read(app)
            .summary_input()
            .read(app)
            .focus_handle()
            .is_focused(window)
    })
}

fn text(editor: &Entity<CommitMessageEditor>, cx: &mut gpui::VisualTestContext) -> String {
    cx.update(|_, app| editor.read(app).text(app))
}

#[gpui::test]
fn the_message_splits_into_summary_and_body(cx: &mut gpui::TestAppContext) {
    let (editor, cx) = editor(cx);
    cx.update(|_, app| {
        editor.update(app, |editor, cx| {
            editor.set_text("Fix parser\n\nHandle CRLF", cx)
        });
        let editor = editor.read(app);
        assert_eq!(editor.summary_input().read(app).text(), "Fix parser");
        assert_eq!(editor.body_input().read(app).text(), "Handle CRLF");
    });
    assert_eq!(text(&editor, cx), "Fix parser\n\nHandle CRLF");
}

#[gpui::test]
fn a_body_without_its_blank_line_gets_one(cx: &mut gpui::TestAppContext) {
    let (editor, cx) = editor(cx);
    cx.update(|_, app| editor.update(app, |editor, cx| editor.set_text("Fix\nbody", cx)));
    assert_eq!(text(&editor, cx), "Fix\n\nbody");
}

#[gpui::test]
fn enter_in_the_summary_moves_to_the_body(cx: &mut gpui::TestAppContext) {
    let (editor, cx) = editor(cx);
    focus_summary(&editor, cx);
    cx.simulate_input("Fix parser");
    cx.simulate_keystrokes("enter");
    cx.run_until_parked();
    assert!(body_focused(&editor, cx));
    cx.simulate_input("why");
    assert_eq!(text(&editor, cx), "Fix parser\n\nwhy");
}

#[gpui::test]
fn down_in_the_summary_moves_to_the_start_of_the_body(cx: &mut gpui::TestAppContext) {
    let (editor, cx) = editor(cx);
    cx.update(|_, app| editor.update(app, |editor, cx| editor.set_text("Fix\n\nbody", cx)));
    focus_summary(&editor, cx);
    cx.simulate_keystrokes("down");
    cx.run_until_parked();
    assert!(body_focused(&editor, cx));
    let caret = cx.update(|_, app| editor.read(app).body_input().read(app).cursor_offset());
    assert_eq!(caret, 0);
}

#[gpui::test]
fn backspace_at_the_start_of_the_body_moves_to_the_summary_end(cx: &mut gpui::TestAppContext) {
    let (editor, cx) = editor(cx);
    cx.update(|_, app| editor.update(app, |editor, cx| editor.set_text("Fix\n\nbody", cx)));
    cx.update(|window, app| {
        let body = editor.read(app).body_input().clone();
        body.update(app, |input, cx| input.set_caret(0, cx));
        let focus = body.read(app).focus_handle();
        window.focus(&focus, app);
        let _ = window.draw(app);
    });
    assert!(body_focused(&editor, cx));
    cx.simulate_keystrokes("backspace");
    cx.run_until_parked();
    assert!(summary_focused(&editor, cx));
    let caret = cx.update(|_, app| editor.read(app).summary_input().read(app).cursor_offset());
    assert_eq!(caret, "Fix".len());
    assert_eq!(text(&editor, cx), "Fix\n\nbody");
}

#[gpui::test]
fn up_on_the_first_body_row_moves_to_the_summary(cx: &mut gpui::TestAppContext) {
    let (editor, cx) = editor(cx);
    cx.update(|_, app| editor.update(app, |editor, cx| editor.set_text("Fix\n\nbody", cx)));
    cx.update(|window, app| {
        let body = editor.read(app).body_input().clone();
        body.update(app, |input, cx| input.set_caret(2, cx));
        let focus = body.read(app).focus_handle();
        window.focus(&focus, app);
        let _ = window.draw(app);
    });
    assert!(body_focused(&editor, cx));
    cx.simulate_keystrokes("up");
    cx.run_until_parked();
    assert!(summary_focused(&editor, cx));
}

#[gpui::test]
fn pasting_lines_into_the_summary_moves_the_rest_to_the_body(cx: &mut gpui::TestAppContext) {
    let (editor, cx) = editor(cx);
    cx.update(|_, app| editor.update(app, |editor, cx| editor.set_text("\n\nkept body", cx)));
    focus_summary(&editor, cx);
    cx.update(|_, app| {
        gitcomet_ui_kit::clipboard::write_text(
            app,
            "Fix parser\n\nHandle CRLF".into(),
            gitcomet_ui_kit::clipboard::CopySource::Extension,
        )
    });
    cx.simulate_keystrokes("secondary-v");
    cx.run_until_parked();
    assert_eq!(text(&editor, cx), "Fix parser\n\nHandle CRLF\nkept body");
    assert!(body_focused(&editor, cx));
}

use super::*;

struct Host {
    editor: Entity<CommitMessageEditor>,
    readout: Entity<CommitMessageReadout>,
}

impl Render for Host {
    fn render(&mut self, _: &mut Window, _: &mut gpui::Context<Self>) -> impl IntoElement {
        div()
            .size_full()
            .flex()
            .flex_col()
            .items_start()
            .child(self.readout.clone())
            .child(div().w_full().child(self.editor.clone()))
    }
}

fn editor(
    cx: &mut gpui::TestAppContext,
) -> (Entity<CommitMessageEditor>, &mut gpui::VisualTestContext) {
    let (editor, _, cx) = editor_and_readout(cx);
    (editor, cx)
}

fn editor_and_readout(
    cx: &mut gpui::TestAppContext,
) -> (
    Entity<CommitMessageEditor>,
    Entity<CommitMessageReadout>,
    &mut gpui::VisualTestContext,
) {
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
        let readout = cx.new(|cx| CommitMessageReadout::new(editor.clone(), cx));
        Host { editor, readout }
    });
    cx.update(|_, app| crate::app::bind_text_input_keys_for_test(app));
    let (editor, readout) = cx.update(|_, app| {
        let host = host.read(app);
        (host.editor.clone(), host.readout.clone())
    });
    (editor, readout, cx)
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

#[test]
fn past_limit_marks_each_line_past_the_limit_by_bytes() {
    assert_eq!(past_limit("abcdef\nab\néabcd", 4), vec![4..6, 15..16]);
}

#[test]
fn past_limit_counts_tabs_to_the_next_tab_stop() {
    assert_eq!(past_limit("\tab", 5), vec![2..3]);
}

#[test]
fn the_summary_warns_past_50_columns_and_more_past_72() {
    let crossed = |limit, severity| Some(LimitCrossed { limit, severity });
    assert_eq!(summary_crossed(&"a".repeat(50)), None);
    assert_eq!(
        summary_crossed(&"a".repeat(51)),
        crossed(50, LimitSeverity::Warning)
    );
    assert_eq!(
        summary_crossed(&"a".repeat(73)),
        crossed(72, LimitSeverity::Danger)
    );
}

#[test]
fn the_caret_counts_message_lines_from_the_summary() {
    let summary = caret_position(MessageField::Summary, "Fix\tit", 4);
    assert_eq!((summary.line, summary.column), (1, 5));
    let body = caret_position(MessageField::Body, "first\nsecond", 9);
    assert_eq!((body.line, body.column), (4, 4));
    assert_eq!(body.crossed, None);
    let long = "x".repeat(73);
    let past = caret_position(MessageField::Body, &long, 0);
    assert_eq!(
        past.crossed,
        Some(LimitCrossed {
            limit: 72,
            severity: LimitSeverity::Warning
        })
    );
}

fn caret(editor: &Entity<CommitMessageEditor>, cx: &mut gpui::VisualTestContext) -> (usize, usize) {
    cx.update(|_, app| {
        let position = editor.read(app).caret_position(app);
        (position.line, position.column)
    })
}

#[gpui::test]
fn the_readout_follows_the_caret_across_both_fields(cx: &mut gpui::TestAppContext) {
    let (editor, cx) = editor(cx);
    focus_summary(&editor, cx);
    cx.simulate_input("Fix");
    assert_eq!(caret(&editor, cx), (1, 4));
    cx.simulate_keystrokes("enter");
    cx.run_until_parked();
    cx.simulate_input("why");
    cx.simulate_keystrokes("shift-enter");
    cx.simulate_input("ab");
    assert_eq!(caret(&editor, cx), (4, 3));
}

#[gpui::test]
fn text_past_the_limits_is_tinted_and_the_body_has_a_ruler(cx: &mut gpui::TestAppContext) {
    let (editor, cx) = editor(cx);
    let summary = "s".repeat(80);
    let body = format!("{}\nshort", "b".repeat(75));
    cx.update(|_, app| {
        editor.update(app, |editor, cx| {
            editor.set_text(format!("{summary}\n\n{body}"), cx)
        })
    });
    cx.run_until_parked();
    cx.update(|_, app| {
        let editor = editor.read(app);
        let theme = AppTheme::current(app);
        let colors = |input: &Entity<components::TextInput>, len: usize, app: &mut App| {
            input.update(app, |input, _| {
                input
                    .debug_effective_highlights_for_range(0..len)
                    .into_iter()
                    .map(|(range, style)| (range, style.color))
                    .collect::<Vec<_>>()
            })
        };
        let warning = Some(theme.colors.status.warning.foreground.into_color());
        let danger = Some(theme.colors.status.danger.foreground.into_color());
        let (summary_input, body_input) =
            (editor.summary_input().clone(), editor.body_input().clone());
        assert_eq!(
            colors(&summary_input, 80, app),
            vec![(50..72, warning), (72..80, danger)]
        );
        assert_eq!(
            colors(&body_input, body.len(), app),
            vec![(72..75, warning)]
        );
        assert_eq!(body_input.read(app).guide_column(), Some(LINE_LIMIT));
        assert_eq!(summary_input.read(app).guide_column(), None);
    });
}

#[gpui::test]
fn the_drawn_readout_follows_the_caret(cx: &mut gpui::TestAppContext) {
    let (editor, cx) = editor(cx);
    cx.update(|_, app| editor.update(app, |editor, cx| editor.set_text("123456789", cx)));
    focus_summary(&editor, cx);
    let readout_width = |cx: &mut gpui::VisualTestContext| {
        cx.update(|window, app| {
            let _ = window.draw(app);
        });
        cx.debug_bounds("commit_message_readout")
            .expect("the readout is drawn")
            .size
            .width
    };
    cx.simulate_keystrokes("home");
    let col_1 = readout_width(cx);
    cx.simulate_keystrokes("end");
    let col_10 = readout_width(cx);
    assert!(
        col_10 > col_1,
        "Col 1 is drawn {col_1:?}, Col 10 {col_10:?}"
    );
}

/// The details pane is a cached view, so the readout repaints only when it is
/// notified itself.
#[gpui::test]
fn a_caret_move_notifies_the_readout(cx: &mut gpui::TestAppContext) {
    let (editor, readout, cx) = editor_and_readout(cx);
    cx.update(|_, app| editor.update(app, |editor, cx| editor.set_text("123456789", cx)));
    focus_summary(&editor, cx);
    cx.simulate_keystrokes("home");
    let notified = std::rc::Rc::new(std::cell::Cell::new(0));
    let _subscription = cx.update(|_, app| {
        let notified = notified.clone();
        app.observe(&readout, move |_, _| notified.set(notified.get() + 1))
    });
    cx.simulate_keystrokes("end");
    assert!(notified.get() > 0, "the readout heard the caret move");
}

#[gpui::test]
fn pasting_a_line_with_its_newline_into_the_summary_leaves_the_body_alone(
    cx: &mut gpui::TestAppContext,
) {
    let (editor, cx) = editor(cx);
    cx.update(|_, app| editor.update(app, |editor, cx| editor.set_text("\n\nkept", cx)));
    focus_summary(&editor, cx);
    cx.update(|_, app| {
        gitcomet_ui_kit::clipboard::write_text(
            app,
            "Fix parser\n".into(),
            gitcomet_ui_kit::clipboard::CopySource::Extension,
        )
    });
    cx.simulate_keystrokes("secondary-v");
    cx.run_until_parked();
    assert_eq!(text(&editor, cx), "Fix parser\n\nkept");
}

#[gpui::test]
fn undo_in_the_body_takes_back_lines_pasted_into_the_summary(cx: &mut gpui::TestAppContext) {
    let (editor, cx) = editor(cx);
    cx.update(|_, app| editor.update(app, |editor, cx| editor.set_text("\n\nkept", cx)));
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
    assert!(body_focused(&editor, cx));
    cx.simulate_keystrokes("secondary-z");
    cx.run_until_parked();
    let body = cx.update(|_, app| editor.read(app).body_input().read(app).text().to_string());
    assert_eq!(body, "kept");
}

#[test]
fn a_carriage_return_is_not_a_column() {
    let line = format!("{}\r\nnext", "x".repeat(72));
    assert_eq!(past_limit(&line, 72), Vec::<std::ops::Range<usize>>::new());
    let caret = caret_position(MessageField::Body, &line, 72);
    assert_eq!(caret.crossed, None);
}

#[gpui::test]
fn the_summary_shows_its_start_once_focus_leaves_it(cx: &mut gpui::TestAppContext) {
    let (editor, cx) = editor(cx);
    focus_summary(&editor, cx);
    cx.simulate_input("A summary longer than the field is wide");
    cx.simulate_keystrokes("enter");
    // Focus changes reach their observers with the next frame.
    cx.update(|window, app| {
        let _ = window.draw(app);
    });
    cx.run_until_parked();
    assert!(body_focused(&editor, cx));
    let caret = cx.update(|_, app| editor.read(app).summary_input().read(app).cursor_offset());
    assert_eq!(caret, 0, "a single line scrolls to its caret");
}

#[gpui::test]
fn the_summary_shows_its_start_when_the_description_is_clicked(cx: &mut gpui::TestAppContext) {
    let (editor, cx) = editor(cx);
    focus_summary(&editor, cx);
    cx.simulate_input("A summary longer than the field is wide");
    let body = cx
        .debug_bounds("commit_message_body")
        .expect("the description is drawn");
    cx.simulate_click(body.center(), gpui::Modifiers::default());
    cx.run_until_parked();
    assert!(body_focused(&editor, cx));
    let caret = cx.update(|_, app| editor.read(app).summary_input().read(app).cursor_offset());
    assert_eq!(caret, 0);
}

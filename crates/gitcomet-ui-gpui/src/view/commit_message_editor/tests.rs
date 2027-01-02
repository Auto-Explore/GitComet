use super::*;
use gitcomet_ui_kit::test_support::{TestWindows as _, VisualTestContext};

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

fn editor(cx: &mut gpui::TestAppContext) -> (Entity<CommitMessageEditor>, &mut VisualTestContext) {
    let (editor, _, cx) = editor_and_readout(cx);
    (editor, cx)
}

fn editor_and_readout(
    cx: &mut gpui::TestAppContext,
) -> (
    Entity<CommitMessageEditor>,
    Entity<CommitMessageReadout>,
    &mut VisualTestContext,
) {
    let (host, cx) = cx.open_view(|window, cx| {
        window.activate_window();
        let editor = cx.new(|cx| {
            CommitMessageEditor::new(
                components::TextInputChrome::None,
                ScrollHandle::new(),
                200.0,
                CommitMessageLimits::default(),
                true,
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

fn focus_editor(editor: &Entity<CommitMessageEditor>, cx: &mut VisualTestContext) {
    cx.update(|window, app| {
        let focus = editor.read(app).focus_handle(app);
        window.focus(&focus, app);
        let _ = window.draw(app);
    });
}

fn text(editor: &Entity<CommitMessageEditor>, cx: &mut VisualTestContext) -> String {
    cx.update(|_, app| editor.read(app).text(app))
}

#[gpui::test]
fn clicking_the_divider_focuses_the_message(cx: &mut gpui::TestAppContext) {
    let (editor, cx) = editor(cx);
    let divider = cx.update(|window, app| {
        let _ = window.draw(app);
        let color = AppTheme::current(app).colors.stroke.subtle;
        let scale = window.scale_factor();
        let quad = gitcomet_ui_kit::test_support::painted_quads(window)
            .into_iter()
            .find(|quad| quad.background == color.into() && quad.bounds.size.height.0 == scale)
            .expect("the commit message divider is drawn");
        let center = quad.bounds.center();
        point(px(center.x.0 / scale), px(center.y.0 / scale))
    });
    cx.simulate_click(divider, gpui::Modifiers::default());
    cx.run_until_parked();
    assert!(cx.update(|window, app| editor.read(app).contains_focus(window, app)));
    cx.simulate_input("Fix");
    assert_eq!(text(&editor, cx), "Fix");
}

#[gpui::test]
fn select_all_and_undo_span_the_entire_message(cx: &mut gpui::TestAppContext) {
    let (editor, cx) = editor(cx);
    focus_editor(&editor, cx);
    cx.simulate_input("Summary");
    cx.simulate_keystrokes("enter");
    cx.simulate_input("Description");
    cx.simulate_keystrokes("secondary-a secondary-c");
    assert_eq!(
        cx.update(|_, app| app
            .read_clipboard(gpui::ClipboardKind::Standard)
            .and_then(|item| item.text())),
        Some("Summary\n\nDescription".to_string())
    );
    cx.simulate_input("X");
    assert_eq!(text(&editor, cx), "X");
    cx.simulate_keystrokes("secondary-z");
    assert_eq!(text(&editor, cx), "Summary\n\nDescription");
}

#[gpui::test]
fn dragging_across_the_divider_selects_both_lines(cx: &mut gpui::TestAppContext) {
    let (editor, cx) = editor(cx);
    cx.update(|_, app| editor.update(app, |editor, cx| editor.set_text("Fix\n\nbody", cx)));
    focus_editor(&editor, cx);
    let (start, end) = cx.update(|_, app| {
        let input = editor.read(app).input().read(app);
        let summary = input.hotspot_bounds(&(0..3)).unwrap();
        let body = input.hotspot_bounds(&(4..8)).unwrap();
        (
            point(summary.left(), summary.center().y),
            point(body.right() + px(1.0), body.center().y),
        )
    });
    cx.simulate_mouse_down(start, MouseButton::Left, gpui::Modifiers::default());
    cx.simulate_mouse_move(end, Some(MouseButton::Left), gpui::Modifiers::default());
    cx.simulate_mouse_up(end, MouseButton::Left, gpui::Modifiers::default());
    cx.simulate_input("Replacement");
    assert_eq!(text(&editor, cx), "Replacement");
}

#[gpui::test]
fn one_input_holds_the_summary_and_body(cx: &mut gpui::TestAppContext) {
    let (editor, cx) = editor(cx);
    cx.update(|_, app| {
        editor.update(app, |editor, cx| {
            editor.set_text("Fix parser\n\nHandle CRLF", cx)
        });
        let editor = editor.read(app);
        assert_eq!(editor.input().read(app).text(), "Fix parser\nHandle CRLF");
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
    focus_editor(&editor, cx);
    cx.simulate_input("Fix parser");
    cx.simulate_keystrokes("enter");
    cx.run_until_parked();
    assert_eq!(caret(&editor, cx).0, 3);
    cx.simulate_input("why");
    assert_eq!(text(&editor, cx), "Fix parser\n\nwhy");
}

#[gpui::test]
fn down_in_the_summary_moves_to_the_start_of_the_body(cx: &mut gpui::TestAppContext) {
    let (editor, cx) = editor(cx);
    cx.update(|_, app| editor.update(app, |editor, cx| editor.set_text("Fix\n\nbody", cx)));
    focus_editor(&editor, cx);
    cx.simulate_keystrokes("down");
    cx.run_until_parked();
    assert_eq!(caret(&editor, cx), (3, 1));
}

#[gpui::test]
fn backspace_at_the_start_of_the_body_moves_to_the_summary_end(cx: &mut gpui::TestAppContext) {
    let (editor, cx) = editor(cx);
    cx.update(|_, app| editor.update(app, |editor, cx| editor.set_text("Fix\n\nbody", cx)));
    focus_editor(&editor, cx);
    cx.simulate_keystrokes("enter");
    assert_eq!(caret(&editor, cx).0, 3);
    cx.simulate_keystrokes("backspace");
    cx.run_until_parked();
    assert_eq!(caret(&editor, cx), (1, 4));
    assert_eq!(text(&editor, cx), "Fix\n\nbody");
}

#[gpui::test]
fn up_on_the_first_body_row_moves_to_the_summary(cx: &mut gpui::TestAppContext) {
    let (editor, cx) = editor(cx);
    cx.update(|_, app| editor.update(app, |editor, cx| editor.set_text("Fix\n\nbody", cx)));
    focus_editor(&editor, cx);
    cx.simulate_keystrokes("enter right right");
    assert_eq!(caret(&editor, cx).0, 3);
    cx.simulate_keystrokes("up");
    cx.run_until_parked();
    assert_eq!(caret(&editor, cx), (1, 4));
}

#[gpui::test]
fn pasting_lines_into_the_summary_moves_the_rest_to_the_body(cx: &mut gpui::TestAppContext) {
    let (editor, cx) = editor(cx);
    cx.update(|_, app| editor.update(app, |editor, cx| editor.set_text("\n\nkept body", cx)));
    focus_editor(&editor, cx);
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
    assert_eq!(caret(&editor, cx).0, 3);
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
    let limits = CommitMessageLimits::default();
    let crossed = |limit, severity| Some(LimitCrossed { limit, severity });
    assert_eq!(summary_crossed(&"a".repeat(50), limits), None);
    assert_eq!(
        summary_crossed(&"a".repeat(51), limits),
        crossed(50, LimitSeverity::Warning)
    );
    assert_eq!(
        summary_crossed(&"a".repeat(73), limits),
        crossed(72, LimitSeverity::Danger)
    );
}

#[test]
fn the_caret_counts_message_lines_from_the_summary() {
    let limits = CommitMessageLimits::default();
    let summary = caret_position("Fix\tit", 4, limits);
    assert_eq!((summary.line, summary.column), (1, 5));
    let body = caret_position("Fix\nfirst\nsecond", 13, limits);
    assert_eq!((body.line, body.column), (4, 4));
    assert_eq!(body.crossed, None);
    let long = "x".repeat(73);
    let past = caret_position(&format!("Fix\n{long}"), 4, limits);
    assert_eq!(
        past.crossed,
        Some(LimitCrossed {
            limit: 72,
            severity: LimitSeverity::Warning
        })
    );
}

fn caret(editor: &Entity<CommitMessageEditor>, cx: &mut VisualTestContext) -> (usize, usize) {
    cx.update(|_, app| {
        let position = editor.read(app).caret_position(app);
        (position.line, position.column)
    })
}

#[gpui::test]
fn the_readout_follows_the_caret_into_the_description(cx: &mut gpui::TestAppContext) {
    let (editor, cx) = editor(cx);
    focus_editor(&editor, cx);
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
        let warning = crate::theme::mix_colors(
            theme.colors.status.warning.foreground,
            theme.colors.foreground.secondary,
            0.4,
        );
        let warning = Some(warning.into());
        let danger = Some(theme.colors.status.danger.foreground.into());
        let input = editor.input().clone();
        assert_eq!(
            colors(&input, summary.len() + 1 + body.len(), app),
            vec![(50..72, warning), (72..80, danger), (153..156, warning)]
        );
        assert_eq!(input.read(app).guide_column(), Some(72));
    });
}

#[gpui::test]
fn changing_guidance_updates_the_readout_and_highlights_without_editing(
    cx: &mut gpui::TestAppContext,
) {
    let (editor, cx) = editor(cx);
    cx.update(|_, app| {
        editor.update(app, |editor, cx| editor.set_text("123456\n\n123456789", cx));
        assert_eq!(editor.read(app).caret_position(app).crossed, None);
        editor.update(app, |editor, cx| {
            editor.set_guidance(CommitMessageLimits::new(4, 8).unwrap(), false, cx)
        });
        let editor = editor.read(app);
        assert_eq!(
            editor.caret_position(app).crossed,
            Some(LimitCrossed {
                limit: 4,
                severity: LimitSeverity::Warning,
            })
        );
        let input = editor.input().clone();
        input.update(app, |input, cx| {
            assert_eq!(input.guide_column(), Some(8));
            assert_eq!(input.hard_wrap_column(), None);
            let ranges = input
                .debug_effective_highlights_for_range(0..16)
                .into_iter()
                .map(|(range, _)| range)
                .collect::<Vec<_>>();
            assert_eq!(ranges, vec![4..6, 15..16]);
            input.set_caret(16, cx);
        });
    });
    assert_eq!(text(&editor, cx), "123456\n\n123456789");
    let position = cx.update(|_, app| editor.read(app).caret_position(app));
    assert_eq!(
        position.crossed,
        Some(LimitCrossed {
            limit: 8,
            severity: LimitSeverity::Warning,
        })
    );
}

#[gpui::test]
fn the_drawn_readout_follows_the_caret(cx: &mut gpui::TestAppContext) {
    let (editor, cx) = editor(cx);
    cx.update(|_, app| editor.update(app, |editor, cx| editor.set_text("123456789", cx)));
    focus_editor(&editor, cx);
    let readout_width = |cx: &mut VisualTestContext| {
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
    focus_editor(&editor, cx);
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
    focus_editor(&editor, cx);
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
    focus_editor(&editor, cx);
    cx.update(|_, app| {
        gitcomet_ui_kit::clipboard::write_text(
            app,
            "Fix parser\n\nHandle CRLF".into(),
            gitcomet_ui_kit::clipboard::CopySource::Extension,
        )
    });
    cx.simulate_keystrokes("secondary-v");
    cx.run_until_parked();
    assert_eq!(caret(&editor, cx).0, 3);
    cx.simulate_keystrokes("secondary-z");
    cx.run_until_parked();
    assert_eq!(text(&editor, cx), "\n\nkept");
}

#[test]
fn a_carriage_return_is_not_a_column() {
    let line = format!("{}\r\nnext", "x".repeat(72));
    assert_eq!(past_limit(&line, 72), Vec::<std::ops::Range<usize>>::new());
    let caret = caret_position(&format!("Fix\n{line}"), 76, CommitMessageLimits::default());
    assert_eq!(caret.crossed, None);
}

#[gpui::test]
fn navigation_into_an_empty_description_is_not_an_undo_step(cx: &mut gpui::TestAppContext) {
    let (editor, cx) = editor(cx);
    focus_editor(&editor, cx);
    cx.simulate_input("A");
    let field = cx.debug_bounds("scrollable_text_input_field").unwrap();
    cx.simulate_click(field.center(), gpui::Modifiers::default());
    assert_eq!(caret(&editor, cx), (3, 1));
    cx.simulate_keystrokes("secondary-z");
    assert_eq!(text(&editor, cx), "");
}

#[gpui::test]
fn clicking_an_empty_description_places_the_caret_there(cx: &mut gpui::TestAppContext) {
    let (editor, cx) = editor(cx);
    cx.update(|window, app| {
        let _ = window.draw(app);
    });
    let field = cx.debug_bounds("scrollable_text_input_field").unwrap();
    cx.simulate_click(field.center(), gpui::Modifiers::default());
    cx.run_until_parked();
    assert_eq!(caret(&editor, cx), (3, 1));
    assert_eq!(text(&editor, cx), "");
    cx.simulate_input("Body");
    assert_eq!(text(&editor, cx), "\n\nBody");
}

#[gpui::test]
fn enter_preserves_an_existing_description_and_subsequent_enters_add_lines(
    cx: &mut gpui::TestAppContext,
) {
    let (editor, cx) = editor(cx);
    cx.update(|_, app| editor.update(app, |editor, cx| editor.set_text("Fix\n\nbody", cx)));
    focus_editor(&editor, cx);
    cx.simulate_keystrokes("enter");
    assert_eq!(caret(&editor, cx), (3, 1));
    cx.simulate_keystrokes("end enter");
    cx.simulate_input("more");
    assert_eq!(text(&editor, cx), "Fix\n\nbody\nmore");
}

#[gpui::test]
fn automatic_line_breaks_only_apply_to_the_description(cx: &mut gpui::TestAppContext) {
    let (editor, cx) = editor(cx);
    focus_editor(&editor, cx);
    let prefix = format!("{} ", "a".repeat(71));
    cx.simulate_input(&prefix);
    cx.simulate_input("b");
    cx.simulate_keystrokes("enter");
    cx.simulate_input(&prefix);
    cx.simulate_input("b");
    assert_eq!(
        text(&editor, cx),
        format!("{prefix}b\n\n{}\nb", "a".repeat(71))
    );
}

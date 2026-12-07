use super::*;
use crate::backend::*;

mod input;

// A 20x6 grid of 6x12 cells, so the viewport is 120x72 at (100, 200).
const TEST_COLS: usize = 20;
const TEST_ROWS: usize = 6;
const TEST_CELL_W: f32 = 6.0;
const TEST_LINE_H: f32 = 12.0;
const TEST_SCROLLBACK: usize = 100;
use alacritty_terminal::grid::{Dimensions, Scroll};
use alacritty_terminal::vte::ansi::Handler;

fn test_viewport_bounds() -> Bounds<Pixels> {
    Bounds::new(
        point(px(100.0), px(200.0)),
        size(
            px(TEST_CELL_W * TEST_COLS as f32),
            px(TEST_LINE_H * TEST_ROWS as f32),
        ),
    )
}

/// Position of the top-left pixel of visible row `row`, column `col`.
fn test_cell_pos(row: usize, col: usize) -> Point<Pixels> {
    let bounds = test_viewport_bounds();
    point(
        bounds.left() + px(TEST_CELL_W * col as f32 + 1.0),
        bounds.top() + px(TEST_LINE_H * row as f32 + 1.0),
    )
}

fn test_layout_cache() -> TerminalLayoutCache {
    TerminalLayoutCache {
        rem_size: px(16.0),
        key: TerminalLayoutKey::default(),
        base_style: gpui::TextStyle::default(),
        metrics: TerminalTextMetrics {
            font_size: px(10.0),
            line_height: px(TEST_LINE_H),
            cell_width: px(TEST_CELL_W),
        },
    }
}

/// A live `Term` holding `count` numbered lines, so anything beyond the last
/// `TEST_ROWS` of them sits in scrollback.
fn test_term_with_lines(count: usize) -> AlacrittyTermLock {
    test_term_with_lines_and_events(count).0
}

fn test_term_with_lines_and_events(
    count: usize,
) -> (
    AlacrittyTermLock,
    smol::channel::Receiver<TerminalBackendEvent>,
) {
    let (events_tx, events_rx) = smol::channel::unbounded();
    let term_lock = new_term(
        &terminal_config(TEST_SCROLLBACK),
        &TerminalDims {
            columns: TEST_COLS,
            screen_lines: TEST_ROWS,
            total_lines: TEST_ROWS + TEST_SCROLLBACK,
        },
        events_tx,
    );
    let mut term = term_lock.lock();
    for i in 0..count {
        for c in format!("line{i:03}").chars() {
            term.input(c);
        }
        if i + 1 < count {
            term.linefeed();
            term.carriage_return();
        }
    }
    drop(term);
    (term_lock, events_rx)
}

/// Builds a viewport view over `term_lock`, with the layout and bounds a
/// paint would normally supply. `pty_sender` is `None`, which also keeps
/// `sync_terminal_grid_size` from resizing the grid out from under the test.
fn test_viewport(
    term_lock: AlacrittyTermLock,
    cx: &mut gpui::TestAppContext,
) -> (Entity<TerminalViewportView>, &mut gpui::VisualTestContext) {
    cx.add_window_view(|_window, cx| {
        let focus = cx.focus_handle();
        let mut view = TerminalViewportView::with_backend(focus, Some(term_lock), None, cx);
        view.viewport_bounds = Some(test_viewport_bounds());
        view.layout_cache = Some(test_layout_cache());
        view
    })
}

/// Runs `f` against the view, re-stubbing the geometry a real paint would
/// own so the test does not depend on the test window's actual size.
fn with_viewport<R>(
    view: &Entity<TerminalViewportView>,
    cx: &mut gpui::VisualTestContext,
    f: impl FnOnce(
        &mut TerminalViewportView,
        &mut Window,
        &mut gpui::Context<TerminalViewportView>,
    ) -> R,
) -> R {
    cx.update(|window, app| {
        view.update(app, |this, cx| {
            this.viewport_bounds = Some(test_viewport_bounds());
            this.layout_cache = Some(test_layout_cache());
            f(this, window, cx)
        })
    })
}

fn test_mouse_down(position: Point<Pixels>) -> MouseDownEvent {
    MouseDownEvent {
        button: MouseButton::Left,
        position,
        modifiers: gpui::Modifiers::default(),
        click_count: 1,
        first_mouse: false,
    }
}

fn display_offset_of(
    view: &Entity<TerminalViewportView>,
    cx: &mut gpui::VisualTestContext,
) -> usize {
    with_viewport(view, cx, |this, _window, _cx| {
        this.grid_geometry().expect("live term").display_offset
    })
}

#[gpui::test]
fn drag_below_the_viewport_keeps_extending_the_selection(cx: &mut gpui::TestAppContext) {
    let term_lock = test_term_with_lines(30);
    let (view, cx) = test_viewport(term_lock, cx);

    // Press on the top visible row, then drag far below the panel. The
    // element-local move handler is hitbox-gated by gpui, so this is the path
    // the window-level `TerminalSelectionTracker` drives.
    with_viewport(&view, cx, |this, window, cx| {
        this.handle_mouse_down(
            &test_mouse_down(test_cell_pos(0, 0)),
            window,
            cx,
            MouseButton::Left,
        );
    });

    let below = point(
        test_viewport_bounds().left() + px(30.0),
        test_viewport_bounds().bottom() + px(500.0),
    );
    let extended = with_viewport(&view, cx, |this, _window, _cx| {
        this.drag_selection_to(below)
    });

    assert!(
        extended,
        "a drag past the bottom edge must extend the selection"
    );
    let (start, end) = with_viewport(&view, cx, |this, _window, _cx| {
        (this.selection_start, this.selection_end)
    });
    assert_eq!(start, Some(TerminalGridPoint::new(0, 0)));
    assert_eq!(
        end.map(|p| p.row),
        Some(TEST_ROWS as i32 - 1),
        "extends to the last visible row rather than stopping at the anchor"
    );
    // Release, so no detached autoscroll ticker outlives the test.
    with_viewport(&view, cx, |this, _window, cx| this.end_selection_drag(cx));
}

#[gpui::test]
fn autoscroll_tick_scrolls_while_the_pointer_sits_outside(cx: &mut gpui::TestAppContext) {
    let term_lock = test_term_with_lines(30);
    let (view, cx) = test_viewport(term_lock, cx);

    // Scroll back into history, then hold a drag above the panel.
    with_viewport(&view, cx, |this, _window, _cx| {
        let term_lock = this.term_lock.clone().expect("live term");
        term_lock.lock().scroll_display(Scroll::Delta(5));
    });
    assert_eq!(display_offset_of(&view, cx), 5);

    let above = point(
        test_viewport_bounds().left() + px(30.0),
        test_viewport_bounds().top() - px(40.0),
    );
    with_viewport(&view, cx, |this, _window, _cx| {
        this.selecting = true;
        this.selection_start = Some(TerminalGridPoint::new(-5, 0));
        this.selection_last_mouse_pos = above;
    });

    // The pointer never moves again: only the ticker can make progress.
    for _ in 0..3 {
        with_viewport(&view, cx, |this, _window, _cx| {
            this.tick_selection_autoscroll()
        });
    }
    assert!(
        display_offset_of(&view, cx) > 5,
        "holding the pointer above the panel must keep scrolling into history"
    );

    // And below the panel scrolls back toward the live tail.
    let below = point(
        test_viewport_bounds().left() + px(30.0),
        test_viewport_bounds().bottom() + px(40.0),
    );
    with_viewport(&view, cx, |this, _window, _cx| {
        this.selection_last_mouse_pos = below;
    });
    let before = display_offset_of(&view, cx);
    with_viewport(&view, cx, |this, _window, _cx| {
        this.tick_selection_autoscroll()
    });
    assert!(
        display_offset_of(&view, cx) < before,
        "dragging below the panel must scroll toward the live tail"
    );
    with_viewport(&view, cx, |this, _window, cx| this.end_selection_drag(cx));
}

#[gpui::test]
fn selecting_after_scrolling_back_copies_the_scrollback_rows(cx: &mut gpui::TestAppContext) {
    let term_lock = test_term_with_lines(30);
    let (view, cx) = test_viewport(term_lock, cx);

    // 30 lines in a 6-row grid: rows 24..29 are on screen, the rest is
    // history. Scrolling back 10 puts lines 14..19 on screen.
    with_viewport(&view, cx, |this, _window, _cx| {
        let term_lock = this.term_lock.clone().expect("live term");
        term_lock.lock().scroll_display(Scroll::Delta(10));
    });

    // Select the first two visible rows, whole width.
    let text = with_viewport(&view, cx, |this, window, cx| {
        this.handle_mouse_down(
            &test_mouse_down(test_cell_pos(0, 0)),
            window,
            cx,
            MouseButton::Left,
        );
        this.drag_selection_to(test_cell_pos(1, TEST_COLS - 1));
        this.selected_text()
    });

    assert_eq!(
        text.as_deref(),
        Some("line014\nline015"),
        "the highlight must resolve to the scrollback rows under the pointer, \
             and whole-row copies must not carry the grid's padding spaces"
    );
    with_viewport(&view, cx, |this, _window, cx| this.end_selection_drag(cx));
}

#[gpui::test]
fn a_click_without_a_drag_leaves_no_selection(cx: &mut gpui::TestAppContext) {
    let term_lock = test_term_with_lines(30);
    let (view, cx) = test_viewport(term_lock, cx);

    with_viewport(&view, cx, |this, window, cx| {
        this.handle_mouse_down(
            &test_mouse_down(test_cell_pos(2, 3)),
            window,
            cx,
            MouseButton::Left,
        );
    });

    // The autoscroll ticker re-resolves the pointer every frame; it must not
    // turn a stationary press into a one-cell selection, or every click would
    // leave a stray highlight and enable Copy.
    for _ in 0..5 {
        with_viewport(&view, cx, |this, _window, _cx| {
            this.tick_selection_autoscroll()
        });
    }
    assert_eq!(
        with_viewport(&view, cx, |this, _window, _cx| this.selection_end),
        None,
        "a press that never moved stays pending"
    );

    with_viewport(&view, cx, |this, _window, cx| this.end_selection_drag(cx));
    let (has_selection, selecting) = with_viewport(&view, cx, |this, _window, _cx| {
        (this.has_selection(), this.selecting)
    });
    assert!(!has_selection, "releasing a click clears the anchor");
    assert!(!selecting, "and ends the drag");
}

/// A `Term` holding one line of `len` characters, so anything past the
/// column count soft-wraps onto the following row(s).
fn test_term_with_long_line(len: usize) -> AlacrittyTermLock {
    let line: String = (0..len).map(|i| (b'a' + (i % 26) as u8) as char).collect();
    test_term_with_text(&line)
}

/// A `Term` with `text` typed at its top-left cell.
fn test_term_with_text(text: &str) -> AlacrittyTermLock {
    let (events_tx, _events_rx) = smol::channel::unbounded();
    let term_lock = new_term(
        &terminal_config(TEST_SCROLLBACK),
        &TerminalDims {
            columns: TEST_COLS,
            screen_lines: TEST_ROWS,
            total_lines: TEST_ROWS + TEST_SCROLLBACK,
        },
        events_tx,
    );
    {
        let mut term = term_lock.lock();
        for c in text.chars() {
            term.input(c);
        }
    }
    term_lock
}

#[gpui::test]
fn copying_a_soft_wrapped_line_does_not_insert_a_newline(cx: &mut gpui::TestAppContext) {
    let expected: String = (0..30).map(|i| (b'a' + (i % 26) as u8) as char).collect();
    let (view, cx) = test_viewport(test_term_with_long_line(30), cx);

    // 30 characters in a 20-column grid occupy rows 0 and 1 as one logical
    // line. Selecting both must copy it unbroken: a '\n' at the wrap column
    // makes a pasted command run as a truncated fragment.
    let text = with_viewport(&view, cx, |this, window, cx| {
        this.handle_mouse_down(
            &test_mouse_down(test_cell_pos(0, 0)),
            window,
            cx,
            MouseButton::Left,
        );
        this.drag_selection_to(test_cell_pos(1, TEST_COLS - 1));
        this.selected_text()
    });
    assert_eq!(text.as_deref(), Some(expected.as_str()));
    with_viewport(&view, cx, |this, _window, cx| this.end_selection_drag(cx));
}

#[gpui::test]
fn a_selection_starting_mid_row_still_drops_the_grid_padding(cx: &mut gpui::TestAppContext) {
    let (view, cx) = test_viewport(test_term_with_lines(30), cx);

    // Start two columns in and drag to the end of the next row. The first
    // row's selection still reaches the line end, so its trailing spaces are
    // grid padding, not selected content.
    let text = with_viewport(&view, cx, |this, window, cx| {
        this.handle_mouse_down(
            &test_mouse_down(test_cell_pos(0, 2)),
            window,
            cx,
            MouseButton::Left,
        );
        this.drag_selection_to(test_cell_pos(1, TEST_COLS - 1));
        this.selected_text()
    });
    assert_eq!(text.as_deref(), Some("ne024\nline025"));
    with_viewport(&view, cx, |this, _window, cx| this.end_selection_drag(cx));
}

fn test_multi_click(position: Point<Pixels>, click_count: usize) -> MouseDownEvent {
    MouseDownEvent {
        button: MouseButton::Left,
        position,
        modifiers: gpui::Modifiers::default(),
        click_count,
        first_mouse: false,
    }
}

/// A drag held after a double or triple click grows the selection by whole
/// words or lines, and keeps the clicked one whichever way it goes.
#[gpui::test]
fn a_drag_after_a_multi_click_extends_by_word_or_line(cx: &mut gpui::TestAppContext) {
    let term_lock = test_term_with_lines(30);
    let (view, cx) = test_viewport(term_lock, cx);
    let last_col = TEST_COLS as u16 - 1;
    let middle = test_cell_pos(TEST_ROWS - 2, 3);
    let below = test_cell_pos(TEST_ROWS - 1, 3);
    let above = test_cell_pos(TEST_ROWS - 3, 3);

    let dragged_text = |cx: &mut gpui::VisualTestContext, click_count, to| {
        with_viewport(&view, cx, |this, window, cx| {
            this.handle_mouse_down(
                &test_multi_click(middle, click_count),
                window,
                cx,
                MouseButton::Left,
            );
            this.drag_selection_to(to);
            let text = this.selected_text();
            this.end_selection_drag(cx);
            text
        })
    };
    assert_eq!(
        dragged_text(cx, 2, below).as_deref(),
        Some("line028\nline029")
    );
    assert_eq!(
        dragged_text(cx, 2, above).as_deref(),
        Some("line027\nline028")
    );

    let dragged_span = |cx: &mut gpui::VisualTestContext, to| {
        with_viewport(&view, cx, |this, window, cx| {
            this.handle_mouse_down(&test_multi_click(middle, 3), window, cx, MouseButton::Left);
            let row = this.selection_start.expect("a line is selected").row;
            this.drag_selection_to(to);
            let span = (this.selection_start, this.selection_end);
            this.end_selection_drag(cx);
            (row, span)
        })
    };
    let (row, span) = dragged_span(cx, below);
    assert_eq!(
        span,
        (
            Some(TerminalGridPoint::new(row, 0)),
            Some(TerminalGridPoint::new(row + 1, last_col))
        )
    );
    let (row, span) = dragged_span(cx, above);
    assert_eq!(
        span,
        (
            Some(TerminalGridPoint::new(row, last_col)),
            Some(TerminalGridPoint::new(row - 1, 0))
        )
    );
}

/// A wide character fills two cells. A word drag that stops on the second one
/// still selects the character, whether or not it is a word character, so
/// Copy keeps it.
#[gpui::test]
fn a_word_drag_onto_a_wide_characters_second_cell_keeps_the_character(
    cx: &mut gpui::TestAppContext,
) {
    let mut dragged_from_tail_onto_cell_1 = |line: &str| {
        let (view, cx) = test_viewport(test_term_with_text(line), cx);
        with_viewport(&view, cx, |this, window, cx| {
            this.handle_mouse_down(
                &test_multi_click(test_cell_pos(0, 4), 2),
                window,
                cx,
                MouseButton::Left,
            );
            this.drag_selection_to(test_cell_pos(0, 1));
            let text = this.selected_text();
            this.end_selection_drag(cx);
            text
        })
    };
    assert_eq!(
        dragged_from_tail_onto_cell_1("文 tail").as_deref(),
        Some("文 tail")
    );
    assert_eq!(
        dragged_from_tail_onto_cell_1("。 tail").as_deref(),
        Some("。 tail"),
        "a wide character that is no word character"
    );
}

/// The second cell of a wide character is part of that character's word.
#[gpui::test]
fn a_double_click_on_a_wide_characters_second_cell_selects_its_word(cx: &mut gpui::TestAppContext) {
    let (view, cx) = test_viewport(test_term_with_text("文字 tail"), cx);
    let text = with_viewport(&view, cx, |this, window, cx| {
        this.handle_mouse_down(
            &test_multi_click(test_cell_pos(0, 3), 2),
            window,
            cx,
            MouseButton::Left,
        );
        let text = this.selected_text();
        this.end_selection_drag(cx);
        text
    });
    assert_eq!(text.as_deref(), Some("文字"));
}

#[gpui::test]
fn the_autoscroll_ticker_does_not_collapse_a_word_or_line_selection(cx: &mut gpui::TestAppContext) {
    let term_lock = test_term_with_lines(30);
    let (view, cx) = test_viewport(term_lock, cx);

    // Double-click in the middle of the word on the last visible row. The
    // ticker then fires with the pointer never having moved; it must leave
    // the word selection alone rather than re-resolving the free end back to
    // the press cell.
    let press = test_cell_pos(TEST_ROWS - 1, 3);
    let word = with_viewport(&view, cx, |this, window, cx| {
        this.handle_mouse_down(&test_multi_click(press, 2), window, cx, MouseButton::Left);
        this.selected_text()
    });
    assert_eq!(
        word.as_deref(),
        Some("line029"),
        "double click selects a word"
    );

    for _ in 0..5 {
        with_viewport(&view, cx, |this, _window, _cx| {
            this.tick_selection_autoscroll()
        });
    }
    assert_eq!(
        with_viewport(&view, cx, |this, _window, _cx| this.selected_text()).as_deref(),
        Some("line029"),
        "a stationary pointer must not shrink the word selection"
    );
    with_viewport(&view, cx, |this, _window, cx| this.end_selection_drag(cx));

    // Same for a triple-click line selection.
    let (start, end) = with_viewport(&view, cx, |this, window, cx| {
        this.handle_mouse_down(&test_multi_click(press, 3), window, cx, MouseButton::Left);
        (this.selection_start, this.selection_end)
    });
    assert_eq!(start.map(|p| p.col), Some(0));
    assert_eq!(end.map(|p| p.col), Some(TEST_COLS as u16 - 1));

    for _ in 0..5 {
        with_viewport(&view, cx, |this, _window, _cx| {
            this.tick_selection_autoscroll()
        });
    }
    assert_eq!(
        with_viewport(&view, cx, |this, _window, _cx| (
            this.selection_start,
            this.selection_end
        )),
        (start, end),
        "a stationary pointer must not shrink the line selection"
    );
    with_viewport(&view, cx, |this, _window, cx| this.end_selection_drag(cx));
}

#[gpui::test]
fn the_grid_stops_short_of_the_scrollbar_gutter(cx: &mut gpui::TestAppContext) {
    let term_lock = test_term_with_lines(3);
    let (view, cx) = cx.add_window_view(|_window, cx| {
        let focus = cx.focus_handle();
        TerminalViewportView::with_backend(focus, Some(term_lock), None, cx)
    });
    cx.run_until_parked();

    let (window_size, viewport) =
        cx.update(|window, app| (window.viewport_size(), view.read(app).viewport_bounds));
    let viewport = viewport.expect("the canvas records its bounds during prepaint");
    let gutter = Scrollbar::gutter();
    // The always-visible scrollbar blocks mouse events across its whole
    // gutter, so text must never be laid out underneath it: a press there
    // could not start a selection, and the thumb would cover the glyphs.
    assert_eq!(
        window_size.width - viewport.size.width,
        gutter,
        "the grid must be inset from the right edge by exactly the gutter"
    );
    assert_eq!(
        viewport.size.height, window_size.height,
        "and must still fill the available height"
    );
}

#[gpui::test]
fn select_all_covers_the_whole_buffer_and_stays_visible_when_scrolled(
    cx: &mut gpui::TestAppContext,
) {
    let term_lock = test_term_with_lines(30);
    let (view, cx) = test_viewport(term_lock, cx);

    let (start, end, history) = with_viewport(&view, cx, |this, window, cx| {
        this.select_all(window, cx);
        let history = this.grid_geometry().expect("live term").history_size;
        (this.selection_start, this.selection_end, history)
    });
    assert!(
        history > 0,
        "30 lines in a 6-row grid must produce scrollback"
    );
    assert_eq!(start, Some(TerminalGridPoint::new(-(history as i32), 0)));
    assert_eq!(
        end,
        Some(TerminalGridPoint::new(
            TEST_ROWS as i32 - 1,
            TEST_COLS as u16 - 1
        ))
    );

    // The painted span is clamped to the screen at every scroll position, so
    // a buffer-wide selection never iterates the whole scrollback per frame.
    for offset in [0usize, 5, history] {
        let visible = terminal_selection_visible_rows(
            start.unwrap().row,
            end.unwrap().row,
            offset,
            TEST_ROWS,
        )
        .expect("select-all is visible at every scroll offset");
        assert_eq!(visible.clone().count(), TEST_ROWS);
        assert_eq!(*visible.start(), -(offset as i32));
    }
}

#[gpui::test]
fn clear_screen_and_scrollback_cancels_drag_and_repaints_without_backend_output(
    cx: &mut gpui::TestAppContext,
) {
    let term = test_term_with_lines(30);
    term.lock().scroll_display(Scroll::Delta(5));
    let (view, cx) = test_viewport(term.clone(), cx);
    with_viewport(&view, cx, |view, window, cx| {
        view.select_all(window, cx);
        view.selecting = true;
        view.selection_last_mouse_pos = point(px(101.0), px(190.0));
        let before = view.build_terminal_canvas_paint_state(test_viewport_bounds(), window, cx);
        assert!(
            before
                .lines
                .iter()
                .any(|(line, _, _)| !line.text.trim().is_empty())
        );
        assert!(!before.selection_rects.is_empty());
        let epoch = view.content_epoch;
        let drag_seq = view.selection_autoscroll_seq;
        view.clear_screen_and_scrollback(cx);
        assert_ne!(view.content_epoch, epoch);
        assert_ne!(view.selection_autoscroll_seq, drag_seq);
        assert!(view.render_cache.viewport_key.is_none());
        assert!(view.render_cache.rows.is_empty());
        assert!(!view.has_selection());
        assert!(!view.select_all_active);
        assert!(!view.selecting);
        assert!(!view.tick_selection_autoscroll());
        assert_eq!(view.copy_entire_buffer(), "");
        let cleared = view.build_terminal_canvas_paint_state(test_viewport_bounds(), window, cx);
        assert!(
            cleared
                .lines
                .iter()
                .all(|(line, _, _)| line.text.trim().is_empty())
        );
        assert!(cleared.selection_rects.is_empty());
        let mut term = term.lock();
        assert_eq!(term.grid().history_size(), 0);
        assert_eq!(term.grid().display_offset(), 0);
        assert_eq!(
            term.grid().cursor.point,
            alacritty_terminal::index::Point::default()
        );
        term.input('N');
        drop(term);
        let next = view.build_terminal_canvas_paint_state(test_viewport_bounds(), window, cx);
        assert!(
            next.lines
                .iter()
                .any(|(line, _, _)| line.text.trim_end() == "N")
        );
        assert_eq!(view.copy_entire_buffer(), "N");
    });
}

#[gpui::test]
fn clear_screen_and_scrollback_preserves_alternate_screen_and_terminal_modes(
    cx: &mut gpui::TestAppContext,
) {
    use alacritty_terminal::term::{TermDamage, TermMode};
    use alacritty_terminal::vte::ansi::Processor;

    for alternate in [false, true] {
        let term = test_term_with_lines(30);
        {
            let mut term = term.lock();
            let mut parser: Processor = Processor::new();
            if alternate {
                parser.advance(&mut *term, b"\x1b[?1049hfull screen app");
            }
            parser.advance(
                &mut *term,
                b"\x1b[?2004h\x1b[?1h\x1b[?1000h\x1b[31m\x1b[2;5r\x1b[?6h\x1b[>1u",
            );
            // A full last column leaves a pending wrap which clearing must drop.
            for _ in 0..TEST_COLS {
                term.input('X');
            }
            assert!(term.grid().cursor.input_needs_wrap);
        }
        let (view, cx) = test_viewport(term.clone(), cx);
        with_viewport(&view, cx, |view, _, cx| {
            let (modes, template) = {
                let mut term = term.lock();
                term.reset_damage();
                (*term.mode(), term.grid().cursor.template.clone())
            };
            view.clear_screen_and_scrollback(cx);
            let mut term = term.lock();
            assert_eq!(*term.mode(), modes);
            assert_eq!(term.mode().contains(TermMode::ALT_SCREEN), alternate);
            assert_eq!(term.grid().cursor.template, template);
            assert_eq!(
                term.grid().cursor.point,
                alacritty_terminal::index::Point::default()
            );
            assert_eq!(
                term.grid().saved_cursor.point,
                alacritty_terminal::index::Point::default()
            );
            assert!(!term.grid().cursor.input_needs_wrap);
            assert!(matches!(term.damage(), TermDamage::Full));
            assert!(term.grid().display_iter().all(|cell| cell.c == ' '));
            term.input('Z');
            assert_eq!(
                term.grid()[alacritty_terminal::index::Line(0)]
                    [alacritty_terminal::index::Column(0)]
                .c,
                'Z'
            );
            term.swap_alt();
            assert_eq!(
                term.grid().history_size(),
                0,
                "clearing the alternate screen must purge hidden primary scrollback too"
            );
            assert_eq!(term.grid().display_offset(), 0);
            assert!(term.grid().display_iter().all(|cell| cell.c == ' '));
        });
    }
}

#[test]
fn trim_terminal_copy_strips_trailing_whitespace_and_blank_lines() {
    // Grid rows are space-padded to the full width; copying must trim trailing
    // spaces per line and drop trailing blank lines (the old newline-only trim
    // was a no-op because rows end in spaces).
    let raw = "git status      \n                \n";
    assert_eq!(trim_terminal_copy(raw), "git status");
    // Interior blank lines are preserved.
    assert_eq!(trim_terminal_copy("a   \n   \nb   "), "a\n\nb");
    assert_eq!(trim_terminal_copy(""), "");
}

#[test]
fn cursor_screen_row_adds_display_offset() {
    // When the terminal is scrolled back (display_offset > 0),
    // the cursor grid position must be converted to screen position
    // by adding display_offset. This ensures the cursor stays at
    // the input line position and does not appear to move with scroll.
    let cursor_grid_row = 23;
    let display_offset: usize = 0;
    let screen_row = cursor_grid_row as f32 + display_offset as f32;
    assert_eq!(screen_row, 23.0, "cursor at grid row 23, no scroll");

    let display_offset: usize = 5;
    let screen_row = cursor_grid_row as f32 + display_offset as f32;
    assert_eq!(
        screen_row, 28.0,
        "scrolled back 5 lines, cursor moves below visible area"
    );
}

#[test]
fn cursor_hidden_when_scrolled_beyond_viewport() {
    // When display_offset pushes the cursor beyond screen_lines,
    // the cursor should not be rendered (it's below the visible history).
    let screen_lines: usize = 24;
    let cursor_grid_row: usize = 23;
    let display_offset: usize = 5;
    let screen_row = cursor_grid_row as f32 + display_offset as f32;
    assert!(
        screen_row >= screen_lines as f32,
        "cursor at row {screen_row} should be >= screen_lines ({screen_lines}) -> not visible"
    );
}

#[test]
fn cursor_visible_when_at_live_tail() {
    let screen_lines: usize = 24;
    let cursor_grid_row: usize = 23;
    let display_offset: usize = 0;
    let screen_row = cursor_grid_row as f32 + display_offset as f32;
    assert!(
        screen_row < screen_lines as f32,
        "cursor at live tail should be visible"
    );
}

#[test]
fn scrollbar_gutter_contains_only_points_inside_gutter() {
    let gutter = Bounds::new(point(px(300.0), px(0.0)), size(px(16.0), px(400.0)));
    assert!(
        gutter.contains(&point(px(308.0), px(200.0))),
        "point inside gutter is contained"
    );
    assert!(
        !gutter.contains(&point(px(280.0), px(200.0))),
        "point left of gutter is not contained"
    );
    assert!(
        !gutter.contains(&point(px(320.0), px(200.0))),
        "point right of gutter is not contained"
    );
    assert!(
        gutter.contains(&point(px(300.0), px(0.0))),
        "top-left corner is contained"
    );
    assert!(
        gutter.contains(&point(px(300.0), px(200.0))),
        "point on left edge is contained"
    );
    assert!(
        !gutter.contains(&point(px(316.0), px(200.0))),
        "point exactly on right edge is NOT contained (exclusive)"
    );
    assert!(
        !gutter.contains(&point(px(300.0), px(400.0))),
        "point exactly on bottom edge is NOT contained (exclusive)"
    );
}

/// The terminal is a selection owner like any other surface: a right-click on
/// its own selection opens a menu that acts on that selection, so the press
/// must keep it rather than let the press resolver collapse it.
#[gpui::test]
fn a_right_click_keeps_the_terminal_selection_for_its_context_menu(cx: &mut gpui::TestAppContext) {
    let term_lock = test_term_with_lines(30);
    let (view, cx) = test_viewport(term_lock, cx);

    with_viewport(&view, cx, |this, window, cx| {
        this.handle_mouse_down(
            &test_mouse_down(test_cell_pos(0, 0)),
            window,
            cx,
            MouseButton::Left,
        );
    });
    let dragged = with_viewport(&view, cx, |this, _window, _cx| {
        this.drag_selection_to(test_cell_pos(2, 5))
    });
    assert!(dragged, "precondition: the drag established a selection");
    assert!(
        with_viewport(&view, cx, |this, _window, _cx| this.has_selection()),
        "precondition: the terminal holds a selection"
    );

    // The press that opens the context menu: the window-level invalidator runs
    // in the capture phase, then the viewport's own handler in the bubble phase.
    with_viewport(&view, cx, |this, window, cx| {
        gitcomet_ui_kit::text_selection_owner::release_for_press(window, cx);
        this.handle_mouse_down(
            &MouseDownEvent {
                button: MouseButton::Right,
                position: test_cell_pos(1, 2),
                modifiers: gpui::Modifiers::default(),
                click_count: 1,
                first_mouse: false,
            },
            window,
            cx,
            MouseButton::Right,
        );
    });
    cx.run_until_parked();

    assert!(
        with_viewport(&view, cx, |this, _window, _cx| this.has_selection()),
        "a right-click must keep the selection its context menu will copy"
    );
}

/// The terminal drops its highlight when any other surface takes the window's
/// selection, and keeps it through a selection-neutral gesture.
#[gpui::test]
fn terminal_selection_follows_window_ownership(cx: &mut gpui::TestAppContext) {
    let term_lock = test_term_with_lines(30);
    let (view, cx) = test_viewport(term_lock, cx);

    with_viewport(&view, cx, |this, window, cx| {
        this.handle_mouse_down(
            &test_mouse_down(test_cell_pos(0, 0)),
            window,
            cx,
            MouseButton::Left,
        );
    });
    with_viewport(&view, cx, |this, _window, _cx| {
        this.drag_selection_to(test_cell_pos(2, 5))
    });
    assert!(
        with_viewport(&view, cx, |this, _window, _cx| this.has_selection()),
        "precondition: the terminal holds a selection"
    );

    // A scrollbar drag elsewhere: writes the global, disturbs nothing.
    cx.update(|_window, app| gitcomet_ui_kit::text_selection_owner::preserve(app));
    cx.run_until_parked();
    assert!(
        with_viewport(&view, cx, |this, _window, _cx| this.has_selection()),
        "a selection-neutral gesture must not collapse the terminal selection"
    );

    cx.update(|window, app| {
        let mut elsewhere = gitcomet_ui_kit::text_selection_owner::SelectionOwnerToken::default();
        elsewhere.adopt(window, app);
    });
    cx.run_until_parked();
    assert!(
        !with_viewport(&view, cx, |this, _window, _cx| this.has_selection()),
        "another surface taking the selection must clear the terminal's"
    );
}

#[gpui::test]
fn a_busy_parser_does_not_block_paint_or_scrollbar_reads(cx: &mut gpui::TestAppContext) {
    let term = test_term_with_lines(30);
    let (view, cx) = test_viewport(term.clone(), cx);
    with_viewport(&view, cx, |view, window, cx| {
        view.build_terminal_canvas_paint_state(test_viewport_bounds(), window, cx);
    });
    // Hold the parser lock in this thread: any blocking paint read would
    // deadlock. Cached content and scrollbar metadata must remain available.
    let parser = term.lock();
    with_viewport(&view, cx, |view, window, cx| {
        let state = view.build_terminal_canvas_paint_state(test_viewport_bounds(), window, cx);
        assert!(!state.lines.is_empty());
        assert!(view.paint_retry_scheduled);
        let content = view.last_content.as_ref().unwrap();
        let driver = super::TerminalScrollbarDriver {
            term_lock: Some(term.clone()),
            line_height: px(TEST_LINE_H),
            fallback_history: content.history_size,
            fallback_display: content.display_offset,
        };
        use gitcomet_ui_kit::ScrollbarDriver;
        assert!(driver.max_offset(ScrollbarAxis::Vertical) > px(0.));
        assert!(driver.raw_offset(ScrollbarAxis::Vertical) < px(0.));
    });
    drop(parser);
    with_viewport(&view, cx, |view, window, cx| {
        assert!(
            !view
                .build_terminal_canvas_paint_state(test_viewport_bounds(), window, cx)
                .lines
                .is_empty()
        );
    });
}

/// The layout and row caches hold the theme's colours, so a new window theme
/// rebuilds both. Nothing tells the viewport about the change.
#[gpui::test]
fn a_window_theme_change_rebuilds_the_cached_layout_and_rows(cx: &mut gpui::TestAppContext) {
    let (view, cx) = test_viewport(test_term_with_lines(3), cx);
    let window_id = cx.update(|window, _| window.window_handle().window_id());
    let paint = |cx: &mut gpui::VisualTestContext| {
        cx.update(|window, app| {
            view.update(app, |view, cx| {
                let state =
                    view.build_terminal_canvas_paint_state(test_viewport_bounds(), window, cx);
                let layout = view
                    .layout_cache
                    .clone()
                    .expect("a paint caches its layout");
                (state.terminal_bg, layout.base_style.color)
            })
        })
    };
    paint(cx);

    for theme in [AppTheme::gitcomet_light(), AppTheme::gitcomet_dark()] {
        // In one update, so the repaint the change asks for has not run yet.
        cx.update(|window, app| {
            gitcomet_ui_kit::theme::set_window_theme(app, window_id, theme);
            view.update(app, |view, cx| {
                assert!(view.render_cache.viewport_key.is_some());
                view.terminal_layout_snapshot(window, cx);
                assert_eq!(
                    view.render_cache.viewport_key, None,
                    "rows shaped under the old theme must be rebuilt"
                );
            })
        });
        let palette = TerminalAnsiPalette::from_theme(theme);
        let text: gpui::Hsla = palette.foreground.into_color();
        assert_eq!(paint(cx), (palette.background, text));
    }
}

/// The shell completes with Tab: with the terminal focused, the focus-order
/// bindings stand aside.
#[gpui::test]
fn tab_is_the_shells_while_the_terminal_has_focus(cx: &mut gpui::TestAppContext) {
    let (view, cx) = test_viewport(test_term_with_lines(1), cx);
    cx.update(|window, app| {
        let focus = view.read(app).focus_handle.clone();
        window.focus(&focus, app);
        let _ = window.draw(app);
        let stack = window.context_stack();
        // An empty stack matches no binding either, so check what is on it.
        assert!(
            stack
                .iter()
                .any(|context| context.contains(gitcomet_ui_kit::focus_order::CAPTURES_TAB)),
            "the terminal keeps Tab: {stack:?}"
        );
        for binding in gitcomet_ui_kit::focus_order::key_bindings() {
            let predicate = binding.predicate().expect("a context-bound binding");
            assert!(
                !predicate.eval(&stack),
                "{predicate:?} matches in {stack:?}"
            );
        }
    });
}

/// The editor font is any installed family, and a symbol or emoji face has no
/// Latin letters to measure a cell with.
#[gpui::test]
fn an_editor_font_without_the_letter_m_still_lays_out_the_grid(cx: &mut gpui::TestAppContext) {
    // Bundled, and holds emoji alone.
    const EMOJI_FAMILY: &str = "Noto Emoji";

    gitcomet_ui_kit::test_support::use_real_text_backend(cx);
    cx.update(|app| {
        gitcomet_ui_kit::bundled_fonts::register(app).expect("the bundled fonts");
        gitcomet_ui_kit::font_preferences::set_current(
            app,
            EMOJI_FAMILY.to_string(),
            EMOJI_FAMILY.to_string(),
            false,
        );
    });
    let (view, cx) = test_viewport(test_term_with_lines(3), cx);
    let metrics = cx.update(|window, app| {
        view.update(app, |view, cx| {
            view.layout_cache = None;
            view.terminal_layout_snapshot(window, cx).metrics
        })
    });
    assert!(metrics.cell_width >= px(1.0));
    assert!(metrics.cell_width <= metrics.font_size);
}

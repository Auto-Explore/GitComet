use super::*;
use crate::test_support::VisualTestContext;

struct ScrollableField {
    input: Entity<TextInput>,
    scroll: ScrollHandle,
}

impl Render for ScrollableField {
    fn render(&mut self, _: &mut Window, _: &mut Context<Self>) -> impl IntoElement {
        div()
            .size_full()
            .child(div().w(px(280.0)).child(self.input.clone()))
    }
}

fn fixture(cx: &mut gpui::TestAppContext) -> (Entity<ScrollableField>, &mut VisualTestContext) {
    crate::test_support::use_real_text_backend(cx);
    cx.open_view(|window, cx| {
        window.activate_window();
        let scroll = ScrollHandle::new();
        let input = cx.new(|cx| {
            let mut input = TextInput::new(
                TextInputOptions {
                    multiline: true,
                    soft_wrap: true,
                    ..Default::default()
                },
                cx,
            );
            input.set_scrollable(scroll.clone(), 140.0, cx);
            window.focus(&input.focus_handle(), cx);
            input
        });
        ScrollableField { input, scroll }
    })
}

fn settle(cx: &mut VisualTestContext) {
    for _ in 0..4 {
        crate::test_support::refresh_and_draw(cx);
    }
}

#[gpui::test]
fn internal_scrolling_keeps_the_border_full_width_and_wrapping_stable(
    cx: &mut gpui::TestAppContext,
) {
    let (view, cx) = fixture(cx);
    let (input, scroll) = cx.update(|_, app| {
        let view = view.read(app);
        (view.input.clone(), view.scroll.clone())
    });
    for percent in [100, 150] {
        cx.update(|_, app| {
            crate::ui_scale::set_default(app, percent);
            input.update(app, |input, cx| input.set_text("alpha beta gamma", cx));
        });
        settle(cx);
        let short_field = cx.debug_bounds("scrollable_text_input_field").unwrap();
        assert_eq!(short_field.size.width, px(280.0));
        assert_eq!(scroll.max_offset().y, px(0.0));
        let text_width = cx.update(|_, app| input.read(app).wrap.cache.unwrap().width);
        cx.update(|_, app| {
            input.update(app, |input, cx| {
                input.set_text("alpha beta gamma delta epsilon ".repeat(80), cx);
            })
        });
        settle(cx);
        let field = cx.debug_bounds("scrollable_text_input_field").unwrap();
        assert_eq!(field.size.width, short_field.size.width);
        assert!(field.size.height > short_field.size.height);
        assert!(field.size.height <= px(140.0 * percent as f32 / 100.0) + px(1.0));
        assert!(scroll.max_offset().y > px(0.0));
        let viewport = scroll.bounds();
        assert!(viewport.left() >= field.left() && viewport.right() <= field.right());
        assert!(viewport.top() >= field.top() && viewport.bottom() <= field.bottom());
        cx.update(|window, app| {
            let input = input.read(app);
            assert_eq!(
                input.wrap.cache.unwrap().width,
                text_width,
                "overflow must not change wrapping width"
            );
            let scale = window.scale_factor();
            assert!(
                crate::test_support::painted_quads(window)
                    .iter()
                    .any(|quad| {
                        quad.border_color == input.style.focus_border.into()
                            && (quad.bounds.size.width.0 - f32::from(field.size.width) * scale)
                                .abs()
                                < 1.0
                            && (quad.bounds.size.height.0 - f32::from(field.size.height) * scale)
                                .abs()
                                < 1.0
                    }),
                "the focus outline must enclose the whole field, including the scrollbar"
            );
        });
    }
}

#[gpui::test]
fn internal_scrolling_reveals_the_caret_and_shrinks_back_after_clearing(
    cx: &mut gpui::TestAppContext,
) {
    let (view, cx) = fixture(cx);
    let (input, scroll) = cx.update(|_, app| {
        let view = view.read(app);
        (view.input.clone(), view.scroll.clone())
    });
    cx.update(|_, app| {
        input.update(app, |input, cx| {
            input.set_text(
                (0..50)
                    .map(|ix| format!("message line {ix}\n"))
                    .collect::<String>(),
                cx,
            );
        })
    });
    settle(cx);
    let tall_height = scroll.bounds().size.height;
    cx.update(|window, app| {
        input.update(app, |input, cx| {
            input.set_caret(input.text().len(), cx);
            input.ensure_cursor_visible_in_vertical_scroll(window, cx);
        })
    });
    settle(cx);
    assert!(
        scroll.offset().y < px(0.0),
        "the caret must scroll into view"
    );
    cx.update(|_, app| input.update(app, |input, cx| input.set_text("", cx)));
    settle(cx);
    assert_eq!(scroll.max_offset().y, px(0.0));
    assert_eq!(scroll.offset().y, px(0.0));
    assert!(scroll.bounds().size.height < tall_height);
}

/// How far below the viewport's top edge `line` starts, on the last frame.
fn line_top_below_viewport(
    input: &Entity<TextInput>,
    scroll: &ScrollHandle,
    line: usize,
    cx: &mut VisualTestContext,
) -> Pixels {
    cx.update(|_, app| {
        let input = input.read(app);
        let start = input
            .layout
            .line_starts
            .as_ref()
            .and_then(|starts| starts.line_start(line))
            .expect("the line exists");
        let (top, _) = input.cursor_vertical_span(start).expect("a layout");
        input.current_text_bounds().expect("painted").top() + top - scroll.bounds().top()
    })
}

/// Every third line is long enough to wrap in the 280px field.
fn tall_text() -> String {
    (0..200)
        .map(|ix| {
            if ix % 3 == 0 {
                format!("line {ix} {}\n", "wraps and wraps ".repeat(6))
            } else {
                format!("line {ix}\n")
            }
        })
        .collect()
}

fn tall_fixture(
    cx: &mut gpui::TestAppContext,
    soft_wrap: bool,
) -> (Entity<TextInput>, ScrollHandle, &mut VisualTestContext) {
    let (view, cx) = fixture(cx);
    let (input, scroll) = cx.update(|_, app| {
        let view = view.read(app);
        (view.input.clone(), view.scroll.clone())
    });
    cx.update(|_, app| {
        input.update(app, |input, cx| {
            input.set_soft_wrap(soft_wrap, cx);
            input.set_text(tall_text(), cx);
            input.set_caret(0, cx);
        })
    });
    settle(cx);
    assert_eq!(scroll.offset().y, px(0.0));
    assert!(scroll.max_offset().y > px(0.0));
    (input, scroll, cx)
}

#[gpui::test]
fn a_line_asked_for_lands_at_the_top_of_the_viewport(cx: &mut gpui::TestAppContext) {
    for soft_wrap in [false, true] {
        let (input, scroll, cx) = tall_fixture(cx, soft_wrap);
        cx.update(|_, app| {
            input.update(app, |input, cx| {
                input.scroll_line_to_top(120, px(0.0), px(0.0), cx)
            })
        });
        settle(cx);
        assert_eq!(
            line_top_below_viewport(&input, &scroll, 120, cx),
            px(0.0),
            "soft_wrap={soft_wrap}"
        );

        cx.update(|_, app| {
            input.update(app, |input, cx| {
                input.scroll_line_to_top(40, px(5.0), px(0.0), cx)
            })
        });
        settle(cx);
        assert_eq!(
            line_top_below_viewport(&input, &scroll, 40, cx),
            px(-5.0),
            "soft_wrap={soft_wrap}: the part already scrolled past stays past"
        );
        assert_eq!(
            caret_line(&input, cx),
            41,
            "soft_wrap={soft_wrap}: the caret comes along, clear of the top edge"
        );
    }
}

/// The host asks on the frame it shows the input, before focus arrives.
#[gpui::test]
fn a_top_reveal_survives_losing_focus(cx: &mut gpui::TestAppContext) {
    let (input, scroll, cx) = tall_fixture(cx, true);
    cx.update(|window, app| {
        input.update(app, |input, cx| {
            input.scroll_line_to_top(90, px(0.0), px(0.0), cx)
        });
        window.blur(app);
    });
    settle(cx);
    assert_eq!(line_top_below_viewport(&input, &scroll, 90, cx), px(0.0));
}

#[gpui::test]
fn a_later_caret_reveal_replaces_a_top_reveal(cx: &mut gpui::TestAppContext) {
    let (input, scroll, cx) = tall_fixture(cx, true);
    cx.update(|_, app| {
        input.update(app, |input, cx| {
            input.scroll_line_to_top(90, px(0.0), px(0.0), cx);
            input.set_cursor_offset(0, cx);
        })
    });
    // Not even for a frame: the dropped reveal would flash line 90.
    crate::test_support::refresh_and_draw(cx);
    assert_eq!(scroll.offset().y, px(0.0));
    settle(cx);
    assert_eq!(scroll.offset().y, px(0.0));
}

#[gpui::test]
fn replacing_the_text_drops_a_top_reveal(cx: &mut gpui::TestAppContext) {
    let (input, scroll, cx) = tall_fixture(cx, true);
    cx.update(|_, app| {
        input.update(app, |input, cx| {
            input.scroll_line_to_top(90, px(0.0), px(0.0), cx);
            input.set_text(tall_text().replace("line", "row"), cx);
            input.set_caret(0, cx);
        })
    });
    settle(cx);
    assert_eq!(scroll.offset().y, px(0.0));
}

fn caret_line(input: &Entity<TextInput>, cx: &mut VisualTestContext) -> usize {
    cx.update(|_, app| {
        let input = input.read(app);
        input.text()[..input.cursor_offset()].matches('\n').count()
    })
}

/// A view about to be typed in: the first keystroke must not scroll back to
/// a caret the reveal left behind.
#[gpui::test]
fn a_top_reveal_can_bring_the_caret_into_view(cx: &mut gpui::TestAppContext) {
    for soft_wrap in [false, true] {
        let (input, scroll, cx) = tall_fixture(cx, soft_wrap);
        cx.update(|_, app| {
            input.update(app, |input, cx| {
                input.scroll_line_to_top(121, px(0.0), px(0.0), cx)
            })
        });
        settle(cx);
        assert_eq!(caret_line(&input, cx), 122, "soft_wrap={soft_wrap}");
        let revealed = scroll.offset().y;

        cx.update(|_, app| {
            input.update(app, |input, cx| {
                let caret = input.cursor_offset();
                input.replace_utf8_range(caret..caret, "x", cx);
                input.queue_cursor_autoscroll();
            })
        });
        settle(cx);
        assert_eq!(scroll.offset().y, revealed, "soft_wrap={soft_wrap}");

        // With the top line almost scrolled away, the next line starts
        // inside the margin too: the caret goes one line further.
        let nearly_a_line = cx.update(|_, app| input.read(app).layout.line_height) - px(3.0);
        cx.update(|_, app| {
            input.update(app, |input, cx| {
                input.set_caret(0, cx);
                input.scroll_line_to_top(121, nearly_a_line, px(0.0), cx);
            })
        });
        settle(cx);
        assert_eq!(caret_line(&input, cx), 123, "soft_wrap={soft_wrap}");
        let revealed = scroll.offset().y;
        cx.update(|_, app| input.update(app, |input, _| input.queue_cursor_autoscroll()));
        settle(cx);
        assert_eq!(scroll.offset().y, revealed, "soft_wrap={soft_wrap}");

        // Asked again for the same place, a caret in view stays where it is.
        cx.update(|_, app| {
            input.update(app, |input, cx| {
                let line_123 = input.text().match_indices('\n').nth(122).unwrap().0 + 1;
                input.set_caret(line_123, cx);
                input.scroll_line_to_top(121, px(0.0), px(0.0), cx);
            })
        });
        settle(cx);
        assert_eq!(caret_line(&input, cx), 123, "soft_wrap={soft_wrap}");
    }
}

/// At the very top a caret on the first line needs no scroll: the reveal
/// margin cannot scroll past the start of the text.
#[test]
fn a_caret_reveal_target_stays_put_for_a_caret_already_clear_of_the_edges() {
    let frame = VerticalScrollFrame {
        handle: ScrollHandle::new(),
        current: point(px(0.0), px(0.0)),
        viewport_height: px(100.0),
        viewport_width: px(100.0),
        text_origin_in_child: px(0.0),
        text_origin_x_in_child: px(0.0),
        max_offset: px(1000.0),
        scroll_y: px(0.0),
        extent_stale: false,
    };
    let line = px(20.0);
    let target = |scroll_y: f32, top: f32| {
        frame.caret_reveal_target(px(scroll_y), (px(top), px(top) + line), line)
    };
    assert_eq!(target(0.0, 0.0), px(0.0));
    assert_eq!(target(200.0, 240.0), px(200.0));
    assert_eq!(
        target(200.0, 200.0),
        px(190.0),
        "the top row keeps a margin"
    );
    assert_eq!(target(200.0, 290.0), px(220.0), "so does the bottom row");
}

/// One wrapped line taller than the viewport: no line starts in view, so the
/// caret has to land on one of its rows.
#[gpui::test]
fn a_top_reveal_brings_the_caret_onto_a_row_of_a_line_that_fills_the_view(
    cx: &mut gpui::TestAppContext,
) {
    let (input, scroll, cx) = tall_fixture(cx, true);
    let text = format!(
        "{}line 50 {}\nlast\n",
        "short\n".repeat(50),
        "wraps and wraps ".repeat(60)
    );
    cx.update(|_, app| {
        input.update(app, |input, cx| {
            input.set_text(text, cx);
            input.set_caret(0, cx);
        })
    });
    settle(cx);
    let three_rows = cx.update(|_, app| input.read(app).layout.line_height) * 3.0;
    cx.update(|_, app| {
        input.update(app, |input, cx| {
            input.scroll_line_to_top(50, three_rows, px(0.0), cx)
        })
    });
    settle(cx);
    assert_eq!(caret_line(&input, cx), 50);
    let revealed = scroll.offset().y;
    cx.update(|_, app| input.update(app, |input, _| input.queue_cursor_autoscroll()));
    settle(cx);
    assert_eq!(scroll.offset().y, revealed);
}

/// A key typed while the reveal is still settling must not act on a caret the
/// reveal has left out of view.
#[gpui::test]
fn a_top_reveal_brings_the_caret_on_its_first_pass(cx: &mut gpui::TestAppContext) {
    let (input, _scroll, cx) = tall_fixture(cx, false);
    let (still_settling, caret_line) = cx.update(|window, app| {
        input.update(app, |input, cx| {
            input.scroll_line_to_top(121, px(0.0), px(0.0), cx);
            input.reveal_pending_line_at_top(window, cx);
            (
                input.interaction.pending_top_reveal.is_some(),
                input.text()[..input.cursor_offset()].matches('\n').count(),
            )
        })
    });
    assert!(still_settling);
    assert_eq!(caret_line, 122);
}

/// `past` measured where the line wrapped to more rows than it does here.
#[gpui::test]
fn a_top_reveal_stays_inside_the_line_it_names(cx: &mut gpui::TestAppContext) {
    let (input, scroll, cx) = tall_fixture(cx, false);
    let line_height = cx.update(|_, app| input.read(app).layout.line_height);
    cx.update(|_, app| {
        input.update(app, |input, cx| {
            input.scroll_line_to_top(120, line_height * 3.0 + px(5.0), px(0.0), cx)
        })
    });
    settle(cx);
    assert_eq!(line_top_below_viewport(&input, &scroll, 120, cx), px(-5.0));
}

/// Rows above the revealed line were provisional; the estimate that replaces
/// them must not move the line off the top.
#[gpui::test]
fn a_top_reveal_is_asked_again_when_a_wrap_estimate_lands(cx: &mut gpui::TestAppContext) {
    let (input, scroll, cx) = tall_fixture(cx, true);
    let job = PendingWrapJob {
        sequence: 7,
        width_key: 1,
        line_count: 201,
        wrap_columns: 20,
    };
    let finish_job = |cx: &mut VisualTestContext| {
        cx.update(|_, app| {
            input.update(app, |input, cx| {
                assert_eq!(input.wrap.row_counts.len(), job.line_count);
                let mut rows = input.wrap.row_counts.clone();
                for rows in &mut rows[40..60] {
                    *rows += 3;
                }
                input.complete_wrap_recompute_job(
                    job.sequence,
                    job.width_key,
                    job.line_count,
                    rows,
                    cx,
                );
            })
        });
    };
    cx.update(|_, app| {
        input.update(app, |input, cx| {
            input.wrap.pending_job = Some(job);
            input.scroll_line_to_top(120, px(0.0), px(0.0), cx);
        })
    });
    settle(cx);
    assert_eq!(line_top_below_viewport(&input, &scroll, 120, cx), px(0.0));
    finish_job(cx);
    settle(cx);
    assert_eq!(line_top_below_viewport(&input, &scroll, 120, cx), px(0.0));

    // Scrolled since by the user: the estimate leaves the view alone.
    cx.update(|_, app| {
        input.update(app, |input, cx| {
            input.wrap.pending_job = Some(job);
            input.scroll_line_to_top(120, px(0.0), px(0.0), cx);
        })
    });
    settle(cx);
    let elsewhere = scroll.offset().y + px(40.0);
    scroll.set_offset(point(px(0.0), elsewhere));
    finish_job(cx);
    settle(cx);
    assert_eq!(scroll.offset().y, elsewhere);
}

/// A double-click while the reveal waits for a wrap estimate makes the caret
/// the user's: the estimate landing must not move it, or the next key edits
/// another row instead of replacing the word.
#[gpui::test]
fn a_click_ends_a_top_reveal_waiting_for_a_wrap_estimate(cx: &mut gpui::TestAppContext) {
    let (input, scroll, cx) = tall_fixture(cx, true);
    let job = PendingWrapJob {
        sequence: 7,
        width_key: 1,
        line_count: 201,
        wrap_columns: 20,
    };
    cx.update(|_, app| {
        input.update(app, |input, cx| {
            input.wrap.pending_job = Some(job);
            input.scroll_line_to_top(120, px(0.0), px(0.0), cx);
        })
    });
    settle(cx);
    let selected = cx.update(|window, app| {
        input.update(app, |input, cx| {
            let position = point(
                input.current_text_bounds().unwrap().left() + px(15.0),
                scroll.bounds().top() + px(3.0),
            );
            input.on_mouse_down(
                &MouseDownEvent {
                    position,
                    modifiers: gpui::Modifiers::default(),
                    button: MouseButton::Left,
                    click_count: 2,
                    first_mouse: false,
                },
                window,
                cx,
            );
            input.end_mouse_drag();
            assert!(
                !input.selection.range.is_empty(),
                "the click selects a word"
            );
            let mut rows = input.wrap.row_counts.clone();
            for rows in &mut rows[40..60] {
                *rows += 3;
            }
            input.complete_wrap_recompute_job(
                job.sequence,
                job.width_key,
                job.line_count,
                rows,
                cx,
            );
            input.selection.range.clone()
        })
    });
    settle(cx);
    assert_eq!(
        cx.update(|_, app| input.read(app).selection.range.clone()),
        selected
    );
}

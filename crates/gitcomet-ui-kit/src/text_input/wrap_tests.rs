use super::row_gaps::RowGaps;
use super::state::*;
use super::wrap::*;
use super::*;
use crate::test_support::refresh_and_draw as draw_frame;

struct WrappedInputView {
    input: Entity<TextInput>,
    scroll: ScrollHandle,
    width: Pixels,
}

#[gpui::test]
fn deferred_editor_face_reshapes_visible_input_and_rewraps_at_its_actual_width(
    cx: &mut gpui::TestAppContext,
) {
    struct Editors([Entity<TextInput>; 2]);
    impl Render for Editors {
        fn render(&mut self, _: &mut Window, _: &mut Context<Self>) -> impl IntoElement {
            div()
                .w(px(160.0))
                .flex()
                .flex_col()
                .font_family(crate::bundled_fonts::LILEX_FONT_FAMILY)
                .children(self.0.iter().cloned())
        }
    }

    crate::test_support::use_real_text_backend_with_startup_font(cx);
    let (view, cx) = cx.add_window_view(|_, app| {
        Editors([false, true].map(|soft_wrap| {
            app.new(|cx| {
                let mut input = TextInput::new(
                    TextInputOptions {
                        multiline: true,
                        chrome: TextInputChrome::None,
                        soft_wrap,
                        text_size: Some(16.0),
                        ..Default::default()
                    },
                    cx,
                );
                input.set_text("i".repeat(120), cx);
                input
            })
        }))
    });
    let dimensions = |cx: &mut gpui::VisualTestContext| {
        cx.update(|_, app| {
            let [plain, wrapped] = &view.read(app).0;
            let Some(TextInputLayout::Plain(lines)) = &plain.read(app).layout.last else {
                panic!("plain editor must have painted");
            };
            let wrapped = wrapped.read(app);
            (
                lines.get(0).unwrap().width,
                wrapped.wrap.row_counts[0],
                wrapped.layout.bounds.unwrap().size.height,
                wrapped.layout.line_height,
                wrapped.wrap.projection().generation(),
            )
        })
    };
    draw_frame(cx);
    let fallback = dimensions(cx);
    cx.update(|_, app| crate::bundled_fonts::register_after_first_frame(app).unwrap());
    crate::test_support::redraw(cx);
    let registered = dimensions(cx);
    assert!(registered.0 > fallback.0, "{fallback:?} -> {registered:?}");
    assert!(registered.1 > fallback.1, "{fallback:?} -> {registered:?}");
    assert_eq!(registered.2, registered.3 * registered.1 as f32);
    assert_ne!(registered.4, fallback.4);
    draw_frame(cx);
    assert_eq!(dimensions(cx), registered);
}

#[gpui::test]
fn typing_fifty_edits_in_a_four_mib_document_keeps_snapshots_lazy(cx: &mut gpui::TestAppContext) {
    crate::test_support::use_real_text_backend(cx);
    let row = format!("{:63}\n", "a line of source text with enough words to wrap");
    let text = row.repeat(65_536);
    assert_eq!(text.len(), 4 * 1024 * 1024);
    for wrapped in [false, true] {
        let (view, cx) = cx.add_window_view(WrappedInputView::new);
        cx.update(|_, app| {
            view.read(app)
                .input
                .clone()
                .update(app, |input, cx| input.set_soft_wrap(wrapped, cx));
        });
        let input = seed_wrapped_input(&view, cx, &text);
        cx.update(|window, app| {
            input.update(app, |input, cx| {
                let middle = text.len() / 2 + 4;
                input.set_selected_range(middle..middle, true, window, cx);
            })
        });
        cx.run_until_parked();
        draw_frame(cx);
        let mut samples = Vec::new();
        let mut flattened = 0u32;
        let mut indexed = 0u32;
        for ix in 0..55 {
            let started = std::time::Instant::now();
            cx.simulate_input("x");
            draw_frame(cx);
            let elapsed = started.elapsed();
            if ix >= 5 {
                samples.push(elapsed);
                cx.update(|_, app| {
                    let snapshot = input.read(app).text_snapshot();
                    flattened += u32::from(snapshot.is_materialized());
                    indexed += u32::from(snapshot.is_line_index_built());
                });
            }
        }
        samples.sort_unstable();
        cx.update(|_, app| assert_eq!(input.read(app).text_snapshot().len(), text.len() + 55));
        eprintln!(
            "4 MiB 50 edits soft_wrap={wrapped}: median {:?}, p95 {:?}, flattened {flattened}/50, indexed {indexed}/50",
            samples[25], samples[47]
        );
        assert_eq!(flattened, 0, "soft_wrap={wrapped}");
        assert_eq!(indexed, 0, "soft_wrap={wrapped}");
    }
}

impl WrappedInputView {
    fn new(window: &mut Window, cx: &mut Context<Self>) -> Self {
        window.activate();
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
            input.set_vertical_scroll_handle(Some(scroll.clone()));
            input
        });
        Self {
            input,
            scroll,
            width: px(280.0),
        }
    }
}

impl Render for WrappedInputView {
    fn render(&mut self, _window: &mut Window, _cx: &mut Context<Self>) -> impl IntoElement {
        div().size_full().child(
            div().w(self.width).child(
                crate::components::ScrollContainer::vertical(
                    "wrap_test_surface",
                    "wrap_test_scrollbar",
                    self.scroll.clone(),
                    px(140.0),
                )
                .render(AppTheme::gitcomet_dark(), self.input.clone()),
            ),
        )
    }
}

fn seed_wrapped_input(
    view: &Entity<WrappedInputView>,
    cx: &mut gpui::VisualTestContext,
    text: &str,
) -> Entity<TextInput> {
    let input = cx.update(|window, app| {
        let input = view.read(app).input.clone();
        input.update(app, |input, cx| {
            input.set_text(text.to_owned(), cx);
            input.set_caret(0, cx);
            window.focus(&input.focus_handle(), cx);
        });
        input
    });
    for _ in 0..4 {
        draw_frame(cx);
    }
    input
}

fn draw_and_assert_end_caret(
    input: &Entity<TextInput>,
    expected_text: &str,
    cx: &mut gpui::VisualTestContext,
) -> usize {
    for _ in 0..3 {
        draw_frame(cx);
    }
    cx.update(|window, app| {
        input.update(app, |input, cx| {
            assert_eq!(input.text(), expected_text);
            let TextInputLayout::Wrapped { lines, .. } = input.layout.last.as_ref().unwrap() else {
                panic!("wrapped layout")
            };
            let rows = (0..lines.len())
                .map(|ix| lines[ix].line_count())
                .sum::<usize>();
            let bounds = input.layout.bounds.unwrap();
            let line_height = input.layout.line_height;
            let expected_top = bounds.top() + line_height * (rows - 1) as f32;
            let end = input.text().encode_utf16().count();
            let ime = input
                .bounds_for_range(end..end, bounds, window, cx)
                .unwrap();
            assert_eq!(ime.top(), expected_top, "IME caret for {:?}", input.text());
            let scale = window.scale_factor();
            let caret = window
                .painted_quads()
                .into_iter()
                .find(|quad| {
                    quad.background == input.style.cursor.into()
                        && (quad.bounds.size.width.0 - scale).abs() < 0.01
                })
                .expect("focused input must paint its caret");
            // The painted caret has a 3 px inset within the visual row.
            assert!(
                (caret.bounds.origin.y.0 - f32::from(expected_top + px(3.0)) * scale).abs() <= 1.0,
                "painted caret for {:?}: {:?}, expected row {}",
                input.text(),
                caret.bounds,
                rows - 1
            );
            assert!(
                (caret.bounds.origin.x.0 - f32::from(ime.left()) * scale).abs() <= 1.0,
                "painted x {:?} must agree with IME {:?} within pixel snapping",
                caret.bounds,
                ime
            );
            rows
        })
    })
}

#[gpui::test]
fn wrapped_caret_follows_typing_deletion_history_and_resize(cx: &mut gpui::TestAppContext) {
    crate::test_support::use_real_text_backend(cx);
    let (view, cx) = cx.add_window_view(WrappedInputView::new);
    let input = seed_wrapped_input(&view, cx, "");
    cx.update(|_window, app| {
        input.update(app, |input, cx| {
            input.text_size = Some(13.0);
            cx.notify();
        });
        let width = input.read(app).layout.bounds.unwrap().size.width;
        view.update(app, |view, cx| {
            view.width += px(120.0) - width;
            cx.notify();
        });
    });
    for _ in 0..4 {
        draw_frame(cx);
    }
    let narrow_width = cx.update(|_, app| view.read(app).width);
    let message = "alpha beta gamma delta epsilon zeta eta theta iota kappa lambda mu";
    let mut rows_seen = [false; 4];
    for (start, character) in message.char_indices() {
        let end = start + character.len_utf8();
        cx.simulate_input(&message[start..end]);
        if character != ' ' {
            let rows = draw_and_assert_end_caret(&input, &message[..end], cx);
            if let Some(seen) = rows_seen.get_mut(rows - 1) {
                *seen = true;
            }
        }
    }
    assert!(
        rows_seen.into_iter().all(|seen| seen),
        "must type through four rows"
    );
    let shortened = "alpha beta gamma de";
    cx.update(|window, app| {
        input.update(app, |input, cx| {
            let end = input.text().encode_utf16().count();
            input.replace_text_in_range(Some(shortened.len()..end), "", window, cx);
        });
    });
    draw_and_assert_end_caret(&input, shortened, cx);
    cx.update(|window, app| input.update(app, |input, cx| input.undo(&Undo, window, cx)));
    draw_and_assert_end_caret(&input, message, cx);
    cx.update(|window, app| input.update(app, |input, cx| input.redo(&Redo, window, cx)));
    draw_and_assert_end_caret(&input, shortened, cx);
    for (width, rows) in [(px(240.0), 1), (narrow_width, 2)] {
        cx.update(|_window, app| {
            view.update(app, |view, cx| {
                view.width = width;
                cx.notify();
            })
        });
        assert_eq!(draw_and_assert_end_caret(&input, shortened, cx), rows);
    }
}

#[gpui::test]
fn reversed_ime_ranges_keep_multiline_text_and_row_caches_in_step(cx: &mut gpui::TestAppContext) {
    crate::test_support::use_real_text_backend(cx);
    let (view, cx) = cx.add_window_view(WrappedInputView::new);
    let original = "first é😀\nsecond\nthird\nfourth";
    for content_width in [false, true] {
        for composing in [false, true] {
            for end in [original.find("third").unwrap(), original.len()] {
                let input = seed_wrapped_input(&view, cx, original);
                cx.update(|window, app| {
                    input.update(app, |input, cx| {
                        input.set_content_width_layout(content_width);
                        let start = original.find('é').unwrap();
                        let reversed = input.offset_to_utf16(end)..input.offset_to_utf16(start);
                        input.drain_recent_utf8_edit_deltas();
                        if composing {
                            input.replace_and_mark_text_in_range(
                                Some(reversed),
                                "new 😀\ntext",
                                None,
                                window,
                                cx,
                            );
                        } else {
                            input.replace_text_in_range(Some(reversed), "new 😀\ntext", window, cx);
                        }
                        let mut expected = original.to_owned();
                        expected.replace_range(start..end, "new 😀\ntext");
                        assert_eq!(input.text(), expected);
                        assert_eq!(
                            input.wrap.row_counts.len(),
                            input.text_snapshot().line_count()
                        );
                        assert_eq!(
                            input.drain_recent_utf8_edit_deltas(),
                            vec![(start..end, start..start + "new 😀\ntext".len())]
                        );
                        if content_width {
                            assert_eq!(
                                input.content_width_cache.as_ref().unwrap().line_units.len(),
                                input.text_snapshot().line_count()
                            );
                        }
                        input.unmark_text(window, cx);
                    });
                });
                draw_frame(cx);
            }
        }
    }
}

#[gpui::test]
fn shrinking_wrap_estimates_fill_the_viewport_in_the_same_frame(cx: &mut gpui::TestAppContext) {
    crate::test_support::use_real_text_backend(cx);
    let (view, cx) = cx.add_window_view(WrappedInputView::new);
    let input = seed_wrapped_input(&view, cx, &"short line\n".repeat(300));
    cx.run_until_parked();
    cx.update(|_window, app| {
        input.update(app, |input, _| {
            // Model a pessimistic estimate before these lines have been shaped.
            // Each pass exposes another line as the previous one shrinks.
            input.wrap.row_counts.fill(40);
            input.wrap.invalidate_geometry();
            input.wrap.row_counts_current.fill(false);
            input.wrap.recompute_requested = false;
            input.wrap.pending_job = None;
            let rows = total_wrap_rows(&input.wrap.row_counts);
            input.wrap.cache.as_mut().unwrap().rows = rows;
            input.wrap.last_rows = Some(rows);
            input.interaction.pending_cursor_autoscroll = false;
        });
    });
    draw_frame(cx);
    cx.update(|_window, app| {
        let input = input.read(app);
        let viewport = view.read(app).scroll.bounds();
        let origin = input.layout.bounds.unwrap().top();
        let TextInputLayout::Wrapped { lines, y_offsets } = input.layout.last.as_ref().unwrap()
        else {
            panic!("wrapped layout")
        };
        let visible = visible_wrapped_line_range(
            y_offsets,
            input.layout.line_height,
            viewport.top() - origin,
            viewport.bottom() - origin,
            0,
        );
        assert!(
            visible.len() > 2,
            "fixture must expose more lines than the old two passes"
        );
        for line in visible {
            assert!(
                lines[line].len() > 0,
                "visible line {line} was left blank for this frame"
            );
        }
    });
}

#[gpui::test]
fn offscreen_wrapped_edits_keep_measured_height_until_current_text_is_shaped(
    cx: &mut gpui::TestAppContext,
) {
    crate::test_support::use_real_text_backend(cx);
    let (view, cx) = cx.add_window_view(WrappedInputView::new);
    let paragraph = format!("{}\n", "aaaaaaa bbbbbbb ccccccc ".repeat(12));
    let input = seed_wrapped_input(&view, cx, &paragraph.repeat(60));
    let measured = cx.update(|_window, app| input.read(app).wrap.row_counts[0]);
    cx.update(|window, app| {
        input.update(app, |input, cx| {
            let (font, size) = input.wrap.row_counts_font.as_ref().unwrap();
            let _ = font;
            let estimate = estimate_wrap_rows_for_line(
                &paragraph,
                wrap_columns_for_width(input.wrap.row_counts_width.unwrap(), *size),
                TEXT_INPUT_WRAP_TAB_STOP_COLUMNS,
            );
            assert_ne!(
                estimate, measured,
                "fixture must distinguish shaping from estimation"
            );
            let at = input.text_snapshot().line_range(30).start;
            input.set_selected_range(at..at, true, window, cx);
        });
    });
    for _ in 0..8 {
        draw_frame(cx);
    }
    let baseline = cx.update(|_window, app| view.read(app).scroll.offset());
    for step in 0..4 {
        cx.update(|_window, app| {
            input.update(app, |input, cx| {
                input.replace_utf8_range_preserving_view(
                    0..1,
                    if step % 2 == 0 { "b" } else { "a" },
                    cx,
                );
            });
        });
        for frame in 0..3 {
            draw_frame(cx);
            cx.update(|_window, app| {
                assert_eq!(
                    input.read(app).wrap.row_counts[0],
                    measured,
                    "offscreen edit {step}, frame {frame}"
                );
                assert_eq!(view.read(app).scroll.offset(), baseline);
            });
        }
    }
}

#[gpui::test]
fn wrapped_reveals_survive_multiple_destination_layout_corrections(cx: &mut gpui::TestAppContext) {
    crate::test_support::use_real_text_backend(cx);
    let (view, cx) = cx.add_window_view(WrappedInputView::new);
    let paragraph = format!("{}\n", "aaaaaaa bbbbbbb ccccccc ".repeat(12));
    for eof in [true, false] {
        let input = seed_wrapped_input(&view, cx, &paragraph.repeat(300));
        cx.run_until_parked();
        cx.update(|_window, app| {
            view.read(app).scroll.set_offset(point(px(0.0), px(-400.0)));
            input.update(app, |input, _| {
                // A foreground estimate may stop before reaching the target.
                input.wrap.row_counts.fill(1);
                input.wrap.invalidate_geometry();
                input.wrap.row_counts_current.fill(false);
                input.wrap.recompute_requested = false;
                input.wrap.pending_job = None;
                let rows = input.wrap.row_counts.len();
                input.wrap.cache.as_mut().unwrap().rows = rows;
                input.wrap.last_rows = Some(rows);
            });
        });
        cx.update(|window, app| {
            input.update(app, |input, cx| {
                if eof {
                    input.document_end(&DocumentEnd, window, cx);
                } else {
                    let at = input.text_snapshot().line_range(260).start + 30;
                    input.set_selected_range(at..at + 5, true, window, cx);
                }
            });
        });
        for _ in 0..16 {
            draw_frame(cx);
        }
        cx.update(|_window, app| {
            let input = input.read(app);
            let viewport = view.read(app).scroll.bounds();
            let origin = input.layout.bounds.unwrap().top();
            let (top, bottom) = input.cursor_vertical_span(input.cursor_offset()).unwrap();
            assert!(
                origin + top >= viewport.top() - px(1.0)
                    && origin + bottom <= viewport.bottom() + px(1.0),
                "eof={eof}: caret {:?}..{:?}, viewport {viewport:?}",
                origin + top,
                origin + bottom
            );
            assert!(
                !input.interaction.pending_cursor_autoscroll,
                "reveal must settle"
            );
        });
    }
}

#[gpui::test]
fn waiting_for_wrap_layout_does_not_exhaust_destination_reveals(cx: &mut gpui::TestAppContext) {
    crate::test_support::use_real_text_backend(cx);
    let (view, cx) = cx.add_window_view(WrappedInputView::new);
    let paragraph = format!("{}\n", "aaaaaaa bbbbbbb ccccccc ".repeat(12));
    let input = seed_wrapped_input(&view, cx, &paragraph.repeat(300));
    cx.run_until_parked();
    cx.update(|_window, app| view.read(app).scroll.set_offset(point(px(0.0), px(-800.0))));
    for _ in 0..3 {
        draw_frame(cx);
    }
    cx.update(|window, app| {
        input.update(app, |input, cx| {
            input.document_end(&DocumentEnd, window, cx);
            // Exercise the state after shaping updates the height, while the
            // parent still reports its earlier scroll extent. Waiting here
            // must not spend the attempts needed after scrolling to EOF.
            input.layout.bounds.as_mut().unwrap().size.height -= input.layout.line_height;
            for _ in 0..TEXT_INPUT_CURSOR_AUTOSCROLL_RETRIES {
                input.ensure_cursor_visible_in_vertical_scroll(window, cx);
            }
        });
    });
    for _ in 0..12 {
        draw_frame(cx);
    }
    cx.update(|_window, app| {
        let input = input.read(app);
        let viewport = view.read(app).scroll.bounds();
        let origin = input.layout.bounds.unwrap().top();
        let (top, bottom) = input.cursor_vertical_span(input.cursor_offset()).unwrap();
        assert!(
            origin + top >= viewport.top() - px(1.0)
                && origin + bottom <= viewport.bottom() + px(1.0),
            "caret {:?}..{:?}, viewport {viewport:?}",
            origin + top,
            origin + bottom
        );
        assert!(!input.interaction.pending_cursor_autoscroll);
    });
}

#[gpui::test]
fn wrapped_highlight_updates_preserve_measured_height(cx: &mut gpui::TestAppContext) {
    crate::test_support::use_real_text_backend(cx);
    let (view, cx) = cx.add_window_view(WrappedInputView::new);
    let text = "a paragraph with several words ".repeat(80);
    let input = seed_wrapped_input(&view, cx, &text);
    cx.update(|_window, app| {
        input.update(app, |input, cx| {
            let rows = input.wrap.row_counts.clone();
            assert!(rows[0] > 1, "fixture must actually wrap: {rows:?}");
            let height = input.wrap.last_rows;
            let highlights = vec![(
                0..1,
                gpui::HighlightStyle {
                    background_color: Some(gpui::hsla(0.1, 0.5, 0.5, 1.0)),
                    ..Default::default()
                },
            )];
            input.set_highlights(highlights, cx);
            assert_eq!(input.wrap.row_counts, rows);
            assert_eq!(input.wrap.last_rows, height);
            input.set_highlight_provider_with_key(
                1,
                HighlightProvider::from_fn(|_| Vec::new()),
                input.content.len(),
                cx,
            );
            assert_eq!(input.wrap.row_counts, rows);
            assert_eq!(input.wrap.last_rows, height);
            input.note_provider_highlights_changed();
            assert_eq!(input.wrap.row_counts, rows);
            assert_eq!(input.wrap.last_rows, height);
        });
    });
}

#[gpui::test]
fn wrapped_typing_and_highlight_rebinding_keep_every_frame_stable(cx: &mut gpui::TestAppContext) {
    crate::test_support::use_real_text_backend(cx);
    let (view, cx) = cx.add_window_view(WrappedInputView::new);
    let paragraph = "words with room for editing ".repeat(12);
    let text = (0..60)
        .map(|_| paragraph.as_str())
        .collect::<Vec<_>>()
        .join("\n");
    let input = seed_wrapped_input(&view, cx, &text);
    cx.update(|window, app| {
        input.update(app, |input, cx| {
            let cursor = input.text_snapshot().line_range(20).start + 2;
            input.set_selected_range(cursor..cursor, true, window, cx);
        });
    });
    for _ in 0..4 {
        draw_frame(cx);
    }
    cx.update(|_window, app| {
        let scroll = view.read(app).scroll.clone();
        let input = input.read(app);
        let (top, _) = input.cursor_vertical_span(input.cursor_offset()).unwrap();
        scroll.set_offset(point(px(0.0), -(top - px(40.0))));
    });
    for _ in 0..3 {
        draw_frame(cx);
    }
    let (offset, width, rows) = cx.update(|_window, app| {
        let input = input.read(app);
        assert!(input.wrap.row_counts[20] > 1);
        (
            view.read(app).scroll.offset(),
            input.layout.bounds.unwrap().size.width,
            input.wrap.row_counts.clone(),
        )
    });
    assert!(offset.y < px(0.0));

    for step in 0..12 {
        cx.update(|window, app| {
            input.update(app, |input, cx| {
                match step % 6 {
                    0 => input.replace_text_in_range(None, "x", window, cx),
                    1 => input.backspace(&Backspace, window, cx),
                    2 => input.undo(&Undo, window, cx),
                    3 => input.redo(&Redo, window, cx),
                    4 => input.replace_and_mark_text_in_range(None, "x", None, window, cx),
                    _ => {
                        input.unmark_text(window, cx);
                        input.backspace(&Backspace, window, cx);
                    }
                }
                input.set_highlight_provider_with_key(
                    step + 1,
                    HighlightProvider::from_fn(|_| Vec::new()),
                    input.content.len(),
                    cx,
                );
            });
        });
        for frame in 0..4 {
            draw_frame(cx);
            cx.update(|_window, app| {
                let actual = view.read(app).scroll.offset();
                assert!(
                    (actual.y - offset.y).abs() <= px(1.0),
                    "step {step}, frame {frame}: {offset:?} -> {actual:?}"
                );
                assert_eq!(actual.x, px(0.0));
                let input = input.read(app);
                assert_eq!(input.layout.bounds.unwrap().size.width, width);
                assert_eq!(
                    input.wrap.row_counts, rows,
                    "fixture edits must not add a wrapped row"
                );
            });
        }
    }
}

#[gpui::test]
fn wrapped_document_end_reveals_the_caret_after_destination_rows_are_measured(
    cx: &mut gpui::TestAppContext,
) {
    crate::test_support::use_real_text_backend(cx);
    let (view, cx) = cx.add_window_view(WrappedInputView::new);
    let paragraph = format!("{}\n", "aaaaaaa bbbbbbb ccccccc ".repeat(12));
    let input = seed_wrapped_input(&view, cx, &paragraph.repeat(300));
    cx.run_until_parked();
    cx.update(|_window, app| {
        view.read(app).scroll.set_offset(point(px(0.0), px(-800.0)));
    });
    for _ in 0..3 {
        draw_frame(cx);
    }
    cx.update(|window, app| {
        input.update(app, |input, cx| {
            input.document_end(&DocumentEnd, window, cx);
        });
    });
    for _ in 0..8 {
        draw_frame(cx);
    }
    let offset = cx.update(|_window, app| {
        let input = input.read(app);
        let viewport = view.read(app).scroll.bounds();
        let bounds = input.layout.bounds.unwrap();
        let (top, bottom) = input.cursor_vertical_span(input.cursor_offset()).unwrap();
        assert!(
            bounds.top() + top >= viewport.top() - px(1.0)
                && bounds.top() + bottom <= viewport.bottom() + px(1.0),
            "EOF caret must remain visible after wrapping settles: caret {:?}..{:?}, viewport {viewport:?}",
            bounds.top() + top,
            bounds.top() + bottom,
        );
        assert!(!input.interaction.pending_cursor_autoscroll);
        view.read(app).scroll.offset()
    });
    for _ in 0..3 {
        draw_frame(cx);
        cx.update(|_window, app| assert_eq!(view.read(app).scroll.offset(), offset));
    }
}

#[gpui::test]
fn wrapped_message_width_is_stable_when_vertical_overflow_starts(cx: &mut gpui::TestAppContext) {
    crate::test_support::use_real_text_backend(cx);
    let (view, cx) = cx.add_window_view(WrappedInputView::new);
    let input = seed_wrapped_input(&view, cx, "short");
    let width = cx.update(|_window, app| {
        assert_eq!(view.read(app).scroll.max_offset().y, px(0.0));
        input.read(app).layout.bounds.unwrap().size.width
    });
    cx.update(|window, app| {
        input.update(app, |input, cx| {
            input.replace_text_in_range(None, &"\nanother line".repeat(30), window, cx);
        });
    });
    for _ in 0..4 {
        draw_frame(cx);
        cx.update(|_window, app| {
            assert_eq!(input.read(app).layout.bounds.unwrap().size.width, width)
        });
    }
    cx.update(|_window, app| assert!(view.read(app).scroll.max_offset().y > px(0.0)));
}

#[gpui::test]
fn wrapped_font_and_viewport_changes_reflow_then_settle(cx: &mut gpui::TestAppContext) {
    crate::test_support::use_real_text_backend(cx);
    let (view, cx) = cx.add_window_view(WrappedInputView::new);
    let input = seed_wrapped_input(&view, cx, &"several words ".repeat(80));
    let mut previous_rows = cx.update(|_window, app| input.read(app).wrap.row_counts[0]);
    assert!(previous_rows > 1);
    for font_change in [false, true] {
        cx.update(|_window, app| {
            view.update(app, |view, cx| {
                if font_change {
                    let mut appearance = crate::appearance::current(cx);
                    appearance.ui_font_size_px = 24;
                    crate::globals::set(cx, appearance);
                } else {
                    view.width = px(180.0);
                }
                cx.notify();
            });
        });
        for _ in 0..4 {
            draw_frame(cx);
        }
        let rows = cx.update(|_window, app| input.read(app).wrap.row_counts[0]);
        assert!(
            rows > previous_rows,
            "font change {font_change}: expected more rows than {previous_rows}, got {rows}"
        );
        for _ in 0..3 {
            draw_frame(cx);
            cx.update(|_window, app| assert_eq!(input.read(app).wrap.row_counts[0], rows));
        }
        previous_rows = rows;
    }
}

#[gpui::test]
fn wrap_estimates_do_not_replace_current_rows_on_small_or_large_documents(
    cx: &mut gpui::TestAppContext,
) {
    crate::test_support::use_real_text_backend(cx);
    let (view, cx) = cx.add_window_view(WrappedInputView::new);
    let input = seed_wrapped_input(&view, cx, "seed");
    for count in [20, TEXT_INPUT_WRAP_SYNC_LINE_THRESHOLD + 20] {
        cx.update(|_window, app| {
            input.update(app, |input, cx| {
                let text = "word ".repeat(100) + "\n";
                input.set_text(text.repeat(count), cx);
                let snapshot = input.text_snapshot();
                let starts = snapshot.shared_line_starts();
                let count = starts.len();
                input.wrap.row_counts = vec![1; count];
                input.wrap.row_counts_current = vec![false; count];
                input.set_measured_wrap_rows(0, 7);
                input.request_wrap_recompute();
                input.maybe_recompute_wrap_rows(
                    snapshot.as_ref(),
                    &starts,
                    px(200.0),
                    px(16.0),
                    count,
                    cx,
                );
                assert_eq!(input.wrap.row_counts[0], 7);
                input.set_measured_wrap_rows(1, 9);
                input.maybe_recompute_wrap_rows(
                    snapshot.as_ref(),
                    &starts,
                    px(200.0),
                    px(16.0),
                    count,
                    cx,
                );
                assert_eq!(
                    input.wrap.row_counts[1], 9,
                    "an idle frame must retain measured rows"
                );
                if let Some(job) = input.wrap.pending_job {
                    let before = input.wrap_projection(count);
                    let offsets = input
                        .wrap
                        .offsets(px(18.), Pixels::ZERO, &RowGaps::default());
                    input.complete_wrap_recompute_job(
                        job.sequence,
                        job.width_key,
                        count,
                        vec![3; count],
                        cx,
                    );
                    assert_eq!(&input.wrap.row_counts[..3], &[7, 9, 3]);
                    let after = input.wrap_projection(count);
                    assert_ne!(after.generation(), before.generation());
                    assert_eq!(&after.line_starts()[..4], &[0, 7, 16, 19]);
                    let measured = input
                        .wrap
                        .offsets(px(18.), Pixels::ZERO, &RowGaps::default());
                    assert!(!Arc::ptr_eq(&offsets, &measured));
                    assert_eq!(measured[3], px(19. * 18.));
                }
            });
        });
    }
}

#[gpui::test]
fn wrapped_edits_rebase_rows_and_pending_dirty_ranges(cx: &mut gpui::TestAppContext) {
    crate::test_support::use_real_text_backend(cx);
    let (view, cx) = cx.add_window_view(WrappedInputView::new);
    let input = seed_wrapped_input(&view, cx, "alpha\nbeta\ngamma\ndelta");
    cx.update(|window, app| {
        input.update(app, |input, cx| {
            input.wrap.row_counts = vec![2, 3, 4, 5];
            input.wrap.row_counts_current = vec![true; 4];
            // Two changes before the next frame: the later dirty line must move
            // along with its text when a preceding line gains a newline.
            input.replace_utf8_range(12..12, "x", cx);
            input.replace_utf8_range(2..2, "\n", cx);
            assert_eq!(&input.wrap.row_counts[2..], &[3, 4, 5]);
            assert_eq!(input.take_normalized_wrap_dirty_ranges(5), vec![0..2, 3..4]);
            input.undo(&Undo, window, cx);
            assert_eq!(&input.wrap.row_counts[1..], &[3, 4, 5]);
            input.redo(&Redo, window, cx);
            assert_eq!(&input.wrap.row_counts[2..], &[3, 4, 5]);
            // An IME update uses the same edit bookkeeping.
            input.replace_and_mark_text_in_range(Some(0..1), "é\n", None, window, cx);
            assert_eq!(&input.wrap.row_counts[3..], &[3, 4, 5]);
            input.unmark_text(window, cx);
        });
    });
}

#[gpui::test]
fn wrapped_background_results_cannot_overwrite_edits_or_changed_line_indices(
    cx: &mut gpui::TestAppContext,
) {
    crate::test_support::use_real_text_backend(cx);
    let (view, cx) = cx.add_window_view(WrappedInputView::new);
    let input = seed_wrapped_input(&view, cx, "alpha\nbeta\ngamma");
    cx.update(|_window, app| {
        input.update(app, |input, cx| {
            input.wrap.row_counts = vec![2, 3, 4];
            input.wrap.row_counts_current = vec![false; 3];
            let job = PendingWrapJob {
                sequence: 40,
                width_key: 200,
                line_count: 3,
                wrap_columns: 20,
            };
            input.wrap.pending_job = Some(job);
            input.replace_utf8_range(7..7, "typed", cx);
            input.complete_wrap_recompute_job(40, 200, 3, vec![1; 3], cx);
            assert_eq!(
                input.wrap.row_counts,
                vec![1, 3, 1],
                "edited row stays provisional until current text is shaped"
            );
            input.wrap.pending_job = Some(job);
            input.replace_utf8_range(0..0, "\n", cx);
            let rows = input.wrap.row_counts.clone();
            input.complete_wrap_recompute_job(40, 200, 3, vec![99; 3], cx);
            assert_eq!(input.wrap.row_counts, rows);
            assert_eq!(rows.len(), 4);
            assert!(input.wrap.recompute_requested);
        });
    });
}

/// Exercise the platform's actual font shaper without opening a desktop window.
#[cfg(target_os = "linux")]
#[test]
fn wrapped_real_font_typing_is_stable_at_normal_and_enlarged_scale() {
    let platform = gpui_platform::current_platform(true);
    for percent in [100, 150] {
        let mut cx = gpui::HeadlessAppContext::new(platform.text_system());
        let window = cx
            .open_window(size(px(640.0), px(480.0)), |window, app| {
                crate::ui_scale::set_default(app, percent);
                crate::ui_scale::apply_to_window(window, percent);
                app.new(|cx| {
                    let mut view = WrappedInputView::new(window, cx);
                    view.width = px(280.0 * percent as f32 / 100.0);
                    view
                })
            })
            .unwrap();
        let (input, scroll) = cx
            .update_window(window.into(), |root, window, app| {
                let root = root.downcast::<WrappedInputView>().unwrap();
                let input = root.read(app).input.clone();
                let scroll = root.read(app).scroll.clone();
                input.update(app, |input, cx| {
                    input.set_text(
                        format!("{}end\n", "alpha beta gamma delta ".repeat(11)).repeat(30),
                        cx,
                    );
                    input.set_caret(0, cx);
                    window.focus(&input.focus_handle(), cx);
                });
                (input, scroll)
            })
            .unwrap();
        let draw = |cx: &mut gpui::HeadlessAppContext| {
            cx.update_window(window.into(), |_, window, app| {
                window.refresh();
                let _ = window.draw(app);
            })
            .unwrap();
            cx.run_until_parked();
        };
        for _ in 0..4 {
            draw(&mut cx);
        }
        cx.update_window(window.into(), |_, window, app| {
            input.update(app, |input, cx| {
                assert!(input.wrap.row_counts[0] > 1);
                let cursor = input.text_snapshot().line_range(10).start + 2;
                input.set_selected_range(cursor..cursor, true, window, cx);
            });
        })
        .unwrap();
        for _ in 0..4 {
            draw(&mut cx);
        }
        cx.update(|app| {
            let input = input.read(app);
            let (top, _) = input.cursor_vertical_span(input.cursor_offset()).unwrap();
            scroll.set_offset(point(px(0.0), -(top - px(40.0))));
        });
        for _ in 0..3 {
            draw(&mut cx);
        }
        let baseline = scroll.offset();
        assert!(baseline.y < px(0.0));
        for step in 0..6 {
            cx.update_window(window.into(), |_, window, app| {
                input.update(app, |input, cx| {
                    if step % 2 == 0 {
                        input.replace_text_in_range(None, "x", window, cx);
                    } else {
                        input.backspace(&Backspace, window, cx);
                    }
                    input.set_highlight_provider_with_key(
                        step + 1,
                        HighlightProvider::from_fn(|_| Vec::new()),
                        input.content.len(),
                        cx,
                    );
                });
            })
            .unwrap();
            for frame in 0..4 {
                draw(&mut cx);
                let actual = scroll.offset();
                assert_eq!(actual.x, px(0.0));
                assert!(
                    (actual.y - baseline.y).abs() <= px(1.0),
                    "scale {percent}%, step {step}, frame {frame}: {baseline:?} -> {actual:?}"
                );
            }
        }
    }
}

fn painted_rows_and_height(
    input: &Entity<TextInput>,
    cx: &mut gpui::VisualTestContext,
) -> (usize, Pixels) {
    cx.update(|_window, app| {
        let input = input.read(app);
        assert!(matches!(
            input.layout.last,
            Some(TextInputLayout::Wrapped { .. })
        ));
        let rows = input
            .wrap
            .cache
            .expect("wrap height for the painted layout")
            .rows;
        let height = input.layout.bounds.unwrap().size.height;
        (rows, height)
    })
}

fn assert_height_fits_painted_rows(
    input: &Entity<TextInput>,
    cx: &mut gpui::VisualTestContext,
    context: &str,
) -> usize {
    let (rows, height) = painted_rows_and_height(input, cx);
    let line_height = cx.update(|_window, app| input.read(app).layout.line_height);
    assert!(
        (height - line_height * rows as f32).abs() <= px(0.5),
        "{context}: painted {rows} rows into a field laid out {height:?} tall"
    );
    rows
}

/// Unlike `draw_frame`, draws only frames the window requested.
fn draw_requested_frames(cx: &mut gpui::VisualTestContext) {
    for _ in 0..16 {
        cx.run_until_parked();
        if cx.update(|window, app| window.simulate_next_frame(app)) == 0 {
            return;
        }
    }
    panic!("text input kept requesting frames");
}

#[gpui::test]
fn wrapped_height_follows_typing_in_the_frame_that_paints_it(cx: &mut gpui::TestAppContext) {
    crate::test_support::use_real_text_backend(cx);
    let (view, cx) = cx.add_window_view(WrappedInputView::new);
    let input = seed_wrapped_input(&view, cx, "");
    let message =
        "Fix the commit box so it grows with its text while typing fast or pasting a long message";
    let mut max_rows = 0;
    for (start, character) in message.char_indices() {
        let end = start + character.len_utf8();
        cx.simulate_input(&message[start..end]);
        let rows = assert_height_fits_painted_rows(
            &input,
            cx,
            &format!("after typing {:?}", &message[..end]),
        );
        max_rows = max_rows.max(rows);
    }
    assert!(max_rows >= 3, "fixture must wrap onto several rows");
    cx.update(|_window, app| assert_eq!(input.read(app).text(), message));

    for _ in 0..message.len() {
        cx.update(|window, app| {
            input.update(app, |input, cx| input.backspace(&Backspace, window, cx));
        });
        assert_height_fits_painted_rows(&input, cx, "after deleting");
    }
    cx.update(|_window, app| assert_eq!(input.read(app).text(), ""));
}

#[gpui::test]
fn wrapped_height_follows_a_paste_in_the_frame_that_paints_it(cx: &mut gpui::TestAppContext) {
    crate::test_support::use_real_text_backend(cx);
    let (view, cx) = cx.add_window_view(WrappedInputView::new);
    let input = seed_wrapped_input(&view, cx, "");
    let pasted = "Subject line\n\nA body paragraph long enough to wrap onto a second row";
    cx.update(|window, app| {
        input.update(app, |input, cx| {
            input.replace_text_in_range(None, pasted, window, cx);
        });
    });
    let rows = assert_height_fits_painted_rows(&input, cx, "after pasting");
    assert!(rows > 3, "fixture must wrap a pasted line: {rows} rows");
    cx.update(|_window, app| {
        assert_eq!(
            view.read(app).scroll.max_offset().y,
            px(0.0),
            "fixture must fit without scrolling"
        );
    });
    draw_requested_frames(cx);
    assert_eq!(assert_height_fits_painted_rows(&input, cx, "settled"), rows);
}

#[gpui::test]
fn wrapped_height_measured_during_paint_is_applied_by_a_requested_frame(
    cx: &mut gpui::TestAppContext,
) {
    crate::test_support::use_real_text_backend(cx);
    let (view, cx) = cx.add_window_view(WrappedInputView::new);
    let input = seed_wrapped_input(&view, cx, "alpha beta gamma delta epsilon zeta eta theta");
    let wide_rows = assert_height_fits_painted_rows(&input, cx, "seeded");
    cx.update(|_window, app| {
        view.update(app, |view, cx| {
            view.width = px(140.0);
            cx.notify();
        });
    });
    draw_requested_frames(cx);
    let narrow_rows = assert_height_fits_painted_rows(&input, cx, "after narrowing");
    assert!(narrow_rows > wide_rows, "{wide_rows} -> {narrow_rows} rows");
}

#[gpui::test]
fn wrapped_paste_reveals_the_caret_without_another_event(cx: &mut gpui::TestAppContext) {
    crate::test_support::use_real_text_backend(cx);
    let (view, cx) = cx.add_window_view(WrappedInputView::new);
    let input = seed_wrapped_input(&view, cx, "");
    let pasted = "a pasted line of a long commit message\n".repeat(20);
    cx.update(|window, app| {
        input.update(app, |input, cx| {
            input.replace_text_in_range(None, &pasted, window, cx);
        });
    });
    draw_requested_frames(cx);
    cx.update(|_window, app| {
        let input = input.read(app);
        let viewport = view.read(app).scroll.bounds();
        let origin = input.layout.bounds.unwrap().top();
        let (top, bottom) = input.cursor_vertical_span(input.cursor_offset()).unwrap();
        assert!(view.read(app).scroll.max_offset().y > px(0.0));
        assert!(
            origin + top >= viewport.top() - px(1.0)
                && origin + bottom <= viewport.bottom() + px(1.0),
            "caret {:?}..{:?}, viewport {viewport:?}",
            origin + top,
            origin + bottom
        );
    });
}

/// Reads row counts while rendering, like the editor gutters.
struct GutterView {
    input: Entity<TextInput>,
    rendered_rows: Vec<usize>,
    projection: WrapProjection,
}

impl Render for GutterView {
    fn render(&mut self, _window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        self.rendered_rows = self.input.read(cx).wrap_row_counts().to_vec();
        self.projection = self
            .input
            .read(cx)
            .wrap_projection(self.rendered_rows.len());
        div().w(px(280.0)).child(self.input.clone())
    }
}

struct CachedGutterHost {
    gutter: Entity<GutterView>,
}

impl Render for CachedGutterHost {
    fn render(&mut self, _window: &mut Window, _cx: &mut Context<Self>) -> impl IntoElement {
        div().size_full().child(
            gpui::AnyView::from(self.gutter.clone()).cached(gpui::StyleRefinement::default()),
        )
    }
}

fn mount_cached_gutter(
    cx: &mut gpui::TestAppContext,
) -> (
    Entity<CachedGutterHost>,
    Entity<GutterView>,
    Entity<TextInput>,
    &mut gpui::VisualTestContext,
) {
    crate::test_support::use_real_text_backend(cx);
    let (host, cx) = cx.add_window_view(|window, cx| {
        window.activate();
        let input = cx.new(|cx| {
            TextInput::new(
                TextInputOptions {
                    multiline: true,
                    soft_wrap: true,
                    ..Default::default()
                },
                cx,
            )
        });
        let gutter = cx.new(|_| GutterView {
            input,
            rendered_rows: Vec::new(),
            projection: Default::default(),
        });
        CachedGutterHost { gutter }
    });
    let (gutter, input) = cx.update(|window, app| {
        let gutter = host.read(app).gutter.clone();
        let input = gutter.read(app).input.clone();
        input.update(app, |input, cx| {
            input.set_text("alpha beta gamma delta".to_owned(), cx);
            input.set_caret(input.text().len(), cx);
            window.focus(&input.focus_handle(), cx);
        });
        (gutter, input)
    });
    for _ in 0..4 {
        draw_frame(cx);
    }
    draw_requested_frames(cx);
    (host, gutter, input, cx)
}

#[gpui::test]
fn a_wrap_correction_can_move_line_numbers_without_changing_height(cx: &mut gpui::TestAppContext) {
    let (_host, gutter, input, cx) = mount_cached_gutter(cx);
    cx.update(|_, app| {
        input.update(app, |input, cx| {
            input.set_text(format!("short\n{}", "several words ".repeat(6)), cx);
        })
    });
    draw_frame(cx);
    draw_requested_frames(cx);
    let original = cx.update(|_, app| {
        input.update(app, |input, cx| {
            let measured = input.wrap.row_counts.clone();
            assert_eq!(measured[0], 1);
            assert!(measured[1] > 1);
            // Off-screen estimates can be too high and too low by the same amount.
            input.wrap.row_counts.swap(0, 1);
            input.wrap.invalidate_geometry();
            input.wrap.row_counts_current.fill(false);
            input.wrap.recompute_requested = false;
            input.wrap.pending_job = None;
            input.interaction.pending_cursor_autoscroll = false;
            cx.notify();
            measured
        })
    });
    cx.run_until_parked();
    let requested = cx.update(|window, app| window.simulate_next_frame(app));
    assert!(
        requested > 0,
        "a corrected line number must request a frame"
    );
    draw_requested_frames(cx);
    cx.update(|_, app| {
        assert_eq!(input.read(app).wrap_row_counts(), original);
        let last = gutter.read(app);
        assert_eq!(last.rendered_rows, original);
        assert_eq!(last.projection.line_for_visual_row(1), (1, false));
    });
}

#[gpui::test]
fn typing_within_a_row_reuses_measured_line_starts_and_pixel_offsets(
    cx: &mut gpui::TestAppContext,
) {
    let (_host, _gutter, input, cx) = mount_cached_gutter(cx);
    let before = cx.update(|_, app| {
        input.update(app, |input, _| {
            let line_height = input.layout.line_height;
            (
                input.wrap_projection(1),
                input
                    .wrap
                    .offsets(line_height, Pixels::ZERO, &RowGaps::default()),
            )
        })
    });
    cx.simulate_input("s");
    draw_requested_frames(cx);
    cx.update(|_, app| {
        input.update(app, |input, _| {
            let after = input.wrap_projection(1);
            assert_eq!(after.total_rows(), before.0.total_rows());
            assert_eq!(after.generation(), before.0.generation());
            assert!(std::ptr::eq(after.line_starts(), before.0.line_starts()));
            assert!(Arc::ptr_eq(
                &input
                    .wrap
                    .offsets(input.layout.line_height, Pixels::ZERO, &RowGaps::default()),
                &before.1
            ));
        })
    });
    cx.simulate_input(&" more words".repeat(12));
    draw_requested_frames(cx);
    cx.update(|_, app| {
        input.update(app, |input, _| {
            let after = input.wrap_projection(1);
            assert!(after.total_rows() > before.0.total_rows());
            assert_ne!(after.generation(), before.0.generation());
            assert!(!Arc::ptr_eq(
                &input
                    .wrap
                    .offsets(input.layout.line_height, Pixels::ZERO, &RowGaps::default()),
                &before.1
            ));
        })
    });
}

#[gpui::test]
fn wrap_rows_measured_after_ancestor_render_rerender_ancestors(cx: &mut gpui::TestAppContext) {
    let (host, gutter, input, cx) = mount_cached_gutter(cx);
    let rendered_and_measured = |cx: &mut gpui::VisualTestContext| {
        cx.update(|_window, app| {
            (
                gutter.read(app).rendered_rows.clone(),
                input.read(app).wrap_row_counts().to_vec(),
            )
        })
    };
    let mut wrapped = false;
    for character in " epsilon zeta eta theta iota kappa lambda mu nu xi".chars() {
        cx.simulate_input(&character.to_string());
        draw_requested_frames(cx);
        let (rendered, measured) = rendered_and_measured(cx);
        assert_eq!(
            rendered, measured,
            "requested frames after typing {character:?}"
        );
        // Unrelated redraw: replays the cached gutter unless it is dirty.
        cx.update(|_window, app| host.update(app, |_, cx| cx.notify()));
        draw_requested_frames(cx);
        let (rendered, measured) = rendered_and_measured(cx);
        assert_eq!(
            rendered, measured,
            "unrelated redraw after typing {character:?}"
        );
        wrapped |= measured.iter().sum::<usize>() > 1;
    }
    assert!(wrapped, "fixture must wrap onto a second row");
}

#[gpui::test]
fn wrap_edit_that_keeps_every_row_count_requests_no_extra_frame(cx: &mut gpui::TestAppContext) {
    let (_host, _gutter, input, cx) = mount_cached_gutter(cx);
    let row_counts = |cx: &mut gpui::VisualTestContext| {
        cx.update(|_window, app| input.read(app).wrap_row_counts().to_vec())
    };
    let mut kept_rows = 0;
    let mut changed_rows = 0;
    for character in " epsilon zeta eta theta iota kappa lambda mu nu xi".chars() {
        let before = row_counts(cx);
        cx.simulate_input(&character.to_string());
        let requested = cx.update(|window, app| window.simulate_next_frame(app));
        if row_counts(cx) == before {
            kept_rows += 1;
            assert_eq!(requested, 0, "typing {character:?} kept the rows");
        } else {
            changed_rows += 1;
            assert!(requested > 0, "typing {character:?} changed the rows");
        }
        draw_requested_frames(cx);
    }
    assert!(
        kept_rows > 0 && changed_rows > 0,
        "{kept_rows} kept, {changed_rows} changed"
    );
}

/// Edited, visible and off-screen caret rows all read from the rope.
#[gpui::test]
fn wrapped_frames_after_edits_do_not_build_a_line_index(cx: &mut gpui::TestAppContext) {
    crate::test_support::use_real_text_backend(cx);
    let (view, cx) = cx.add_window_view(WrappedInputView::new);
    // Rows that wrap, in a document large enough for the background estimate.
    let text = ("word ".repeat(30) + "\n").repeat(TEXT_INPUT_WRAP_SYNC_LINE_THRESHOLD * 2);
    let input = seed_wrapped_input(&view, cx, &text);
    cx.run_until_parked();
    draw_frame(cx);

    let middle = text.len() / 2;
    let edits = [
        (middle..middle, "x"),
        (middle..middle, "\n"),
        (middle..middle + 200, ""),
        (0..0, "é日本🙂 "),
        (usize::MAX..usize::MAX, "\nlast row"),
    ];
    for (range, new_text) in edits {
        cx.update(|_window, app| {
            input.update(app, |input, cx| {
                input.replace_utf8_range(range.clone(), new_text, cx);
            });
        });
        for _ in 0..3 {
            draw_frame(cx);
        }
        cx.update(|window, app| {
            input.update(app, |input, cx| {
                assert!(
                    !input.content.snapshot().is_line_index_built(),
                    "replacing {range:?} with {new_text:?}"
                );
                assert!(
                    !input.content.snapshot().is_materialized(),
                    "wrapped frame after {range:?}"
                );
                // The caret the frame painted is on the row hit-testing finds.
                let cursor = input.cursor_offset();
                let caret = input
                    .caret_point_for_hit_testing(cursor)
                    .expect("the caret's row is shaped");
                assert_eq!(input.index_for_position(caret), cursor);
                let caret_utf16 = input.offset_to_utf16(cursor);
                let bounds = input.layout.bounds.expect("the frame recorded its bounds");
                assert!(
                    input
                        .bounds_for_range(caret_utf16..caret_utf16, bounds, window, cx)
                        .is_some()
                );
            });
        });
    }
}

#[test]
fn unchanged_measured_rows_share_gutter_and_pixel_offsets_on_scroll() {
    let mut wrap = WrapState::new();
    wrap.row_counts = (0..100_000).map(|row| [3, 1, 2][row % 3]).collect();
    let projection = wrap.projection().clone();
    assert_eq!(projection.total_rows(), 200_001);
    let visual = wrap.offsets(px(17.7), Pixels::ZERO, &RowGaps::default());
    let mut y = px(0.);
    for (row, &height) in visual.iter().enumerate() {
        assert_eq!(height, y);
        y += px(17.7) * wrap.row_counts[row] as f32;
    }
    for _ in 0..60 {
        assert!(std::ptr::eq(
            projection.line_starts(),
            wrap.projection().line_starts()
        ));
        assert!(Arc::ptr_eq(
            &visual,
            &wrap.offsets(px(17.7), Pixels::ZERO, &RowGaps::default())
        ));
    }
    let resized = wrap.offsets(px(20.0), Pixels::ZERO, &RowGaps::default());
    assert_ne!(visual[1], resized[1]);
    assert!(std::ptr::eq(
        projection.line_starts(),
        wrap.projection().line_starts()
    ));
}

#[test]
fn a_wrapped_line_owns_its_gutter_rows_and_numbers_only_the_first() {
    let mut wrap = WrapState::new();
    wrap.row_counts = vec![3, 0, 2];
    let layout = wrap.projection();
    assert_eq!(layout.line_starts(), &[0, 3, 4]);
    assert_eq!(layout.total_rows(), 6);
    let expected = [
        (0, false),
        (0, true),
        (0, true),
        (1, false),
        (2, false),
        (2, true),
    ];
    for (ix, want) in expected.into_iter().enumerate() {
        assert_eq!(layout.line_for_visual_row(ix), want);
        assert_eq!(
            WrapProjection::unwrapped(6).line_for_visual_row(ix),
            (ix, false)
        );
    }
}

#[gpui::test]
fn a_wrap_projection_tracks_layout_width_edits_and_missing_counts(cx: &mut gpui::TestAppContext) {
    crate::test_support::use_real_text_backend(cx);
    let (view, cx) = cx.add_window_view(WrappedInputView::new);
    let input = seed_wrapped_input(&view, cx, &("word ".repeat(24) + "\nend"));
    cx.run_until_parked();
    draw_frame(cx);
    let original = cx.update(|_, app| input.read(app).wrap_projection(2));
    assert!(!original.line_starts().is_empty());
    cx.update(|_, app| {
        view.update(app, |view, cx| {
            view.width += px(150.);
            cx.notify();
        })
    });
    draw_frame(cx);
    cx.update(|_, app| {
        input.update(app, |input, cx| {
            let wider = input.wrap_projection(2);
            assert_ne!(wider.generation(), original.generation());
            let stale = input.wrap_projection(3);
            assert_eq!(stale.total_rows(), 3);
            assert!(stale.line_starts().is_empty());
            input.set_text("x\ny", cx);
            assert_ne!(input.wrap_projection(2).generation(), wider.generation());
        })
    });
    draw_frame(cx);
    cx.update(|_, app| {
        input.update(app, |input, cx| {
            assert_eq!(input.wrap_projection(2).line_starts(), &[0, 1]);
            input.set_soft_wrap(false, cx);
            let unwrapped = input.wrap_projection(2);
            assert_eq!(unwrapped.total_rows(), 2);
            assert!(unwrapped.line_starts().is_empty());
        })
    });
}

#[gpui::test]
fn scrolling_a_large_wrapped_document_retains_only_the_shaped_lines(cx: &mut gpui::TestAppContext) {
    let (view, cx) = cx.add_window_view(WrappedInputView::new);
    let input = seed_wrapped_input(&view, cx, &"x\n".repeat(100_000));
    cx.run_until_parked();
    draw_frame(cx);
    let (height, projection, offsets) = cx.update(|_, app| {
        let input = input.read(app);
        let Some(TextInputLayout::Wrapped { y_offsets, .. }) = input.layout.last.as_ref() else {
            panic!("wrapped fixture")
        };
        (
            input.layout.line_height,
            input.wrap_projection(100_001),
            y_offsets.clone(),
        )
    });
    let mut max_slots = 0;
    for ix in 0..60 {
        cx.update(|_, app| {
            view.read(app)
                .scroll
                .set_offset(point(px(0.), -(height * (ix as f32))));
        });
        draw_frame(cx);
        cx.update(|_, app| {
            let input = input.read(app);
            let Some(TextInputLayout::Wrapped { lines, y_offsets }) = input.layout.last.as_ref()
            else {
                panic!("wrapped fixture")
            };
            assert!(Arc::ptr_eq(y_offsets, &offsets));
            let current = input.wrap_projection(100_001);
            assert!(std::ptr::eq(
                projection.line_starts(),
                current.line_starts()
            ));
            assert_eq!(lines.len(), 100_001);
            max_slots = max_slots.max(lines.capacity());
            assert_eq!(lines[0].len(), 1, "off-screen caret still shaped");
            assert!(
                input
                    .layout
                    .painted_lines
                    .lines()
                    .all(|row| lines[row].len() == 1)
            );
        });
    }
    assert!(
        max_slots < 100,
        "allocated slots for {max_slots} wrapped lines per frame"
    );
}

/// Lines of long words, whose rows are more than their length says.
fn badly_wrapping_text(lines: usize) -> String {
    (0..lines)
        .map(|line| "wrapsbadlyinmostplace ".repeat(line % 9) + "\n")
        .collect()
}

#[gpui::test]
fn rows_leave_a_margin_free_that_belongs_to_the_text(cx: &mut gpui::TestAppContext) {
    crate::test_support::use_real_text_backend(cx);
    let (view, cx) = cx.add_window_view(WrappedInputView::new);
    let text = "words that go on ".repeat(12);
    let input = seed_wrapped_input(&view, cx, &text);
    let rows =
        |cx: &mut gpui::VisualTestContext| cx.update(|_, app| input.read(app).wrap.row_counts[0]);
    let without = rows(cx);
    for margin in [100.0, 0.0, 60.0] {
        cx.update(|_, app| {
            input.update(app, |input, cx| input.set_wrap_margin(px(margin), cx));
        });
        draw_frame(cx);
        // The first frame says how high the text is, and the next one is it.
        draw_frame(cx);
        assert_eq!(rows(cx) > without, margin > 0.0, "{margin}");
        cx.update(|_, app| {
            let input = input.read(app);
            let bounds = input.layout.bounds.unwrap();
            let word_ends = input.text().match_indices(' ').map(|(end, _)| end);
            let right = word_ends
                .map(|end| input.hotspot_bounds(&(end - 1..end)).unwrap().right())
                .fold(px(0.0), Pixels::max);
            assert!(right <= bounds.right() - px(margin), "{margin}: {right:?}");
        });
    }

    // A press there is one beside the row, at its end.
    let (at, end) = cx.update(|_, app| {
        let input = input.read(app);
        let bounds = input.layout.bounds.unwrap();
        let second = bounds.top() + input.layout.line_height * 1.5;
        let at = point(bounds.right() - px(5.0), second);
        let offsets = 0..input.text().len();
        let is_above = |&offset: &usize| {
            let (top, _) = input.cursor_vertical_span(offset).unwrap();
            bounds.top() + top < second
        };
        (at, offsets.filter(is_above).max().unwrap())
    });
    cx.simulate_click(at, gpui::Modifiers::default());
    let caret = cx.update(|_, app| input.read(app).cursor_offset());
    assert!(
        caret.abs_diff(end) <= 1,
        "{caret} for a row that ends at {end}"
    );
}

#[gpui::test]
fn lines_can_be_measured_before_they_are_laid_out(cx: &mut gpui::TestAppContext) {
    crate::test_support::use_real_text_backend(cx);
    let (view, cx) = cx.add_window_view(WrappedInputView::new);
    let input = seed_wrapped_input(&view, cx, &badly_wrapping_text(3_000));
    cx.update(|_, app| {
        input.update(app, |input, cx| input.set_wrap_margin(px(20.0), cx));
    });
    draw_frame(cx);
    cx.run_until_parked();
    draw_frame(cx);
    let rows = |cx: &mut gpui::VisualTestContext| {
        cx.update(|_, app| input.read(app).wrap.row_counts.clone())
    };
    let measure = |cx: &mut gpui::VisualTestContext, line: usize| {
        cx.update(|window, app| {
            input.update(app, |input, cx| {
                let lines = input.line_geometry(window);
                let top = lines.line_top(line);
                input.measure_rows_in(top..top + px(1_500.0), window, cx);
                let around = lines.line_at(top - px(500.0))..lines.line_at(top + px(2_000.0)) + 1;
                (line..lines.line_at(top + px(1_500.0)) + 1, around)
            })
        })
    };
    let guessed = rows(cx);
    let (wanted, around) = measure(cx, 1_000);
    let measured = rows(cx);
    assert!(measured[wanted.clone()] != guessed[wanted.clone()]);
    // Not many more than that are measured.
    assert!(around.start < wanted.start && wanted.end < around.end);
    assert_eq!(measured[..around.start], guessed[..around.start]);
    assert_eq!(measured[around.end..], guessed[around.end..]);

    // Nothing changes there when they come into view.
    for line in wanted.step_by(2) {
        cx.update(|window, app| {
            let top = input.read(app).line_geometry(window).line_top(line);
            view.read(app).scroll.set_offset(point(px(0.0), -top));
        });
        draw_frame(cx);
        assert!(rows(cx) == measured, "{line}");
    }

    // Small steps have something to do only now and then.
    let mut changed = 0;
    let mut before = rows(cx);
    for line in 1_000..1_100 {
        measure(cx, line);
        let now = rows(cx);
        changed += usize::from(now != before);
        before = now;
    }
    assert!((1..20).contains(&changed), "{changed} of 100 steps");
}

#[gpui::test]
fn the_rows_of_some_lines_can_be_guessed_for_any_width(cx: &mut gpui::TestAppContext) {
    crate::test_support::use_real_text_backend(cx);
    let (view, cx) = cx.add_window_view(WrappedInputView::new);
    let text = format!("{}\n\nshort\n{}", "a b c ".repeat(200), "a b c ".repeat(50));
    let input = seed_wrapped_input(&view, cx, &text);
    cx.update(|_, app| {
        input.update(app, |input, cx| {
            input.set_content_width_layout(true);
            input.set_editor_font(cx);
            input.set_text(text.clone(), cx);
        });
    });
    draw_frame(cx);
    draw_frame(cx);
    cx.update(|_, app| {
        let input = input.read(app);
        let (_, font_size) = input.wrap.row_counts_font.clone().unwrap();
        let rows = |lines, width| input.wrapped_rows_of(lines, width, font_size);
        let width = input.wrap.width_in(input.layout.bounds.unwrap());
        let (long, short) = (rows(0..1, width), rows(3..4, width));
        let measured = input.wrap.row_counts[0];
        assert!(
            long.abs_diff(measured) <= measured / 8,
            "{long} for {measured}"
        );
        assert!(long.abs_diff(short * 4) <= 4);
        assert!(rows(0..1, width / 2.0).abs_diff(long * 2) <= 2);
        // An empty line has a row too, and no lines have none.
        assert_eq!(rows(1..3, width), 2);
        assert_eq!(rows(2..2, width), 0);
        assert_eq!(rows(0..4, width), long + 2 + short);
    });
}

use super::super::row_gaps::{LineRuns, RowGaps, WrappedOffsets};
use super::*;
use crate::RowGap;

/// Every line's top and bottom and every gap's span, found by walking down the
/// text. `None` for a hidden line.
struct Walked {
    lines: Vec<Option<Range<Pixels>>>,
    gaps: Vec<Range<Pixels>>,
    height: Pixels,
}

fn walk(rows: &[usize], line_height: Pixels, gaps: &[RowGap]) -> Walked {
    let mut y = Pixels::ZERO;
    let mut walked = Walked {
        lines: Vec::new(),
        gaps: Vec::new(),
        height: y,
    };
    let mut remaining = gaps.iter().peekable();
    let mut line = 0;
    while line <= rows.len() {
        while let Some(gap) = remaining.next_if(|gap| gap.line == line) {
            walked.gaps.push(y..y + gap.height);
            y += gap.height;
            walked.lines.extend(std::iter::repeat_n(None, gap.hidden));
            line += gap.hidden;
        }
        if let Some(&rows) = rows.get(line) {
            let bottom = y + line_height * rows as f32;
            walked.lines.push(Some(y..bottom));
            y = bottom;
        }
        line += 1;
    }
    walked.height = y;
    walked
}

/// A small deterministic generator, so a failure repeats.
struct Numbers(u64);

impl Numbers {
    fn below(&mut self, limit: usize) -> usize {
        self.0 = self
            .0
            .wrapping_mul(6_364_136_223_846_793_005)
            .wrapping_add(1_442_695_040_888_963_407);
        ((self.0 >> 33) as usize) % limit.max(1)
    }
}

fn random_gaps(numbers: &mut Numbers, line_count: usize) -> Vec<RowGap> {
    let mut gaps = Vec::new();
    let mut line = 0;
    while line <= line_count {
        if numbers.below(3) == 0 {
            // Whole pixels, so sums carry no rounding.
            let height = px(numbers.below(4) as f32 * 7.0);
            let hidden = numbers.below(4).min(line_count - line);
            gaps.push(RowGap {
                line,
                hidden,
                height,
            });
            line += hidden;
            if hidden == 0 && numbers.below(2) == 0 {
                continue;
            }
            if hidden > 0 {
                continue;
            }
        }
        line += 1;
    }
    gaps
}

#[test]
fn geometry_matches_a_walk_down_the_text() {
    let mut numbers = Numbers(7);
    let line_height = px(20.0);
    for case in 0..400 {
        let line_count = 1 + numbers.below(14);
        let gaps = random_gaps(&mut numbers, line_count);
        let wraps = case % 2 == 1;
        let rows: Vec<usize> = (0..line_count)
            .map(|_| if wraps { 1 + numbers.below(3) } else { 1 })
            .collect();
        let placed = RowGaps::new(gaps.iter().copied(), line_count);
        let wrapped = wraps.then(|| {
            let mut wrap = WrapState::new();
            wrap.row_counts = rows.clone();
            WrappedOffsets {
                offsets: wrap.offsets(line_height, Pixels::ZERO, &placed),
                projection: wrap.projection().clone(),
            }
        });
        let geometry = LineGeometry::new(line_count, line_height, placed.clone(), wrapped);
        let walked = walk(&rows, line_height, &gaps);
        let context = format!("case {case}: {rows:?} {gaps:?}");

        assert_eq!(geometry.height(), walked.height, "{context}");
        for (index, span) in walked.gaps.iter().enumerate() {
            assert_eq!(geometry.gap_span(index).as_ref(), Some(span), "{context}");
        }
        for (line, span) in walked.lines.iter().enumerate() {
            let Some(span) = span else {
                assert_eq!(geometry.line_top(line), geometry.line_bottom(line));
                continue;
            };
            assert_eq!(geometry.line_top(line), span.start, "{context} line {line}");
            assert_eq!(
                geometry.line_bottom(line),
                span.end,
                "{context} line {line}"
            );
            assert_eq!(geometry.lines_span(&(line..line + 1)), *span);
        }
        let shown: Vec<usize> = (0..line_count)
            .filter(|&line| walked.lines[line].is_some())
            .collect();
        for line in 0..line_count {
            let below = shown.iter().copied().find(|&shown| shown >= line);
            let above = shown.iter().copied().rfind(|&shown| shown <= line);
            let from = below.unwrap_or(line_count);
            assert_eq!(placed.shown_from(line), from, "{context} line {line}");
            assert_eq!(placed.shown_up_to(line), above, "{context} line {line}");
            assert_eq!(placed.hides(line), above != Some(line), "{context} {line}");
        }
        if shown.is_empty() {
            continue;
        }
        for y in (0..f32::from(walked.height) as usize).step_by(3) {
            let y = px(y as f32);
            let expected = shown
                .iter()
                .copied()
                .take_while(|&line| walked.lines[line].as_ref().unwrap().start <= y)
                .last()
                .unwrap_or(shown[0]);
            assert_eq!(geometry.line_at(y), expected, "{context} at {y:?}");
        }
        let everything = geometry.lines_between(Pixels::ZERO, walked.height, 1);
        assert_eq!(everything.lines().collect::<Vec<_>>(), shown, "{context}");
        let half = Pixels::ZERO..walked.height / 2.0;
        let above: Vec<_> = geometry.lines_in(&half).collect();
        assert!(shown.starts_with(&above), "{context}: {above:?}");
        let starts_in_half = |line: &&usize| geometry.line_top(**line) < half.end;
        let expected = shown.iter().filter(starts_in_half).count();
        assert!((expected..expected + 2).contains(&above.len()), "{context}");
    }
}

#[test]
fn overlapping_and_overhanging_gaps_are_dropped() {
    let gaps = RowGaps::new(
        [
            RowGap::fold(2..6, px(10.0)),
            RowGap::space(4, px(10.0)),
            RowGap::space(6, px(10.0)),
            RowGap::fold(8..12, px(10.0)),
        ],
        10,
    );
    assert_eq!(
        gaps.iter().collect::<Vec<_>>(),
        [RowGap::fold(2..6, px(10.0)), RowGap::space(6, px(10.0))]
    );
}

#[test]
fn an_edit_moves_the_gaps_below_it() {
    let gaps = RowGaps::new(
        [
            RowGap::space(1, px(5.0)),
            RowGap::fold(4..6, px(5.0)),
            RowGap::space(9, px(5.0)),
        ],
        12,
    );
    let moved = gaps.after_edit(&(2..3), &(2..5), 14);
    assert_eq!(
        moved.iter().collect::<Vec<_>>(),
        [
            RowGap::space(1, px(5.0)),
            RowGap::fold(6..8, px(5.0)),
            RowGap::space(11, px(5.0)),
        ]
    );
    let joined = gaps.after_edit(&(3..6), &(3..4), 10);
    assert_eq!(
        joined.iter().collect::<Vec<_>>(),
        [RowGap::space(1, px(5.0)), RowGap::space(7, px(5.0))],
        "a fold the edit reached into is gone"
    );
    // Other lines are in its place, also when there are as many of them.
    let replaced = gaps.after_edit(&(3..7), &(3..7), 12);
    assert_eq!(
        replaced.iter().collect::<Vec<_>>(),
        [RowGap::space(1, px(5.0)), RowGap::space(9, px(5.0))]
    );
}

#[test]
fn a_gap_keeps_its_number_for_the_host() {
    let gaps = [
        RowGap::space(1, px(5.0)),
        RowGap::fold(4..6, px(6.0)),
        RowGap::space(9, px(7.0)),
        // It reaches below the text.
        RowGap::fold(11..14, px(8.0)),
        RowGap::space(12, px(9.0)),
    ];
    let gaps = RowGaps::new(gaps, 12);
    let numbered =
        |gaps: &RowGaps| -> Vec<_> { (0..5).map(|index| Some(gaps.get(index)?.line)).collect() };
    assert_eq!(numbered(&gaps), [Some(1), Some(4), Some(9), None, Some(12)]);
    let edited = gaps.after_edit(&(3..7), &(3..5), 10);
    assert_eq!(numbered(&edited), [Some(1), None, Some(7), None, Some(10)]);

    let geometry = LineGeometry::new(10, px(20.0), edited, None);
    let heights: Vec<_> = (0..5)
        .map(|index| geometry.gap_span(index).map(|span| span.end - span.start))
        .collect();
    let height = |height: f32| Some(px(height));
    assert_eq!(heights, [height(5.0), None, height(7.0), None, height(9.0)]);
}

struct FoldedEditor {
    input: Entity<TextInput>,
    scroll: ScrollHandle,
}

impl Render for FoldedEditor {
    fn render(&mut self, _: &mut Window, _: &mut Context<Self>) -> impl IntoElement {
        div()
            .id("folded_editor")
            .w(px(300.0))
            .h(px(200.0))
            .overflow_scroll()
            .track_scroll(&self.scroll)
            .child(self.input.clone())
    }
}

fn numbered_lines(count: usize) -> String {
    (0..count)
        .map(|line| format!("line {line}\n"))
        .collect::<String>()
}

fn folded_editor(
    cx: &mut gpui::TestAppContext,
    soft_wrap: bool,
) -> (
    Entity<TextInput>,
    ScrollHandle,
    &mut gpui::VisualTestContext,
) {
    crate::test_support::use_real_text_backend(cx);
    let (view, cx) = cx.add_window_view(|window, cx| {
        window.activate();
        let scroll = ScrollHandle::new();
        let input = cx.new(|cx| {
            let mut input = TextInput::new(
                TextInputOptions {
                    multiline: true,
                    soft_wrap,
                    chrome: TextInputChrome::None,
                    ..Default::default()
                },
                cx,
            );
            input.set_line_height(Some(px(20.0)), cx);
            input.set_vertical_scroll_handle(Some(scroll.clone()));
            input.set_text(numbered_lines(1000), cx);
            // Lines 3 to 902 fold into one row of 30, and 50 stay free above 905.
            input.set_row_gaps(
                vec![RowGap::fold(3..903, px(30.0)), RowGap::space(905, px(50.0))],
                cx,
            );
            window.focus(&input.focus_handle(), cx);
            input
        });
        FoldedEditor { input, scroll }
    });
    for _ in 0..3 {
        crate::test_support::refresh_and_draw(cx);
    }
    let (input, scroll) = cx.update(|_, app| {
        let view = view.read(app);
        (view.input.clone(), view.scroll.clone())
    });
    (input, scroll, cx)
}

#[gpui::test]
fn a_fold_costs_nothing_and_lines_below_it_stay_reachable(cx: &mut gpui::TestAppContext) {
    for soft_wrap in [false, true] {
        let (input, scroll, cx) = folded_editor(cx, soft_wrap);
        cx.update(|window, app| {
            input.update(app, |input, cx| {
                let painted: Vec<usize> = input.layout.painted_lines.lines().collect();
                assert!(
                    painted.starts_with(&[0, 1, 2, 903, 904, 905]),
                    "{painted:?}"
                );
                assert!(painted.len() < 15, "{painted:?}");
                // 1001 lines with the last empty one, less the 900 hidden.
                let height = px(20.0 * 101.0 + 30.0 + 50.0);
                assert_eq!(input.document_height(window), height);
                assert_eq!(scroll.max_offset().y, height - px(200.0));

                let top = input.current_text_bounds().unwrap().top();
                for (y, line) in [
                    (50.0, 2),
                    (75.0, 2),
                    (95.0, 903),
                    (125.0, 904),
                    (185.0, 905),
                ] {
                    let offset = input.index_for_position(point(px(0.0), top + px(y)));
                    assert_eq!(
                        input.content.snapshot().row_for_offset(offset),
                        line,
                        "at {y}"
                    );
                }

                let start_of =
                    |input: &TextInput, line| input.content.snapshot().line_range(line).start;
                input.set_caret(start_of(input, 2), cx);
            });
        });
        crate::test_support::refresh_and_draw(cx);
        cx.update(|window, app| {
            input.update(app, |input, cx| {
                let row = |input: &TextInput| {
                    input
                        .content
                        .snapshot()
                        .row_for_offset(input.cursor_offset())
                };
                input.down(&Down, window, cx);
                assert_eq!(row(input), 903, "past the fold");
                input.down(&Down, window, cx);
                input.down(&Down, window, cx);
                assert_eq!(row(input), 905, "past the free space");
                input.up(&Up, window, cx);
                assert_eq!(row(input), 904);
                input.up(&Up, window, cx);
                input.up(&Up, window, cx);
                assert_eq!(row(input), 2, "and back over the fold");
            });
        });
    }
}

#[gpui::test]
fn typing_moves_the_gaps_below_and_new_text_drops_them(cx: &mut gpui::TestAppContext) {
    let (input, _, cx) = folded_editor(cx, false);
    cx.update(|_, app| {
        input.update(app, |input, cx| {
            input.replace_utf8_range(0..0, "above\n", cx);
            assert_eq!(
                input.row_gaps.iter().collect::<Vec<_>>(),
                [RowGap::fold(4..904, px(30.0)), RowGap::space(906, px(50.0)),]
            );
            input.set_text("short", cx);
            assert!(input.row_gaps.is_empty());
        });
    });
}

/// Also where the rows of every wrapped line are measured already.
#[gpui::test]
fn an_edit_of_hidden_lines_shows_them(cx: &mut gpui::TestAppContext) {
    for soft_wrap in [false, true] {
        let (input, _, cx) = folded_editor(cx, soft_wrap);
        cx.update(|window, app| {
            input.update(app, |input, cx| {
                let start = input.content.snapshot().line_range(500).start;
                input.replace_utf8_range(start..start + 4, "text", cx);
                assert!(input.row_gaps.iter().eq([RowGap::space(905, px(50.0))]));
                let lines = input.line_geometry(window);
                assert_eq!(lines.line_top(904), px(20.0 * 904.0));
                assert_eq!(lines.line_top(905), px(20.0 * 905.0 + 50.0));
            });
        });
    }
}

#[gpui::test]
fn highlights_reach_the_lines_on_both_sides_of_a_fold(cx: &mut gpui::TestAppContext) {
    let (input, _, cx) = folded_editor(cx, false);
    let asked = Arc::new(std::sync::Mutex::new(Vec::new()));
    cx.update(|_, app| {
        input.update(app, |input, cx| {
            let asked = asked.clone();
            let provider = HighlightProvider::from_fn(move |range| {
                asked.lock().unwrap().push(range.clone());
                vec![(
                    range,
                    gpui::HighlightStyle {
                        color: Some(gpui::red()),
                        ..Default::default()
                    },
                )]
            });
            let len = input.text().len();
            input.set_highlight_provider_with_key(1, provider, len, cx);
        });
    });
    crate::test_support::refresh_and_draw(cx);
    cx.update(|_, app| {
        let input = input.read(app);
        let fold = {
            let snapshot = input.content.snapshot();
            snapshot.line_range(3).start..snapshot.line_range(903).start
        };
        let asked = asked.lock().unwrap();
        assert!(asked.iter().any(|range| range.start == 0));
        assert!(asked.iter().any(|range| range.start == fold.end));
        assert!(
            asked
                .iter()
                .all(|range| range.end <= fold.start || range.start >= fold.end),
            "hidden text is not highlighted: {asked:?}"
        );
    });
}

#[gpui::test]
fn undo_and_redo_bring_back_the_hosts_state(cx: &mut gpui::TestAppContext) {
    let (input, cx) = multiline_input(cx);
    cx.update(|window, app| {
        input.update(app, |input, cx| {
            let state = |input: &TextInput| {
                input
                    .undo_companion()
                    .and_then(UndoCompanion::downcast::<&'static str>)
                    .map(|state| *state)
            };
            let set = |input: &mut TextInput, state: &'static str| {
                input.set_undo_companion(UndoCompanion::new(Arc::new(state)));
            };
            input.set_text("base\n", cx);
            assert_eq!(state(input), None);
            set(input, "open");

            input.replace_utf8_range_preserving_view(0..5, "local\n", cx);
            assert_eq!(state(input), None, "an edit is the host's to describe");
            set(input, "local taken");

            // A choice that leaves the text alone is a step too.
            input.record_undo_step();
            set(input, "remote ignored");

            input.undo(&Undo, window, cx);
            assert_eq!(
                (input.text(), state(input)),
                ("local\n", Some("local taken"))
            );
            input.undo(&Undo, window, cx);
            assert_eq!((input.text(), state(input)), ("base\n", Some("open")));
            input.undo(&Undo, window, cx);
            assert_eq!((input.text(), state(input)), ("base\n", Some("open")));

            input.redo(&Redo, window, cx);
            input.redo(&Redo, window, cx);
            assert_eq!(
                (input.text(), state(input)),
                ("local\n", Some("remote ignored"))
            );

            input.set_text("another file\n", cx);
            assert_eq!(state(input), None);
        });
    });
}

#[test]
fn runs_skip_folds_only() {
    let gaps = RowGaps::new(
        [
            RowGap::fold(2..4, px(5.0)),
            RowGap::space(6, px(5.0)),
            RowGap::fold(8..9, px(5.0)),
        ],
        12,
    );
    let shown = gaps.shown(1..10);
    assert_eq!(shown.iter().collect::<Vec<_>>(), [1..2, 4..8, 9..10]);
    assert_eq!(shown.len(), 6);
    assert!(shown.contains(7) && !shown.contains(8));
    assert_eq!(gaps.shown(2..4), LineRuns::default());
}

//! Long lines that go on below, in every text at once.

use super::*;
use crate::kit::test_support::use_real_text_backend;
use crate::view::components::Scrollbar;

const PANES: [Pane; 3] = [Pane::Local, Pane::Result, Pane::Remote];
/// The height of a row.
const ROW: Pixels = px(22.0);

/// A line of so many words, each with its place in the line.
fn words(name: &str, count: usize) -> String {
    let words: Vec<_> = (0..count).map(|at| format!("{name}.{at}")).collect();
    words.join(" ") + "\n"
}

/// 90 lines, of which every third is a long one. There are conflicts in the
/// lines 30 and 60, and Local changed line 45.
fn prose(name: &str) -> String {
    numbered(90, |at| match at {
        30 | 60 => Some(words(&format!("{name}{at}"), 24)),
        45 if name == "local" => Some(words("own45", 12)),
        _ if at % 3 == 0 => Some(words(&format!("all{at}"), 6 + at / 3)),
        _ => None,
    })
}

pub(super) fn plain(cx: &mut TestAppContext) -> Merging<'_> {
    use_real_text_backend(cx);
    Merging::open(cx, &prose("base"), &prose("local"), &prose("remote"))
}

pub(super) fn wrapped(cx: &mut TestAppContext) -> Merging<'_> {
    let mut merging = plain(cx);
    merging.wrap(true);
    merging
}

impl Merging<'_> {
    fn wrap(&mut self, word_wrap: bool) {
        self.show_as(|display| display.word_wrap = word_wrap);
    }

    /// Turn the wheel and draw a single frame.
    fn wheel_once(&mut self, at: Point<Pixels>, lines: f32) {
        self.cx.update(|window, app| {
            let delta = gpui::ScrollDelta::Pixels(point(px(0.0), px(-20.0 * lines)));
            let event = gpui::ScrollWheelEvent {
                position: at,
                delta,
                ..Default::default()
            };
            window.dispatch_event(gpui::PlatformInput::ScrollWheel(event), app);
            let _ = window.draw(app);
        });
    }

    /// Scroll a pane until a line is at its top.
    pub(super) fn scroll_to(&mut self, pane: Pane, line: usize) {
        self.update(|view, cx| {
            let top = view.placement.lines(pane).unwrap().line_top(line);
            let scroll = &view.panes[pane.index()].scroll;
            scroll.set_offset(point(px(0.0), -top));
            cx.notify();
        });
    }

    /// The panes that are on screen.
    fn shown(&mut self) -> Vec<Pane> {
        let shown = self.read(|view, _| view.shown_panes());
        let panes = Pane::ALL.into_iter();
        panes.filter(|pane| shown[pane.index()]).collect()
    }

    /// How many rows every line of a pane has room for.
    pub(super) fn rows(&mut self, pane: Pane) -> Vec<usize> {
        self.read(|view, _| {
            let lines = view.placement.lines(pane).unwrap();
            let height = |line| lines.line_bottom(line) - lines.line_top(line);
            let rows = |line| (height(line) / lines.line_height()).round() as usize;
            (0..lines.line_count()).map(rows).collect()
        })
    }

    /// Where every line in view was drawn, by the height in the window. Fails
    /// when it is not where everything beside it was placed for.
    fn drawn(&mut self, pane: Pane) -> Vec<(usize, Range<Pixels>)> {
        self.read(|view, cx| {
            let input = view.input(pane).read(cx);
            let text = input.text_snapshot().rope();
            let lines = view.placement.lines(pane).unwrap();
            let in_view = view.text_in_view(pane);
            let drawn = lines.lines_in(&in_view).map(|line| {
                let own = text.line_range(line as u32);
                let (top, _) = input
                    .cursor_vertical_span(own.start)
                    .expect("a line in view");
                let (_, bottom) = input.cursor_vertical_span(own.end).expect("a line in view");
                for (drawn, placed) in [
                    (top, lines.line_top(line)),
                    (bottom, lines.line_bottom(line)),
                ] {
                    assert!((drawn - placed).abs() < px(0.1), "{pane:?} {line}");
                }
                (line, view.window_y(pane, top)..view.window_y(pane, bottom))
            });
            drawn.collect()
        })
    }

    /// Everything is placed for the rows that were drawn.
    pub(super) fn check_places(&mut self) {
        for pane in self.shown() {
            assert!(!self.drawn(pane).is_empty(), "{pane:?}");
        }
        let view = self.view.clone();
        self.cx.update(|_, app| {
            view.update(app, |view, cx| {
                let marks = |view: &MergeView| {
                    let marks = view.marks.edits.iter();
                    marks.map(|mark| mark.top).collect::<Vec<_>>()
                };
                let drawn = marks(view);
                view.mark_changes();
                assert!(marks(view) == drawn, "the marks on the map are old");

                // The height of a text, before it is laid out and after.
                let rows = view.pane_rows();
                let bounds = |pane: Pane| view.panes[pane.index()].scroll.bounds();
                let (first, last) = (bounds(rows[0].panes[0]), rows.last().unwrap().panes[0]);
                let mut body = Bounds::from_corners(first.origin, bounds(last).bottom_right());
                body.size.height += view.strip();
                for pane in rows.iter().flat_map(|row| row.panes) {
                    let (before, after) =
                        (view.pane_height(*pane, body, cx), bounds(*pane).size.height);
                    assert!(
                        (before - after).abs() <= px(1.0),
                        "{pane:?} {before:?} {after:?}"
                    );
                }
            })
        });
    }

    /// Where a word was drawn. `None` when it is out of view.
    fn word(&mut self, pane: Pane, word: &str) -> Option<Bounds<Pixels>> {
        let area = self.text_area(pane);
        self.read(|view, cx| {
            let input = view.input(pane).read(cx);
            let start = input.text().find(word).expect("a word of the text");
            let bounds = input.hotspot_bounds(&(start..start + word.len()))?;
            let is_in_view = area.top() <= bounds.top() && bounds.bottom() <= area.bottom();
            is_in_view.then_some(bounds)
        })
    }
}

#[gpui::test]
fn long_lines_go_on_below_instead_of_beyond_the_edge(cx: &mut TestAppContext) {
    let mut merging = plain(cx);
    let has_more = |merging: &mut Merging| {
        let more = |view: &MergeView, pane: Pane| view.panes[pane.index()].scroll.max_offset().x;
        PANES.map(|pane| merging.read(|view, _| more(view, pane) > px(0.0)))
    };
    let below = |merging: &mut Merging| {
        PANES.map(|pane| merging.find(pane.id()).bottom() - merging.text_area(pane).bottom())
    };
    for _ in 0..2 {
        assert_eq!(has_more(&mut merging), [true; 3]);
        assert_eq!(below(&mut merging), [Scrollbar::gutter(); 3]);
        assert!(merging.rows(Pane::Local).iter().all(|&rows| rows == 1));
        merging.check_places();
        merging.wrap(true);
        assert_eq!(has_more(&mut merging), [false; 3]);
        // The texts have the space of the scrollbars too.
        assert_eq!(below(&mut merging), [px(0.0); 3]);
        assert!(merging.rows(Pane::Local)[30] > 4);
        merging.check_places();
        let result = merging.find("merge_result");
        let frame = merging.update(|view, cx| {
            let numbers = view.numbers(cx);
            view.row_frame(view.pane_rows().last().unwrap(), &numbers)
        });
        assert_eq!(frame.bottom(), result.bottom());
        // Every text ends at the bottom when one of them does. The first step
        // there finds out how many rows there are.
        merging.wheel(result.center(), 1_000.0);
        merging.wheel(result.center(), 1_000.0);
        for pane in PANES {
            let left = merging.read(|view, _| {
                let scroll = &view.panes[pane.index()].scroll;
                scroll.max_offset().y + scroll.offset().y
            });
            assert!(left.abs() <= px(1.0), "{pane:?}: {left:?}");
        }
        merging.wrap(false);
    }
}

#[gpui::test]
fn what_belongs_to_a_line_is_beside_its_rows(cx: &mut TestAppContext) {
    let mut merging = wrapped(cx);
    for layout in [COLUMNS, STACKED] {
        merging.arrange(layout);
        merging.show(0);
        merging.check_places();
        for (pane, word, beside) in [
            (Pane::Local, "local30", "merge_take_local_0"),
            (Pane::Remote, "remote30", "merge_take_remote_0"),
            (Pane::Result, "base30", "merge_base_tag_0"),
        ] {
            let first = merging.word(pane, &format!("{word}.0 ")).unwrap();
            let last = merging.word(pane, &format!("{word}.23")).unwrap();
            assert!(last.top() - first.top() >= ROW, "{layout:?} {pane:?}");
            let beside = merging.find(beside).center().y;
            assert!(
                (beside - first.center().y).abs() <= px(1.0),
                "{layout:?} {pane:?}"
            );
            let rows = merging.read(|view, _| {
                let rows = view.placement.rows(pane, 0).unwrap();
                view.window_y(pane, rows.start)..view.window_y(pane, rows.end)
            });
            assert!((rows.start - first.top()).abs() < px(0.1));
            assert!((rows.end - last.bottom()).abs() < px(0.1));
        }
    }
}

#[gpui::test]
fn the_same_line_wraps_in_the_same_place_in_every_pane_beside_it(cx: &mut TestAppContext) {
    let mut merging = wrapped(cx);
    let sides = vec![Pane::Local, Pane::Remote];
    let columns = vec![Pane::Local, Pane::Result, Pane::Remote];
    let above = vec![Pane::Local, Pane::Base, Pane::Remote];
    for (layout, base_pane, panes) in [
        (COLUMNS, false, columns),
        (STACKED, false, sides),
        (STACKED, true, above),
    ] {
        merging.arrange(layout);
        merging.show_base_pane(base_pane);
        // The last word of a line is in the last row, and as far to the right.
        let mut ends = Vec::new();
        for pane in panes {
            merging.scroll_to(pane, 18);
            let area = merging.text_area(pane);
            let line = merging.word(pane, "all21.0 ").unwrap();
            let last = merging.word(pane, "all21.12").unwrap();
            assert!(last.top() >= line.top() + ROW);
            ends.push((
                last.top() - line.top(),
                (last.right() - area.left()).round(),
                merging.rows(pane)[..30].to_vec(),
            ));
        }
        let first = ends[0].clone();
        assert!(ends.into_iter().all(|end| end == first), "{layout:?}");
    }
}

/// No row of a line runs below what is drawn on top of it.
#[gpui::test]
fn wrapped_text_leaves_room_for_the_buttons(cx: &mut TestAppContext) {
    use_real_text_backend(cx);
    // Every row is as full as it can be.
    let text = |name: &str| {
        numbered(20, |at| {
            (at == 5).then(|| format!("{name}{}\n", " a b c d".repeat(60)))
        })
    };
    let mut merging = Merging::open(cx, &text("base"), &text("local"), &text("remote"));
    merging.wrap(true);
    let right_end = |input: &crate::kit::TextInput, line: usize| {
        let bytes = input.text_snapshot().rope().line_range(line as u32);
        let letter = |at: usize| input.hotspot_bounds(&(at..at + 1)).unwrap();
        // The last one of a row has no end that says where it is.
        let width = letter(bytes.start).size.width;
        let letters = bytes.filter(|&at| input.text().as_bytes()[at] != b' ');
        letters.fold(px(0.0), |right, at| right.max(letter(at).left() + width))
    };
    let check = |merging: &mut Merging, pane: Pane, beside: &str| {
        let text = merging.read(|view, cx| right_end(view.input(pane).read(cx), 5));
        let room = merging.find(beside).left() - text;
        assert!(room >= px(0.0) && room < px(40.0), "{beside}: {room:?}");
    };
    check(&mut merging, Pane::Result, "merge_base_tag_0");
    merging.arrange(STACKED);
    merging.check_places();
    check(&mut merging, Pane::Local, "merge_take_local_0");
    check(&mut merging, Pane::Remote, "merge_take_remote_0");
    check(&mut merging, Pane::Result, "merge_base_tag_0");

    // A card has only its own border there.
    let mut merging = merging.narrow();
    for width in [504.0, 508.0, 512.0, 516.0, 520.0] {
        merging.resize(width);
        let text = merging.excerpt(0, LOCAL, |text, cx| right_end(text.input.read(cx), 0));
        let room = merging.find("merge_card_local_0").right() - text.unwrap();
        assert!(room >= px(8.0) && room < px(32.0), "{width}: {room:?}");
    }
    // The button that takes a decision back stands beside the one of the base.
    merging.update(|view, cx| view.decide(0, MergeAction::TakeOnly(LOCAL), cx));
    check(&mut merging, Pane::Result, "merge_base_0");
}

#[gpui::test]
fn a_card_has_room_for_the_rows_of_its_texts(cx: &mut TestAppContext) {
    use_real_text_backend(cx);
    let text = |name: &str| {
        let line = |count: usize| format!("{name}wrapsverybadlyinmostplaces ").repeat(count) + "\n";
        numbered(40, |at| match at {
            5 => Some(line(if name == "local" { 40 } else { 9 })),
            20 => Some(line(7) + &line(2)),
            _ => None,
        })
    };
    let mut merging = Merging::open(cx, &text("base"), &text("local"), &text("remote")).narrow();
    merging.wrap(true);
    for change in [0, 1] {
        merging.show(change);
        merging.show_base_pane(true);
        let mut end = None;
        for (input, id) in [
            (MergeInput::Local, "local"),
            (MergeInput::Base, "base"),
            (MergeInput::Remote, "remote"),
        ] {
            let more = merging.excerpt(change, input, |excerpt, _| excerpt.scroll.max_offset());
            let more = more.expect("a text on the card");
            let area = merging.find(&format!("merge_card_{id}_{change}"));
            let rows = merging.excerpt(change, input, |excerpt, cx| excerpt.rows(cx).unwrap());
            let rows = rows.unwrap();
            assert!(rows >= 9, "one for each word");
            assert_eq!(more.x, px(0.0));
            if (change, input) == (0, MergeInput::Local) {
                assert!(rows > 12);
                assert_eq!(area.size.height, ROW * 12.0);
                assert_eq!(more.y, ROW * (rows - 12) as f32);
            } else {
                assert_eq!(area.size.height, ROW * rows as f32, "{change} {input:?}");
                assert_eq!(more.y, px(0.0));
            }
            // The next text is directly below, with its title above it.
            if let Some(end) = end {
                assert_eq!(area.top() - end, px(32.0), "{change} {input:?}");
            }
            end = Some(area.bottom());
        }
        let card = merging.find(&format!("merge_card_{change}"));
        assert!(end.unwrap() < card.bottom());
        // The lines of the file go on below it.
        let below = merging.line(Pane::Result, if change == 0 { 6 } else { 22 });
        assert_eq!(below.y - ROW / 2.0 - card.bottom(), px(6.0));
        merging.show_base_pane(false);
    }
}

#[gpui::test]
fn the_card_of_a_base_has_room_for_its_rows(cx: &mut TestAppContext) {
    use_real_text_backend(cx);
    let text = |name: &str| {
        numbered(90, |at| match at {
            30 => Some(format!("{name}\n")),
            45 if name == "local" => Some("own\n".to_string()),
            45 => Some("averylongwordthatwrapsbadly ".repeat(9) + "\n"),
            _ => None,
        })
    };
    let mut merging = Merging::open(cx, &text("base"), &text("local"), &text("remote"));
    merging.wrap(true);
    for layout in [COLUMNS, STACKED] {
        merging.arrange(layout);
        merging.update(|view, cx| view.toggle_base_of(1, cx));
        let (rows, more) = merging.read(|view, cx| {
            let text = view.base_card.as_ref().unwrap().text.as_ref().unwrap();
            (text.rows(cx).unwrap(), text.scroll.max_offset())
        });
        assert!(rows > 2);
        assert_eq!(more, point(px(0.0), px(0.0)));
        let (card, text) = (
            merging.find("merge_base_card"),
            merging.find("merge_base_card_text"),
        );
        // There is some space around them, and the file goes on below.
        let space = card.bottom() - (text.top() + ROW * rows as f32);
        assert!(space > px(4.0) && space < ROW, "{space:?}");
        let below = merging.line(Pane::Result, 46).y - ROW / 2.0;
        assert_eq!(below - card.bottom(), px(6.0));
        merging.check_places();
        merging.update(|view, cx| view.toggle_base_of(1, cx));
    }
}

#[gpui::test]
fn folds_hide_long_lines_with_all_of_their_rows(cx: &mut TestAppContext) {
    let mut merging = wrapped(cx);
    merging.show_as(|display| display.collapse_unchanged = true);
    merging.go_to_top();
    merging.check_places();
    for pane in PANES {
        let rows = merging.rows(pane);
        assert_eq!(rows[..27], [0; 27]);
        assert!(rows[27] > 1 && rows[30] > 4);
        let above = merging.drawn(pane)[0].clone();
        assert_eq!(above.0, 27, "{pane:?}");
        let row = merging.find(&format!("{}_0", pane.fold_id()));
        assert!((row.bottom() - above.1.start).abs() <= px(1.0));
        assert_eq!(row.size.height, ROW);
    }
}

/// 3,000 lines with a conflict in line 1,000 and in line 2,000. No other line
/// takes as many rows as its length says.
fn long_file(name: &str) -> String {
    numbered(3_000, |at| match at {
        1_000 | 2_000 => Some(words(&format!("{name}{at}"), 20)),
        _ if at % 2 == 0 => Some("wrapsbadlyinmostplaces ".repeat(1 + at % 7) + "\n"),
        _ => None,
    })
}

#[gpui::test]
fn a_long_file_opens_at_its_first_conflict(cx: &mut TestAppContext) {
    let mut merging = wrapped(cx);
    let (base, local, remote) = (long_file("base"), long_file("local"), long_file("remote"));
    for layout in [COLUMNS, STACKED] {
        merging.show_as(|display| {
            display.layout = layout;
            display.word_wrap = false;
        });
        merging.update(|view, cx| {
            let (document, result) = merge(Some(&base), &local, &remote);
            view.open(prepared((document, result)), Path::new("merge.rs"), cx);
            let display = MergeDisplay {
                word_wrap: true,
                ..view.display.unwrap()
            };
            view.show_as(display, cx);
        });
        let conflict = |merging: &mut Merging| {
            merging.check_places();
            let names = [
                (Pane::Local, "local1000.0 "),
                (Pane::Result, "base1000.0 "),
                (Pane::Remote, "remote1000.0 "),
            ];
            names.map(|(pane, word)| merging.word(pane, word).expect("in view").top())
        };
        let before = conflict(&mut merging);
        // More is known about the rows of the file later.
        for _ in 0..3 {
            merging.draw();
            assert_eq!(conflict(&mut merging), before, "{layout:?}");
        }
        // The way to the next one leads over lines that nobody saw yet.
        merging.update(|view, cx| view.step(MergeStep::NextConflict, cx));
        merging.check_places();
        for (pane, word) in [
            (Pane::Local, "local2000.0 "),
            (Pane::Result, "base2000.0 "),
            (Pane::Remote, "remote2000.0 "),
        ] {
            assert!(merging.word(pane, word).is_some(), "{layout:?} {pane:?}");
        }
    }
}

#[gpui::test]
fn the_place_in_the_file_stays_when_lines_start_to_wrap(cx: &mut TestAppContext) {
    let mut merging = plain(cx);
    let at = merging.find("merge_result").center();
    merging.wheel(at, 53.0);
    let top = merging.text_area(Pane::Result).top();
    let first = |merging: &mut Merging| merging.drawn(Pane::Result)[0].clone();
    let (line, before) = first(&mut merging);
    assert!(
        line > 40 && before.start < top,
        "a part of it is above the view"
    );
    for word_wrap in [true, false, true] {
        merging.wrap(word_wrap);
        merging.check_places();
        let (now, rows) = first(&mut merging);
        assert_eq!(now, line);
        assert!((rows.start - before.start).abs() <= px(1.0), "{word_wrap}");
    }
    // Other columns have other rows.
    for layout in [STACKED, CARDS, COLUMNS] {
        merging.arrange(layout);
        merging.check_places();
        assert_eq!(first(&mut merging).0, line, "{layout:?}");
    }
    // So has another window.
    for width in [1000.0, 1700.0, 1200.0] {
        merging.resize(width);
        merging.check_places();
        assert_eq!(first(&mut merging).0, line, "{width}");
    }
}

/// The lines above are only measured on the way.
#[gpui::test]
fn text_moves_as_far_as_the_wheel_says(cx: &mut TestAppContext) {
    let mut merging = wrapped(cx);
    let (base, local, remote) = (long_file("base"), long_file("local"), long_file("remote"));
    merging.update(|view, cx| {
        let (document, result) = merge(Some(&base), &local, &remote);
        view.open(prepared((document, result)), Path::new("merge.rs"), cx);
    });
    for (pane, line) in PANES.into_iter().zip([700, 1_700, 2_700]) {
        merging.scroll_to(pane, line);
        let rows = merging.rows(pane);
        let at = merging.find(pane.id()).center();
        for step in 0..60 {
            let before: FxHashMap<_, _> = merging.drawn(pane).into_iter().collect();
            merging.wheel_once(at, -6.0);
            merging.check_places();
            let mut compared = 0;
            for (line, now) in merging.drawn(pane) {
                if let Some(before) = before.get(&line) {
                    let moved = now.start - before.start;
                    assert!(
                        (moved - px(120.0)).abs() <= px(1.0),
                        "{pane:?} {step}: {moved:?}"
                    );
                    compared += 1;
                }
            }
            assert!(compared > 5);
        }
        assert!(merging.rows(pane) != rows, "some were only estimated");
    }
}

/// A frame that finds out about other rows is followed by one that puts the
/// texts where they were.
#[gpui::test]
fn no_wheel_step_is_lost_while_rows_are_measured(cx: &mut TestAppContext) {
    let mut merging = wrapped(cx);
    merging.scroll_to(Pane::Result, 50);
    let below_top = |merging: &mut Merging, line: usize| {
        let top = merging.text_area(Pane::Result).top();
        let mut lines = merging.drawn(Pane::Result).into_iter();
        lines.find(|(own, _)| *own == line).unwrap().1.start - top
    };
    let before = below_top(&mut merging, 50);
    // The texts get another width with this, which the rows were not measured
    // for.
    let mut display = merging.read(|view, _| view.display.unwrap());
    display.layout = STACKED;
    let view = merging.view.clone();
    merging.cx.update(|window, app| {
        view.update(app, |view, cx| view.show_as(display, cx));
        window.refresh();
        let _ = window.draw(app);
        view.update(app, |view, cx| {
            let kept = view.scrolling.aim.anchors[Pane::Result.index()];
            assert!(kept.is_some(), "another frame is to come");
            let scroll = &view.panes[Pane::Result.index()].scroll;
            scroll.set_offset(scroll.offset() + point(px(0.0), px(15.0)));
            cx.notify();
        });
        window.refresh();
        let _ = window.draw(app);
    });
    merging.check_places();
    let moved = below_top(&mut merging, 50) - before;
    assert!((moved - px(15.0)).abs() <= px(1.0), "{moved:?}");
}

#[gpui::test]
fn a_match_far_inside_a_long_line_is_brought_into_view(cx: &mut TestAppContext) {
    use_real_text_backend(cx);
    let text = |name: &str| {
        numbered(60, |at| match at {
            20 => Some(words(name, 900)),
            40 => Some(words("all", 900)),
            _ => None,
        })
    };
    let mut merging = Merging::open(cx, &text("base"), &text("local"), &text("remote"));
    merging.wrap(true);
    for layout in [COLUMNS, STACKED] {
        merging.arrange(layout);
        for (pane, word) in [
            (Pane::Result, "all.870"),
            (Pane::Local, "local.850"),
            (Pane::Remote, "remote.30"),
        ] {
            assert_eq!(merging.go_to(word, 0).pane, pane);
            merging.check_places();
            assert!(merging.word(pane, word).is_some(), "{layout:?} {word}");
        }
    }

    // On a card the text scrolls, and the file with it.
    let mut merging = merging.narrow();
    for (side, id, word) in [
        (LOCAL, "merge_card_local_0", "local.850"),
        (REMOTE, "merge_card_remote_0", "remote.30"),
    ] {
        merging.go_to(word, 0);
        let word = merging.excerpt(0, side, |excerpt, cx| {
            let input = excerpt.input.read(cx);
            let start = input.text().find(word).unwrap();
            input.hotspot_bounds(&(start..start + word.len())).unwrap()
        });
        let (word, card) = (word.unwrap(), merging.find(id));
        let result = merging.text_area(Pane::Result);
        for area in [card, result] {
            assert!(area.top() <= word.top() && word.bottom() <= area.bottom());
        }
    }
}

#[gpui::test]
fn everything_follows_a_line_that_grows(cx: &mut TestAppContext) {
    let mut merging = wrapped(cx);
    merging.scroll_to(Pane::Result, 20);
    merging.click_line(22);
    merging.keys("end");
    let rows = merging.rows(Pane::Result);
    for _ in 0..4 {
        merging.typing(" and some more words");
        merging.check_places();
    }
    let longer = merging.rows(Pane::Result);
    assert!(longer[22] >= rows[22] + 2);
    assert_eq!((&longer[..22], &longer[23..]), (&rows[..22], &rows[23..]));
}

/// 40 conflicts that are cards. The rows of most lines are not as many as their
/// length says.
fn many_cards(cx: &mut TestAppContext) -> Merging<'_> {
    use_real_text_backend(cx);
    let text = |name: &str| {
        numbered(320, |at| match at % 8 {
            0 => Some(format!("{name}wrapsbadlyinmostplaces{at} ").repeat(3 + at % 5) + "\n"),
            _ => None,
        })
    };
    let mut merging = Merging::open(cx, &text("base"), &text("local"), &text("remote")).narrow();
    merging.show_as(|display| {
        display.word_wrap = true;
        display.auto_advance = false;
    });
    merging.go_to_top();
    merging
}

/// The rows of a card count before it is seen, and after its texts are gone.
#[gpui::test]
fn text_stays_in_place_while_cards_come_and_go(cx: &mut TestAppContext) {
    let mut merging = many_cards(cx);
    let at = merging.find("merge_result").center();
    let lines = |merging: &mut Merging| -> FxHashMap<_, _> {
        merging.check_places();
        merging.drawn(Pane::Result).into_iter().collect()
    };
    for step in [8.0, -5.0] {
        let mut steps = 0;
        loop {
            let (top, before) = (merging.scroll_top(Pane::Result), lines(&mut merging));
            merging.wheel(at, step);
            let after = lines(&mut merging);
            if (merging.scroll_top(Pane::Result) - top).abs() < 1.0 {
                break;
            }
            let moved = after.iter().filter_map(|(line, now)| {
                let before = before.get(line)?;
                Some(now.start - before.start)
            });
            let moved: Vec<_> = moved.collect();
            let is_right = |moved: &Pixels| (*moved + px(20.0 * step)).abs() <= px(1.0);
            let is_at_an_end = moved
                .iter()
                .all(|moved| moved.abs() < px(20.0 * step.abs()));
            assert!(
                is_at_an_end || moved.iter().all(is_right),
                "{steps}: {moved:?}"
            );
            steps += 1;
        }
        assert!(steps > 100);
    }

    // Down again to a card near the end, whose lines take its place.
    merging.show(35);
    let line = 35 * 8 - 1;
    let before = lines(&mut merging)[&line].clone();
    merging.update(|view, cx| {
        view.pick(35, MergeAction::TakeOnly(REMOTE), cx);
    });
    assert_eq!(lines(&mut merging)[&line], before);
}

#[gpui::test]
fn cards_out_of_view_keep_the_rows_they_had(cx: &mut TestAppContext) {
    let mut merging = many_cards(cx);
    let heights = |merging: &mut Merging| -> Vec<_> {
        let height = |view: &MergeView, card, cx: &gpui::App| view.card_height(card, cx);
        merging.read(|view, cx| (0..40).map(|card| height(view, card, cx)).collect())
    };
    let guessed = heights(&mut merging);
    for card in 0..40 {
        merging.show(card);
    }
    merging.go_to_top();
    let measured = heights(&mut merging);
    let differ = |(a, b): (&Pixels, &Pixels)| a != b;
    assert!(
        guessed
            .iter()
            .zip(&measured)
            .filter(|&pair| differ(pair))
            .count()
            > 10
    );

    // They go along when the changes are counted anew.
    merging.update(|view, cx| view.join(4..6, cx));
    let joined = heights(&mut merging);
    assert_eq!(
        (&joined[..4], &joined[5..39]),
        (&measured[..4], &measured[6..])
    );
    let view = merging.view.clone();
    merging
        .cx
        .update(|window, app| view.update(app, |view, cx| view.undo(window, cx)));
    merging.draw();
    assert_eq!(heights(&mut merging)[6..], measured[6..]);

    // In a wider window they are guessed again, as in another file.
    merging.resize(900.0);
    let wide = heights(&mut merging);
    assert!(
        wide.iter()
            .zip(&measured)
            .all(|(wide, narrow)| wide <= narrow)
    );
    assert!(
        wide.iter()
            .zip(&measured)
            .filter(|&pair| differ(pair))
            .count()
            > 15
    );
    merging.resize(520.0);
    for card in 0..40 {
        merging.show(card);
    }
    let short = |name: &str| numbered(320, |at| (at % 8 == 0).then(|| format!("{name} {at}\n")));
    let (document, result) = merge(Some(&short("base")), &short("local"), &short("remote"));
    merging.update(|view, cx| view.open(prepared((document, result)), Path::new("merge.rs"), cx));
    let short = heights(&mut merging);
    assert!(short.iter().all(|height| *height == short[0]));
}

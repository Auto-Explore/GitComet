//! How the panes are arranged, and what else depends on it.

use super::*;

impl Merging<'_> {
    pub(super) fn arrange(&mut self, layout: Option<MergeLayout>) {
        self.show_as(|display| display.layout = layout);
    }

    /// Give the merge another width, as a window or a panel does.
    pub(super) fn resize(&mut self, width: f32) {
        self.cx.simulate_resize(size(px(width), px(760.0)));
        self.show_as(|display| display.width = px(width));
    }

    fn layout(&mut self) -> MergeLayout {
        self.read(|view, _| view.layout())
    }

    /// The part of the window that shows the text of a pane.
    pub(super) fn text_area(&mut self, pane: Pane) -> Bounds<Pixels> {
        self.read(|view, _| view.panes[pane.index()].scroll.bounds())
    }

    pub(super) fn is_seen(&mut self, pane: Pane, line: usize) -> bool {
        let (at, area) = (self.line(pane, line), self.text_area(pane));
        (area.top()..area.bottom()).contains(&at.y)
    }
}

/// 60 lines with a conflict in line 5 and in line 40, and a change of Local in
/// line 20.
pub(super) fn sixty(cx: &mut TestAppContext) -> Merging<'_> {
    let text = |name: &str| {
        numbered(60, |at| match at {
            5 | 40 => Some(format!("{name} {at}\n")),
            20 if name == "local" => Some("own 20\n".into()),
            _ => None,
        })
    };
    Merging::open(cx, &text("base"), &text("local"), &text("remote"))
}

#[gpui::test]
fn the_width_decides_how_the_panes_stand(cx: &mut TestAppContext) {
    let mut merging = sixty(cx);
    merging.arrange(None);
    // The width of 40 characters is what every text has to have.
    let least = {
        let first = merging.read(|view, cx| view.input(Pane::Result).read(cx).cursor_content_x(0));
        let last = merging.read(|view, cx| view.input(Pane::Result).read(cx).cursor_content_x(4));
        (last.unwrap() - first.unwrap()) * 10.0
    };
    let mut narrowest = None;
    for width in (400..=2000).rev().step_by(4) {
        merging.resize(width as f32);
        if merging.layout() != MergeLayout::Columns {
            break;
        }
        narrowest = Some(width);
    }
    let narrowest = narrowest.expect("three columns in a wide window");
    assert!(narrowest > 400, "a narrow window has no room for them");
    merging.resize(narrowest as f32);
    for pane in [Pane::Local, Pane::Result, Pane::Remote] {
        let room = merging.text_area(pane).size.width;
        assert!(
            room >= least && room < least + px(4.0),
            "{pane:?}: {room:?} for {least:?}"
        );
    }

    // Two texts need room for the buttons beside their lines too.
    let mut narrowest = narrowest - 4;
    for width in (200..=narrowest).rev().step_by(4) {
        merging.resize(width as f32);
        if merging.layout() != MergeLayout::Stacked {
            break;
        }
        narrowest = width;
    }
    assert_eq!(merging.layout(), MergeLayout::Cards);
    merging.resize(narrowest as f32);
    for (pane, button) in [
        (Pane::Local, "merge_take_local_0"),
        (Pane::Remote, "merge_take_remote_0"),
    ] {
        let room = merging.find(button).left() - merging.text_area(pane).left();
        assert!(
            room >= least && room < least + px(12.0),
            "{pane:?}: {room:?} for {least:?}"
        );
    }

    // What people chose stays.
    for (layout, width) in [(COLUMNS, 500.0), (STACKED, 2000.0), (CARDS, 2000.0)] {
        merging.arrange(layout);
        merging.resize(width);
        assert_eq!(Some(merging.layout()), layout);
        // Nothing stands beside the one column, so it needs no title.
        let title = merging.bounds("merge_title_result");
        assert_eq!(title.is_some(), layout != CARDS);
    }
}

#[gpui::test]
fn the_result_can_stand_below_both_sides(cx: &mut TestAppContext) {
    let mut merging = sixty(cx);
    merging.arrange(STACKED);
    let (local, remote, result) = (
        merging.find("merge_local"),
        merging.find("merge_remote"),
        merging.find("merge_result"),
    );
    assert_eq!(
        (local.top(), local.bottom()),
        (remote.top(), remote.bottom())
    );
    assert!((local.size.width - remote.size.width).abs() <= px(1.0));
    assert!(
        (remote.left() - local.right()).abs() <= px(1.0),
        "they touch"
    );
    assert_eq!(
        (result.left(), result.right()),
        (local.left(), remote.right())
    );
    // The title of the result is between them.
    let title = merging.find("merge_title_result");
    assert!(local.bottom() < title.top() && title.bottom() < result.top());
    assert!(result.size.height > local.size.height);
    // One map runs beside both rows, and each side has its title above it.
    let map = merging.find("merge_map");
    assert_eq!((map.top(), map.bottom()), (local.top(), result.bottom()));
    for (title, pane) in [("merge_title_local", local), ("merge_title_remote", remote)] {
        let title = merging.find(title);
        assert!((pane.left()..pane.right()).contains(&title.left()));
        assert!(title.bottom() < pane.top());
    }

    // The base stands between the sides, and has a title there too.
    merging.show_base_pane(true);
    let (local, base, remote) = (
        merging.find("merge_local"),
        merging.find("merge_base"),
        merging.find("merge_remote"),
    );
    assert_eq!((base.top(), base.bottom()), (local.top(), local.bottom()));
    assert!(local.right() <= base.left() && base.right() <= remote.left());
    let title = merging.find("merge_title_base");
    assert!((base.left()..base.right()).contains(&title.left()));
    merging.show_base_pane(false);
    assert_eq!(merging.bounds("merge_title_base"), None);
}

#[gpui::test]
fn without_gutters_the_buttons_are_on_the_rows(cx: &mut TestAppContext) {
    let mut merging = sixty(cx);
    merging.arrange(STACKED);
    let row = |merging: &mut Merging, pane: Pane, line: usize| merging.line(pane, line).y;
    for (side, pane) in [("local", Pane::Local), ("remote", Pane::Remote)] {
        let area = merging.text_area(pane);
        let y = row(&mut merging, pane, 5);
        for verb in ["take", "ignore"] {
            let button = merging.find(&format!("merge_{verb}_{side}_0"));
            assert!((button.center().y - y).abs() <= px(1.0), "{verb} {side}");
            // The lines around the change can still be seen beside it.
            assert!(button.size.height < px(22.0));
            assert!(area.center().x < button.left() && button.right() < area.right());
        }
    }
    merging.click("merge_take_remote_0");
    merging.click("merge_take_local_0");
    assert!(
        merging
            .result()
            .contains("line 4\nremote 5\nlocal 5\nline 6\n")
    );

    merging.update(|view, cx| view.show_change(1, cx));
    let undo = merging.find("merge_undo_local_1");
    let y = row(&mut merging, Pane::Local, 20);
    assert!((undo.center().y - y).abs() <= px(1.0));
    merging.click("merge_undo_local_1");
    assert!(merging.result().contains("line 19\nline 20\nline 21\n"));
}

#[gpui::test]
fn panes_of_different_heights_scroll_together(cx: &mut TestAppContext) {
    let mut merging = sixty(cx);
    merging.arrange(STACKED);
    for pane in [Pane::Local, Pane::Result, Pane::Remote] {
        merging.go_to_top();
        let at = merging.find(pane.id()).center();
        let line = merging.line(pane, 30);
        merging.wheel(at, f32::from(line.y - at.y) / 20.0);
        for other in [Pane::Local, Pane::Result, Pane::Remote] {
            assert!(
                merging.is_seen(other, 30),
                "{other:?} does not follow {pane:?}"
            );
        }
    }
}

#[gpui::test]
fn another_arrangement_keeps_the_place(cx: &mut TestAppContext) {
    let mut merging = sixty(cx);
    merging.update(|view, cx| view.show_change(2, cx));
    for layout in [STACKED, COLUMNS, STACKED] {
        merging.arrange(layout);
        for pane in [Pane::Local, Pane::Result, Pane::Remote] {
            assert!(merging.is_seen(pane, 40), "{pane:?} of {layout:?}");
        }
    }

    // With one column its card is there.
    merging.arrange(CARDS);
    let (card, area) = (
        merging.find("merge_card_2"),
        merging.text_area(Pane::Result),
    );
    assert!(area.top() <= card.top() && card.bottom() <= area.bottom());
    merging.arrange(STACKED);
    assert!(merging.is_seen(Pane::Result, 40));

    // Away from the selected change the text stays where it is.
    merging.go_to_top();
    assert!(!merging.is_seen(Pane::Result, 40));
    merging.arrange(COLUMNS);
    assert_eq!(merging.scroll_top(Pane::Result), 0.0);

    // Below the cards it is the first line that stays.
    let result = merging.find("merge_result").center();
    merging.wheel(result, 24.0);
    let line = merging.read(|view, _| {
        let lines = view.placement.lines(Pane::Result).unwrap();
        lines.line_at(-view.panes[Pane::Result.index()].scroll.offset().y)
    });
    assert!((10..40).contains(&line));
    let top = merging.text_area(Pane::Result).top();
    let before = merging.line(Pane::Result, line).y - top;
    merging.arrange(CARDS);
    let area = merging.text_area(Pane::Result);
    let after = merging.line(Pane::Result, line).y - area.top();
    assert!((after - before).abs() <= px(1.0), "{before:?} {after:?}");
    merging.arrange(COLUMNS);

    // Also when another pane was scrolled last, or is gone.
    merging.arrange(STACKED);
    merging.go_to_top();
    let local = merging.find("merge_local").center();
    merging.wheel(local, 10.0);
    let top = merging.scroll_top(Pane::Result);
    assert!(top > 0.0);
    merging.arrange(COLUMNS);
    assert_eq!(merging.scroll_top(Pane::Result), top);
    merging.arrange(STACKED);
    merging.show_base_pane(true);
    let base = merging.find("merge_base").center();
    merging.wheel(base, 15.0);
    let top = merging.scroll_top(Pane::Result);
    assert!(top > 0.0);
    merging.show_base_pane(false);
    assert_eq!(merging.scroll_top(Pane::Result), top);
}

#[gpui::test]
fn the_text_looks_the_same_in_every_editor(cx: &mut TestAppContext) {
    let mut merging = sixty(cx);
    let editors = |merging: &mut Merging| {
        merging.draw();
        merging.read(|view, cx| {
            let looks = view.editors().map(|input| {
                let input = input.read(cx);
                (
                    input.tab_size(),
                    input.reveals_whitespace(),
                    input.soft_wrap(),
                )
            });
            looks.collect::<Vec<_>>()
        })
    };
    merging.click("merge_take_local_0");
    merging.update(|view, cx| view.toggle_base_of(0, cx));
    assert_eq!(editors(&mut merging), [(4, false, false); 5]);
    merging.show_as(|display| {
        display.tab_size = 3;
        display.reveal_whitespace = true;
        display.word_wrap = true;
    });
    assert_eq!(editors(&mut merging), [(3, true, true); 5]);
    // The base of a change is in an editor that comes and goes.
    merging.update(|view, cx| view.toggle_base_of(0, cx));
    assert_eq!(editors(&mut merging), [(3, true, true); 4]);
    merging.update(|view, cx| view.toggle_base_of(0, cx));
    assert_eq!(editors(&mut merging), [(3, true, true); 5]);

    // The texts on a card are editors of their own.
    merging.arrange(CARDS);
    let all_look = |merging: &mut Merging, expected| {
        let on_cards = editors(merging);
        on_cards.len() > 5 && on_cards.iter().all(|look| *look == expected)
    };
    assert!(all_look(&mut merging, (3, true, true)));
    merging.show_as(|display| display.reveal_whitespace = false);
    assert!(all_look(&mut merging, (3, false, true)));

    // The texts of another merge were read with the tabs that were set then.
    let (document, result) = merge(Some("base\n"), "local\n", "remote\n");
    let read_before = PreparedMerge::new(document, &result, None, 4);
    merging.update(|view, cx| view.open(read_before, Path::new("other.txt"), cx));
    assert!(all_look(&mut merging, (3, false, true)));
    merging.show_as(|display| display.word_wrap = false);
    assert!(all_look(&mut merging, (3, false, false)));
}

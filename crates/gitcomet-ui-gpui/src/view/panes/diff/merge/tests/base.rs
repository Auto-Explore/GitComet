//! Seeing what the file said before both sides changed it.

use super::super::base::NO_BASE;
use super::*;
use std::cell::RefCell;
use std::rc::Rc;

const SAME: &str = "The result shows the base text already.";

/// 30 lines with a conflict at 5, a change of Local at 15, and a line that
/// Remote added below 25.
fn three_changes() -> (MergeDocument, String) {
    let text = |name: &str, own: bool, other: bool| {
        numbered(30, |at| match at {
            5 => Some(format!("{name} {at}\n")),
            15 if own => Some("own 15\n".into()),
            25 if other => Some("line 25\nadded\n".into()),
            _ => None,
        })
    };
    merge(
        Some(&text("base", false, false)),
        &text("local", true, false),
        &text("remote", false, true),
    )
}

fn three(cx: &mut TestAppContext) -> Merging<'_> {
    Merging::open_document(cx, three_changes())
}

impl Merging<'_> {
    fn show_base_pane(&mut self, base_pane: bool) {
        self.update(|view, cx| {
            let display = view.display.unwrap();
            view.show_as(
                MergeDisplay {
                    base_pane,
                    ..display
                },
                cx,
            );
        });
    }

    /// The text of the open card. `None` when there is no card, or no text.
    fn card_text(&mut self) -> Option<String> {
        self.read(|view, cx| {
            let input = view.base_card.as_ref()?.input()?;
            Some(input.read(cx).text().to_string())
        })
    }

    fn hover(&mut self, at: Point<Pixels>) {
        self.cx.simulate_mouse_move(at, None, Modifiers::default());
        self.draw();
    }

    /// What the merge asks for from now on: "hide" or "menu".
    fn asked_for(&mut self) -> Rc<RefCell<Vec<&'static str>>> {
        let asked = Rc::new(RefCell::new(Vec::new()));
        self.cx.update(|_, app| {
            let asked = Rc::clone(&asked);
            app.subscribe(&self.view, move |_, event, _| match event {
                MergeEvent::HideBasePane => asked.borrow_mut().push("hide"),
                MergeEvent::Menu { .. } => asked.borrow_mut().push("menu"),
                MergeEvent::Changed => {}
            })
            .detach();
        });
        asked
    }
}

#[gpui::test]
fn the_pane_of_the_base_stands_above_the_others(cx: &mut TestAppContext) {
    let mut merging = three(cx);
    assert_eq!(merging.bounds("merge_base"), None);
    let before = merging.find("merge_local");
    merging.show_base_pane(true);

    let (base, local, remote) = (
        merging.find("merge_base"),
        merging.find("merge_local"),
        merging.find("merge_remote"),
    );
    assert_eq!((base.left(), base.right()), (local.left(), remote.right()));
    assert_eq!(base.top(), before.top(), "it is below the first header");
    let header = merging.find("merge_headers");
    assert!(base.bottom() <= header.top() && header.bottom() <= local.top());
    assert_eq!(local.bottom(), before.bottom());
    assert!(base.size.height < local.size.height);
    // One map runs beside both rows.
    let map = merging.find("merge_map");
    assert_eq!((map.top(), map.bottom()), (base.top(), local.bottom()));
    assert!(map.left() >= header.right() - px(1.0));

    let asked = merging.asked_for();
    merging.click("merge_base_hide");
    assert_eq!(*asked.borrow(), ["hide"]);
    merging.show_base_pane(false);
    assert_eq!(merging.bounds("merge_base"), None);
    assert_eq!(merging.find("merge_local"), before);
}

#[gpui::test]
fn the_pane_of_the_base_scrolls_with_the_others(cx: &mut TestAppContext) {
    let text = |name: &str, extra: usize| {
        numbered(300, |at| {
            (at % 100 == 40).then(|| format!("{name} {at}\n").repeat(extra + 1))
        })
    };
    let (base, local, remote) = (text("base", 10), text("local", 0), text("remote", 0));
    let mut merging = Merging::open(cx, &base, &local, &remote);
    merging.show_base_pane(true);
    // An unchanged line after two conflicts, which have ten lines more in the
    // base, and in the result for as long as they are undecided.
    let place = |pane: Pane, line: usize| match pane {
        Pane::Base | Pane::Result => line + 20,
        Pane::Local | Pane::Remote => line,
    };
    for pane in [Pane::Base, Pane::Result, Pane::Remote] {
        merging.to_the_top();
        let at = merging.find(pane.id()).center();
        let (line, own) = (190, merging.line(pane, place(pane, 190)));
        merging.wheel(at, f32::from(own.y - at.y) / 20.0);
        for other in Pane::ALL {
            let (at, bounds) = (
                merging.line(other, place(other, line)),
                merging.find(other.id()),
            );
            assert!(
                (bounds.top()..bounds.bottom()).contains(&at.y),
                "{other:?} does not show what is in the middle of {pane:?}"
            );
        }
    }
    let at = merging.find(Pane::Local.id()).center();
    merging.wheel(at, 10_000.0);
    for pane in Pane::ALL {
        let (top, max) = merging.read(|view, _| {
            let scroll = &view.panes[pane.index()].scroll;
            (-scroll.offset().y, scroll.max_offset().y)
        });
        assert!((top - max).abs() < px(1.0), "{pane:?}: {top:?} of {max:?}");
    }
}

#[gpui::test]
fn opening_the_pane_of_the_base_keeps_the_conflict_in_view(cx: &mut TestAppContext) {
    let text = |name: &str| numbered(60, |at| (at == 24).then(|| format!("{name}\n")));
    let mut merging = Merging::open(cx, &text("base"), &text("local"), &text("remote"));
    let is_seen = |merging: &mut Merging| {
        let (at, pane) = (merging.line(Pane::Result, 24), merging.find("merge_result"));
        (pane.top()..pane.bottom()).contains(&at.y)
    };
    assert!(is_seen(&mut merging));
    merging.show_base_pane(true);
    assert!(is_seen(&mut merging));
    assert!(merging.scroll_top(Pane::Result) > 0.0, "it had to scroll");
}

#[gpui::test]
fn without_a_base_there_is_nothing_to_show(cx: &mut TestAppContext) {
    let document = merge(None, "a\nlocal\nc\n", "a\nremote\nc\n");
    let mut merging = Merging::open_document(cx, document);
    merging.show_base_pane(true);
    assert_eq!(merging.bounds("merge_base"), None);
    merging.update(|view, cx| {
        view.pick(0, MergeAction::TakeOnly(LOCAL), cx);
        assert_eq!(view.base_unavailable(0, cx), Some(NO_BASE));
        view.toggle_base_of(0, cx);
    });
    assert_eq!(merging.bounds("merge_base_0"), None);
    assert_eq!(merging.bounds("merge_base_card"), None);
}

#[gpui::test]
fn the_change_under_the_pointer_offers_its_base(cx: &mut TestAppContext) {
    let mut merging = three(cx);
    let conflict = merging.line(Pane::Result, 5);
    merging.hover(conflict);
    assert!(merging.bounds("merge_base_tag_0").is_some());
    assert_eq!(merging.bounds("merge_base_0"), None, "it is in the result");

    for (pane, line) in [(Pane::Result, 15), (Pane::Local, 15), (Pane::Remote, 15)] {
        let at = merging.line(pane, line);
        merging.hover(at);
        assert!(merging.bounds("merge_base_1").is_some(), "{pane:?}");
        assert_eq!(merging.bounds("merge_base_2"), None);
    }
    let at = merging.line(Pane::Result, 26);
    merging.hover(at);
    assert_eq!(merging.bounds("merge_base_1"), None);
    assert!(merging.bounds("merge_base_2").is_some());
    let at = merging.find("merge_headers").center();
    merging.hover(at);
    assert_eq!(merging.bounds("merge_base_2"), None);

    // The selected one has it wherever the pointer is.
    merging.update(|view, cx| view.pick(0, MergeAction::TakeOnly(LOCAL), cx));
    assert!(merging.bounds("merge_base_0").is_some());
}

#[gpui::test]
fn a_card_shows_the_base_below_its_change(cx: &mut TestAppContext) {
    let mut merging = three(cx);
    let at = merging.line(Pane::Result, 15);
    merging.cx.simulate_click(at, Modifiers::default());
    merging.draw();
    let below = |merging: &mut Merging| merging.line(Pane::Result, 16).y;
    let before = below(&mut merging);
    merging.click("merge_base_1");
    assert_eq!(merging.card_text().as_deref(), Some("line 15"));

    let card = merging.find("merge_base_card");
    let (above, after) = (merging.line(Pane::Result, 15).y, below(&mut merging));
    assert!(above < card.top() && card.bottom() < after);
    assert!(after - before > card.size.height, "the lines made room");
    let result = merging.find("merge_result");
    assert!(card.left() > result.left() && card.right() < result.right());
    // Nothing is decided by looking.
    assert!(merging.result().contains("own 15\n"));

    // It says so when the change comes under the pointer elsewhere.
    let at = merging.line(Pane::Result, 26);
    merging.cx.simulate_click(at, Modifiers::default());
    merging.draw();
    merging.click("merge_base_2");
    assert_eq!(merging.card_text(), None, "Remote added the line");
    assert!(merging.bounds("merge_base_card").is_some());
    assert_eq!(merging.bounds("merge_base_card_copy"), None);
    assert_eq!(below(&mut merging), before, "there is one card at a time");

    merging.click("merge_base_2");
    assert_eq!(merging.bounds("merge_base_card"), None);
}

#[gpui::test]
fn the_card_puts_the_base_into_the_result(cx: &mut TestAppContext) {
    let mut merging = three(cx);
    let result = merging.result();
    merging.update(|view, cx| view.toggle_base_of(1, cx));
    merging.click("merge_base_card_use");
    assert_eq!(merging.result(), result.replace("own 15", "line 15"));
    assert_eq!(merging.bounds("merge_base_card"), None);

    merging.update(|view, cx| view.toggle_base_of(2, cx));
    merging.click("merge_base_card_use");
    let base = result.replace("own 15", "line 15").replace("added\n", "");
    assert_eq!(merging.result(), base);

    let at = merging.line(Pane::Result, 0);
    merging.cx.simulate_click(at, Modifiers::default());
    merging.keys("secondary-z secondary-z");
    assert_eq!(merging.result(), result);
}

#[gpui::test]
fn the_card_copies_the_base(cx: &mut TestAppContext) {
    let mut merging = three(cx);
    merging.update(|view, cx| view.toggle_base_of(1, cx));
    merging.click("merge_base_card_copy");
    let copied = merging
        .cx
        .read_from_clipboard()
        .and_then(|item| item.text());
    assert_eq!(copied.as_deref(), Some("line 15"));
}

#[gpui::test]
fn a_card_closes_when_the_result_says_the_same(cx: &mut TestAppContext) {
    let mut merging = three(cx);
    merging.update(|view, cx| {
        assert_eq!(view.base_unavailable(0, cx), Some(SAME));
        view.toggle_base_of(0, cx);
    });
    assert_eq!(merging.bounds("merge_base_card"), None);

    merging.update(|view, cx| {
        view.pick(0, MergeAction::TakeOnly(LOCAL), cx);
        assert_eq!(view.base_unavailable(0, cx), None);
        view.toggle_base_of(0, cx);
    });
    assert_eq!(merging.card_text().as_deref(), Some("base 5"));
    // Typed over with the same text.
    let at = merging.result().find("local 5").unwrap();
    merging.update(|view, cx| {
        let input = view.input(Pane::Result).clone();
        input.update(cx, |input, cx| {
            input.replace_utf8_range(at..at + "local".len(), "base", cx);
        });
    });
    assert_eq!(merging.bounds("merge_base_card"), None);
    assert_eq!(
        merging.read(|view, cx| view.base_unavailable(0, cx)),
        Some(SAME)
    );
}

#[gpui::test]
fn a_new_file_has_no_card_of_the_one_before(cx: &mut TestAppContext) {
    let mut merging = three(cx);
    merging.update(|view, cx| view.toggle_base_of(1, cx));
    assert!(merging.bounds("merge_base_card").is_some());
    let (document, result) = three_changes();
    merging.update(|view, cx| view.open(document, result, None, cx));
    assert_eq!(merging.bounds("merge_base_card"), None);
}

#[gpui::test]
fn a_long_base_scrolls_inside_its_card(cx: &mut TestAppContext) {
    let text = |lines: usize| {
        numbered(80, |at| match at {
            10 => Some((0..lines).map(|own| format!("own {own}\n")).collect()),
            _ => None,
        })
    };
    let mut merging = Merging::open(cx, &text(40), &text(1), &text(40));
    merging.update(|view, cx| view.toggle_base_of(0, cx));
    let card = merging.find("merge_base_card_text");
    assert!(card.size.height < px(40.0 * 22.0));
    let card_top = |merging: &mut Merging| {
        merging.read(|view, _| {
            let text = view.base_card.as_ref().unwrap().text.as_ref().unwrap();
            f32::from(-text.scroll.offset().y)
        })
    };
    let before = merging.scroll_top(Pane::Result);
    merging.wheel(card.center(), 10.0);
    assert_eq!(card_top(&mut merging), 200.0);
    assert_eq!(merging.scroll_top(Pane::Result), before);

    // At its end, the wheel goes on with the merge.
    merging.wheel(card.center(), 1000.0);
    let end = card_top(&mut merging);
    assert_eq!(merging.scroll_top(Pane::Result), before);
    merging.wheel(card.center(), 5.0);
    assert_eq!(card_top(&mut merging), end);
    assert!(merging.scroll_top(Pane::Result) > before);
}

#[gpui::test]
fn a_card_at_the_end_of_the_view_scrolls_into_it(cx: &mut TestAppContext) {
    let text = |name: &str| numbered(80, |at| (at == 31).then(|| format!("{name}\n")));
    let mut merging = Merging::open(cx, &text("base"), &text("local"), &text("base"));
    merging.to_the_top();
    let at = merging.line(Pane::Result, 31);
    let result = merging.find("merge_result");
    assert!((result.top()..result.bottom()).contains(&at.y));
    merging.cx.simulate_click(at, Modifiers::default());
    merging.draw();
    merging.click("merge_base_0");
    let card = merging.find("merge_base_card");
    let result = merging.find("merge_result");
    assert!(card.bottom() <= result.bottom(), "{card:?} in {result:?}");
}

#[gpui::test]
fn a_press_on_the_card_is_not_one_on_the_result(cx: &mut TestAppContext) {
    let mut merging = three(cx);
    merging.update(|view, cx| view.toggle_base_of(1, cx));
    let at = merging.find("merge_base_card_text").center();
    merging.cx.simulate_click(at, Modifiers::default());
    merging.draw();
    let has_keyboard = |merging: &mut Merging, in_card: bool| {
        merging.cx.update(|window, app| {
            let view = merging.view.read(app);
            let input = match &view.base_card {
                Some(card) if in_card => card.input().unwrap(),
                _ => view.input(Pane::Result),
            };
            input.read(app).focus_handle().is_focused(window)
        })
    };
    assert!(has_keyboard(&mut merging, true));

    // Its text has a menu of its own.
    let asked = merging.asked_for();
    for (at, expected) in [
        (at, Vec::new()),
        (merging.line(Pane::Result, 15), vec!["menu"]),
    ] {
        let (right, none) = (MouseButton::Right, Modifiers::default());
        merging.cx.simulate_mouse_down(at, right, none);
        merging.cx.simulate_mouse_up(at, right, none);
        merging.draw();
        assert_eq!(*asked.borrow(), expected);
    }
    merging.cx.simulate_click(at, Modifiers::default());
    merging.draw();

    // The keyboard does not go with the card.
    assert!(merging.update(|view, cx| view.close_base_card(cx)));
    assert!(has_keyboard(&mut merging, false));
    assert!(!merging.update(|view, cx| view.close_base_card(cx)));
}

#[gpui::test]
fn the_card_has_the_colours_of_the_whole_base(cx: &mut TestAppContext) {
    // Only the whole text tells that the line is inside a comment.
    let text = |line: &str| format!("fn main() {{}}\n/* a\n{line}\nb */\nfn end() {{}}\n");
    let mut merging = Merging::open(
        cx,
        &text("let old = 1;"),
        &text("let own = 1;"),
        &text("let old = 1;"),
    );
    merging.update(|view, cx| view.toggle_base_of(0, cx));
    let runs = |merging: &mut Merging, in_card: bool| {
        merging.update(|view, cx| {
            let (input, start) = if in_card {
                (view.base_card.as_ref().unwrap().input().unwrap().clone(), 0)
            } else {
                let text = view.input(Pane::Base).read(cx).text();
                let start = text.find("let old").unwrap();
                (view.input(Pane::Base).clone(), start)
            };
            let bytes = start..start + "let old = 1;".len();
            let runs = input.update(cx, |input, _| {
                input.debug_effective_highlights_for_range(bytes.clone())
            });
            let runs = runs.into_iter().map(|(range, style)| {
                let start = range.start.max(bytes.start) - bytes.start;
                (start..range.end.min(bytes.end) - bytes.start, style)
            });
            runs.filter(|(range, _)| !range.is_empty())
                .collect::<Vec<_>>()
        })
    };
    let (card, whole) = (runs(&mut merging, true), runs(&mut merging, false));
    assert_eq!(card, whole);
    let comment = merging.read(|view, _| view.theme).syntax.comment;
    let comment: gpui::Hsla = palette::IntoColor::into_color(comment);
    assert!(!card.is_empty());
    assert!(card.iter().all(|(_, style)| style.color == Some(comment)));
    assert!(
        card.iter()
            .any(|(_, style)| style.background_color.is_some()),
        "the word that differs stands out"
    );
}

#[gpui::test]
fn a_base_that_nobody_looks_at_is_not_parsed(cx: &mut TestAppContext) {
    let mut merging = three(cx);
    let is_parsed = |merging: &mut Merging| {
        merging.read(|view, _| {
            let syntax = &view.panes[Pane::Base.index()].syntax;
            syntax.document.is_some() || syntax.job.is_some()
        })
    };
    assert!(!is_parsed(&mut merging));
    merging.show_base_pane(true);
    assert!(is_parsed(&mut merging));
}

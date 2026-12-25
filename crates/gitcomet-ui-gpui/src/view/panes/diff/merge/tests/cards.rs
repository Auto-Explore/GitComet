//! The layout with one column, where everything that needs a decision is a card.

use super::layout::sixty;
use super::*;
use crate::view::components::Scrollbar;

const BASE: MergeInput = MergeInput::Base;

impl Merging<'_> {
    /// Show the merge in one narrow column.
    pub(super) fn narrow(mut self) -> Self {
        self.arrange(CARDS);
        self.resize(520.0);
        self
    }

    fn excerpt<R>(
        &mut self,
        change: usize,
        input: impl Into<MergeInput>,
        f: impl FnOnce(&Excerpt, &gpui::App) -> R,
    ) -> Option<R> {
        let key = (change, input.into());
        self.read(|view, cx| Some(f(view.excerpts.get(&key)?, cx)))
    }

    /// The lines of a text on a card. `None` when the card is not there, or
    /// says that the text has nothing.
    fn on_card(&mut self, change: usize, input: impl Into<MergeInput>) -> Option<String> {
        self.excerpt(change, input, |excerpt, cx| {
            excerpt.input.read(cx).text().to_string()
        })
    }

    fn click_line(&mut self, line: usize) {
        let at = self.line(Pane::Result, line);
        self.cx.simulate_click(at, Modifiers::default());
        self.draw();
    }

    fn selected(&mut self) -> Option<usize> {
        self.read(|view, _| view.selected())
    }

    /// Bring a change into view.
    fn show(&mut self, change: usize) {
        self.update(|view, cx| view.show_change(change, cx));
    }
}

fn narrow<'a>(cx: &'a mut TestAppContext, base: &str, local: &str, remote: &str) -> Merging<'a> {
    Merging::open(cx, base, local, remote).narrow()
}

#[gpui::test]
fn an_open_conflict_is_a_card_in_place_of_its_lines(cx: &mut TestAppContext) {
    let mut merging = sixty(cx).narrow();
    for gone in ["merge_local", "merge_remote", "merge_headers"] {
        assert_eq!(merging.bounds(gone), None, "{gone}");
    }
    let (card, result) = (merging.find("merge_card_0"), merging.find("merge_result"));
    assert!(result.left() < card.left() && card.right() < result.right());
    let (above, below) = (merging.line(Pane::Result, 4), merging.line(Pane::Result, 6));
    assert!(above.y < card.top() && card.bottom() < below.y);
    assert!(below.y - card.bottom() < px(22.0), "nothing else is there");
    assert_eq!(merging.bounds("merge_base_tag_0"), None);

    assert_eq!(merging.on_card(0, LOCAL).as_deref(), Some("local 5"));
    assert_eq!(merging.on_card(0, REMOTE).as_deref(), Some("remote 5"));
    assert_eq!(merging.on_card(0, BASE), None);
    let (local, remote) = (
        merging.find("merge_card_local_0"),
        merging.find("merge_card_remote_0"),
    );
    assert!(card.top() < local.top() && local.bottom() < remote.top());
    assert!(remote.bottom() < card.bottom());
    // They start where the lines of the result do.
    let text = merging.text_area(Pane::Result);
    assert!((local.left() - text.left()).abs() <= px(1.0));
    for (button, own) in [
        ("merge_take_local_0", local),
        ("merge_take_remote_0", remote),
    ] {
        let button = merging.find(button);
        assert!(button.bottom() <= own.top() && button.top() > own.top() - px(40.0));
    }
}

#[gpui::test]
fn a_card_decides_its_conflict_in_one_press(cx: &mut TestAppContext) {
    let mut merging = sixty(cx).narrow();
    let undecided = merging.result();
    for (button, text) in [
        ("merge_take_local_0", "local 5\n"),
        ("merge_take_remote_0", "remote 5\n"),
        ("merge_take_both_0", "local 5\nremote 5\n"),
    ] {
        merging.click(button);
        assert_eq!(merging.result(), undecided.replace("base 5\n", text));
        assert_eq!(merging.open_conflicts(), 1);
        // It goes on to the next one.
        assert_eq!(merging.selected(), Some(2));
        assert!(merging.bounds("merge_card_2").is_some());

        merging.show(0);
        assert_eq!(merging.bounds("merge_card_0"), None);
        merging.click("merge_undo_0");
        assert_eq!(merging.result(), undecided);
        assert_eq!(merging.on_card(0, LOCAL).as_deref(), Some("local 5"));
    }

    merging.click("merge_ignore_local_0");
    assert_eq!(merging.open_conflicts(), 2, "Remote is still open");
    assert_eq!(merging.bounds("merge_take_both_0"), None);
    merging.click("merge_ignore_remote_0");
    assert_eq!(merging.open_conflicts(), 1);
    assert_eq!(merging.result(), undecided);
    merging.show(0);
    assert_eq!(merging.bounds("merge_card_0"), None);
    assert!(merging.is_seen(Pane::Result, 5));
}

#[gpui::test]
fn a_side_that_is_used_already_gets_the_other_below_it(cx: &mut TestAppContext) {
    let mut merging = sixty(cx);
    merging.click("merge_take_remote_0");
    let mut merging = merging.narrow();
    assert_eq!(merging.on_card(0, REMOTE).as_deref(), Some("remote 5"));
    assert_eq!(merging.bounds("merge_take_remote_0"), None);
    assert_eq!(merging.bounds("merge_take_both_0"), None);
    merging.click("merge_undo_remote_0");
    assert!(merging.result().contains("line 4\nbase 5\nline 6\n"));
    merging.keys("secondary-z");

    merging.update(|view, cx| view.decide(0, MergeAction::Take(REMOTE), cx));
    merging.click("merge_take_local_0");
    assert!(
        merging
            .result()
            .contains("line 4\nremote 5\nlocal 5\nline 6\n")
    );
    assert_eq!(merging.open_conflicts(), 1);
}

#[gpui::test]
fn a_change_that_is_taken_back_becomes_a_card(cx: &mut TestAppContext) {
    let mut merging = sixty(cx).narrow();
    merging.show(1);
    assert_eq!(merging.bounds("merge_card_1"), None);
    let (undo, line) = (merging.find("merge_undo_1"), merging.line(Pane::Result, 20));
    assert!((undo.center().y - line.y).abs() <= px(1.0));
    merging.click("merge_undo_1");
    assert!(merging.result().contains("line 19\nline 20\nline 21\n"));
    assert_eq!(merging.on_card(1, LOCAL).as_deref(), Some("own 20"));
    for other in ["merge_take_remote_1", "merge_take_both_1"] {
        assert_eq!(merging.bounds(other), None, "{other}");
    }
    merging.click("merge_take_local_1");
    assert!(merging.result().contains("line 19\nown 20\nline 21\n"));
    assert_eq!(merging.bounds("merge_card_1"), None);
}

#[gpui::test]
fn a_card_shows_the_base_between_the_sides(cx: &mut TestAppContext) {
    let mut merging = sixty(cx).narrow();
    let before = merging.find("merge_card_0").size.height;
    merging.click("merge_base_0");
    assert_eq!(merging.on_card(0, BASE).as_deref(), Some("base 5"));
    let texts = ["local", "base", "remote"].map(|text| format!("merge_card_{text}_0"));
    let [local, base, remote] = texts.map(|text| merging.find(&text));
    assert!(local.bottom() < base.top() && base.bottom() < remote.top());
    assert!(merging.find("merge_card_0").size.height > before);

    // The others have none.
    merging.show(2);
    assert_eq!(merging.on_card(2, BASE), None);
    // The setting is about all of them, and one can still be different.
    merging.show_base_pane(true);
    assert_eq!(merging.on_card(2, BASE).as_deref(), Some("base 40"));
    assert_eq!(merging.bounds("merge_base"), None, "there is no pane");
    merging.click("merge_base_2");
    assert_eq!(merging.bounds("merge_card_base_2"), None);
    merging.show(0);
    assert!(merging.bounds("merge_card_base_0").is_some());

    merging.click("merge_use_base_0");
    assert!(merging.result().contains("line 4\nbase 5\nline 6\n"));
    assert_eq!(merging.open_conflicts(), 1);
}

#[gpui::test]
fn without_a_base_the_cards_have_only_the_sides(cx: &mut TestAppContext) {
    let document = merge(None, "a\nlocal\nc\n", "a\nremote\nc\n");
    let mut merging = Merging::open_document(cx, document).narrow();
    let before = merging.find("merge_card_0");
    merging.click("merge_base_0");
    merging.show_base_pane(true);
    assert_eq!(merging.find("merge_card_0"), before);
    merging.click("merge_take_local_0");
    assert_eq!(merging.result(), "a\nlocal\nc\n");
}

#[gpui::test]
fn a_side_without_lines_says_so(cx: &mut TestAppContext) {
    let mut merging = narrow(cx, "a\nb\nc\n", "a\nB\nc\n", "a\nc\n");
    assert_eq!(merging.on_card(0, LOCAL).as_deref(), Some("B"));
    assert_eq!(merging.on_card(0, REMOTE), None);
    assert_eq!(merging.bounds("merge_take_both_0"), None);
    merging.click("merge_take_remote_0");
    assert_eq!(merging.result(), "a\nc\n");
    merging.click("merge_undo_0");
    assert_eq!(merging.result(), "a\nb\nc\n");

    // And neither does a card need any in the result.
    let mut merging = narrow(cx, "a\nc\n", "a\nL\nc\n", "a\nR\nc\n");
    let card = merging.find("merge_card_0");
    assert!(merging.line(Pane::Result, 0).y < card.top());
    assert!(card.bottom() < merging.line(Pane::Result, 1).y);
    merging.click("merge_take_both_0");
    assert_eq!(merging.result(), "a\nL\nR\nc\n");
}

#[gpui::test]
fn people_type_beside_a_card_and_never_behind_it(cx: &mut TestAppContext) {
    let mut merging = sixty(cx).narrow();
    merging.click_line(4);
    merging.keys("end enter");
    merging.typing("above");
    merging.keys("down home");
    merging.typing("below ");
    let expected = "line 4\nabove\nbase 5\nbelow line 6\n";
    assert!(merging.result().contains(expected), "{}", merging.result());
    let card = merging.find("merge_card_0");
    assert!(merging.line(Pane::Result, 5).y < card.top());
    assert!(card.bottom() < merging.line(Pane::Result, 7).y);
    // The keys that delete stop at it.
    merging.keys("home backspace");
    assert!(merging.result().contains(expected));
    assert_eq!(merging.open_conflicts(), 2);
}

#[gpui::test]
fn a_file_that_is_one_card_keeps_its_text(cx: &mut TestAppContext) {
    let mut merging = narrow(cx, "base", "local", "remote");
    merging.update(|view, cx| {
        let input = view.input(Pane::Result).clone();
        cx.defer(move |app| {
            let window = app.windows()[0];
            let _ = window.update(app, |_, window, app| {
                let focus = input.read(app).focus_handle();
                window.focus(&focus, app);
            });
        });
    });
    merging.typing("x");
    merging.keys("backspace delete enter");
    assert_eq!(merging.result(), "base");
    assert_eq!(merging.open_conflicts(), 1);
    merging.click("merge_take_local_0");
    assert_eq!(merging.result(), "local");
    merging.typing("x");
    assert_eq!(merging.result().replace('x', ""), "local");
    assert!(
        merging.result().contains('x'),
        "now there is a line to type in"
    );
}

#[gpui::test]
fn a_press_on_a_card_selects_it_and_leaves_the_keyboard(cx: &mut TestAppContext) {
    let mut merging = sixty(cx).narrow();
    merging.show(1);
    merging.click_line(6);
    assert_eq!(merging.selected(), Some(1));
    let asked = merging.asked_for();
    merging.click("merge_card_title_0");
    assert_eq!(merging.selected(), Some(0));
    merging.typing("x");
    let result = merging.result();
    assert!(result.contains("base 5\n") && result.contains('x'));
    assert_eq!(merging.open_conflicts(), 2);
    assert!(asked.borrow().is_empty());

    let title = merging.find("merge_card_title_0").center();
    for (at, menus) in [
        (title, 1),
        // The text has the menu of an editor.
        (merging.find("merge_card_local_0").center(), 1),
    ] {
        merging
            .cx
            .simulate_mouse_down(at, MouseButton::Right, Modifiers::default());
        merging
            .cx
            .simulate_mouse_up(at, MouseButton::Right, Modifiers::default());
        merging.draw();
        assert_eq!(*asked.borrow(), vec!["menu"; menus]);
    }
}

#[gpui::test]
fn a_press_on_the_card_of_a_base_leaves_the_keyboard(cx: &mut TestAppContext) {
    let mut merging = sixty(cx);
    merging.update(|view, cx| {
        view.pick(0, MergeAction::TakeOnly(LOCAL), cx);
        view.toggle_base_of(0, cx);
    });
    merging.click_line(6);
    let card = merging.find("merge_base_card");
    let at = point(card.left() + px(60.0), card.top() + px(10.0));
    merging.cx.simulate_click(at, Modifiers::default());
    merging.draw();
    merging.typing("x");
    assert!(merging.result().contains('x'));
}

#[gpui::test]
fn the_texts_of_a_card_can_be_copied_from(cx: &mut TestAppContext) {
    let mut merging = sixty(cx).narrow();
    let text = merging.find("merge_card_remote_0");
    let at = point(text.left() + px(4.0), text.center().y);
    for click_count in [1, 2] {
        merging.cx.simulate_event(gpui::MouseDownEvent {
            position: at,
            modifiers: Modifiers::default(),
            button: MouseButton::Left,
            click_count,
            first_mouse: false,
        });
        merging
            .cx
            .simulate_mouse_up(at, MouseButton::Left, Modifiers::default());
    }
    merging.draw();
    merging.keys("secondary-c");
    let copied = merging.cx.read_from_clipboard();
    assert_eq!(
        copied.and_then(|item| item.text()).as_deref(),
        Some("remote")
    );
    // Nobody can type there.
    merging.typing("x");
    assert_eq!(merging.on_card(0, REMOTE).as_deref(), Some("remote 5"));

    // Once the card is gone, the keys are for the result.
    merging.click("merge_take_local_0");
    merging.typing("x");
    assert!(merging.result().contains('x'));
}

#[gpui::test]
fn a_long_text_scrolls_inside_its_card(cx: &mut TestAppContext) {
    let text = |name: &str, lines: usize| {
        numbered(80, |at| match at {
            4 => Some((0..lines).map(|own| format!("{name} {own}\n")).collect()),
            _ => None,
        })
    };
    let (base, local, remote) = (text("base", 1), text("local", 40), text("remote", 12));
    let mut merging = narrow(cx, &base, &local, &remote);
    let own = merging.find("merge_card_local_0");
    assert_eq!(
        own.size.height,
        merging.find("merge_card_remote_0").size.height
    );
    assert_eq!(own.size.height, px(12.0 * 22.0));
    let scrolled = |merging: &mut Merging| {
        let top = merging.excerpt(0, LOCAL, |excerpt, _| -excerpt.scroll.offset().y);
        f32::from(top.unwrap())
    };
    let before = merging.scroll_top(Pane::Result);
    merging.wheel(own.center(), 10.0);
    assert_eq!(scrolled(&mut merging), 200.0);
    merging.wheel(own.center(), 1000.0);
    assert_eq!(scrolled(&mut merging), 28.0 * 22.0);
    assert_eq!(merging.scroll_top(Pane::Result), before);
    // At its end the wheel goes on with the file.
    merging.wheel(own.center(), 2.0);
    assert_eq!(merging.scroll_top(Pane::Result), before + 40.0);
}

#[gpui::test]
fn a_card_has_room_for_a_scrollbar_only_where_a_line_is_long(cx: &mut TestAppContext) {
    let text = |name: &str, is_long: bool| {
        numbered(12, |at| match at {
            2 => Some(format!("{name}\n")),
            7 if is_long => Some(format!("{name} {}\n", "0123456789".repeat(10))),
            7 => Some(format!("{name}\n")),
            _ => None,
        })
    };
    let (base, local, remote) = (
        text("base", false),
        text("local", true),
        text("remote", false),
    );
    let mut merging = narrow(cx, &base, &local, &remote);
    let more = |merging: &mut Merging| {
        let (short, long) = (merging.find("merge_card_0"), merging.find("merge_card_1"));
        long.size.height - short.size.height
    };
    assert_eq!(more(&mut merging), Scrollbar::gutter());
    merging.resize(1600.0);
    assert_eq!(more(&mut merging), px(0.0));
}

#[gpui::test]
fn the_colours_of_the_file_are_on_the_cards(cx: &mut TestAppContext) {
    let page = |name: &str| format!("fn a() {{\n    let {name} = \"text\";\n}}\n");
    let mut merging = narrow(cx, &page("base"), &page("local"), &page("remote"));
    merging.click("merge_base_0");
    let colour = |merging: &mut Merging, input: MergeInput, word: &str| {
        merging.update(|view, cx| {
            let excerpt = view.excerpts.get(&(0, input)).unwrap();
            excerpt.input.clone().update(cx, |input, _| {
                let offset = input.text().find(word).unwrap();
                let runs = input.debug_effective_highlights_for_range(0..input.text().len());
                let run = runs.iter().find(|(range, _)| range.contains(&offset))?;
                Some((run.1.color?, run.1.background_color))
            })
        })
    };
    for theme in [AppTheme::gitcomet_dark(), AppTheme::gitcomet_light()] {
        merging.show_as(|display| display.theme = theme);
        for (input, name) in [
            (MergeInput::Local, "local"),
            (BASE, "base"),
            (MergeInput::Remote, "remote"),
        ] {
            let text = colour(&mut merging, input, "\"text\"").unwrap();
            let expected: gpui::Hsla = palette::IntoColor::into_color(theme.syntax.string);
            assert_eq!(text, (expected, None), "{name}");
            // The word that differs is marked.
            let word = colour(&mut merging, input, name).unwrap();
            assert!(word.1.is_some(), "{name}");
        }
    }
}

#[gpui::test]
fn only_the_cards_nearby_keep_their_texts(cx: &mut TestAppContext) {
    let text = |name: &str| numbered(800, |at| (at % 4 == 1).then(|| format!("{name} {at}\n")));
    let mut merging = narrow(cx, &text("base"), &text("local"), &text("remote"));
    let kept = |merging: &mut Merging| merging.read(|view, _| view.excerpts.len());
    let all = merging.read(|view, _| view.document().unwrap().changes().len());
    assert_eq!(all, 200);
    assert!(kept(&mut merging) < 20);
    for change in (0..all).step_by(5) {
        merging.show(change);
        assert_eq!(
            merging.on_card(change, LOCAL),
            Some(format!("local {}", change * 4 + 1))
        );
    }
    assert!(kept(&mut merging) < 70);
}

#[gpui::test]
fn a_change_both_sides_made_has_one_text_on_its_card(cx: &mut TestAppContext) {
    let mut merging = narrow(cx, "a\nb\nc\n", "a\nB\nc\n", "a\nB\nc\n");
    for (button, result) in [
        ("merge_take_local_0", "a\nB\nc\n"),
        ("merge_ignore_local_0", "a\nb\nc\n"),
    ] {
        merging.click("merge_undo_0");
        assert_eq!(merging.result(), "a\nb\nc\n");
        assert_eq!(merging.on_card(0, LOCAL).as_deref(), Some("B"));
        assert_eq!(merging.bounds("merge_card_remote_0"), None);
        merging.click(button);
        assert_eq!(merging.bounds("merge_card_0"), None, "{button}");
        assert_eq!(merging.result(), result);
    }
}

#[gpui::test]
fn the_selected_card_stays_selected_beside_another_change(cx: &mut TestAppContext) {
    let mut merging = narrow(
        cx,
        "a\nb\nc\nd\ne\n",
        "a\nleft\nC\nd\ne\n",
        "a\nright\nc\nd\ne\n",
    );
    let changes = merging.read(|view, _| view.document().unwrap().changes().len());
    assert_eq!(
        changes, 2,
        "a conflict, and a change of Local right below it"
    );
    // From above, the caret goes past the lines behind the card to the other
    // change.
    merging.click_line(0);
    merging.show(0);
    assert_eq!(merging.selected(), Some(0));
    merging.click("merge_take_local_0");
    merging.show(0);
    merging.click("merge_undo_0");
    assert_eq!(merging.selected(), Some(0));
    // The caret selects the change it is moved to.
    merging.click_line(2);
    assert_eq!(merging.selected(), Some(1));
}

#[gpui::test]
fn a_decided_card_leaves_its_lines_in_view(cx: &mut TestAppContext) {
    let text = |name: &str| {
        numbered(200, |at| match at {
            60 => Some((0..12).map(|own| format!("{name} {own}\n")).collect()),
            _ => None,
        })
    };
    let mut merging = narrow(cx, &text("base"), &text("local"), &text("remote"));
    merging.show(0);
    // Only the lower part of the card is in view.
    let (card, area) = (
        merging.find("merge_card_0"),
        merging.text_area(Pane::Result),
    );
    merging.wheel(
        area.center(),
        (card.center().y - area.top()).as_f32() / 20.0,
    );
    assert!(merging.find("merge_card_0").top() < area.top());
    merging.click("merge_take_remote_0");
    assert!(merging.is_seen(Pane::Result, 60));
    assert!(merging.is_seen(Pane::Result, 71));
}

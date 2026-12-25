//! Moving the borders between the panes.

use super::layout::sixty;
use super::wrapping::wrapped;
use super::*;
use crate::view::components::Scrollbar;

const PANES: [Pane; 3] = [Pane::Local, Pane::Result, Pane::Remote];

impl Merging<'_> {
    /// Press a border and take it along to a place this far away.
    fn move_border(&mut self, border: &str, across: f32, down: f32) {
        let from = self.find(border).center();
        let (left, none) = (MouseButton::Left, Modifiers::default());
        self.cx.simulate_mouse_down(from, left, none);
        for step in [0.5, 1.0] {
            let to = from + point(px(across * step), px(down * step));
            self.cx.simulate_mouse_move(to, Some(left), none);
            self.draw();
        }
        self.cx
            .simulate_mouse_up(from + point(px(across), px(down)), left, none);
        self.draw();
    }

    fn widths(&mut self) -> [f32; 3] {
        PANES.map(|pane| self.find(pane.id()).size.width.into())
    }

    fn heights(&mut self, panes: [Pane; 2]) -> [f32; 2] {
        panes.map(|pane| self.find(pane.id()).size.height.into())
    }

    /// The first line of the result in view.
    fn first_line(&mut self) -> usize {
        self.read(|view, _| {
            let lines = view.placement.lines(Pane::Result).unwrap();
            lines.line_at(view.text_in_view(Pane::Result).start)
        })
    }
}

fn is_about(sizes: &[f32], expected: &[f32]) {
    let far = |(own, expected): (&f32, &f32)| (own - expected).abs() > 1.0;
    assert!(
        !sizes.iter().zip(expected).any(far),
        "{sizes:?} for {expected:?}"
    );
}

#[gpui::test]
fn the_panes_beside_a_border_share_their_room(cx: &mut TestAppContext) {
    let mut merging = sixty(cx);
    let [local, result, remote] = merging.widths();
    is_about(&[local, remote], &[result; 2]);
    let title = merging.find("merge_title_result").left();
    let strip = merging.find("merge_border_texts_0");
    assert_eq!(strip, merging.find("merge_gutter_local"));

    merging.move_border("merge_border_texts_0", 80.0, 5.0);
    is_about(&merging.widths(), &[local + 80.0, result - 80.0, remote]);
    // The title and the buttons go along.
    let moved = merging.find("merge_title_result").left() - title;
    is_about(&[moved.into()], &[80.0]);
    let title = merging.find("merge_title_result").left() - merging.find("merge_result").left();
    is_about(&[title.into()], &[8.0]);
    let strip = merging.find("merge_border_texts_0");
    let button = merging.find("merge_take_local_0");
    assert!(strip.left() < button.left() && button.right() < strip.right());

    merging.move_border("merge_border_texts_1", 60.0, 0.0);
    is_about(
        &merging.widths(),
        &[local + 80.0, result - 20.0, remote - 60.0],
    );
    merging.click("merge_take_local_0");
    assert!(merging.result().contains("local 5\n"));
}

#[gpui::test]
fn every_pane_keeps_some_room(cx: &mut TestAppContext) {
    let mut merging = sixty(cx);
    let numbers = merging.text_area(Pane::Local).left() - merging.find("merge_local").left();
    let least = crate::view::DIFF_SPLIT_COL_MIN_PX + f32::from(numbers);
    let all: f32 = merging.widths().iter().sum();
    let remote = merging.widths()[2];
    merging.move_border("merge_border_texts_0", -900.0, 0.0);
    is_about(&merging.widths(), &[least, all - least - remote, remote]);
    merging.move_border("merge_border_texts_0", 900.0, 0.0);
    is_about(&merging.widths(), &[all - least - remote, least, remote]);
    merging.move_border("merge_border_texts_1", 900.0, 0.0);
    is_about(&merging.widths(), &[all - least - remote, remote, least]);
    merging.move_border("merge_border_texts_1", -900.0, 0.0);
    is_about(&merging.widths(), &[all - least - remote, least, remote]);

    // Four lines are what a row of panes needs, and its scrollbar.
    let line = merging.read(|view, cx| f32::from(view.line_height(cx)));
    let least = line * 4.0 + f32::from(Scrollbar::gutter());
    merging.arrange(STACKED);
    let rows = [Pane::Local, Pane::Result];
    let all: f32 = merging.heights(rows).iter().sum();
    merging.move_border("merge_border_sides_and_result_0", 0.0, -900.0);
    is_about(&merging.heights(rows), &[least, all - least]);
    merging.move_border("merge_border_sides_and_result_0", 0.0, 900.0);
    is_about(&merging.heights(rows), &[all - least, least]);

    // A window without room for both leaves the border where it is.
    merging.arrange(COLUMNS);
    let before = merging.read(|view, _| view.borders());
    merging.resize(500.0);
    merging.move_border("merge_border_texts_0", 40.0, 0.0);
    assert_eq!(merging.read(|view, _| view.borders()), before);
}

#[gpui::test]
fn every_layout_has_borders_of_its_own(cx: &mut TestAppContext) {
    let mut merging = sixty(cx);
    merging.move_border("merge_border_texts_0", 80.0, 0.0);
    let columns = merging.widths();

    merging.arrange(STACKED);
    let [local, _, remote] = merging.widths();
    is_about(&[local], &[remote]);
    merging.move_border("merge_border_sides_0", -100.0, 0.0);
    let stacked = merging.widths();
    is_about(&stacked, &[local - 100.0, stacked[1], remote + 100.0]);
    let rows = [Pane::Local, Pane::Result];
    let [sides, result] = merging.heights(rows);
    merging.move_border("merge_border_sides_and_result_0", 30.0, -50.0);
    is_about(&merging.heights(rows), &[sides - 50.0, result + 50.0]);
    let title = merging.find("merge_title_result");
    let below = merging.find("merge_result").top() - title.bottom();
    assert!(below > px(0.0) && below < px(10.0), "{below:?}");
    let between = merging.find("merge_border_sides_and_result_0").center().y;
    is_about(
        &[between.into()],
        &[merging.find("merge_local").bottom().into()],
    );

    // With the base in a pane, too.
    merging.show_base_pane(true);
    let of_base = |merging: &mut Merging| f32::from(merging.find("merge_base").size.width);
    let [local, _, remote] = merging.widths();
    let base = of_base(&mut merging);
    is_about(&[local, remote], &[base; 2]);
    merging.move_border("merge_border_inputs_1", 70.0, 0.0);
    is_about(&[of_base(&mut merging)], &[base + 70.0]);
    merging.arrange(COLUMNS);
    is_about(&merging.widths(), &columns);
    let rows = [Pane::Base, Pane::Result];
    let [base, texts] = merging.heights(rows);
    merging.move_border("merge_border_base_and_texts_0", 0.0, 40.0);
    is_about(&merging.heights(rows), &[base + 40.0, texts - 40.0]);
    let [local, result, remote] = columns;
    merging.move_border("merge_border_texts_0", 30.0, 0.0);
    is_about(&merging.widths(), &[local + 30.0, result - 30.0, remote]);
    merging.move_border("merge_border_texts_0", -30.0, 0.0);

    merging.show_base_pane(false);
    is_about(&merging.widths(), &columns);
    merging.arrange(STACKED);
    is_about(&merging.widths(), &stacked);
    // One column has no border.
    merging.arrange(CARDS);
    for border in ["texts_0", "sides_0", "inputs_0", "sides_and_result_0"] {
        assert_eq!(merging.bounds(&format!("merge_border_{border}")), None);
    }
}

#[gpui::test]
fn two_clicks_put_a_border_back(cx: &mut TestAppContext) {
    let mut merging = sixty(cx);
    let usual = merging.widths();
    merging.move_border("merge_border_texts_0", 80.0, 0.0);
    merging.move_border("merge_border_texts_1", -60.0, 0.0);
    let moved = merging.widths();
    let asked = merging.asked_for();
    let twice = |merging: &mut Merging, border: &str| {
        let at = merging.find(border).center();
        let (button, modifiers) = (MouseButton::Left, Modifiers::default());
        for click_count in 1..=2 {
            merging.cx.simulate_event(gpui::MouseDownEvent {
                position: at,
                modifiers,
                button,
                click_count,
                first_mouse: false,
            });
            merging.cx.simulate_event(gpui::MouseUpEvent {
                position: at,
                modifiers,
                button,
                click_count,
            });
            merging.draw();
        }
    };
    twice(&mut merging, "merge_border_texts_0");
    is_about(&merging.widths(), &[usual[0], moved[1] + 80.0, moved[2]]);
    assert_eq!(asked.borrow().len(), 1);
    twice(&mut merging, "merge_border_texts_1");
    is_about(&merging.widths(), &usual);
    let last = asked.borrow().last().copied();
    assert_eq!(last, Some(Asked::KeepBorders(Borders::default())));
}

#[gpui::test]
fn a_border_is_kept_once_somebody_lets_go_of_it(cx: &mut TestAppContext) {
    let mut merging = sixty(cx);
    let asked = merging.asked_for();
    let usual = merging.widths();
    // A press alone moves nothing, not even with a hand that shakes.
    merging.move_border("merge_border_texts_0", 0.0, 0.0);
    merging.move_border("merge_border_texts_0", 1.0, 1.0);
    assert_eq!(merging.widths(), usual);
    assert_eq!(*asked.borrow(), []);

    let from = merging.find("merge_border_texts_0").center();
    let (left, none) = (MouseButton::Left, Modifiers::default());
    merging.cx.simulate_mouse_down(from, left, none);
    for across in [10.0, 20.0, 40.0] {
        let to = from + point(px(across), px(0.0));
        merging.cx.simulate_mouse_move(to, Some(left), none);
        merging.draw();
        // The pane around the merge says how to show it before every frame.
        merging.show_as(|_| {});
    }
    is_about(
        &merging.widths(),
        &[usual[0] + 40.0, usual[1] - 40.0, usual[2]],
    );
    assert_eq!(*asked.borrow(), []);
    let end = from + point(px(40.0), px(0.0));
    merging.cx.simulate_mouse_up(end, left, none);
    merging.draw();
    let borders = merging.read(|view, _| view.borders());
    assert_eq!(*asked.borrow(), [Asked::KeepBorders(borders)]);
    is_about(
        &merging.widths(),
        &[usual[0] + 40.0, usual[1] - 40.0, usual[2]],
    );

    // The pointer is free again.
    merging.cx.simulate_mouse_move(from, None, none);
    merging.draw();
    assert_eq!(merging.read(|view, _| view.borders()), borders);
    // Another merge that is told about them has them from the start.
    merging.reopen_as(|_| {});
    merging.draw();
    assert_eq!(merging.read(|view, _| view.borders()), borders);
}

#[gpui::test]
fn borders_leave_the_other_things_alone(cx: &mut TestAppContext) {
    let mut merging = sixty(cx);
    let usual = merging.widths();
    // A button on the gutter is pressed, not the border below it.
    let button = merging.find("merge_take_local_0").center();
    merging.drag(button, button + point(px(3.0), px(0.0)));
    merging.drag(button, button + point(px(60.0), px(0.0)));
    assert_eq!(merging.widths(), usual);

    // The change that the pointer comes from is still the one it is at.
    let line = merging.line(Pane::Local, 20);
    let none = Modifiers::default();
    merging.cx.simulate_mouse_move(line, None, none);
    merging.draw();
    let hovered = merging.read(|view, _| view.hovered);
    assert!(hovered.is_some());
    let gutter = merging.find("merge_gutter_local").center();
    let beside = point(gutter.x, line.y);
    merging.cx.simulate_mouse_move(beside, None, none);
    merging.draw();
    assert_eq!(merging.read(|view, _| view.hovered), hovered);

    // Whoever types goes on typing afterwards.
    merging.click_line(1);
    merging.move_border("merge_border_texts_0", 30.0, 0.0);
    merging.typing("typed ");
    assert!(merging.result().contains("typed "));

    // The wheel turns the text below a border, and what is beside it can be
    // selected.
    merging.arrange(STACKED);
    let strip = merging.find("merge_border_sides_0");
    assert_eq!(strip.size.width, px(8.0));
    let selected = merging.selected();
    let conflict = merging.line(Pane::Local, 5);
    let edge = point(strip.left() + px(1.0), conflict.y);
    assert!(edge.x < merging.find("merge_local").right());
    merging.drag(edge, edge + point(px(-2.0), px(44.0)));
    assert_eq!(merging.selected(), selected, "no line was pressed");
    let text = merging.read(|view, cx| view.selected_text(Pane::Local, cx));
    assert_eq!(text, None);
    let strip = merging.find("merge_border_sides_0");
    let borders = merging.read(|view, _| view.borders());
    let top = merging.scroll_top(Pane::Local);
    merging.wheel(strip.origin + point(px(1.0), px(40.0)), 3.0);
    assert!(merging.scroll_top(Pane::Local) > top);
    merging.go_to_top();
    merging.select(Pane::Local, 1..3);
    let line = merging.line(Pane::Local, 2);
    let start = point(strip.left() - px(2.0), line.y);
    merging.drag(start, line);
    assert_eq!(merging.read(|view, _| view.borders()), borders);
    let selected = merging.read(|view, cx| view.selected_text(Pane::Local, cx));
    assert_eq!(selected.as_deref(), Some("line 2"));
}

#[gpui::test]
fn wrapped_lines_follow_a_border(cx: &mut TestAppContext) {
    let mut merging = wrapped(cx);
    for (layout, border, across, down) in [
        (COLUMNS, "merge_border_texts_0", 70.0, 0.0),
        (COLUMNS, "merge_border_texts_1", -50.0, 0.0),
        (STACKED, "merge_border_sides_0", -90.0, 0.0),
        (STACKED, "merge_border_sides_and_result_0", 0.0, -70.0),
    ] {
        merging.arrange(layout);
        merging.scroll_to(Pane::Result, 40);
        let before = merging.first_line();
        // The border is at the end of this pane.
        let pane = if border.ends_with("texts_1") {
            Pane::Remote
        } else {
            Pane::Local
        };
        let rows = merging.rows(pane);
        merging.move_border(border, across, down);
        merging.check_places();
        assert_eq!(merging.first_line(), before, "{border}");
        let is_wider = across != 0.0;
        assert_eq!(merging.rows(pane) != rows, is_wider, "{border}");
    }
}

#[test]
fn only_borders_that_leave_room_are_remembered() {
    let borders = |places: &[(&str, &[u16])]| {
        let places = places.iter();
        let places = places.map(|(split, places)| (split.to_string(), places.to_vec()));
        Borders::remembered(&places.collect())
    };
    let usual = Borders::default();
    assert_eq!(usual.chosen(), Default::default());
    assert_eq!(borders(&[]), usual);

    let chosen = borders(&[("texts", &[3_000, 9_000]), ("sides", &[2_000])]);
    assert_ne!(chosen, usual);
    let places = chosen.chosen();
    assert_eq!(places.keys().collect::<Vec<_>>(), ["sides", "texts"]);
    assert_eq!(Borders::remembered(&places), chosen);

    for odd in [
        &[][..],
        &[3_000],
        &[9_000, 3_000],
        &[3_000, 3_000],
        &[0, 6_000],
        &[6_000, 12_000],
        &[6_000, 60_000],
        &[3_000, 6_000, 9_000],
    ] {
        assert_eq!(borders(&[("texts", odd)]), usual, "{odd:?}");
        let one = borders(&[("texts", odd), ("sides", &[2_000])]);
        assert_eq!(one, borders(&[("sides", &[2_000])]), "{odd:?}");
    }
    assert_eq!(borders(&[("another layout", &[3_000])]), usual);
}

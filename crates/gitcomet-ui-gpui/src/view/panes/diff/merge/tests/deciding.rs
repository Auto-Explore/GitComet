use super::*;

const BASE: &str = "fn main() {\n    one();\n    two();\n}\n";
const OURS: &str = "fn main() {\n    one(1);\n    two();\n}\n";
const THEIRS: &str = "fn main() {\n    one(2);\n    two();\n}\n";

#[gpui::test]
fn every_text_is_shown_with_the_base_in_an_undecided_conflict(cx: &mut TestAppContext) {
    let mut merging = Merging::open(cx, BASE, OURS, THEIRS);
    assert_eq!(merging.text(Pane::Local), OURS);
    assert_eq!(merging.text(Pane::Remote), THEIRS);
    assert_eq!(merging.result(), BASE);
    let conflict = merging.line(Pane::Result, 1);
    let tag = merging.find("merge_base_tag_0");
    assert!(tag.top() < conflict.y && conflict.y < tag.bottom());
    assert_eq!(merging.read(|view, _| view.selected()), Some(0));
}

#[gpui::test]
fn the_arrows_put_their_sides_below_each_other(cx: &mut TestAppContext) {
    let mut merging = Merging::open(cx, BASE, OURS, THEIRS);
    merging.click("merge_take_remote_0");
    assert_eq!(merging.result(), THEIRS);
    assert_eq!(merging.open_conflicts(), 1);
    assert_eq!(merging.bounds("merge_base_tag_0"), None);
    assert_eq!(merging.bounds("merge_take_remote_0"), None);

    merging.click("merge_take_local_0");
    let both = "fn main() {\n    one(2);\n    one(1);\n    two();\n}\n";
    assert_eq!(merging.result(), both);
    assert_eq!(merging.open_conflicts(), 0);

    merging.click("merge_undo_remote_0");
    assert_eq!(merging.result(), OURS);
    merging.click("merge_ignore_remote_0");
    assert_eq!(merging.result(), OURS);
    assert_eq!(merging.open_conflicts(), 0);
}

#[gpui::test]
fn a_ctrl_click_on_an_arrow_leaves_out_the_other_side(cx: &mut TestAppContext) {
    let mut merging = Merging::open(cx, BASE, OURS, THEIRS);
    merging.click_with("merge_take_local_0", Modifiers::secondary_key());
    assert_eq!(merging.result(), OURS);
    assert_eq!(merging.open_conflicts(), 0);
}

#[gpui::test]
fn undo_goes_back_one_press_at_a_time(cx: &mut TestAppContext) {
    let mut merging = Merging::open(cx, BASE, OURS, THEIRS);
    merging.click("merge_take_local_0");
    merging.click("merge_ignore_remote_0");
    let at = merging.line(Pane::Result, 2);
    merging.cx.simulate_click(at, Modifiers::default());

    merging.keys("secondary-z");
    assert_eq!(
        (merging.result().as_str(), merging.open_conflicts()),
        (OURS, 1)
    );
    merging.keys("secondary-z");
    assert_eq!(
        (merging.result().as_str(), merging.open_conflicts()),
        (BASE, 1)
    );
    merging.find("merge_take_local_0");
    merging.keys("secondary-shift-z");
    merging.keys("secondary-shift-z");
    assert_eq!(
        (merging.result().as_str(), merging.open_conflicts()),
        (OURS, 0)
    );
}

#[gpui::test]
fn typing_in_a_conflict_decides_it(cx: &mut TestAppContext) {
    let mut merging = Merging::open(cx, BASE, OURS, THEIRS);
    let at = merging.line(Pane::Result, 1);
    merging.cx.simulate_click(at, Modifiers::default());
    merging.keys("end");
    merging.typing(" // both");
    assert_eq!(
        merging.result(),
        "fn main() {\n    one(); // both\n    two();\n}\n"
    );
    assert_eq!(merging.open_conflicts(), 0);
    // Either side takes the typed text back.
    merging.click("merge_undo_local_0");
    assert_eq!(
        (merging.result().as_str(), merging.open_conflicts()),
        (BASE, 1)
    );
}

#[gpui::test]
fn a_conflict_without_base_text_has_a_row_to_type_into(cx: &mut TestAppContext) {
    let mut merging = Merging::open_document(cx, merge(None, "a\nlocal\nz\n", "a\nremote\nz\n"));
    assert_eq!(merging.result(), "a\nz\n");
    let row = merging.find("merge_empty_conflict_0");
    let (first, last) = (merging.line(Pane::Result, 0), merging.line(Pane::Result, 1));
    assert!(first.y < row.top() && row.bottom() < last.y);

    merging.click("merge_empty_conflict_0");
    assert_eq!(merging.bounds("merge_empty_conflict_0"), None);
    merging.typing("both");
    assert_eq!(merging.result(), "a\nboth\nz\n");
    assert_eq!(merging.open_conflicts(), 0);
}

#[gpui::test]
fn deciding_a_conflict_leads_to_the_next(cx: &mut TestAppContext) {
    let text = |name: &str| numbered(200, |at| (at % 60 == 30).then(|| format!("{name} {at}\n")));
    let mut merging = Merging::open(cx, &text("base"), &text("local"), &text("remote"));
    assert_eq!(merging.open_conflicts(), 3);
    merging.click_with("merge_take_local_0", Modifiers::secondary_key());
    assert_eq!(merging.read(|view, _| view.selected()), Some(1));
    merging.find("merge_take_local_1");

    // From the last one it goes back to one that was left out before.
    merging.update(|view, cx| view.show_change(2, cx));
    merging.click_with("merge_take_remote_2", Modifiers::secondary_key());
    assert_eq!(merging.read(|view, _| view.selected()), Some(1));
    merging.find("merge_take_local_1");
}

#[gpui::test]
fn take_all_decides_what_is_left(cx: &mut TestAppContext) {
    let text = |name: &str| numbered(30, |at| (at % 10 == 5).then(|| format!("{name} {at}\n")));
    let mut merging = Merging::open(cx, &text("base"), &text("local"), &text("remote"));
    merging.click_with("merge_take_local_1", Modifiers::secondary_key());
    merging.click("merge_take_all_remote");
    let expected = numbered(30, |at| {
        (at % 10 == 5).then(|| format!("{} {at}\n", if at == 15 { "local" } else { "remote" }))
    });
    assert_eq!(merging.result(), expected);
    assert_eq!(merging.open_conflicts(), 0);

    // All of them are one step to undo.
    let at = merging.line(Pane::Result, 0);
    merging.cx.simulate_click(at, Modifiers::default());
    merging.keys("secondary-z");
    assert_eq!(merging.open_conflicts(), 2);
}

#[gpui::test]
fn a_press_on_a_change_selects_it(cx: &mut TestAppContext) {
    let text = |name: &str| numbered(30, |at| (at % 10 == 5).then(|| format!("{name} {at}\n")));
    let mut merging = Merging::open(cx, &text("base"), &text("local"), &text("remote"));
    for (pane, line, selected) in [
        (Pane::Local, 15, 1),
        (Pane::Result, 25, 2),
        (Pane::Remote, 5, 0),
        // Nothing is there to select.
        (Pane::Remote, 8, 0),
    ] {
        let at = merging.line(pane, line);
        merging.cx.simulate_click(at, Modifiers::default());
        merging.draw();
        assert_eq!(merging.read(|view, _| view.selected()), Some(selected));
    }
}

#[gpui::test]
fn the_caret_and_the_selected_change_go_together(cx: &mut TestAppContext) {
    let text = |name: &str| numbered(30, |at| (at % 10 == 5).then(|| format!("{name} {at}\n")));
    let mut merging = Merging::open(cx, &text("base"), &text("local"), &text("remote"));
    let caret_line = |merging: &mut Merging<'_>| {
        merging.read(|view, cx| {
            let input = view.input(Pane::Result).read(cx);
            input.text()[..input.cursor_offset()].matches('\n').count()
        })
    };
    let selected = |merging: &mut Merging<'_>| merging.read(|view, _| view.selected());
    assert_eq!(caret_line(&mut merging), 5);

    // Whoever types goes on at the change that a key or a button went to.
    let at = merging.line(Pane::Result, 0);
    merging.cx.simulate_click(at, Modifiers::default());
    assert_eq!(caret_line(&mut merging), 0);
    merging.update(|view, cx| view.step(MergeStep::NextConflict, cx));
    assert_eq!(caret_line(&mut merging), 15);

    // The keys decide the change that the caret was moved to.
    merging.keys(&["down"; 9].join(" "));
    assert_eq!(selected(&mut merging), Some(1), "none is there yet");
    merging.keys("down end");
    assert_eq!(selected(&mut merging), Some(2));
    merging.keys("down");
    assert_eq!(selected(&mut merging), Some(2), "none is there");
    merging.keys(&["up"; 11].join(" "));
    assert_eq!(selected(&mut merging), Some(1));

    // A decision above the caret moves its text, not the caret.
    merging.show_as(|display| display.auto_advance = false);
    merging.click("merge_take_local_0");
    merging.click("merge_take_remote_0");
    assert_eq!(caret_line(&mut merging), 16);
    assert_eq!(selected(&mut merging), Some(0));

    // And the keyboard is still there.
    merging.typing("x");
    assert!(merging.result().contains("base 15x\n"));
}

#[gpui::test]
fn a_change_of_one_side_can_be_taken_back(cx: &mut TestAppContext) {
    let mut merging = Merging::open(cx, "a\nb\nc\n", "a\nB\nc\n", "a\nb\nc\n");
    assert_eq!(merging.result(), "a\nB\nc\n");
    assert_eq!(merging.bounds("merge_undo_remote_0"), None);
    merging.click("merge_undo_local_0");
    assert_eq!(merging.result(), "a\nb\nc\n");
    assert_eq!(merging.open_conflicts(), 0);
    merging.click("merge_take_local_0");
    assert_eq!(merging.result(), "a\nB\nc\n");
}

#[gpui::test]
fn the_decision_messages_name_the_side(_cx: &mut TestAppContext) {
    let (mut document, text) = merge(Some(BASE), OURS, THEIRS);
    let result = crate::kit::rope::Rope::from_text(&text);
    let take = |document: &MergeDocument, side, on_card| {
        let decision = document.decision(0).unwrap();
        let change = document.change(0).unwrap();
        buttons::take_tooltip(side, change, &decision, on_card).to_string()
    };
    assert!(take(&document, LOCAL, false).starts_with("Use Local."));
    assert_eq!(
        take(&document, LOCAL, true),
        "Use Local and leave out Remote"
    );
    document.decide(0, MergeAction::Take(LOCAL), &result);
    for on_card in [false, true] {
        assert_eq!(take(&document, REMOTE, on_card), "Add Remote below Local");
    }
}

use super::*;
use std::cell::RefCell;

const BASE: &str = "one\ntwo\nthree\nfour\nfive\n";
const OURS: &str = "one\nTWO\nthree\nFOUR\nfive\n";
const THEIRS: &str = "one\n2\nthree\n4\nfive\n";

fn markers(local: &str, remote: &str) -> String {
    format!("<<<<<<< ours\n{local}=======\n{remote}>>>>>>> theirs\n")
}

/// 200 numbered lines in conflict at 20 and 150.
fn two_conflicts(name: &str) -> String {
    numbered(200, |at| {
        [20, 150].contains(&at).then(|| format!("{name} {at}\n"))
    })
}

#[gpui::test]
fn the_texts_that_were_still_loading_take_their_places(cx: &mut TestAppContext) {
    let (local, remote) = (two_conflicts("local"), two_conflicts("remote"));
    let marked = numbered(200, |at| {
        [20, 150]
            .contains(&at)
            .then(|| markers(&format!("local {at}\n"), &format!("remote {at}\n")))
    });
    let mut merging = Merging::open_document(cx, MergeDocument::from_markers(&marked));
    merging.update(|view, cx| view.step(MergeStep::NextConflict, cx));
    // Not where the view would scroll to by itself.
    let at = merging.find(Pane::Result.id()).center();
    merging.wheel(at, -5.0);
    let top = |merging: &mut Merging| {
        merging.read(|view, _| {
            let conflict = view.placement.change(Pane::Result, 1).unwrap();
            view.window_y(Pane::Result, conflict.start)
        })
    };
    let before = top(&mut merging);

    let (document, result) = merge(Some(&two_conflicts("base")), &local, &remote);
    merging.update(|view, cx| view.replace(document, result, None, cx));
    assert_eq!(merging.read(|view, _| view.selected()), Some(1));
    assert_eq!(top(&mut merging), before);
    assert_eq!(merging.result(), two_conflicts("base"));
}

#[gpui::test]
fn a_merge_that_was_not_drawn_yet_still_shows_its_first_conflict(cx: &mut TestAppContext) {
    let mut merging = Merging::open(cx, BASE, OURS, THEIRS);
    let texts = |name: &str| numbered(300, |at| (at == 250).then(|| format!("{name}\n")));
    let marked = numbered(300, |at| {
        (at == 250).then(|| markers("local\n", "remote\n"))
    });
    merging.update(|view, cx| {
        let (document, result) = MergeDocument::from_markers(&marked);
        view.open(document, result, None, cx);
        let (document, result) = merge(Some(&texts("base")), &texts("local"), &texts("remote"));
        view.replace(document, result, None, cx);
    });
    let conflict = merging.line(Pane::Result, 250);
    assert!(merging.find(Pane::Result.id()).contains(&conflict));
}

#[gpui::test]
fn undo_stops_at_the_file_that_was_opened(cx: &mut TestAppContext) {
    let mut merging = Merging::open(cx, BASE, OURS, THEIRS);
    merging.click("merge_take_local_0");
    let (document, result) = merge(Some(BASE), OURS, THEIRS);
    merging.update(|view, cx| view.replace(document, result, None, cx));
    let at = merging.line(Pane::Result, 0);
    merging.cx.simulate_click(at, Modifiers::default());
    merging.keys("secondary-z");
    assert_eq!(merging.result(), BASE);
    assert_eq!(merging.open_conflicts(), 2);
    merging.find("merge_take_local_0");
}

#[gpui::test]
fn starting_over_is_one_step_to_undo(cx: &mut TestAppContext) {
    let mut merging = Merging::open(cx, BASE, OURS, THEIRS);
    merging.click_with("merge_take_local_0", Modifiers::secondary_key());
    merging.click_with("merge_take_remote_1", Modifiers::secondary_key());
    let at = merging.line(Pane::Result, 4);
    merging.cx.simulate_click(at, Modifiers::default());
    merging.typing("my ");
    let decided = merging.result();

    let (document, result) = merge(Some(BASE), OURS, THEIRS);
    merging.update(|view, cx| view.start_over(document, result, cx));
    assert_eq!(merging.result(), BASE);
    assert_eq!(merging.open_conflicts(), 2);
    assert_eq!(merging.read(|view, _| view.selected()), Some(0));
    merging.find("merge_take_local_0");

    let at = merging.line(Pane::Result, 0);
    merging.cx.simulate_click(at, Modifiers::default());
    merging.keys("secondary-z");
    assert_eq!(merging.result(), decided);
    assert_eq!(merging.open_conflicts(), 0);
}

#[gpui::test]
fn a_merge_is_as_it_was_after_an_undo(cx: &mut TestAppContext) {
    let mut merging = Merging::open(cx, BASE, OURS, THEIRS);
    let version = |merging: &mut Merging| merging.read(|view, cx| view.version(cx));
    let opened = version(&mut merging);
    assert_eq!(version(&mut merging), opened);

    // A decision that leaves the text alone counts too.
    merging.click("merge_ignore_local_0");
    let ignored = version(&mut merging);
    assert_ne!(ignored, opened);
    merging.click("merge_take_remote_0");
    assert_ne!(version(&mut merging), ignored);

    let at = merging.line(Pane::Result, 0);
    merging.cx.simulate_click(at, Modifiers::default());
    merging.keys("secondary-z");
    assert_eq!(version(&mut merging), ignored);
    merging.keys("secondary-z");
    assert_eq!(version(&mut merging), opened);
    merging.keys("secondary-shift-z secondary-shift-z");
    assert_ne!(version(&mut merging), opened);
}

#[gpui::test]
fn open_conflicts_are_written_with_markers(cx: &mut TestAppContext) {
    let mut merging = Merging::open(cx, BASE, OURS, THEIRS);
    merging.click_with("merge_take_remote_0", Modifiers::secondary_key());
    let written = merging.read(|view, cx| view.text_with_markers(&MarkerStyle::default(), cx));
    let expected = format!("one\n2\nthree\n{}five\n", markers("FOUR\n", "4\n"));
    assert_eq!(written, expected);
}

#[gpui::test]
fn a_right_click_asks_for_the_menu_of_the_change_there(cx: &mut TestAppContext) {
    let mut merging = Merging::open(cx, BASE, OURS, THEIRS);
    let asked = Rc::new(RefCell::new(Vec::new()));
    let _events = merging.cx.update(|_, app| {
        let asked = asked.clone();
        app.subscribe(&merging.view, move |_, event, _| {
            if let MergeEvent::Menu { pane, change, .. } = event {
                asked.borrow_mut().push((*pane, *change));
            }
        })
    });
    for (pane, line) in [(Pane::Remote, 3), (Pane::Result, 1), (Pane::Local, 4)] {
        let at = merging.line(pane, line);
        merging
            .cx
            .simulate_mouse_down(at, MouseButton::Right, Modifiers::default());
        merging
            .cx
            .simulate_mouse_up(at, MouseButton::Right, Modifiers::default());
    }
    assert_eq!(
        *asked.borrow(),
        [
            (Pane::Remote, Some(1)),
            (Pane::Result, Some(0)),
            (Pane::Local, None)
        ]
    );
    assert_eq!(merging.read(|view, _| view.selected()), Some(0));
}

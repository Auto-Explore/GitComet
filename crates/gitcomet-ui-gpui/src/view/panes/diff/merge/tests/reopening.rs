use super::*;
use gitcomet_core::conflict_session::MarkerSize;

const BASE: &str = "one\ntwo\nthree\nfour\nfive\n";
const OURS: &str = "one\nTWO\nthree\nFOUR\nfive\n";
const THEIRS: &str = "one\n2\nthree\n4\nfive\n";

fn markers(local: &str, remote: &str) -> String {
    format!("<<<<<<< ours\n{local}=======\n{remote}>>>>>>> theirs\n")
}

/// The merge of a file whose sides are not loaded yet.
fn from_markers(text: &str) -> (MergeDocument, String) {
    let (document, result, _) = MergeDocument::from_markers(text, MarkerSize::default());
    (document, result)
}

impl Merging<'_> {
    fn written(&mut self) -> String {
        self.read(|view, cx| {
            let result = view.result(cx).unwrap();
            result.text_with_markers(&MarkerStyle::default())
        })
    }

    /// Show the same file as `merge`, which knows its sides.
    fn take_sides(&mut self, (document, fresh): (MergeDocument, String)) {
        let (document, result, marked) = document.adopt(&fresh, &self.written());
        let merge = PreparedMerge::new(document, &result, Some(marked), 4);
        self.update(|view, cx| view.replace(merge, Path::new("merge.txt"), cx));
    }

    /// Where the line that reads `text` is in the window.
    fn place_of(&mut self, pane: Pane, text: &str) -> Pixels {
        let of_pane = self.text(pane);
        let mut lines = of_pane.lines();
        let line = lines.position(|line| line == text).expect("the line");
        self.line(pane, line).y
    }

    /// Where the text of a change starts in the result.
    fn change_top(&mut self, change: usize) -> Pixels {
        self.read(|view, _| {
            let lines = view.placement.change(Pane::Result, change).unwrap();
            view.window_y(Pane::Result, lines.start)
        })
    }
}

/// 200 numbered lines in conflict at 20 and 150. The first conflict has a long
/// base, which moves everything below it once it is loaded.
fn two_conflicts(name: &str) -> String {
    numbered(200, |at| match at {
        20 if name == "base" => Some("base 20\n".repeat(12)),
        20 | 150 => Some(format!("{name} {at}\n")),
        _ => None,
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
    let mut merging = Merging::open_document(cx, from_markers(&marked));
    merging.update(|view, cx| view.step(MergeStep::NextConflict, cx));
    // Not where the view would scroll to by itself.
    let at = merging.find(Pane::Result.id()).center();
    merging.wheel(at, -5.0);
    let before = merging.change_top(1);

    let planned = || merge(Some(&two_conflicts("base")), &local, &remote);
    merging.take_sides(planned());
    assert_eq!(merging.selected(), Some(1));
    assert_eq!(merging.change_top(1), before);
    assert_eq!(merging.result(), two_conflicts("base"));

    // The conflicts of a file that was read again are likely the same.
    merging.update(|view, cx| {
        view.replace(prepared(planned()), Path::new("merge.txt"), cx);
    });
    assert_eq!(merging.selected(), Some(1));
    assert_eq!(merging.change_top(1), before);
}

/// Local has fewer lines than Git's file, which has those of Remote too.
#[gpui::test]
fn the_sides_come_to_the_conflict_also_when_each_scrolls_on_its_own(cx: &mut TestAppContext) {
    let text = |conflict: String, has_more: bool| {
        numbered(200, |at| match at {
            100 if has_more => Some("more\n".repeat(60)),
            150 => Some(conflict.clone()),
            _ => None,
        })
    };
    let marked = text(markers("local\n", "remote\n"), true);
    let mut merging = Merging::open_document(cx, from_markers(&marked));
    merging.scroll_as(DiffScrollSync::None);
    let remote = merging.find(Pane::Remote.id()).center();
    merging.wheel(remote, -10_000.0);
    let [base, local] = ["base\n", "local\n"].map(|own| text(own.into(), false));
    merging.take_sides(merge(Some(&base), &local, &text("remote\n".into(), true)));
    for (pane, line) in [(Pane::Local, 150), (Pane::Result, 209), (Pane::Remote, 209)] {
        assert!(merging.is_seen(pane, line), "{pane:?}");
    }
}

/// Git marks conflicts that are close together as one, so there may be more of
/// them than it looked like.
#[gpui::test]
fn the_same_conflict_is_selected_among_more(cx: &mut TestAppContext) {
    let text = |name: &str| {
        numbered(60, |at| {
            [3, 5, 9].contains(&at).then(|| format!("{name} {at}\n"))
        })
    };
    let (base, local, remote) = (text("base"), text("local"), text("remote"));
    let base = base.replace("base 5\n", &"base 5\n".repeat(12));
    let marked = numbered(60, |at| match at {
        3 => {
            let lines = |name| format!("{name} 3\nline 4\n{name} 5\n");
            Some(markers(&lines("local"), &lines("remote")))
        }
        4 | 5 => Some(String::new()),
        9 => Some(markers("local 9\n", "remote 9\n")),
        _ => None,
    });
    let mut merging = Merging::open_document(cx, from_markers(&marked));
    merging.update(|view, cx| view.step(MergeStep::NextConflict, cx));
    let before = merging.change_top(1);
    merging.take_sides(merge(Some(&base), &local, &remote));
    assert_eq!(merging.open_conflicts(), 3);
    assert_eq!(merging.selected(), Some(2));
    assert_eq!(merging.change_top(2), before);
}

/// Whoever reads or types elsewhere is still there when the sides are loaded.
#[gpui::test]
fn the_text_in_view_and_the_caret_stay(cx: &mut TestAppContext) {
    let marked = numbered(200, |at| {
        [20, 150]
            .contains(&at)
            .then(|| markers(&format!("local {at}\n"), &format!("remote {at}\n")))
    });
    let mut merging = Merging::open_document(cx, from_markers(&marked));
    let at = merging.find(Pane::Result.id()).center();
    merging.wheel(at, 75.0);
    let line = merging.result().lines().position(|line| line == "line 90");
    merging.click_line(line.unwrap());
    merging.keys("home");
    merging.typing("my ");
    let before = merging.place_of(Pane::Result, "my line 90");
    assert_eq!(merging.selected(), Some(0), "it is far above");

    let sides = ["base", "local", "remote"].map(two_conflicts);
    merging.take_sides(merge(Some(&sides[0]), &sides[1], &sides[2]));
    assert_eq!(merging.place_of(Pane::Result, "my line 90"), before);
    assert_eq!(merging.selected(), Some(0));
    merging.typing("own ");
    let expected = two_conflicts("base").replace("line 90\n", "my own line 90\n");
    assert_eq!(merging.result(), expected);
}

/// Nobody knows what else a side changed, only what is in conflict.
#[gpui::test]
fn the_view_stays_at_a_change_that_is_no_conflict(cx: &mut TestAppContext) {
    let text = |name: &str| {
        numbered(200, |at| {
            let is_changed = at == 150 || (at == 20 && name == "local");
            is_changed.then(|| format!("{name} {at}\n"))
        })
    };
    let sides = ["base", "local", "remote"].map(text);
    let planned = || merge(Some(&sides[0]), &sides[1], &sides[2]);
    let mut merging = Merging::open_document(cx, planned());
    merging.update(|view, cx| view.show_change(0, cx));
    let before = merging.place_of(Pane::Result, "local 20");
    merging.take_sides(planned());
    assert_eq!(merging.place_of(Pane::Result, "local 20"), before);
    assert_eq!(merging.selected(), Some(1));
}

/// The base text of a long conflict fills the view, and nothing else has a
/// place that can be told.
#[gpui::test]
fn a_long_conflict_stays_in_view(cx: &mut TestAppContext) {
    let long = |name: &str| {
        (0..100)
            .map(|at| format!("{name} {at}\n"))
            .collect::<String>()
    };
    let text = |name: &str| {
        numbered(60, |at| match at {
            5 if name == "base" => Some("base above\n".repeat(12)),
            5 => Some(format!("{name} above\n")),
            30 => Some(long(name)),
            _ => None,
        })
    };
    let marked = |text: &dyn Fn(&str) -> String| {
        let base = format!("||||||| base\n{}=======\n", text("base"));
        Some(markers(&text("local"), &text("remote")).replace("=======\n", &base))
    };
    let marked = numbered(60, |at| match at {
        5 => marked(&|name| format!("{name} above\n")),
        30 => marked(&long),
        _ => None,
    });
    let mut merging = Merging::open_document(cx, from_markers(&marked));
    merging.go_to_top();
    let at = merging.find(Pane::Result.id()).center();
    merging.wheel(at, 80.0);
    let before = merging.place_of(Pane::Result, "base 50");
    let scrolled = merging.scroll_top(Pane::Result);
    merging.take_sides(merge(Some(&text("base")), &text("local"), &text("remote")));
    assert_eq!(merging.place_of(Pane::Result, "base 50"), before);
    assert_ne!(merging.scroll_top(Pane::Result), scrolled);
}

#[gpui::test]
fn a_merge_that_was_not_drawn_yet_still_shows_its_first_conflict(cx: &mut TestAppContext) {
    let mut merging = Merging::open(cx, BASE, OURS, THEIRS);
    let texts = |name: &str| numbered(300, |at| (at == 250).then(|| format!("{name}\n")));
    let marked = numbered(300, |at| {
        (at == 250).then(|| markers("local\n", "remote\n"))
    });
    merging.update(|view, cx| {
        let (document, result) = from_markers(&marked);
        view.open(prepared((document, result)), Path::new("merge.txt"), cx);
        let (document, result) = merge(Some(&texts("base")), &texts("local"), &texts("remote"));
        view.replace(prepared((document, result)), Path::new("merge.txt"), cx);
    });
    let conflict = merging.line(Pane::Result, 250);
    assert!(merging.find(Pane::Result.id()).contains(&conflict));
}

#[gpui::test]
fn a_conflict_that_was_not_there_before_is_selected(cx: &mut TestAppContext) {
    let mut merging = Merging::open(cx, BASE, OURS, BASE);
    assert_eq!(merging.selected(), None);
    let conflicted = prepared(merge(Some(BASE), OURS, THEIRS));
    merging.update(|view, cx| view.replace(conflicted, Path::new("merge.txt"), cx));
    assert_eq!(merging.selected(), Some(0));
}

#[gpui::test]
fn undo_stops_at_the_file_that_was_opened(cx: &mut TestAppContext) {
    let mut merging = Merging::open(cx, BASE, OURS, THEIRS);
    merging.click("merge_take_local_0");
    let (document, result) = merge(Some(BASE), OURS, THEIRS);
    merging
        .update(|view, cx| view.replace(prepared((document, result)), Path::new("merge.txt"), cx));
    let at = merging.line(Pane::Result, 0);
    merging.cx.simulate_click(at, Modifiers::default());
    merging.keys("secondary-z");
    assert_eq!(merging.result(), BASE);
    assert_eq!(merging.open_conflicts(), 2);
    merging.find("merge_take_local_0");

    // Not even one that says the same goes on from the one before it.
    merging.typing("x");
    merging.keys("secondary-z");
    assert_eq!(merging.result(), BASE);
    let same = prepared(merge(Some(BASE), OURS, THEIRS));
    merging.update(|view, cx| view.replace(same, Path::new("merge.txt"), cx));
    merging.keys("secondary-shift-z");
    assert_eq!(merging.result(), BASE);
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
    let expected = format!("one\n2\nthree\n{}five\n", markers("FOUR\n", "4\n"));
    assert_eq!(merging.written(), expected);
}

#[gpui::test]
fn a_right_click_asks_for_the_menu_of_the_change_there(cx: &mut TestAppContext) {
    let mut merging = Merging::open(cx, BASE, OURS, THEIRS);
    let asked = merging.asked_for();
    for (pane, line, change) in [
        (Pane::Remote, 3, Some(1)),
        (Pane::Result, 1, Some(0)),
        (Pane::Local, 4, None),
    ] {
        let at = merging.line(pane, line);
        merging.right_click(at);
        assert_eq!(asked.take(), [Asked::Menu(pane, change)]);
    }
    assert_eq!(merging.read(|view, _| view.selected()), Some(0));
}

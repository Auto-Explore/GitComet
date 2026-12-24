//! The base of a merge: its button in the header, its menu entry and its keys.

use super::*;
use crate::view::panes::diff::merge::{NO_BASE, Pane};
use gpui::MouseButton;

/// The entry of the menu that opens the card.
const SHOW: &str = "context_menu_show_base";

impl Opened<'_> {
    fn is_on_screen(&mut self, selector: &'static str) -> bool {
        self.cx.debug_bounds(selector).is_some()
    }

    /// Go to a change, open its menu on what has `selector` there, and click
    /// one of the entries.
    fn choose(&mut self, change: usize, selector: &'static str, entry: &'static str) {
        let merge = merge_view(self.cx, &self.view);
        merge.update(self.cx, |merge, cx| merge.show_change(change, cx));
        self.draw();
        let place = self.cx.debug_bounds(selector);
        let at = place.unwrap_or_else(|| panic!("{selector} is not on screen"));
        let at = at.center();
        let (right, none) = (MouseButton::Right, Modifiers::default());
        self.cx.simulate_mouse_down(at, right, none);
        self.cx.simulate_mouse_up(at, right, none);
        self.draw();
        self.click(entry);
    }

    /// The change whose base has a card now.
    fn open_card(&mut self) -> Option<usize> {
        self.read(|pane, cx| {
            let merge = pane.merge_view()?.read(cx);
            let count = merge.document()?.changes().len();
            (0..count).find(|&change| merge.shows_base_of(change))
        })
    }
}

#[gpui::test]
fn the_header_shows_and_hides_the_pane_of_the_base(cx: &mut TestAppContext) {
    let mut opened = Opened::new(cx, &Conflicted::twice("a.txt"));
    assert!(!opened.is_on_screen("merge_base"), "it is closed at first");
    opened.click("merge_show_base");
    assert!(opened.is_on_screen("merge_base"));

    // The next file has it too.
    let next = Conflicted::twice("b.txt");
    opened.load(|repo| {
        set_test_conflict_status(repo, &next.path, DiffArea::Unstaged);
        next.load_into(repo);
    });
    assert!(opened.is_on_screen("merge_base"));

    opened.click("merge_base_hide");
    assert!(!opened.is_on_screen("merge_base"));
    assert!(!opened.read(|pane, _| pane.merge_tool.show_base));
}

#[gpui::test]
fn a_file_without_a_base_says_so(cx: &mut TestAppContext) {
    let file = Conflicted {
        path: "a.txt".into(),
        local: "local\n".into(),
        remote: "remote\n".into(),
        on_disk: "<<<<<<< HEAD\nlocal\n=======\nremote\n>>>>>>> theirs\n".into(),
        ..Conflicted::default()
    };
    // Only the file is read, and its markers do not say what the base was.
    let mut opened = Opened::showing(cx, &file.path, |repo| file.load_file_into(repo));
    opened.click("merge_show_base");
    assert!(!opened.is_on_screen("merge_base"));
    let reason = crate::kit::test_support::hover_tooltip(opened.cx, "merge_show_base");
    assert_eq!(reason.as_deref(), Some(NO_BASE));
}

#[gpui::test]
fn the_menu_shows_the_base_and_escape_closes_it(cx: &mut TestAppContext) {
    let mut opened = Opened::new(cx, &Conflicted::twice("a.txt"));
    opened.pick(0, MergeAction::TakeOnly(MergeSide::Local));
    // The keyboard is in the result, in the card, or somewhere else.
    for (place, focused) in [("result", Some("merge_result")), ("elsewhere", None)] {
        opened.choose(0, "merge_base_0", SHOW);
        assert_eq!(opened.open_card(), Some(0), "{place}");
        match focused {
            Some(_) => opened.focus_result(),
            None => focus_diff_panel(opened.cx, &opened.view),
        }
        opened.keys("escape");
        assert_eq!(opened.open_card(), None, "{place}");
        // It still is the same file.
        assert_eq!(opened.progress().open, [1]);
    }

    opened.choose(0, "merge_base_0", SHOW);
    opened.click("merge_base_card_text");
    opened.keys("escape");
    assert_eq!(opened.open_card(), None, "in the card");
    let in_result = opened.read(|pane, cx| {
        let merge = pane.merge_view().unwrap().read(cx);
        merge.input(Pane::Result).read(cx).focus_handle()
    });
    let has_keyboard = opened.cx.update(|window, _| in_result.is_focused(window));
    assert!(has_keyboard, "the result gets the keyboard");

    opened.choose(0, "merge_base_0", SHOW);
    opened.choose(0, "merge_base_0", "context_menu_hide_base");
    assert_eq!(opened.open_card(), None);
    assert!(!opened.is_on_screen(SHOW));

    // An undecided conflict has its base in the result.
    opened.choose(1, "merge_base_tag_1", SHOW);
    assert_eq!(opened.open_card(), None);
}

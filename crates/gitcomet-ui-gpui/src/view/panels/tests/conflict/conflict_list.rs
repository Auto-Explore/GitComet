//! Finding a conflict: the list that opens from the count of them, and the keys
//! that go from one to the next.

use super::*;
use crate::view::panes::diff::merge::Pane;

/// The count in the header.
const COUNT: &str = "merge_conflicts_left";

/// Conflicts at the lines 5, 150 and 290, where a side changed others.
fn far_apart(path: &str) -> Conflicted {
    let line = |own| (own, own, own);
    Conflicted::long(
        path,
        300,
        &[
            (4, ("  old one", "  local one", "  remote one")),
            (80, ("old", "new", "old")),
            (149, ("  old two", "  local two", "  remote two")),
            (200, line("another")),
            (289, ("  old three", "  local three", "  remote three")),
        ],
    )
}

impl Opened<'_> {
    /// The rows of the list, and which one the keyboard is at.
    fn listed(&mut self) -> (Vec<String>, Option<usize>) {
        self.cx.update(|_, app| {
            self.view
                .read(app)
                .popover_host
                .read(app)
                .listed_conflicts(app)
        })
    }

    fn list_is_open(&mut self) -> bool {
        self.cx
            .update(|_, app| self.view.read(app).popover_host.read(app).is_open())
    }

    /// The conflict that is selected in the merge, if it is on screen.
    fn at_conflict(&mut self) -> Option<usize> {
        let selected = self.progress().selected?;
        let tag = ["merge_base_tag_0", "merge_base_tag_2", "merge_base_tag_3"][selected];
        self.cx.debug_bounds(tag).map(|_| selected)
    }

    fn result_has_keyboard(&mut self) -> bool {
        self.cx.update(|window, app| {
            let input = result_input(self.renderer.read(app), app);
            input.read(app).focus_handle().is_focused(window)
        })
    }
}

#[gpui::test]
fn the_count_opens_a_list_that_goes_to_a_conflict(cx: &mut TestAppContext) {
    let mut opened = Opened::new(cx, &far_apart("a.txt"));
    opened.click(COUNT);
    let (rows, selected) = opened.listed();
    assert_eq!(rows, ["  5  old one", "150  old two", "290  old three"]);
    assert_eq!(selected, Some(0), "it starts where the merge is");

    opened.click("picker_prompt_item_2");
    assert!(!opened.list_is_open());
    assert_eq!(opened.at_conflict(), Some(2));

    opened.click(COUNT);
    assert_eq!(opened.listed().1, Some(2));
    opened.click(COUNT);
    assert!(!opened.list_is_open(), "a second click closes it");
}

#[gpui::test]
fn typing_finds_a_conflict_and_the_keyboard_goes_back(cx: &mut TestAppContext) {
    let mut opened = Opened::new(cx, &far_apart("a.txt"));
    opened.focus_result();
    opened.click(COUNT);
    assert!(!opened.result_has_keyboard());
    opened.keys("t h r");
    assert_eq!(opened.listed(), (vec!["290  old three".into()], Some(0)));
    opened.keys("enter");
    assert!(!opened.list_is_open());
    assert_eq!(opened.at_conflict(), Some(2));
    assert!(opened.result_has_keyboard());

    // By the number of a line.
    opened.click(COUNT);
    opened.keys("1 5 0 enter");
    assert_eq!(opened.at_conflict(), Some(1));

    // What matches nothing goes nowhere, and Escape neither.
    opened.click(COUNT);
    opened.keys("x y z");
    assert_eq!(opened.listed(), (vec![], None));
    opened.keys("enter");
    assert!(opened.list_is_open());
    opened.keys("escape");
    assert!(!opened.list_is_open());
    assert_eq!(opened.at_conflict(), Some(1));
    assert!(opened.result_has_keyboard());
    assert!(
        !opened.is_modified(),
        "nothing of it was typed into the file"
    );
}

#[gpui::test]
fn the_list_has_the_keys_of_every_list_and_of_the_merge(cx: &mut TestAppContext) {
    let mut opened = Opened::new(cx, &far_apart("a.txt"));
    opened.click(COUNT);
    for (keys, row) in [
        ("down", 1),
        ("shift-f3", 2),
        ("shift-f2", 1),
        ("up", 0),
        ("tab", 1),
    ] {
        opened.keys(keys);
        assert_eq!(opened.listed().1, Some(row), "{keys}");
    }
    assert_eq!(opened.at_conflict(), Some(0), "the merge stays where it is");
    opened.keys("enter");
    assert_eq!(opened.at_conflict(), Some(1));
}

#[gpui::test]
fn the_list_has_the_resolved_conflicts_on_request(cx: &mut TestAppContext) {
    let mut opened = Opened::new(cx, &far_apart("a.txt"));
    opened.click(COUNT);
    opened.keys("down");
    // It follows the merge.
    opened.pick(0, MergeAction::TakeOnly(MergeSide::Local));
    assert_eq!(opened.listed().0, ["150  old two", "290  old three"]);

    // The keyboard stays at its conflict.
    opened.keys("up down");
    assert_eq!(opened.listed().1, Some(1));
    opened.click("merge_conflicts_with_resolved");
    let all = ["  5  local one  resolved", "150  old two", "290  old three"];
    let (rows, selected) = opened.listed();
    assert_eq!(rows, all);
    assert_eq!(selected, Some(2));
    opened.click("merge_conflicts_with_resolved");
    let (rows, selected) = opened.listed();
    assert_eq!(rows, all[1..]);
    assert_eq!(selected, Some(1));
    opened.keys("escape");

    // With none left there are only resolved ones to see.
    opened.pick(1, MergeAction::TakeOnly(MergeSide::Remote));
    opened.pick(2, MergeAction::TakeOnly(MergeSide::Remote));
    opened.click(COUNT);
    let (rows, _) = opened.listed();
    let resolved = ["  5  local one", "150  remote two", "290  remote three"];
    assert_eq!(rows, resolved.map(|row| format!("{row}  resolved")));
    opened.click("merge_conflicts_with_resolved");
    assert_eq!(opened.listed(), (vec![], None));
}

#[gpui::test]
fn another_file_closes_the_list(cx: &mut TestAppContext) {
    let mut opened = Opened::new(cx, &far_apart("a.txt"));
    opened.click(COUNT);
    let next = Conflicted::twice("b.txt");
    opened.load(|repo| {
        set_test_conflict_status(repo, &next.path, DiffArea::Unstaged);
        next.load_into(repo);
    });
    assert!(!opened.list_is_open());
}

#[gpui::test]
fn the_list_leads_from_the_preview_to_the_text(cx: &mut TestAppContext) {
    let mut opened = Opened::new(cx, &far_apart("a.md"));
    opened.click("markdown_diff_view_preview");
    let is_preview =
        |opened: &mut Opened<'_>| opened.read(|pane, _| pane.is_conflict_rendered_preview_active());
    assert!(is_preview(&mut opened));
    opened.click(COUNT);
    opened.click("picker_prompt_item_1");
    assert!(!is_preview(&mut opened));
    assert_eq!(opened.at_conflict(), Some(1));
}

#[gpui::test]
fn going_to_a_conflict_works_while_typing(cx: &mut TestAppContext) {
    let mut opened = Opened::new(cx, &far_apart("a.txt"));
    opened.focus_result();
    // The one in the middle is resolved, and the last one is next.
    opened.pick(1, MergeAction::TakeOnly(MergeSide::Local));
    assert_eq!(opened.at_conflict(), Some(2));
    for (keys, conflict) in [
        ("f2", 1),
        ("shift-f7", 0),
        ("f3", 1),
        ("f7", 2),
        // The resolved one is not left.
        ("shift-f2", 0),
        ("shift-f3", 2),
    ] {
        opened.keys(keys);
        assert_eq!(opened.progress().selected, Some(conflict), "{keys}");
        assert!(opened.result_has_keyboard(), "{keys}");
    }
    for (button, conflict) in [("conflict_prev", 1), ("conflict_next", 2)] {
        opened.click(button);
        assert_eq!(opened.progress().selected, Some(conflict), "{button}");
        assert!(opened.result_has_keyboard(), "{button}");
    }
    opened.click("merge_show_base");
    assert!(opened.result_has_keyboard());

    // What is typed goes there, and none of the keys did.
    opened.keys("x");
    let typed = opened.read(|pane, cx| {
        let merge = pane.merge_view().unwrap().read(cx);
        merge.input(Pane::Result).read(cx).text().to_string()
    });
    let changed = |line: &str| match line {
        "old" => "new".into(),
        "  old two" => "  local two".into(),
        "  old three" => "x  old three".into(),
        line => line.to_string(),
    };
    let base = far_apart("a.txt").base;
    let expected: Vec<String> = base.lines().map(changed).collect();
    assert_eq!(typed.lines().collect::<Vec<_>>(), expected);
}

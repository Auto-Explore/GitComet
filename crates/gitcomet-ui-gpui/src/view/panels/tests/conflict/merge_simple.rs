//! Resolving the conflicts that need no choice, from the header, its menu, the
//! menu of a conflict and the list of them.

use super::*;
use crate::view::conflict_resolver::document::SimpleRule;
use crate::view::panes::diff::merge::SimpleCounts;

const BUTTON: &str = "merge_simple";
const MENU: &str = "merge_simple_menu";
const OTHER_WORDS: &str = "fetch(link, 5)\n";
const BOTH_SIZES: &str = "size = 2\nsize = 3\n";

/// A conflict for each of the rules, and one that needs a choice.
fn simple(path: &str) -> Conflicted {
    let same = |line| (line, line, line);
    Conflicted::from_lines(
        path,
        [
            ("fetch(url, 3)", "fetch(link, 3)", "fetch(url, 5)"),
            same("one"),
            same("two"),
            same("three"),
            same("four"),
            ("size = 1", "size = 2", "size = 3"),
            same("five"),
            same("six"),
            same("seven"),
            same("eight"),
            ("begin", "\tbegin", "    begin"),
            same("nine"),
            same("ten"),
            same("eleven"),
            same("twelve"),
            ("- old", "- old\n- local", "- old\n- remote"),
        ],
    )
}

impl Opened<'_> {
    fn simple_counts(&mut self) -> SimpleCounts {
        self.read(|pane, cx| pane.merge_view().unwrap().read(cx).simple_counts())
    }

    fn result(&mut self) -> String {
        self.read(|pane, cx| {
            let input = pane.merge_result_input(cx).unwrap();
            input.read(cx).text().to_string()
        })
    }

    fn is_shown(&mut self, selector: &'static str) -> bool {
        self.cx.debug_bounds(selector).is_some()
    }
}

#[gpui::test]
fn the_header_merges_simple_conflicts(cx: &mut TestAppContext) {
    let mut opened = Opened::new(cx, &simple("a.txt"));
    opened.resize(3000.0);
    assert_eq!(opened.simple_counts(), [1, 1, 1]);
    opened.focus_result();
    opened.click(BUTTON);
    assert_eq!(opened.simple_counts(), [0, 1, 1]);
    assert!(opened.result().contains(OTHER_WORDS));
    assert_eq!(opened.progress().open.len(), 3);
    assert_eq!(opened.progress().selected, Some(1), "the next one");
    let before = opened.result();
    opened.click(BUTTON);
    assert_eq!(opened.result(), before, "nothing is left for it");

    opened.click(MENU);
    opened.click("context_menu_only_whitespace_differs_use_local_1");
    assert_eq!(opened.simple_counts(), [0, 0, 1]);
    assert!(opened.result().contains("\tbegin\n"));
    opened.click(MENU);
    opened.click("context_menu_entries_added_to_a_list_1");
    assert!(opened.result().contains("- old\n- local\n- remote\n"));
    assert!(!opened.is_shown(BUTTON), "no conflict is a simple one");
    assert_eq!(opened.progress().open.len(), 1);

    // The keyboard is still in the result, and each rule was one step.
    opened.keys("ctrl-z");
    assert_eq!(opened.simple_counts(), [0, 0, 1]);
    opened.keys("ctrl-z ctrl-z");
    assert_eq!(opened.simple_counts(), [1, 1, 1]);
    assert!(opened.is_shown(BUTTON));
}

#[gpui::test]
fn a_conflict_can_be_merged_from_its_menu(cx: &mut TestAppContext) {
    let mut opened = Opened::new(cx, &simple("a.txt"));
    opened.resize(3000.0);
    let entry = "context_menu_merge_both_edits";
    for (tag, both) in [
        ("merge_base_tag_0", Some(OTHER_WORDS)),
        ("merge_base_tag_1", None),
    ] {
        let at = opened.cx.debug_bounds(tag).unwrap().center();
        opened
            .cx
            .simulate_mouse_down(at, gpui::MouseButton::Right, Modifiers::default());
        opened.draw();
        let before = opened.result();
        opened.click(entry);
        match both {
            Some(text) => assert!(opened.result().contains(text), "{tag}"),
            None => assert_eq!(opened.result(), before, "the same word was changed"),
        }
        if opened.is_shown(entry) {
            opened.keys("escape");
        }
    }
}

#[gpui::test]
fn the_list_has_the_button_that_the_header_has_no_room_for(cx: &mut TestAppContext) {
    let mut opened = Opened::new(cx, &simple("a.txt"));
    let button = "merge_conflicts_merge_simple";
    opened.resize(3000.0);
    opened.click("merge_conflicts_left");
    assert!(!opened.is_shown(button), "the header has it");
    opened.keys("escape");

    opened.resize(900.0);
    assert!(!opened.is_shown(BUTTON), "the header has no room for it");
    opened.click("merge_conflicts_left");
    opened.click(button);
    assert!(!opened.is_shown(button), "the list closes");
    assert!(opened.result().contains(OTHER_WORDS));
    opened.click("merge_conflicts_left");
    assert!(!opened.is_shown(button), "the others need a choice");

    let words = SimpleRule::Words as usize;
    assert_eq!(opened.simple_counts()[words], 0);
    opened.keys("escape");
    opened.pick(
        1,
        MergeAction::TakeBoth {
            first: MergeSide::Local,
        },
    );
    assert!(opened.result().contains(BOTH_SIZES));
}

//! How the texts of a merge are arranged: what fits the window, and what
//! people choose in the header.

use super::*;
use crate::view::panes::diff::merge::{Borders, MergeLayout};

impl Opened<'_> {
    fn layout(&mut self) -> MergeLayout {
        self.read(|pane, cx| pane.merge_view().unwrap().read(cx).layout())
    }

    pub(super) fn resize(&mut self, width: f32) {
        self.cx.simulate_resize(size(px(width), px(900.0)));
        self.draw();
    }
}

#[gpui::test]
fn the_window_decides_until_people_choose(cx: &mut TestAppContext) {
    let mut opened = Opened::new(cx, &Conflicted::twice("a.txt"));
    opened.resize(3000.0);
    assert_eq!(opened.layout(), MergeLayout::Columns);
    opened.resize(1000.0);
    assert_eq!(opened.layout(), MergeLayout::Cards);
    opened.resize(1500.0);
    assert_eq!(opened.layout(), MergeLayout::Stacked);

    let entry = "context_menu_three_columns";
    opened.click("merge_layout");
    opened.click(entry);
    assert_eq!(opened.layout(), MergeLayout::Columns);
    let layouts = |settings: UiSettings| settings.mergetool_layout;
    assert_eq!(opened.remembered(layouts), ["columns"]);
    assert_eq!(opened.cx.debug_bounds(entry), None, "the menu closes");

    // The next file is shown the same way.
    let next = Conflicted::twice("b.txt");
    opened.load(|repo| {
        set_test_conflict_status(repo, &next.path, DiffArea::Unstaged);
        next.load_into(repo);
    });
    assert_eq!(opened.layout(), MergeLayout::Columns);

    opened.click("merge_layout");
    opened.click("context_menu_fit_to_window");
    assert_eq!(opened.layout(), MergeLayout::Stacked);
    assert_eq!(opened.remembered(layouts), ["fit"]);
}

#[gpui::test]
fn unchanged_lines_are_folded_when_people_want_it(cx: &mut TestAppContext) {
    // Only the lines above the conflict are enough for a fold.
    let conflict = ("base", "local", "remote");
    let file = |path: &str| Conflicted::long(path, 40, &[(36, conflict)]);
    let mut opened = Opened::new(cx, &file("a.txt"));
    opened.resize(3000.0);
    let (menu, fold) = ("mergetool_settings_menu", "merge_fold_result_0");
    assert!(!opened.is_shown(fold));
    opened.click(menu);
    opened.click("merge_menu_collapsed");
    // The menu is still there for another option.
    opened.keys("escape");
    assert!(opened.is_shown(fold));
    let collapses = |settings: UiSettings| settings.mergetool_collapse_unchanged;
    assert_eq!(opened.remembered(collapses), [true]);

    opened.click(fold);
    assert!(!opened.is_shown(fold), "a press shows the lines");

    // The next file is folded too.
    let next = file("b.txt");
    opened.load(|repo| {
        set_test_conflict_status(repo, &next.path, DiffArea::Unstaged);
        next.load_into(repo);
    });
    assert!(opened.is_shown(fold));
    opened.click(menu);
    opened.click("merge_menu_full");
    assert!(!opened.is_shown(fold));
    assert_eq!(opened.remembered(collapses), [false]);
}

#[gpui::test]
fn the_options_of_the_diff_view_say_which_changes_count(cx: &mut TestAppContext) {
    let file = |path: &str| {
        let others = [
            (2, ("call(a, b)", "call(a,  b)", "call(a, b)")),
            (6, ("let Name", "let Name", "let name")),
            (10, ("base", "local", "remote")),
        ];
        Conflicted::long(path, 14, &others)
    };
    let mut opened = Opened::new(cx, &file("a.txt"));
    opened.resize(3000.0);
    let have_buttons = |opened: &mut Opened| {
        [
            "merge_undo_local_0",
            "merge_undo_remote_1",
            "merge_take_local_2",
        ]
        .map(|button| opened.is_shown(button))
    };
    assert_eq!(have_buttons(&mut opened), [true; 3]);
    opened.click("mergetool_settings_menu");
    opened.click("context_menu_show_whitespace_changes");
    assert_eq!(have_buttons(&mut opened), [false, true, true]);
    // The menu is still there for another option.
    opened.click("context_menu_ignore_case");
    opened.keys("escape");
    assert_eq!(have_buttons(&mut opened), [false, false, true]);
    let whitespace = |settings: UiSettings| settings.diff_whitespace_mode;
    assert_eq!(opened.remembered(whitespace), ["ignore"]);

    // The next file is shown the same way.
    let next = file("b.txt");
    opened.load(|repo| {
        set_test_conflict_status(repo, &next.path, DiffArea::Unstaged);
        next.load_into(repo);
    });
    assert_eq!(have_buttons(&mut opened), [false, false, true]);
}

#[gpui::test]
fn whitespace_characters_are_shown_in_a_merge_too(cx: &mut TestAppContext) {
    let mut opened = Opened::new(cx, &Conflicted::twice("a.txt"));
    opened.resize(3000.0);
    let are_shown = |opened: &mut Opened| {
        opened.read(|pane, cx| {
            let result = pane.merge_result_input(cx).unwrap();
            result.read(cx).reveals_whitespace()
        })
    };
    assert!(!are_shown(&mut opened));
    opened.keys("alt-w");
    assert!(are_shown(&mut opened));
    opened.click("mergetool_settings_menu");
    opened.click("context_menu_reveal_whitespace_characters");
    opened.keys("escape");
    assert!(!are_shown(&mut opened));
    let reveal = |settings: UiSettings| settings.diff_reveal_whitespace_chars;
    assert_eq!(opened.remembered(reveal), [true, false]);

    // A key belongs to the editor while somebody types there.
    opened.focus_result();
    opened.keys("alt-w");
    assert!(!are_shown(&mut opened));
}

#[gpui::test]
fn long_lines_wrap_in_a_merge_too(cx: &mut TestAppContext) {
    let mut opened = Opened::new(cx, &Conflicted::twice("a.txt"));
    opened.resize(3000.0);
    let wraps = |opened: &mut Opened| {
        opened.read(|pane, cx| pane.merge_result_input(cx).unwrap().read(cx).soft_wrap())
    };
    let choose = |opened: &mut Opened| {
        opened.click("mergetool_settings_menu");
        opened.click("context_menu_word_wrap");
        assert!(opened.is_shown("context_menu_word_wrap"));
        opened.keys("escape");
        assert!(!opened.is_shown("context_menu_word_wrap"));
    };
    assert!(!wraps(&mut opened));
    choose(&mut opened);
    assert!(wraps(&mut opened));

    // The next file is shown the same way, until people switch it off.
    let next = Conflicted::twice("b.txt");
    opened.load(|repo| {
        set_test_conflict_status(repo, &next.path, DiffArea::Unstaged);
        next.load_into(repo);
    });
    assert!(wraps(&mut opened));
    choose(&mut opened);
    assert!(!wraps(&mut opened));
    let word_wrap = |settings: UiSettings| settings.diff_word_wrap;
    assert_eq!(opened.remembered(word_wrap), [true, false]);
}

#[gpui::test]
fn the_texts_of_a_merge_scroll_as_the_settings_say(cx: &mut TestAppContext) {
    let conflict = [(20, ("base", "local", "remote"))];
    let mut opened = Opened::new(cx, &Conflicted::long("a.txt", 300, &conflict));
    opened.resize(3000.0);
    let buttons = |opened: &mut Opened| {
        ["merge_take_local_0", "merge_take_remote_0"].map(|id| {
            let bounds = opened.cx.debug_bounds(id);
            bounds.unwrap_or_else(|| panic!("no {id}")).top()
        })
    };
    for (sync, are_together) in [
        (DiffScrollSync::Vertical, true),
        (DiffScrollSync::Horizontal, false),
    ] {
        set_diff_scroll_sync_for_test(opened.cx, &opened.view, sync);
        let [local, remote] = buttons(&mut opened);
        let pane = opened.cx.debug_bounds("merge_local").expect("the pane");
        opened.cx.simulate_event(gpui::ScrollWheelEvent {
            position: pane.center(),
            delta: gpui::ScrollDelta::Pixels(point(px(0.0), px(-100.0))),
            ..Default::default()
        });
        opened.draw();
        let moved = if are_together { px(100.0) } else { px(0.0) };
        let expected = [local - px(100.0), remote - moved];
        assert_eq!(buttons(&mut opened), expected, "{sync:?}");
    }
}

#[gpui::test]
fn borders_stay_where_people_put_them(cx: &mut TestAppContext) {
    let mut opened = Opened::new(cx, &Conflicted::twice("a.txt"));
    opened.resize(3000.0);
    let width = |opened: &mut Opened| {
        let local = opened.cx.debug_bounds("merge_local");
        f32::from(local.expect("the pane of Local").size.width)
    };
    let before = width(&mut opened);
    let border = opened.cx.debug_bounds("merge_border_texts_0");
    let from = border.expect("a border").center();
    let none = Modifiers::default();
    opened.cx.simulate_mouse_down(from, MouseButton::Left, none);
    for across in [50.0, 200.0] {
        let to = from + gpui::point(px(across), px(0.0));
        let held = Some(MouseButton::Left);
        opened.cx.simulate_mouse_move(to, held, none);
        opened.draw();
    }
    let to = from + gpui::point(px(200.0), px(0.0));
    opened.cx.simulate_mouse_up(to, MouseButton::Left, none);
    opened.draw();
    let moved = width(&mut opened);
    assert!((moved - before - 200.0).abs() < 1.5, "{before} {moved}");

    // The next file is shown the same way.
    let next = Conflicted::twice("b.txt");
    opened.load(|repo| {
        set_test_conflict_status(repo, &next.path, DiffArea::Unstaged);
        next.load_into(repo);
    });
    assert_eq!(width(&mut opened), moved);
    let remembered = opened.remembered(|settings| settings.mergetool_borders);
    let [borders] = remembered.as_slice() else {
        panic!("a drag is remembered once: {remembered:?}");
    };
    assert_eq!(borders.keys().collect::<Vec<_>>(), ["texts"]);
    let borders = Borders::remembered(borders);
    assert_eq!(opened.read(|pane, _| pane.merge_tool.borders), borders);
}

#[gpui::test]
fn whoever_types_in_the_result_goes_on_after_the_choice(cx: &mut TestAppContext) {
    let mut opened = Opened::new(cx, &Conflicted::twice("a.txt"));
    opened.resize(3000.0);
    opened.focus_result();
    opened.click("merge_layout");
    opened.click("context_menu_result_below");
    assert_eq!(opened.layout(), MergeLayout::Stacked);
    opened.keys("x");
    assert!(opened.is_modified(), "the key went into the result");
}

#[gpui::test]
fn in_one_column_the_list_can_use_one_side_everywhere(cx: &mut TestAppContext) {
    let mut opened = Opened::new(cx, &Conflicted::twice("a.txt"));
    let button = "merge_conflicts_take_remote";
    opened.resize(3000.0);
    opened.click("merge_conflicts_left");
    assert_eq!(opened.cx.debug_bounds(button), None, "its title has it");
    opened.keys("escape");

    opened.resize(1000.0);
    opened.click("merge_conflicts_left");
    opened.click(button);
    assert_eq!(opened.cx.debug_bounds(button), None, "the list closes");
    let result = opened.result();
    assert!(result.contains("remote") && !result.contains("local"));
    opened.click("merge_conflicts_left");
    assert_eq!(opened.cx.debug_bounds(button), None, "nothing is left");
}

/// What the header of a merge can have, beside the title.
const HEADER: [&str; 13] = [
    "merge_conflicts_left",
    "merge_changes_applied",
    "merge_simple",
    "merge_simple_menu",
    "merge_show_base",
    "merge_layout",
    "markdown_diff_view_toggle",
    "conflict_prev",
    "conflict_next",
    "diff_search_toggle",
    "mergetool_settings_menu",
    "diff_close",
    "diff_title_text",
];

#[gpui::test]
fn the_header_has_room_for_what_it_shows(cx: &mut TestAppContext) {
    // Each side changed another word, so "Merge simple" is there too.
    let lines = [
        ("fetch(url, 3)", "fetch(link, 3)", "fetch(url, 5)"),
        ("one", "one", "one"),
        ("two", "two", "two"),
        ("three", "three", "three"),
        ("old", "new", "old"),
    ];
    let mut opened = Opened::new(cx, &Conflicted::from_lines("a.txt", lines));
    for path in ["a.txt", "a.md"] {
        let file = Conflicted::from_lines(path, lines);
        opened.load(|repo| {
            set_test_conflict_status(repo, &file.path, DiffArea::Unstaged);
            file.load_into(repo);
        });
        let mut before = 0;
        for width in (740..2400).step_by(40) {
            opened.resize(width as f32);
            let header = opened.cx.debug_bounds("diff_file_header").unwrap();
            let mut shown: Vec<_> = HEADER
                .into_iter()
                .filter_map(|id| Some((id, opened.cx.debug_bounds(id)?)))
                .collect();
            for (id, bounds) in &shown {
                let is_inside = header.contains(&bounds.origin)
                    && header.right() >= bounds.right()
                    && header.bottom() >= bounds.bottom();
                assert!(
                    is_inside,
                    "{path}, {width}: {id} at {bounds:?} in {header:?}"
                );
            }
            shown.sort_by_key(|(_, bounds)| {
                let is_below = bounds.center().y > header.top() + px(38.0);
                (is_below, bounds.left())
            });
            for pair in shown.windows(2) {
                let [(one, left), (other, right)] = pair else {
                    unreachable!("two of them");
                };
                let in_one_row = (left.center().y - right.center().y).abs() < px(10.0);
                assert!(
                    !in_one_row || left.right() <= right.left() + px(0.5),
                    "{path}, {width}: {one} at {left:?}, {other} at {right:?}"
                );
            }
            // One row has less room for the counts than two.
            shown.retain(|(id, _)| *id != "merge_changes_applied");
            let is_more = shown.len() >= before;
            assert!(is_more, "{path}, {width}: something went");
            before = shown.len();
        }
        let applied = opened.cx.debug_bounds("merge_changes_applied");
        assert!(applied.is_some());
        let without_previews = usize::from(path == "a.txt");
        assert_eq!(before, HEADER.len() - 1 - without_previews);
    }
}

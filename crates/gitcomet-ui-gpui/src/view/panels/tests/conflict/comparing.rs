//! Two versions of a merge in a diff, in place of the merge.

use super::*;
use crate::kit::test_support::hover_tooltip;
use crate::view::panels::ContextMenuItem;
use crate::view::panes::diff::merge::NO_BASE;
use crate::view::preferences::RemoteMarkdownImagePolicy;
use crate::view::{
    DiffScrollSync, DiffTextRegion, DiffWhitespaceMode, MergeHeaderMenu, PopoverKind,
    RenderedPreviewKind, RenderedPreviewMode,
};
use gitcomet_core::diff_engine::DiffEngine;
use gitcomet_core::domain::DiffTarget;
use gpui::{Context, FocusHandle};

const LOCAL: MergeSide = MergeSide::Local;
const COMPARE: &str = "context_menu_compare_two_versions";
const BACK: &str = "merge_compare_back";
/// The button in the header that has the same menu.
const VERSIONS: &str = "merge_compared_versions";

/// The entries of the menu for every two versions of a file, in order.
const PAIRS: [&str; 6] = [
    "context_menu_base_and_local",
    "context_menu_base_and_remote",
    "context_menu_local_and_remote",
    "context_menu_base_and_result",
    "context_menu_local_and_result",
    "context_menu_remote_and_result",
];
const BASE_AND_LOCAL: &str = PAIRS[0];
const BASE_AND_REMOTE: &str = PAIRS[1];
const LOCAL_AND_REMOTE: &str = PAIRS[2];
const BASE_AND_RESULT: &str = PAIRS[3];
const LOCAL_AND_RESULT: &str = PAIRS[4];

impl Opened<'_> {
    fn comparison(&mut self) -> Option<Entity<DiffRenderer>> {
        self.read(|pane, _| pane.comparison_pane().cloned())
    }

    /// Choose two versions in the menu of the layouts.
    fn compare(&mut self, versions: &'static str) {
        self.click("merge_layout");
        self.click(COMPARE);
        self.click(versions);
    }

    /// Choose two other versions in the header of the diff.
    fn compare_instead(&mut self, versions: &'static str) {
        self.click(VERSIONS);
        self.click(versions);
    }

    fn read_comparison<R>(&mut self, read: impl FnOnce(&DiffRenderer) -> R) -> R {
        let diff = self.comparison().expect("two versions on screen");
        self.cx.update(|_, app| read(diff.read(app)))
    }

    /// What the diff says on its left and on its right, row by row.
    fn compared(&mut self) -> Vec<(String, String)> {
        self.read_comparison(|diff| {
            let text = |row, region| diff.diff_text_line_for_region(row, region).to_string();
            let rows = 0..diff.diff_visible_len();
            rows.map(|row| {
                let left = text(row, DiffTextRegion::SplitLeft);
                (left, text(row, DiffTextRegion::SplitRight))
            })
            .collect()
        })
    }

    /// What the change that the diff outlines says first, on the right.
    fn outlined(&mut self) -> Option<String> {
        self.read_comparison(|diff| {
            let row = diff.diff_focused_change_block.as_ref()?.anchor;
            let text = diff.diff_text_line_for_region(row, DiffTextRegion::SplitRight);
            Some(text.to_string())
        })
    }

    /// Put the keyboard into the message of the next commit.
    fn focus_commit_message(&mut self) -> FocusHandle {
        let focus = self.cx.update(|window, app| {
            let details = self.view.read(app).details_pane.read(app);
            let focus = details.commit_message_editor.read(app).focus_handle(app);
            window.focus(&focus, app);
            focus
        });
        self.draw();
        focus
    }

    /// Whether keys go to the diff first.
    fn has_keyboard(&mut self) -> bool {
        let diff = self.comparison().expect("two versions on screen");
        self.cx.update(|window, app| {
            let focus = &diff.read(app).diff_panel_focus_handle;
            focus.contains_focused(window, app)
        })
    }

    /// The entries of the menu: whether two versions are on screen now, their
    /// label, and why they cannot be compared.
    fn versions(&mut self) -> Vec<(bool, String, Option<String>)> {
        let menu = PopoverKind::MergeHeaderMenu(MergeHeaderMenu::Versions);
        let model = self.cx.update(|_, app| {
            let host = self.view.read(app).popover_host.clone();
            host.update(app, |host, cx| host.context_menu_model(&menu, cx))
        });
        let entry = |item| match item {
            ContextMenuItem::Entry {
                label,
                icon,
                disabled_reason,
                ..
            } => Some((
                icon.is_some(),
                label.into(),
                disabled_reason.map(Into::into),
            )),
            _ => None,
        };
        let items = model.expect("the menu").items;
        items.into_iter().filter_map(entry).collect()
    }

    /// The file that the store goes to next.
    fn chosen_file(&mut self) -> Option<PathBuf> {
        let state = self.store.snapshot();
        let target = state.repos[0].diff_state.diff_target.as_ref();
        target.and_then(DiffTarget::file_path).map(Into::into)
    }
}

fn rows(rows: &[(&str, &str)]) -> Vec<(String, String)> {
    let rows = rows.iter();
    rows.map(|(left, right)| (left.to_string(), right.to_string()))
        .collect()
}

#[gpui::test]
fn every_two_versions_can_be_compared(cx: &mut TestAppContext) {
    let mut opened = Opened::new(cx, &Conflicted::twice("a.txt"));
    opened.resize(1500.0);
    opened.pick(0, MergeAction::TakeOnly(LOCAL));
    let result = "local one\nmiddle\nbase two\n";
    assert_eq!(opened.progress().result, result);

    let (base, local, remote) = (
        ["base one", "base two"],
        ["local one", "local two"],
        ["remote one", "remote two"],
    );
    let result = ["local one", "base two"];
    let texts = [
        (base, local),
        (base, remote),
        (local, remote),
        (base, result),
        (local, result),
        (remote, result),
    ];
    for (entry, (left, right)) in PAIRS.into_iter().zip(texts) {
        opened.compare(entry);
        opened.click("diff_split");
        opened.click("diff_full");
        assert_eq!(
            opened.compared(),
            rows(&[
                (left[0], right[0]),
                ("middle", "middle"),
                (left[1], right[1])
            ]),
            "{entry}"
        );
        // Below it are still the ways to save the merge, and nothing else is
        // there twice.
        for (selector, is_there) in [
            ("diff_file_header", true),
            ("diff_title_text", true),
            ("conflict_save_stage", true),
            ("merge_conflicts_left", false),
            ("merge_layout", false),
            ("diff_close", false),
            ("diff_bar_stage", false),
        ] {
            assert_eq!(opened.is_shown(selector), is_there, "{entry}: {selector}");
        }
        opened.click(BACK);
        assert!(opened.comparison().is_none());
        assert!(opened.is_shown("merge_layout"), "the merge is back");
    }
    assert!(!opened.is_shown(BACK));
}

/// Two versions that say the same have no change to go to.
#[gpui::test]
fn two_versions_can_say_the_same(cx: &mut TestAppContext) {
    let mut opened = Opened::new(cx, &Conflicted::twice("a.txt"));
    // An open conflict shows its base in the result.
    opened.compare(BASE_AND_RESULT);
    opened.click("diff_full");
    assert_eq!(opened.compared().len(), 3);
    assert_eq!(opened.outlined(), None);
    let next = "There is no next change in this file.";
    assert_eq!(
        hover_tooltip(opened.cx, "diff_next_hunk").as_deref(),
        Some(next)
    );
    opened.click("diff_collapsed");
    assert_eq!(opened.compared().len(), 0);
}

#[gpui::test]
fn the_versions_have_the_names_of_their_branches(cx: &mut TestAppContext) {
    let mut opened = Opened::new(cx, &Conflicted::twice("a.txt"));
    opened.load(|repo| repo.head_branch = Loadable::Ready("main".into()));
    let labels = [
        "Base and Local (main)",
        "Base and Remote",
        "Local (main) and Remote",
        "Base and Result",
        "Local (main) and Result",
        "Remote and Result",
    ];
    let with_tick_at = |shown: Option<usize>| {
        let entries = labels.iter().enumerate();
        entries
            .map(|(index, label)| (Some(index) == shown, label.to_string(), None))
            .collect::<Vec<_>>()
    };
    assert_eq!(opened.versions(), with_tick_at(None));
    opened.compare("context_menu_base_and_local_main");
    assert_eq!(opened.versions(), with_tick_at(Some(0)));
    // Another two of them take their place.
    opened.compare_instead("context_menu_local_main_and_result");
    assert_eq!(opened.versions(), with_tick_at(Some(4)));
    assert!(!opened.is_shown(BASE_AND_RESULT), "the menu closes");
    // The button shows whether its menu is open.
    let is_open = |opened: &mut Opened<'_>| {
        opened.read_comparison(|diff| diff.compared_merge().unwrap().is_menu_open)
    };
    assert!(!is_open(&mut opened));
    opened.click(VERSIONS);
    assert!(is_open(&mut opened));
    opened.keys("escape");
    assert!(!is_open(&mut opened));
}

/// How a diff is shown is one setting for the merge and for the diff in its
/// place.
#[gpui::test]
fn the_merge_and_the_diff_share_their_settings(cx: &mut TestAppContext) {
    let mut opened = Opened::new(cx, &Conflicted::twice("a.txt"));
    opened.resize(1500.0);
    let settings = |pane: &DiffRenderer| {
        let comparison = pane.diff_comparison();
        [
            format!("{:?}", pane.diff_content_mode),
            format!("{:?}", pane.requested_diff_view_mode()),
            format!("{:?}", comparison.whitespace),
            format!("{:?}", comparison.case),
            pane.reveal_whitespace_chars.to_string(),
            pane.diff_word_wrap.to_string(),
            pane.diff_show_line_numbers.to_string(),
        ]
    };
    let of_merge = |opened: &mut Opened<'_>| opened.read(|pane, _| settings(pane));
    let of_diff = |opened: &mut Opened<'_>| opened.read_comparison(settings);
    let before = of_merge(&mut opened);
    opened.compare(BASE_AND_LOCAL);
    assert_eq!(of_diff(&mut opened), before);

    // Everything is changed in the diff.
    for (button, other) in [
        ("diff_full", "diff_collapsed"),
        ("diff_split", "diff_inline"),
    ] {
        opened.click(button);
        opened.click(other);
    }
    opened.click("diff_action_menu");
    for entry in [
        "context_menu_show_whitespace_changes",
        "context_menu_ignore_case",
        "context_menu_reveal_whitespace_characters",
        "context_menu_word_wrap",
        "context_menu_show_line_numbers",
    ] {
        opened.click(entry);
    }
    opened.keys("escape");
    let changed = of_diff(&mut opened);
    assert_eq!(changed[..2], ["Collapsed", "Inline"]);
    let is_other = |(before, after): (&String, &String)| before != after;
    let others = before
        .iter()
        .zip(&changed)
        .skip(2)
        .filter(|it| is_other(*it));
    assert_eq!(others.count(), 5, "{before:?} {changed:?}");
    assert_eq!(of_merge(&mut opened), changed);
    let wrap = |settings: UiSettings| settings.diff_word_wrap;
    assert_eq!(opened.remembered(wrap), [true], "it is remembered once");

    // The next two versions are shown the same way.
    opened.compare_instead(LOCAL_AND_REMOTE);
    assert_eq!(of_diff(&mut opened), changed);

    // What is changed in the merge holds in the diff.
    opened.click(BACK);
    opened.keys("alt-w");
    opened.click("mergetool_settings_menu");
    opened.click("context_menu_word_wrap");
    opened.keys("escape");
    let changed = of_merge(&mut opened);
    assert_eq!((&changed[4], &changed[5]), (&before[4], &before[5]));
    opened.compare(BASE_AND_LOCAL);
    assert_eq!(of_diff(&mut opened), changed);
}

/// Everything else about it is chosen for the window, or for the file.
#[gpui::test]
fn a_comparison_looks_like_the_diffs_of_its_window(cx: &mut TestAppContext) {
    let mut opened = Opened::new(cx, &Conflicted::twice("a.txt"));
    opened.compare(BASE_AND_LOCAL);
    let look = |pane: &DiffRenderer| {
        (
            pane.theme,
            pane.diff_scroll_sync,
            pane.diff_engine_default,
            pane.remote_markdown_images.policy,
            pane.effective_tab_size().0,
        )
    };
    let before = opened.read(|pane, _| look(pane));
    assert_eq!(opened.read_comparison(look), before);
    opened.renderer.update(opened.cx, |pane, cx| {
        let is_dark = pane.theme == AppTheme::gitcomet_dark();
        let other = if is_dark {
            AppTheme::gitcomet_light()
        } else {
            AppTheme::gitcomet_dark()
        };
        pane.set_theme(other, cx);
        pane.set_diff_scroll_sync(DiffScrollSync::None, cx);
        pane.set_diff_engine_default(DiffEngine::Difftastic, cx);
        pane.set_remote_markdown_image_policy(RemoteMarkdownImagePolicy::NeverLoad, cx);
        pane.set_tab_size_override(Some(7));
    });
    crate::view::test_support::drain_store_worker(&opened.view, opened.cx);
    let state = opened.store.snapshot();
    opened.show(state);
    let after = opened.read(|pane, _| look(pane));
    assert_eq!(after.4, 7);
    assert!(after.0 != before.0 && after.1 != before.1 && after.2 != before.2);
    assert!(after.3 != before.3);
    assert_eq!(opened.read_comparison(look), after);
    assert_eq!(opened.read_comparison(|diff| diff.display_tab_width), 7);
}

/// The engine is chosen for the diffs on screen, and so is a way to see the
/// lines that it leaves out.
#[gpui::test]
fn the_engine_stays_for_the_next_two_versions(cx: &mut TestAppContext) {
    let mut opened = Opened::new(cx, &Conflicted::twice("a.txt"));
    let set = |opened: &mut Opened<'_>, set: fn(&mut DiffRenderer, &mut Context<DiffRenderer>)| {
        let diff = opened.comparison().unwrap();
        diff.update(opened.cx, set);
        opened.draw();
    };
    let of_diff = |opened: &mut Opened<'_>| {
        opened.read_comparison(|diff| (diff.diff_engine_override(), diff.diff_whitespace_mode))
    };
    let (ignored, shown) = (DiffWhitespaceMode::Ignore, DiffWhitespaceMode::Show);
    let by_line = Some(DiffEngine::LineByLine);
    opened.renderer.update(opened.cx, |pane, cx| {
        pane.set_diff_whitespace_mode(ignored, cx);
    });
    opened.compare(BASE_AND_LOCAL);
    assert_eq!(of_diff(&mut opened), (None, ignored));
    set(&mut opened, |diff, cx| diff.show_line_changes(cx));
    assert_eq!(of_diff(&mut opened), (by_line, shown));
    opened.compare_instead(BASE_AND_REMOTE);
    assert_eq!(of_diff(&mut opened), (by_line, shown));
    set(&mut opened, |diff, cx| {
        diff.set_diff_engine_override(None, cx)
    });
    assert_eq!(of_diff(&mut opened), (None, ignored));
}

/// What is chosen for two versions does not hold for the merge.
#[gpui::test]
fn a_comparison_starts_with_the_engine_of_the_merge(cx: &mut TestAppContext) {
    let difftastic = Some(DiffEngine::Difftastic);
    let notice = "diff_engine_notice";
    let mut opened = Opened::new(cx, &Conflicted::twice("a.txt"));
    opened.renderer.update(opened.cx, |pane, cx| {
        pane.set_diff_engine_override(difftastic, cx);
    });
    opened.draw();
    assert!(opened.is_shown(notice));
    let engine =
        |opened: &mut Opened<'_>| opened.read_comparison(DiffRenderer::diff_engine_override);
    opened.compare(BASE_AND_LOCAL);
    assert_eq!(engine(&mut opened), difftastic);
    let diff = opened.comparison().unwrap();
    diff.update(opened.cx, |diff, cx| {
        diff.set_diff_engine_override(None, cx)
    });
    opened.draw();
    assert!(!opened.is_shown(notice), "it is about the merge");
    opened.compare_instead(BASE_AND_REMOTE);
    assert_eq!(engine(&mut opened), None);

    opened.click(BACK);
    assert_eq!(
        opened.read(|pane, _| pane.diff_engine_override()),
        difftastic
    );
    assert!(opened.is_shown(notice));
}

/// Three conflicts, far from each other.
fn far_apart() -> Conflicted {
    Conflicted::long(
        "a.txt",
        400,
        &[
            (20, ("base one", "local one", "remote one")),
            (200, ("base two", "local two", "remote two")),
            (390, ("base three", "local three", "remote three")),
        ],
    )
}

#[gpui::test]
fn the_keys_of_a_diff_work_while_versions_are_compared(cx: &mut TestAppContext) {
    let mut opened = Opened::new(cx, &far_apart());
    opened.compare(BASE_AND_LOCAL);
    let progress = opened.progress();
    // The keyboard is in the diff, or in the pane around it.
    for is_in_diff in [true, false] {
        if !is_in_diff {
            opened.keys("f2 f2");
            focus_diff_panel(opened.cx, &opened.view);
        }
        assert_eq!(opened.has_keyboard(), is_in_diff);
        let mut said = vec![opened.outlined()];
        for key in ["f3", "f7", "f2"] {
            opened.keys(key);
            said.push(opened.outlined());
        }
        let said: Vec<_> = said.iter().flatten().collect();
        let expected = ["local one", "local two", "local three", "local two"];
        assert_eq!(said, expected, "in the diff: {is_in_diff}");
        // Nobody decides what they cannot see.
        opened.keys("a b c d u ctrl-1 ctrl-2 ctrl-3 ctrl-shift-2 ctrl-z ctrl-shift-z shift-f3");
        assert_eq!(opened.progress(), progress, "in the diff: {is_in_diff}");
        assert!(!opened.is_modified());
        assert!(opened.comparison().is_some());
    }
    // No text needs these keys, so they work from the next commit as well.
    opened.focus_commit_message();
    for (key, expected) in [
        ("f3", "local three"),
        ("f2", "local two"),
        ("f7", "local three"),
    ] {
        opened.keys(key);
        assert_eq!(opened.outlined().as_deref(), Some(expected), "{key}");
    }
    // These are for the diff as well when the pane around it has the keyboard.
    focus_diff_panel(opened.cx, &opened.view);
    for (key, layout) in [
        ("alt-i", DiffViewMode::Inline),
        ("alt-s", DiffViewMode::Split),
    ] {
        opened.keys(key);
        let shown = opened.read_comparison(|diff| diff.diff_view);
        assert_eq!(shown, layout, "{key}");
    }
}

#[gpui::test]
fn the_search_looks_into_the_versions_on_screen(cx: &mut TestAppContext) {
    let mut opened = Opened::new(cx, &far_apart());
    opened.compare(BASE_AND_LOCAL);
    for is_in_diff in [true, false] {
        if !is_in_diff {
            focus_diff_panel(opened.cx, &opened.view);
        }
        opened.keys("secondary-f");
        opened.cx.simulate_input("local t");
        let diff = opened.comparison().unwrap();
        shortcuts::wait_until(opened.cx, "the matches in the diff", |cx| {
            cx.update(|_, app| diff.read(app).diff_search_matches.len() == 2)
        });
        opened.draw();
        assert!(!opened.read(|pane, _| pane.diff_search_active));
        // Escape closes the search first.
        opened.keys("escape");
        assert!(!opened.read_comparison(|diff| diff.diff_search_active));
    }
    opened.keys("escape");
    assert!(opened.comparison().is_none());
    assert!(opened.is_shown("merge_layout"));
}

/// The diff opens where the merge was.
#[gpui::test]
fn a_comparison_opens_at_the_conflict_that_is_selected(cx: &mut TestAppContext) {
    let mut opened = Opened::new(cx, &far_apart());
    opened.pick(0, MergeAction::TakeOnly(LOCAL));
    assert_eq!(opened.progress().selected, Some(1));
    opened.compare(BASE_AND_REMOTE);
    assert_eq!(opened.outlined().as_deref(), Some("remote two"));
    opened.compare_instead(LOCAL_AND_REMOTE);
    assert_eq!(opened.outlined().as_deref(), Some("remote two"));
    // The result has the base there, so the change before it is the last one.
    opened.compare_instead(BASE_AND_RESULT);
    assert_eq!(opened.outlined().as_deref(), Some("local one"));
    opened.keys("escape");
    opened.pick(1, MergeAction::TakeOnly(LOCAL));
    assert_eq!(opened.progress().selected, Some(2));
    opened.compare(BASE_AND_RESULT);
    assert_eq!(opened.outlined().as_deref(), Some("local two"));
}

/// Lines that one side deleted are still there in the version before it.
#[gpui::test]
fn a_comparison_opens_at_deleted_lines(cx: &mut TestAppContext) {
    let mut file = far_apart();
    file.local = file.local.replace("local two\n", "");
    file.on_disk = file.on_disk.replace("local two\n", "");
    let mut opened = Opened::new(cx, &file);
    opened.pick(0, MergeAction::TakeOnly(LOCAL));
    assert_eq!(opened.progress().selected, Some(1));
    opened.compare(BASE_AND_LOCAL);
    let row = opened.read_comparison(|diff| {
        let change = diff.diff_focused_change_block.as_ref().expect("a change");
        diff.diff_text_line_for_region(change.anchor, DiffTextRegion::SplitLeft)
            .to_string()
    });
    assert_eq!(row, "base two");
}

/// A press in a merge, on a button or a menu, leaves the keyboard where it is.
#[gpui::test]
fn whoever_types_in_the_result_goes_on_after_a_comparison(cx: &mut TestAppContext) {
    let mut opened = Opened::new(cx, &Conflicted::twice("a.txt"));
    opened.resize(1500.0);
    for back in ["escape", "button"] {
        opened.focus_result();
        opened.compare(BASE_AND_LOCAL);
        assert!(opened.has_keyboard());
        opened.keys("x");
        assert!(opened.has_keyboard(), "nothing to type into");
        opened.compare_instead(BASE_AND_REMOTE);
        assert!(opened.has_keyboard());
        let before = opened.result();
        match back {
            "escape" => opened.keys("escape"),
            _ => opened.click(BACK),
        }
        assert_eq!(opened.result(), before);
        opened.keys("x");
        assert_eq!(opened.result().len(), before.len() + 1, "{back}");
    }
}

#[gpui::test]
fn a_press_in_the_diff_leaves_the_keyboard_there(cx: &mut TestAppContext) {
    let mut opened = Opened::new(cx, &Conflicted::twice("a.txt"));
    opened.compare(BASE_AND_LOCAL);
    let header = opened.cx.debug_bounds("diff_file_header").unwrap();
    let in_text = gpui::point(header.center().x, header.bottom() + px(30.0));
    let title = opened.cx.debug_bounds("diff_title_text").unwrap().center();
    for at in [in_text, title] {
        focus_diff_panel(opened.cx, &opened.view);
        assert!(!opened.has_keyboard());
        opened.cx.simulate_click(at, Modifiers::default());
        opened.draw();
        assert!(opened.has_keyboard(), "{at:?}");
    }
}

/// The files of the list are the same ones, whatever is on screen.
#[gpui::test]
fn the_next_file_is_one_key_away(cx: &mut TestAppContext) {
    let first = Conflicted::twice("a.txt");
    let show_first = |repo: &mut RepoState| {
        set_test_conflict_status(repo, "b.txt", DiffArea::Unstaged);
        let Loadable::Ready(status) = &repo.status else {
            unreachable!("it was set");
        };
        let mut files = status.unstaged.as_ref().clone();
        set_test_conflict_status(repo, &first.path, DiffArea::Unstaged);
        if let Loadable::Ready(status) = &mut repo.status {
            let status = Arc::make_mut(status);
            files.splice(0..0, status.unstaged.iter().cloned());
            status.unstaged = Arc::new(files);
        }
        first.load_into(repo);
    };
    // The keyboard is in the diff, or in its search.
    for keys in ["f4", "secondary-f f4"] {
        let mut opened = Opened::showing(cx, &first.path, show_first);
        opened.compare(BASE_AND_LOCAL);
        assert_eq!(opened.chosen_file(), Some("a.txt".into()));
        opened.keys(keys);
        let store = opened.store.clone();
        shortcuts::wait_until(opened.cx, "the next file", |_| {
            let state = store.snapshot();
            let target = state.repos[0].diff_state.diff_target.as_ref();
            target.and_then(DiffTarget::file_path) == Some(Path::new("b.txt"))
        });
    }
}

#[gpui::test]
fn another_file_is_merged_first(cx: &mut TestAppContext) {
    let (first, second) = (Conflicted::twice("a.txt"), Conflicted::twice("b.txt"));
    let mut opened = Opened::new(cx, &first);
    opened.pick(0, MergeAction::TakeOnly(LOCAL));
    opened.compare(BASE_AND_LOCAL);
    let show = |opened: &mut Opened<'_>, file: &Conflicted| {
        opened.load(|repo| {
            set_test_conflict_status(repo, &file.path, DiffArea::Unstaged);
            file.load_into(repo);
        });
        assert!(opened.comparison().is_none(), "{:?}", file.path);
        assert!(opened.is_shown("merge_layout"));
    };
    show(&mut opened, &second);
    // What was done in the first file is still there.
    show(&mut opened, &first);
    assert_eq!(opened.progress().open, [1]);
}

#[gpui::test]
fn a_comparison_follows_the_file(cx: &mut TestAppContext) {
    let mut file = Conflicted::twice("a.txt");
    let mut opened = Opened::new(cx, &file);
    opened.compare(BASE_AND_LOCAL);
    opened.click("diff_full");
    opened.click("diff_split");
    let expected = |last| {
        let same = [("base one", "local one"), ("middle", "middle")];
        rows(&[same[0], same[1], ("base two", last)])
    };
    assert_eq!(opened.compared(), expected("local two"));
    for text in [&mut file.local, &mut file.on_disk] {
        *text = text.replace("local two", "another two");
    }
    opened.load(|repo| file.load_into(repo));
    assert_eq!(opened.compared(), expected("another two"));
}

/// The merge comes back when a version is gone. It takes the keyboard from the
/// diff, but not from somebody who types somewhere else.
#[gpui::test]
fn a_comparison_ends_with_its_base(cx: &mut TestAppContext) {
    let mut file = Conflicted::twice("a.txt");
    for is_in_diff in [true, false] {
        let mut opened = Opened::new(cx, &file);
        opened.compare(BASE_AND_LOCAL);
        let elsewhere = (!is_in_diff).then(|| opened.focus_commit_message());
        assert_eq!(opened.has_keyboard(), is_in_diff);
        file.on_disk += "one more line\n";
        opened.load(|repo| file.load_file_into(repo));
        assert!(opened.comparison().is_none());
        assert!(opened.is_shown("merge_layout"));
        let in_merge = opened.read(|pane, _| pane.diff_panel_focus_handle.clone());
        let expected = elsewhere.unwrap_or(in_merge);
        let is_there = opened.cx.update(|window, _| expected.is_focused(window));
        assert!(is_there, "in the diff: {is_in_diff}");
    }
}

#[gpui::test]
fn a_file_without_a_base_has_three_versions(cx: &mut TestAppContext) {
    let file = Conflicted {
        path: "a.txt".into(),
        local: "local\n".into(),
        remote: "remote\n".into(),
        on_disk: "<<<<<<< HEAD\nlocal\n=======\nremote\n>>>>>>> theirs\n".into(),
        ..Conflicted::default()
    };
    let mut opened = Opened::showing(cx, &file.path, |repo| file.load_file_into(repo));
    let has_none = |label: &str| label.starts_with("Base");
    for (is_shown, label, reason) in opened.versions() {
        let expected = has_none(&label).then_some(NO_BASE);
        assert_eq!((is_shown, reason.as_deref()), (false, expected), "{label}");
    }
    opened.compare(BASE_AND_LOCAL);
    assert!(opened.comparison().is_none());
    opened.click(LOCAL_AND_REMOTE);
    opened.click("diff_full");
    opened.click("diff_split");
    assert_eq!(opened.compared(), rows(&[("local", "remote")]));
}

/// A preview opens in the diff if there is one in the merge, and it is still
/// there for the next two versions.
#[gpui::test]
fn a_comparison_opens_as_text_or_as_a_preview(cx: &mut TestAppContext) {
    use RenderedPreviewMode::{Rendered, Source};
    let kind = RenderedPreviewKind::Markdown;
    let (empty, same) = (("", "", ""), ("same", "same", "same"));
    let lines = [
        ("base one", "local one", "remote one"),
        empty,
        same,
        empty,
        ("base two", "local two", "remote two"),
        empty,
        same,
        empty,
        ("base three", "local three", "remote three"),
    ];
    let mut opened = Opened::new(cx, &Conflicted::from_lines("a.md", lines));
    let mode = |opened: &mut Opened<'_>| {
        opened.read_comparison(|diff| {
            let is_preview = diff.is_markdown_preview_active();
            let mode = diff.rendered_preview_modes.get(kind);
            assert_eq!(is_preview, mode == Rendered);
            mode
        })
    };
    opened.compare(BASE_AND_LOCAL);
    assert_eq!(mode(&mut opened), Source);
    opened.click(kind.rendered_button_id());
    assert_eq!(mode(&mut opened), Rendered);
    opened.compare_instead(BASE_AND_REMOTE);
    assert_eq!(mode(&mut opened), Rendered);

    // The merge itself is still a text, and now at its second conflict.
    opened.click(BACK);
    opened.pick(0, MergeAction::TakeOnly(LOCAL));
    assert_eq!(opened.progress().selected, Some(1));
    assert!(opened.is_shown("merge_layout"));
    opened.click(kind.rendered_button_id());
    assert!(!opened.is_shown("merge_layout"));
    opened.click("mergetool_settings_menu");
    opened.click(COMPARE);
    opened.click(BASE_AND_LOCAL);
    assert_eq!(mode(&mut opened), Rendered);
    // It has no lines, so it opens at the first change.
    let can_step = opened.read_comparison(|diff| diff.change_arrow_states(false));
    assert_eq!(can_step, (false, true));
}

#[gpui::test]
fn the_pictures_of_two_versions_can_be_compared(cx: &mut TestAppContext) {
    let picture = |color: &str| {
        format!(
            "<svg xmlns=\"http://www.w3.org/2000/svg\" viewBox=\"0 0 8 8\">\
             <rect width=\"8\" height=\"8\" fill=\"{color}\"/></svg>"
        )
    };
    let (base, local, remote) = (picture("red"), picture("lime"), picture("blue"));
    let lines = [(&base[..], &local[..], &remote[..])];
    let mut opened = Opened::new(cx, &Conflicted::from_lines("a.svg", lines));
    opened.compare(LOCAL_AND_REMOTE);
    let controls = "image_format_strip";
    assert!(!opened.is_shown(controls), "it is merged as a text");
    opened.click(RenderedPreviewKind::Svg.rendered_button_id());
    let diff = opened.comparison().unwrap();
    shortcuts::wait_until(opened.cx, "the pictures", |cx| {
        draw_and_drain_test_window(cx);
        cx.update(|_, app| diff.read(app).image_preview_active)
    });
    opened.draw();
    assert!(opened.is_shown(controls));
    assert!(
        opened.is_shown("conflict_save_stage"),
        "and those of the merge"
    );
}

/// What the header of a diff of two versions can have.
const HEADER: [&str; 9] = [
    BACK,
    VERSIONS,
    "diff_title_text",
    "diff_prev_hunk",
    "diff_next_hunk",
    "diff_split",
    "markdown_diff_view_toggle",
    "diff_search_toggle",
    "diff_action_menu",
];

#[gpui::test]
fn the_header_of_a_comparison_has_room_for_what_it_shows(cx: &mut TestAppContext) {
    let mut opened = Opened::new(cx, &Conflicted::twice("a.md"));
    opened.resize(2400.0);
    opened.compare(LOCAL_AND_RESULT);
    for id in HEADER {
        assert!(opened.is_shown(id), "{id}");
    }
    let in_full = opened.cx.debug_bounds(VERSIONS).unwrap().size.width;
    for width in (740..2400).step_by(40) {
        opened.resize(width as f32);
        let header = opened.cx.debug_bounds("diff_file_header").unwrap();
        let versions = opened.cx.debug_bounds(VERSIONS).unwrap().size.width;
        assert!(width < 860 || versions == in_full, "{width}: {versions:?}");
        let shown: Vec<_> = HEADER
            .into_iter()
            .filter_map(|id| Some((id, opened.cx.debug_bounds(id)?)))
            .collect();
        // The way back and the settings are always there.
        for id in [BACK, VERSIONS, "diff_action_menu"] {
            assert!(shown.iter().any(|(shown, _)| *shown == id), "{width}: {id}");
        }
        for (id, bounds) in &shown {
            let is_inside = header.contains(&bounds.origin) && header.right() >= bounds.right();
            assert!(is_inside, "{width}: {id} at {bounds:?} in {header:?}");
        }
        for (index, (one, first)) in shown.iter().enumerate() {
            for (other, second) in &shown[index + 1..] {
                let overlap = first.intersect(second).size;
                let is_apart = overlap.width <= px(0.5) || overlap.height <= px(0.5);
                assert!(
                    is_apart,
                    "{width}: {one} at {first:?}, {other} at {second:?}"
                );
            }
        }
    }
}

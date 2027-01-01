use super::{
    CheckState, ContextMenuItem, DiffArea, GitCometView, StashSeed, click_debug_selector, git,
    open_named_stash, refresh_and_draw, stash_store, wait_for_stash_close, wait_for_stash_control,
    wait_until,
};
use crate::view::DiffContentMode;
use gpui::{Entity, VisualTestContext};
use std::fs;

fn entry_selector(
    view: &Entity<GitCometView>,
    cx: &mut VisualTestContext,
    entry: &str,
) -> &'static str {
    let index = cx.update(|_, app| {
        view.read(app).popover_host.clone().update(app, |host, cx| {
            let model = host
                .picker_row_menu
                .as_ref()
                .expect("menu over stash")
                .model_for_test(host, cx);
            assert!(!model.entry_labels().contains(&"Panel position"));
            model.items.iter().position(|item| matches!(item,
                ContextMenuItem::Entry { label, disabled_reason: None, .. } if label.as_ref() == entry
            )).unwrap_or_else(|| panic!("missing {entry} in {:?}", model.entry_labels()))
        })
    });
    format!("picker_row_action_{index}").leak()
}

fn choose(
    view: &Entity<GitCometView>,
    cx: &mut VisualTestContext,
    menu: &'static str,
    entry: &str,
) {
    if cx.debug_bounds("picker_row_menu").is_none() {
        click_debug_selector(cx, menu);
        refresh_and_draw(cx);
    }
    let selector = entry_selector(view, cx, entry);
    click_debug_selector(cx, selector);
    refresh_and_draw(cx);
}

#[gpui::test]
fn stash_menu_gets_the_click_over_a_recent_copy_notice(cx: &mut gpui::TestAppContext) {
    let (_dir, store, events, _) = stash_store();
    let (view, cx) = GitCometView::open_test_window(cx, store, events);
    open_named_stash(&view, cx, StashSeed::All);
    click_debug_selector(cx, "stash_file_0");
    wait_for_stash_control(cx, "stash_patch_7");
    let preview =
        cx.update(|window, app| view.read(app).diff_shortcut_target(window, app).unwrap());
    crate::view::test_support::assert_diff_menu_over_copy_notice(cx, &preview, |cx| {
        entry_selector(&view, cx, "Difftastic")
    });
    cx.update(|_, app| {
        assert_eq!(
            preview.read(app).diff_engine_override(),
            Some(gitcomet_core::diff_engine::DiffEngine::Difftastic)
        );
    });
}

#[gpui::test]
fn stash_diff_actions_are_local_to_the_draft_and_follow_the_file_selection(
    cx: &mut gpui::TestAppContext,
) {
    let (_dir, store, events, _) = stash_store();
    let (view, cx) = GitCometView::open_test_window(cx, store, events);
    open_named_stash(&view, cx, StashSeed::All);
    click_debug_selector(cx, "stash_file_0");
    wait_for_stash_control(cx, "stash_patch_7");
    click_debug_selector(cx, "stash_patch_7");
    let preview =
        cx.update(|window, app| view.read(app).diff_shortcut_target(window, app).unwrap());
    let initial = cx.update(|_, app| {
        let pane = preview.read(app);
        (
            pane.diff_word_wrap,
            pane.diff_show_line_numbers,
            pane.reveal_whitespace_chars,
        )
    });
    for entry in [
        "Word wrap",
        "Show line numbers",
        "Reveal whitespace characters",
        "Ignore case",
        "Show whitespace changes",
    ] {
        choose(&view, cx, "diff_action_menu", entry);
    }
    assert!(cx.debug_bounds("picker_row_menu").is_some());
    cx.simulate_keystrokes("escape");
    cx.run_until_parked();
    refresh_and_draw(cx);
    assert!(cx.debug_bounds("picker_row_menu").is_none());
    cx.update(|_, app| {
        let host = view.read(app).popover_host.read(app);
        assert!(host.showing_stash_prompt());
        assert_eq!(host.stash_message_input.read(app).text(), "part");
        assert_eq!(
            host.stash_area_state("a.txt", DiffArea::Unstaged),
            CheckState::Mixed
        );
        let main = host.primary_diff_renderer.read(app);
        assert_eq!(
            (
                main.diff_word_wrap,
                main.diff_show_line_numbers,
                main.reveal_whitespace_chars
            ),
            initial
        );
    });
    for file in [None, Some("stash_file_2")] {
        if let Some(file) = file {
            click_debug_selector(cx, file);
            wait_for_stash_control(cx, "stash_patch_6");
        }
        cx.update(|window, app| {
            let preview = view.read(app).diff_shortcut_target(window, app).unwrap();
            let pane = preview.read(app);
            assert_eq!(
                (
                    pane.diff_word_wrap,
                    pane.diff_show_line_numbers,
                    pane.reveal_whitespace_chars
                ),
                (!initial.0, !initial.1, !initial.2)
            );
            assert_ne!(pane.diff_comparison.case, Default::default());
            assert_ne!(pane.diff_comparison.whitespace, Default::default());
        });
    }
}

#[gpui::test]
fn stash_full_shows_searchable_context_and_maps_both_sides_to_the_original_patch(
    cx: &mut gpui::TestAppContext,
) {
    let (dir, store, events, _) = stash_store();
    let root = dir.path();
    let base: String = (0..15).map(|i| format!("row {i}\n")).collect();
    let changed = base.replace("row 7\n", "replacement\n");
    fs::write(root.join("0.txt"), &base).unwrap();
    git(root, &["add", "0.txt"]);
    git(root, &["commit", "-qm", "base", "--", "0.txt"]);
    fs::write(root.join("0.txt"), &changed).unwrap();
    let (view, cx) = cx.add_window_view(|window, cx| {
        window.activate();
        GitCometView::new(store, events, None, window, cx)
    });
    cx.update(|_, app| {
        crate::app::bind_text_input_keys_for_test(app);
        crate::app::bind_app_keys_for_test(app);
    });
    open_named_stash(&view, cx, StashSeed::All);
    click_debug_selector(cx, "stash_select_all");
    click_debug_selector(cx, "stash_file_0");
    wait_for_stash_control(cx, "stash_patch_8");
    click_debug_selector(cx, "diff_split");
    wait_for_stash_control(cx, "stash_patch_9");
    click_debug_selector(cx, "stash_patch_8");
    let preview =
        cx.update(|window, app| view.read(app).diff_shortcut_target(window, app).unwrap());
    click_debug_selector(cx, "diff_full");
    wait_until("full preview", || {
        cx.run_until_parked();
        refresh_and_draw(cx);
        cx.update(|_, app| preview.read(app).diff_visible_len() == 15)
    });
    let old = cx.debug_bounds("stash_patch_8").unwrap();
    let new = cx.debug_bounds("stash_patch_9").unwrap();
    assert_eq!(old.top(), new.top());
    assert!(old.left() < new.left());
    assert!(
        cx.debug_bounds("stash_patch_7").is_none(),
        "context has no checkbox"
    );
    click_debug_selector(cx, "diff_search_toggle");
    wait_for_stash_control(cx, "diff_search_overlay");
    cx.update(|window, app| {
        let input = preview.read(app).diff_search_input.read(app);
        assert!(input.focus_handle().is_focused(window));
    });
    cx.simulate_input("row 0");
    wait_until("searching unchanged text", || {
        cx.run_until_parked();
        refresh_and_draw(cx);
        cx.update(|_, app| !preview.read(app).diff_search_result_pending())
    });
    cx.update(|_, app| {
        let pane = preview.read(app);
        assert_eq!(pane.diff_search_query.as_ref(), "row 0");
        assert_eq!(pane.diff_search_matches, [0]);
    });
    click_debug_selector(cx, "diff_search_toggle");
    refresh_and_draw(cx);
    assert!(cx.debug_bounds("diff_search_overlay").is_none());
    click_debug_selector(cx, "diff_inline");
    refresh_and_draw(cx);
    assert!(
        cx.debug_bounds("stash_patch_8").unwrap().top()
            < cx.debug_bounds("stash_patch_9").unwrap().top()
    );
    click_debug_selector(cx, "stash_patch_9");
    click_debug_selector(cx, "diff_collapsed");
    wait_for_stash_control(cx, "stash_patch_4");
    cx.update(|_, app| {
        assert_eq!(
            preview.read(app).diff_content_mode,
            DiffContentMode::Collapsed
        );
        assert!(preview.read(app).diff_visible_len() < 15);
        let host = view.read(app).popover_host.read(app);
        assert_eq!(
            host.stash_area_state("0.txt", DiffArea::Unstaged),
            CheckState::Checked
        );
    });
    click_debug_selector(cx, "stash_go");
    wait_for_stash_close(&view, cx);
    assert_eq!(git(root, &["show", "stash:0.txt"]), changed.as_bytes());
    assert_eq!(fs::read_to_string(root.join("0.txt")).unwrap(), base);
}

#[gpui::test]
fn stash_search_follows_the_matched_line_between_full_and_collapsed(cx: &mut gpui::TestAppContext) {
    let (dir, store, events, _) = stash_store();
    let root = dir.path();
    let padding = "long enough to wrap ".repeat(6);
    let text = |edited| {
        (1..=600)
            .map(|line| match line {
                89 | 509 => format!("needle {line}\n"),
                _ if edited && line % 60 == 30 => format!("edited {line}\n"),
                _ => format!("row {line} {padding}\n"),
            })
            .collect::<String>()
    };
    fs::write(root.join("0.txt"), text(false)).unwrap();
    git(root, &["add", "0.txt"]);
    git(root, &["commit", "-qm", "base", "--", "0.txt"]);
    fs::write(root.join("0.txt"), text(true)).unwrap();
    let (view, cx) = cx.add_window_view(|window, cx| {
        window.activate();
        GitCometView::new(store, events, None, window, cx)
    });
    cx.update(|_, app| crate::app::bind_text_input_keys_for_test(app));
    open_named_stash(&view, cx, StashSeed::All);
    click_debug_selector(cx, "stash_file_0");
    wait_for_stash_control(cx, "stash_patch_8");
    let preview =
        cx.update(|window, app| view.read(app).diff_shortcut_target(window, app).unwrap());
    click_debug_selector(cx, "diff_split");
    refresh_and_draw(cx);
    choose(&view, cx, "diff_action_menu", "Word wrap");
    cx.simulate_keystrokes("escape");
    cx.run_until_parked();
    refresh_and_draw(cx);
    click_debug_selector(cx, "diff_search_toggle");
    wait_for_stash_control(cx, "diff_search_overlay");
    cx.simulate_input("needle");
    // Cover both the first file build and toggling back to its cached rows.
    for (mode, full, wrapped) in [
        ("initial", false, true),
        ("Full", true, true),
        ("Collapsed", false, true),
        ("Full", true, true),
        ("Word wrap", true, false),
        ("Word wrap", true, true),
    ] {
        match mode {
            "initial" => {}
            "Word wrap" => choose(&view, cx, "diff_action_menu", mode),
            _ => click_debug_selector(cx, if full { "diff_full" } else { "diff_collapsed" }),
        }
        wait_until("search results", || {
            cx.run_until_parked();
            refresh_and_draw(cx);
            cx.update(|_, app| {
                let pane = preview.read(app);
                pane.is_file_diff_view_active() == full && !pane.diff_search_result_pending()
            })
        });
        cx.update(|_, app| {
            let pane = preview.read(app);
            assert_eq!(pane.diff_wrap_projection_active(), wrapped);
            assert_eq!(pane.diff_search_matches.len(), 2);
            let row = pane.diff_search_current_match_row().unwrap();
            assert_eq!(pane.hosted_line_numbers(row).1, Some(89), "{mode:?}");
            let handle = pane.diff_scroll.0.borrow().base_handle.clone();
            let pitch = crate::view::panes::diff::list_row_pitch(
                &pane.diff_scroll,
                pane.diff_visible_len(),
            )
            .unwrap();
            let top = handle.offset().y + pitch * row as f32;
            assert!(
                top >= gpui::px(0.) && top + pitch <= handle.bounds().size.height,
                "{mode:?} matched row {row} is outside the viewport at {top:?}"
            );
        });
    }
    // Both sides must jump on the first frame of search navigation.
    cx.update(|window, app| {
        let before = preview.read(app).diff_list_offset().y;
        preview.update(app, |pane, cx| {
            pane.diff_search_step(true);
            cx.notify();
        });
        window.refresh();
        let _ = window.draw(app);
        let pane = preview.read(app);
        let row = pane.diff_search_current_match_row().unwrap();
        assert_eq!(pane.hosted_line_numbers(row).1, Some(509));
        let left = pane.diff_list_offset().y;
        let right = pane
            .diff_split_right_scroll
            .0
            .borrow()
            .base_handle
            .offset()
            .y;
        assert!(left < before);
        assert_eq!(
            left, right,
            "both columns must reveal a search hit together"
        );
    });
}

#[gpui::test]
fn stash_mode_menu_keeps_full_on_other_files_and_search_and_actions_on_additions(
    cx: &mut gpui::TestAppContext,
) {
    let (_dir, store, events, _) = stash_store();
    let (view, cx) = GitCometView::open_test_window(cx, store, events);
    open_named_stash(&view, cx, StashSeed::All);
    click_debug_selector(cx, "stash_file_0");
    wait_for_stash_control(cx, "stash_patch_7");
    click_debug_selector(cx, "diff_action_menu");
    wait_for_stash_control(cx, "diff_menu_full");
    click_debug_selector(cx, "diff_menu_full");
    wait_for_stash_control(cx, "stash_patch_7");
    assert!(cx.debug_bounds("picker_row_menu").is_none());
    cx.update(|window, app| {
        let pane = view.read(app).diff_shortcut_target(window, app).unwrap();
        assert_eq!(pane.read(app).diff_content_mode, DiffContentMode::Full);
    });
    click_debug_selector(cx, "stash_file_1");
    wait_for_stash_control(cx, "diff_search_toggle");
    assert!(cx.debug_bounds("diff_action_menu").is_some());
    assert!(cx.debug_bounds("diff_content_mode_header").is_none());
    assert!(cx.debug_bounds("diff_view_toggle").is_none());
    click_debug_selector(cx, "stash_file_2");
    wait_for_stash_control(cx, "stash_patch_6");
    cx.update(|window, app| {
        let pane = view.read(app).diff_shortcut_target(window, app).unwrap();
        let pane = pane.read(app);
        assert!(pane.is_file_diff_view_active());
        assert_eq!(pane.file_diff_old_text.as_ref(), "base\n");
        assert_eq!(pane.file_diff_new_text.as_ref(), "base\nstaged\n");
    });
}

#[gpui::test]
fn switching_diff_engines_keeps_the_stash_selection_bound_to_git_lines(
    cx: &mut gpui::TestAppContext,
) {
    let (dir, store, events, _) = stash_store();
    let root = dir.path();
    let path = root.join("0.rs");
    fs::write(&path, "fn a() -> i32 {\n    1\n}\n").unwrap();
    git(root, &["add", "0.rs"]);
    git(root, &["commit", "-qm", "base", "--", "0.rs"]);
    fs::write(&path, "pub fn a() -> i32 {\n    let two = 2;\n    1\n}\n").unwrap();
    let (view, cx) = GitCometView::open_test_window(cx, store, events);
    open_named_stash(&view, cx, StashSeed::All);
    click_debug_selector(cx, "stash_select_all");
    click_debug_selector(cx, "stash_file_0");
    wait_for_stash_control(cx, "stash_patch_7");
    click_debug_selector(cx, "diff_inline");
    refresh_and_draw(cx);
    let preview =
        cx.update(|window, app| view.read(app).diff_shortcut_target(window, app).unwrap());
    choose(&view, cx, "diff_action_menu", "Difftastic");
    wait_until("structural rows", || {
        cx.run_until_parked();
        refresh_and_draw(cx);
        cx.update(|_, app| {
            preview.read(app).structural_diff_active()
                && preview.read(app).is_collapsed_diff_projection_active()
        })
    });
    click_debug_selector(cx, "stash_patch_5");
    click_debug_selector(cx, "stash_file_1");
    wait_for_stash_control(cx, "diff_action_menu");
    cx.update(|window, app| {
        let pane = view.read(app).diff_shortcut_target(window, app).unwrap();
        assert_eq!(
            pane.read(app).diff_engine_override(),
            Some(gitcomet_core::diff_engine::DiffEngine::Difftastic)
        );
    });
    click_debug_selector(cx, "stash_file_0");
    wait_for_stash_control(cx, "stash_patch_5");
    choose(&view, cx, "diff_action_menu", "Line by line");
    wait_for_stash_control(cx, "stash_patch_4");
    click_debug_selector(cx, "stash_go");
    wait_for_stash_close(&view, cx);
    assert_eq!(
        git(root, &["show", "stash:0.rs"]),
        b"pub fn a() -> i32 {\n    1\n}\n"
    );
    assert_eq!(
        fs::read(path).unwrap(),
        b"fn a() -> i32 {\n    let two = 2;\n    1\n}\n"
    );
}

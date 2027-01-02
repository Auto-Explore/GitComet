use super::*;
use gitcomet_ui_kit::test_support::VisualTestContext;

#[gpui::test]
fn collapsed_mixed_hunk_omits_ignored_lines_and_keeps_real_line_numbers(
    cx: &mut gpui::TestAppContext,
) {
    for mode in [DiffViewMode::Inline, DiffViewMode::Split] {
        let (view, renderer, cx) = open_diff(
            cx,
            "ignore_case_collapsed",
            mode,
            DiffArea::Unstaged,
            mixed_query(),
        );
        set_diff_content_mode_for_test(cx, &view, DiffContentMode::Collapsed);
        let patch = cx.update(|_, app| {
            renderer.update(app, |pane, _| {
                assert!(pane.zero_row_notice().is_none());
                let lines: Vec<_> = (0..pane.diff_visible_len())
                    .map(|ix| pane.hosted_line_numbers(ix))
                    .collect();
                match mode {
                    DiffViewMode::Inline => {
                        assert_eq!(
                            lines,
                            [(Some(2), None), (None, Some(2)), (Some(4), Some(4))]
                        );
                        assert_eq!(
                            inline_text(pane),
                            ["FROM users", "from accounts", "ORDER BY name;"]
                        );
                    }
                    DiffViewMode::Split => {
                        assert_eq!(lines, [(Some(2), Some(2)), (Some(4), Some(4))]);
                        assert_eq!(
                            pane.diff_text_line_for_region(0, DiffTextRegion::SplitLeft),
                            "FROM users"
                        );
                        assert_eq!(
                            pane.diff_text_line_for_region(0, DiffTextRegion::SplitRight),
                            "from accounts"
                        );
                    }
                }
                assert_eq!(pane.diff_nav_entries().as_ref(), [0]);
                pane.diff_search_active = true;
                pane.diff_search_query = "where".into();
                pane.diff_search_recompute_matches();
                assert!(pane.diff_search_matches.is_empty());
                pane.diff_selection_range = Some((0, pane.diff_visible_len() - 1));
                pane.selected_diff_lines_patch(DiffLineAction::Stage)
                    .unwrap()
            })
        });
        let (_, old, _) = mixed_query();
        assert_eq!(
            apply_sql_patch(&old, &patch, DiffLineAction::Stage),
            old.replace("FROM users", "from accounts")
        );
    }
}

fn case_only_query() -> (String, String, String) {
    sql_diff(
        "@@ -1,2 +1,2 @@\n-SELECT name\n+select name\n FROM users;\n",
        "SELECT name\nFROM users;\n",
        "select name\nFROM users;\n",
    )
}

fn click_control(cx: &mut VisualTestContext, selector: &'static str, button: gpui::MouseButton) {
    let pos = cx
        .debug_bounds(selector)
        .unwrap_or_else(|| panic!("expected {selector}"))
        .center();
    cx.simulate_mouse_move(pos, None, gpui::Modifiers::default());
    cx.simulate_mouse_down(pos, button, gpui::Modifiers::default());
    cx.simulate_mouse_up(pos, button, gpui::Modifiers::default());
    draw_and_drain_test_window(cx);
}

#[gpui::test]
fn collapsed_case_only_notice_reveals_both_spellings_locally(cx: &mut gpui::TestAppContext) {
    for mode in [DiffViewMode::Inline, DiffViewMode::Split] {
        let (view, renderer, cx) = open_diff(
            cx,
            "ignore_case_notice",
            mode,
            DiffArea::Unstaged,
            case_only_query(),
        );
        set_diff_content_mode_for_test(cx, &view, DiffContentMode::Collapsed);
        cx.update(|_, app| {
            let pane = renderer.read(app);
            assert_eq!(pane.diff_visible_len(), 0);
            assert_eq!(
                pane.zero_row_notice().unwrap().message(),
                "Only letter case differs."
            );
            assert!(pane.diff_nav_entries().is_empty());
        });
        click_control(cx, "diff_case_show_3", gpui::MouseButton::Left);
        cx.update(|_, app| {
            renderer.update(app, |pane, _| {
                assert!(pane.zero_row_notice().is_none());
                assert_eq!(pane.diff_case_mode, DiffCaseMode::Ignore);
                assert_eq!(
                    pane.effective_diff_content_mode(),
                    DiffContentMode::Collapsed
                );
                assert_eq!(pane.diff_nav_entries().as_ref(), [1]);
                match mode {
                    DiffViewMode::Inline => {
                        assert_eq!(
                            &inline_text(pane)[1..],
                            ["SELECT name", "select name", "FROM users;"]
                        );
                        assert_eq!(
                            pane.file_diff_inline_word_ranges(0).as_ref(),
                            std::slice::from_ref(&(0..6))
                        );
                        assert_eq!(
                            pane.file_diff_inline_word_ranges(1).as_ref(),
                            std::slice::from_ref(&(0..6))
                        );
                    }
                    DiffViewMode::Split => {
                        assert_eq!(
                            pane.diff_text_line_for_region(1, DiffTextRegion::SplitLeft),
                            "SELECT name"
                        );
                        assert_eq!(
                            pane.diff_text_line_for_region(1, DiffTextRegion::SplitRight),
                            "select name"
                        );
                        for region in [DiffTextRegion::SplitLeft, DiffTextRegion::SplitRight] {
                            assert_eq!(
                                pane.file_diff_split_word_ranges(0, region).as_ref(),
                                std::slice::from_ref(&(0..6))
                            );
                        }
                    }
                }
                pane.diff_selection_range = Some((1, pane.diff_visible_len() - 1));
                assert!(
                    pane.selected_diff_lines_patch(DiffLineAction::Stage)
                        .is_some()
                );
                pane.diff_search_active = true;
                pane.diff_search_query = "select".into();
                pane.diff_search_recompute_matches();
                assert!(!pane.diff_search_matches.is_empty());
            });
        });
        draw_and_drain_test_window(cx);
        click_control(cx, "diff_case_hide_3", gpui::MouseButton::Left);
        cx.update(|_, app| {
            let pane = renderer.read(app);
            assert_eq!(pane.diff_visible_len(), 0, "{mode:?} after hiding");
            assert!(pane.diff_selection_range.is_none());
            assert!(pane.diff_search_matches.is_empty());
            assert!(pane.diff_nav_entries().is_empty());
            assert_eq!(pane.diff_case_mode, DiffCaseMode::Ignore);
        });
    }
}

fn spaced_query_edits(edits: &[(usize, &'static str, &'static str)]) -> (String, String, String) {
    let (patch, old, new) = build_collapsed_diff_multi_hunk_fixture_texts(edits);
    (patch.replace("src/lib.rs", "query.sql"), old, new)
}

#[gpui::test]
fn collapsed_case_toggle_and_menu_follow_horizontal_scroll(cx: &mut gpui::TestAppContext) {
    let (patch, old, new) = spaced_query_edits(&[
        (5, "SELECT name", "select name"),
        (16, "FROM users", "FROM accounts"),
    ]);
    let wide = "long line ".repeat(80);
    let (view, renderer, cx) = open_diff(
        cx,
        "ignore_case_scroll",
        DiffViewMode::Inline,
        DiffArea::Unstaged,
        (
            patch.replace("line 15", &wide),
            old.replace("line 15", &wide),
            new.replace("line 15", &wide),
        ),
    );
    set_diff_content_mode_for_test(cx, &view, DiffContentMode::Collapsed);
    let toggle = "diff_case_show_4";
    let before = cx.debug_bounds(toggle).unwrap();
    let handle = cx.update(|_, app| {
        renderer
            .read(app)
            .diff_scroll
            .0
            .borrow()
            .base_handle
            .clone()
    });
    handle.set_offset(gpui::point(gpui::px(-64.), gpui::px(0.)));
    draw_and_drain_test_window(cx);
    assert_eq!(
        cx.debug_bounds(toggle).unwrap().left(),
        before.left() - gpui::px(64.)
    );
    click_control(cx, toggle, gpui::MouseButton::Right);
    cx.update(|_, app| {
        assert!(matches!(
            view.read(app)
                .popover_host
                .read(app)
                .popover_kind_for_tests(),
            Some(PopoverKind::DiffHunkMenu { src_ix: 4, .. })
        ));
    });
    cx.simulate_keystrokes("escape");
    draw_and_drain_test_window(cx);
    click_control(cx, toggle, gpui::MouseButton::Left);
    assert!(cx.debug_bounds("diff_case_hide_4").is_some());
}

#[gpui::test]
fn collapsed_case_hunks_can_be_shown_independently_across_context_and_layout_changes(
    cx: &mut gpui::TestAppContext,
) {
    let (view, renderer, cx) = open_diff(
        cx,
        "ignore_case_nearby_hunks",
        DiffViewMode::Inline,
        DiffArea::Staged,
        spaced_query_edits(&[
            (5, "SELECT name", "select name"),
            (16, "FROM users", "from users"),
            (30, "SELECT name", "select email"),
        ]),
    );
    set_diff_content_mode_for_test(cx, &view, DiffContentMode::Collapsed);
    let [first, second, third] = cx.update(|_, app| {
        let pane = renderer.read(app);
        assert_eq!(pane.diff_nav_entries().len(), 1);
        assert!(
            !inline_text(pane)
                .iter()
                .any(|text| text == "from users" || text == "select name")
        );
        std::array::from_fn(|i| pane.collapsed_diff_hunks[i].src_ix)
    });
    assert_eq!([first, second, third], [4, 13, 22]);
    click_control(cx, "diff_case_show_13", gpui::MouseButton::Left);
    cx.update(|_, app| {
        renderer.update(app, |pane, cx| {
            let text = inline_text(pane);
            assert!(text.iter().any(|text| text == "FROM users"));
            assert!(text.iter().any(|text| text == "from users"));
            assert!(!text.iter().any(|text| text == "select name"));
            assert_eq!(pane.diff_nav_entries().len(), 2);
            let renamed = text.iter().position(|t| t == "select email").unwrap();
            let mapped = pane.diff_mapped_ix_for_visible_ix(renamed).unwrap();
            assert_eq!(
                pane.file_diff_inline_word_ranges(mapped).as_ref(),
                std::slice::from_ref(&(7..12))
            );
            pane.collapsed_diff_reveal_hunk_short(second, cx);
            pane.collapsed_diff_reveal_hunk_short(third, cx);
            assert_eq!(pane.collapsed_diff_hunks.len(), 3);
            pane.set_diff_view_mode(DiffViewMode::Split, cx);
        });
    });
    draw_and_drain_test_window(cx);
    assert!(cx.debug_bounds("diff_case_show_4").is_some());
    click_control(cx, "diff_case_hide_13", gpui::MouseButton::Left);
    cx.update(|_, app| {
        let pane = renderer.read(app);
        assert_eq!(pane.diff_nav_entries().len(), 1);
        assert_eq!(pane.diff_case_mode, DiffCaseMode::Ignore);
        assert!(
            !(0..pane.diff_visible_len())
                .any(|i| matches!(pane.hosted_line_numbers(i).1, Some(5 | 16)))
        );
    });
}

#[gpui::test]
fn collapsed_case_hunk_menu_targets_the_exact_hunk_before_and_after_show(
    cx: &mut gpui::TestAppContext,
) {
    for area in [DiffArea::Unstaged, DiffArea::Staged] {
        let (view, _, cx) = open_diff(
            cx,
            "ignore_case_hunk_menu",
            DiffViewMode::Inline,
            area,
            case_only_query(),
        );
        set_diff_content_mode_for_test(cx, &view, DiffContentMode::Collapsed);
        for (selector, button) in [
            ("diff_only_case", gpui::MouseButton::Right),
            ("diff_case_hunk_actions", gpui::MouseButton::Left),
            ("collapsed_diff_inline_hunk_shell", gpui::MouseButton::Right),
        ] {
            if selector == "collapsed_diff_inline_hunk_shell" {
                click_control(cx, "diff_case_show_3", gpui::MouseButton::Left);
            }
            click_control(cx, selector, button);
            cx.update(|_, app| {
                view.read(app).popover_host.clone().update(app, |host, cx| {
                    let menu = host.popover_kind_for_tests().unwrap();
                    assert!(matches!(menu, PopoverKind::DiffHunkMenu { src_ix:3, .. }));
                    let model = host.context_menu_model(&menu,cx).unwrap();
                    let enabled = |expected: &str| model.items.iter().any(|item| matches!(
                        item, ContextMenuItem::Entry { label, disabled_reason: None, .. } if label.as_ref()==expected
                    ));
                    assert!(enabled(if area == DiffArea::Unstaged {"Stage hunk"} else {"Unstage hunk"}));
                    assert_eq!(enabled("Discard hunk"), area == DiffArea::Unstaged);
                });
            });
            cx.simulate_keystrokes("escape");
            draw_and_drain_test_window(cx);
        }
    }
}

#[gpui::test]
fn hiding_the_last_case_hunk_leaves_only_the_hunk_controls(cx: &mut gpui::TestAppContext) {
    let (view, renderer, cx) = open_diff(
        cx,
        "ignore_case_all_hunks",
        DiffViewMode::Inline,
        DiffArea::Unstaged,
        spaced_query_edits(&[
            (5, "SELECT name", "select name"),
            (16, "FROM users", "from users"),
        ]),
    );
    set_diff_content_mode_for_test(cx, &view, DiffContentMode::Collapsed);
    for selector in ["diff_case_show_4", "diff_case_show_13"] {
        assert!(cx.debug_bounds(selector).is_some());
    }
    click_control(cx, "diff_case_show_13", gpui::MouseButton::Right);
    cx.update(|_, app| {
        assert!(matches!(
            view.read(app)
                .popover_host
                .read(app)
                .popover_kind_for_tests(),
            Some(PopoverKind::DiffHunkMenu { src_ix: 13, .. })
        ));
    });
    cx.simulate_keystrokes("escape");
    draw_and_drain_test_window(cx);
    click_control(cx, "diff_case_show_4", gpui::MouseButton::Left);
    cx.update(|_, app| {
        renderer.update(app, |pane, cx| {
            pane.collapsed_diff_reveal_hunk_short(13, cx);
            assert!(inline_text(pane).iter().any(|text| text == "line 10"));
        });
    });
    draw_and_drain_test_window(cx);
    click_control(cx, "diff_case_hide_4", gpui::MouseButton::Left);
    cx.update(|_, app| {
        renderer.update(app, |pane, _| {
            assert_eq!(pane.diff_visible_len(), 2);
            assert!(pane.diff_nav_entries().is_empty());
            pane.diff_search_active = true;
            pane.diff_search_query = "line 10".into();
            pane.diff_search_recompute_matches();
            assert!(pane.diff_search_matches.is_empty());
        });
    });
}

#[gpui::test]
fn case_reveal_is_scoped_to_the_current_comparison(cx: &mut gpui::TestAppContext) {
    let (view, renderer, cx) = open_diff(
        cx,
        "ignore_case_scope",
        DiffViewMode::Inline,
        DiffArea::Unstaged,
        case_only_query(),
    );
    set_diff_content_mode_for_test(cx, &view, DiffContentMode::Collapsed);
    click_control(cx, "diff_case_show_3", gpui::MouseButton::Left);
    set_diff_content_mode_for_test(cx, &view, DiffContentMode::Full);
    cx.update(|_, app| {
        let pane = renderer.read(app);
        assert_eq!(inline_text(pane), ["select name", "FROM users;"]);
        assert!(pane.diff_nav_entries().is_empty());
    });
    set_diff_content_mode_for_test(cx, &view, DiffContentMode::Collapsed);
    assert!(cx.debug_bounds("diff_case_hide_3").is_some());
    for mode in [DiffCaseMode::Sensitive, DiffCaseMode::Ignore] {
        cx.update(|_, app| {
            renderer.update(app, |pane, cx| {
                pane.set_diff_case_mode(mode, cx);
            });
        });
        draw_and_drain_test_window(cx);
    }
    click_control(cx, "diff_case_show_3", gpui::MouseButton::Left);
    let (patch, old, new) = case_only_query();
    push_commit_file_diff_state(
        cx,
        &view,
        gitcomet_state::model::RepoId(871),
        "ignore_case_scope",
        DiffTarget::working_tree("other.sql".into(), DiffArea::Unstaged),
        2,
        patch.replace("query.sql", "other.sql"),
        old,
        new,
    );
    draw_and_drain_test_window(cx);
    assert!(cx.debug_bounds("diff_case_show_3").is_some());
    cx.update(|_, app| {
        let pane = renderer.read(app);
        assert!(pane.diff_nav_entries().is_empty());
        assert_eq!(pane.diff_visible_len(), 0);
    });
}

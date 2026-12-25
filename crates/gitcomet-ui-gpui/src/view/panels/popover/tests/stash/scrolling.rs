use super::{
    GitCometView, StashSeed, click_debug_selector, git, open_named_stash, refresh_and_draw,
    stash_store, wait_for_stash_close, wait_for_stash_control,
};
use gitcomet_ui_kit::test_support::VisualTestContext;
use gpui::{point, px};
use std::fs;

#[gpui::test]
fn stash_collapsed_headers_scroll_with_text_while_hunk_checks_stay_pinned(
    cx: &mut gpui::TestAppContext,
) {
    use crate::view::{DiffTextRegion, DiffViewMode};

    let (dir, store, events, _) = stash_store();
    let root = dir.path();
    let base: String = (0..80)
        .map(|i| format!("row {i} {}\n", "x".repeat(280)))
        .collect();
    fs::write(root.join("0.txt"), &base).unwrap();
    git(root, &["add", "0.txt"]);
    git(root, &["commit", "-qm", "base", "--", "0.txt"]);
    fs::write(
        root.join("0.txt"),
        base.replace("row 40 ", "inserted\nrow 40 "),
    )
    .unwrap();
    let (view, cx) = GitCometView::open_test_window(cx, store, events);
    open_named_stash(&view, cx, StashSeed::All);
    click_debug_selector(cx, "stash_file_0");
    wait_for_stash_control(cx, "stash_patch_8");
    let renderer =
        cx.update(|window, app| view.read(app).diff_shortcut_target(window, app).unwrap());
    for (mode, shell, up, region) in [
        (
            DiffViewMode::Inline,
            "collapsed_diff_inline_hunk_shell",
            "collapsed_diff_inline_hunk_up",
            DiffTextRegion::Inline,
        ),
        (
            DiffViewMode::Split,
            "collapsed_diff_split_left_hunk_shell",
            "collapsed_diff_split_left_hunk_up",
            DiffTextRegion::SplitLeft,
        ),
    ] {
        cx.update(|_, app| {
            renderer.update(app, |pane, cx| pane.set_diff_view_mode(mode, cx));
        });
        refresh_and_draw(cx);
        let header = cx
            .debug_bounds(shell)
            .expect("same collapsed separator as the main pane");
        let checkbox = cx.debug_bounds("stash_patch_4").unwrap();
        let reveal = cx.debug_bounds(up).expect("leading separator");
        assert!((checkbox.center().y - reveal.center().y).abs() <= px(1.));
        let (scroll, text_left) = cx.update(|_, app| {
            let scale = crate::ui_scale::UiScale::current(app);
            let pane = renderer.read(app);
            assert!(pane.is_collapsed_diff_projection_active());
            assert_eq!(
                pane.diff_visible_len(),
                9,
                "two separators and seven file rows"
            );
            let scroll = pane.diff_scroll.0.borrow().base_handle.clone();
            let expected = scroll.bounds().left() + pane.hosted_gutter_width(scale);
            assert!(
                (header.left() - expected).abs() <= px(1.),
                "{mode:?} separator should start after one selection gutter at {expected:?}, got {:?}",
                header.left()
            );
            assert!(header.right() >= scroll.bounds().right() - px(1.));
            let text = &pane.diff_text_hitboxes[&(1, region)];
            (scroll, text.bounds.left())
        });
        cx.update(|window, app| {
            use crate::view::rows;
            rows::clear_diff_paint_log_for_tests();
            let _ = window.draw(app);
            let painted = rows::diff_paint_log_for_tests();
            let added = painted
                .iter()
                .find(|row| row.text.as_ref() == "inserted")
                .unwrap();
            assert!(
                added.highlights.iter().all(|(_, _, bg)| bg.is_none()),
                "an insertion has no changed words on top of its line tint"
            );
        });
        let gap = (checkbox.right() + header.left()) / 2.;
        assert!(gap > checkbox.right());
        scroll.set_offset(point(gap - reveal.center().x, px(0.)));
        refresh_and_draw(cx);
        assert!((cx.debug_bounds(up).unwrap().center().x - gap).abs() <= px(1.));
        click_debug_selector(cx, up);
        refresh_and_draw(cx);
        cx.update(|_, app| {
            assert_eq!(
                renderer.read(app).diff_visible_len(),
                9,
                "the gutter covers the arrow"
            );
        });
        scroll.set_offset(point(px(-140.), px(0.)));
        refresh_and_draw(cx);
        assert!(scroll.offset().x < px(0.));
        let moved = cx.debug_bounds(shell).unwrap();
        assert_eq!(moved.left() - header.left(), scroll.offset().x);
        assert!(moved.right() >= scroll.bounds().right() - px(1.));
        assert_eq!(
            cx.debug_bounds(up).unwrap().left() - reveal.left(),
            scroll.offset().x
        );
        assert_eq!(
            cx.debug_bounds("stash_patch_4").unwrap().left(),
            checkbox.left()
        );
        cx.update(|_, app| {
            let pane = renderer.read(app);
            assert!(pane.diff_text_hitboxes[&(1, region)].bounds.left() < text_left);
        });
        click_debug_selector(cx, "stash_patch_4");
        refresh_and_draw(cx);
        cx.update(|_, app| {
            let host = view.read(app).popover_host.read(app);
            let expected = if mode == DiffViewMode::Inline {
                super::CheckState::Clear
            } else {
                super::CheckState::Checked
            };
            assert_eq!(host.stash_file_state("0.txt"), expected);
        });
        scroll.set_offset(point(px(0.), px(0.)));
        refresh_and_draw(cx);
        if mode == DiffViewMode::Split {
            click_debug_selector(cx, up);
            refresh_and_draw(cx);
            cx.update(|_, app| {
                let pane = renderer.read(app);
                assert!(pane.diff_visible_len() > 9);
                assert!(pane.collapsed_diff_hidden_up_rows(4) < 37);
            });
        }
    }
}

#[gpui::test]
fn revealing_the_gap_between_stash_hunks_keeps_both_git_selections(cx: &mut gpui::TestAppContext) {
    let (dir, store, events, _) = stash_store();
    let root = dir.path();
    let base: String = (0..15).map(|i| format!("row {i}\n")).collect();
    let first = base.replace("row 0\n", "first\n");
    let both = first.replace("row 10\n", "second\n");
    fs::write(root.join("0.txt"), &base).unwrap();
    git(root, &["add", "0.txt"]);
    git(root, &["commit", "-qm", "base", "--", "0.txt"]);
    fs::write(root.join("0.txt"), &both).unwrap();
    let (view, cx) = GitCometView::open_test_window(cx, store, events);
    open_named_stash(&view, cx, StashSeed::All);
    click_debug_selector(cx, "stash_select_all");
    click_debug_selector(cx, "stash_file_0");
    wait_for_stash_control(cx, "stash_patch_5");
    click_debug_selector(cx, "diff_inline");
    refresh_and_draw(cx);
    let short = "collapsed_diff_inline_hunk_short";
    let second = "stash_patch_10";
    let before = cx.debug_bounds(second).unwrap();
    assert!((before.center().y - cx.debug_bounds(short).unwrap().center().y).abs() <= px(1.));
    click_debug_selector(cx, short);
    refresh_and_draw(cx);
    assert!(cx.debug_bounds(short).is_none());
    for (hunk, line) in [
        ("stash_patch_4", "stash_patch_5"),
        (second, "stash_patch_14"),
    ] {
        let group = cx.debug_bounds(hunk).unwrap();
        let edit = cx.debug_bounds(line).unwrap();
        assert_eq!(group.top(), edit.top());
        assert!(group.right() <= edit.left());
    }
    click_debug_selector(cx, second);
    click_debug_selector(cx, "stash_go");
    wait_for_stash_close(&view, cx);
    assert_eq!(
        git(root, &["show", "stash:0.txt"]),
        base.replace("row 10\n", "second\n").as_bytes()
    );
    assert_eq!(fs::read_to_string(root.join("0.txt")).unwrap(), first);
}

#[gpui::test]
fn stash_uses_the_editor_row_height_without_extra_headers_for_a_fully_visible_file(
    cx: &mut gpui::TestAppContext,
) {
    use crate::view::DiffViewMode;
    use crate::view::panes::diff::{device_snapped, list_row_pitch};

    let (_dir, store, events, _) = stash_store();
    let (view, cx) = GitCometView::open_test_window(cx, store, events);
    open_named_stash(&view, cx, StashSeed::All);
    click_debug_selector(cx, "stash_file_0");
    wait_for_stash_control(cx, "stash_patch_7");
    let renderer =
        cx.update(|window, app| view.read(app).diff_shortcut_target(window, app).unwrap());
    for zoom in [100, 125, 80] {
        crate::view::panels::tests::set_ui_scale_percent_for_test(cx, &view, zoom);
        for mode in [DiffViewMode::Inline, DiffViewMode::Split] {
            cx.update(|_, app| {
                renderer.update(app, |pane, cx| pane.set_diff_view_mode(mode, cx));
            });
            refresh_and_draw(cx);
            let first_edit = cx.debug_bounds("stash_patch_7").unwrap();
            let hunk = cx.debug_bounds("stash_patch_4").unwrap();
            assert!(hunk.right() <= first_edit.left());
            assert!((first_edit.center().y - hunk.center().y).abs() <= px(1.));
            cx.update(|window, app| {
                let scale = crate::ui_scale::UiScale::current(app);
                assert_eq!(scale.percent(), zoom);
                let pane = renderer.read(app);
                let height = pane.theme.editor_row_height(scale.percent());
                let pitch = device_snapped(height, window.scale_factor());
                let rows = pane.diff_visible_len();
                assert_eq!(rows, 4, "{mode:?} shows exactly the four lines in the file");
                let top = pane.diff_scroll.0.borrow().base_handle.bounds().top();
                assert!((first_edit.center().y - top - pitch * 2.5).abs() <= px(1.));
                assert_eq!(
                    list_row_pitch(&pane.diff_scroll, rows),
                    Some(pitch),
                    "{mode:?}"
                );
                if mode == DiffViewMode::Split {
                    assert_eq!(
                        list_row_pitch(&pane.diff_split_right_scroll, rows),
                        Some(pitch)
                    );
                }
            });
        }
    }
}

#[gpui::test]
fn stash_diff_reuses_its_frame_when_the_message_changes(cx: &mut gpui::TestAppContext) {
    let _cached_views = crate::view::enable_stable_cached_views_for_test();
    let (_dir, store, events, _) = stash_store();
    let (view, cx) = GitCometView::open_test_window(cx, store, events);
    open_named_stash(&view, cx, StashSeed::All);
    click_debug_selector(cx, "stash_file_0");
    wait_for_stash_control(cx, "stash_patch_7");
    cx.run_until_parked();
    cx.update(|window, app| {
        let host = view.read(app).popover_host.clone();
        let renderer = host.read(app).stash_preview_renderer().unwrap().clone();
        let _ = window.draw(app);
        let before = renderer.read(app).render_count;
        host.update(app, |host, cx| {
            host.stash_message_input
                .update(cx, |input, cx| input.set_text("updated", cx));
            cx.notify();
        });
        let _ = window.draw(app);
        assert_eq!(renderer.read(app).render_count, before);
    });
    refresh_and_draw(cx);
    click_debug_selector(cx, "stash_check_0");
    wait_for_stash_control(cx, "stash_patch_7");
}

fn edit_every_tenth_line(root: &std::path::Path, file: &str) {
    let text = |edited| {
        (0..3000)
            .map(|line| {
                let value = if edited && line % 10 == 0 {
                    "changed"
                } else {
                    "original"
                };
                format!("{line} {value}\n")
            })
            .collect::<String>()
    };
    fs::write(root.join(file), text(false)).unwrap();
    git(root, &["add", file]);
    git(root, &["commit", "-qm", "base", "--", file]);
    fs::write(root.join(file), text(true)).unwrap();
}

#[gpui::test]
fn stash_split_scroll_keeps_the_columns_together_and_offscreen_rows_paged(
    cx: &mut gpui::TestAppContext,
) {
    let _cached_views = crate::view::enable_stable_cached_views_for_test();
    let (dir, store, events, _) = stash_store();
    let root = dir.path();
    edit_every_tenth_line(root, "0.txt");
    let (view, cx) = GitCometView::open_test_window(cx, store, events);
    cx.update(|_, app| {
        view.update(app, |view, cx| {
            view.set_diff_view_mode(crate::view::DiffViewMode::Split, cx)
        });
    });
    open_named_stash(&view, cx, StashSeed::All);
    click_debug_selector(cx, "stash_file_0");
    wait_for_stash_control(cx, "stash_patch_4");
    let (left, right, pane) = cx.update(|_, app| {
        let host = view.read(app).popover_host.read(app);
        let renderer = host.stash_preview_renderer().unwrap();
        let pane = renderer.read(app);
        (
            pane.diff_scroll.0.borrow().base_handle.clone(),
            pane.diff_split_right_scroll.0.borrow().base_handle.clone(),
            renderer.clone(),
        )
    });
    let main = crate::view::test_support::diff_renderer(cx, &view);
    let sibling_renders = |cx: &mut VisualTestContext| {
        cx.update(|_, app| {
            let host = view.read(app).popover_host.read(app);
            (
                main.read(app).render_count,
                host.stash_file_list_renders(app),
            )
        })
    };
    // The pointer is on the file it picked, and that row redraws as it leaves.
    cx.simulate_mouse_move(right.bounds().center(), None, gpui::Modifiers::default());
    cx.run_until_parked();
    let before_scroll = sibling_renders(cx);
    for column in [&right, &left, &right] {
        let before = column.offset().y;
        cx.simulate_event(gpui::ScrollEvent {
            position: column.bounds().center(),
            delta: gpui::ScrollDelta::Pixels(point(px(0.0), px(-120.0))),
            modifiers: gpui::Modifiers::default(),
            touch_phase: gpui::TouchPhase::Moved,
            ..Default::default()
        });
        cx.run_until_parked();
        cx.update(|window, app| {
            let _ = window.draw(app);
        });
        assert!(
            column.offset().y < before,
            "{:?} vs {before:?}",
            column.offset()
        );
        assert_eq!(left.offset().y, right.offset().y);
    }
    assert_eq!(
        sibling_renders(cx),
        before_scroll,
        "scrolling should only redraw the diff"
    );
    cx.update(|_, app| {
        let pane = pane.read(app);
        assert_eq!(pane.diff_nav_entries().len(), 300);
        assert!(pane.is_collapsed_diff_projection_active());
        let rows = pane.file_diff_row_provider.as_ref().unwrap();
        assert!(
            rows.materialized_row_count() < pane.diff_visible_len() / 2,
            "scrolling near the top built {} rows for a {}-row list",
            rows.materialized_row_count(),
            pane.diff_visible_len()
        );
    });
}

#[gpui::test]
fn stash_large_replacement_only_highlights_visible_pairs(cx: &mut gpui::TestAppContext) {
    use crate::view::DiffViewMode;

    const LINES: usize = 4096;
    let (dir, store, events, _) = stash_store();
    let root = dir.path();
    let text = |word| {
        (0..LINES)
            .map(|line| format!("line {line} = {word} value\n"))
            .collect::<String>()
    };
    fs::write(root.join("0.txt"), text("old")).unwrap();
    git(root, &["add", "0.txt"]);
    git(root, &["commit", "-qm", "base", "--", "0.txt"]);
    fs::write(root.join("0.txt"), text("new")).unwrap();
    let (view, cx) = GitCometView::open_test_window(cx, store, events);
    cx.update(|_, app| {
        view.update(app, |view, cx| {
            view.set_diff_view_mode(DiffViewMode::Inline, cx)
        });
    });
    open_named_stash(&view, cx, StashSeed::All);
    click_debug_selector(cx, "stash_file_0");
    wait_for_stash_control(cx, "stash_patch_5");
    let renderer =
        cx.update(|window, app| view.read(app).diff_shortcut_target(window, app).unwrap());
    cx.update(|_, app| {
        renderer.update(app, |pane, cx| {
            assert!(pane.is_collapsed_diff_projection_active());
            let count = pane.file_diff_inline_word_highlights.len();
            assert!(
                count > 0 && count < LINES / 2,
                "highlighted {count} of {} lines",
                LINES * 2
            );
            // The file view interleaves old/new lines for a replacement.
            for ix in [LINES, LINES + 1] {
                assert!(pane.file_diff_inline_word_highlights.peek(&ix).is_none());
                let highlights = pane.file_diff_inline_word_ranges(ix);
                assert_eq!(highlights.len(), 1);
                assert_eq!(highlights[0], 12..15);
            }
            pane.set_diff_view_mode(DiffViewMode::Split, cx);
        });
    });
    refresh_and_draw(cx);
    cx.update(|_, app| {
        let pane = renderer.read(app);
        let rows = pane.file_diff_row_provider.as_ref().unwrap();
        let count = rows.materialized_row_count();
        assert!(
            count < LINES / 2,
            "built {count} rows for one split viewport"
        );
        // A scrollbar jump after the first frame skips the intervening pages.
        assert!(pane.file_diff_split_row(LINES - 1).is_some());
        assert!(
            rows.materialized_row_count() < LINES / 2,
            "jumping to the end built {} split rows",
            rows.materialized_row_count()
        );
    });
}

/// Exercise the same working-tree comparison through both hosts with stable
/// view caching, real wheel events and an explicit draw on every step.
#[gpui::test]
#[ignore = "scroll timing probe"]
fn stash_and_main_diff_scroll_timing(cx: &mut gpui::TestAppContext) {
    use crate::view::test_support::diff_renderer;
    use crate::view::{DiffContentMode, DiffViewMode};
    use gitcomet_core::domain::{DiffArea, DiffTarget};
    use gitcomet_state::msg::Msg;
    use std::time::Instant;

    let _cached = crate::view::enable_stable_cached_views_for_test();
    let (dir, store, events, repo_id) = stash_store();
    let root = dir.path();
    edit_every_tenth_line(root, "a.txt");
    let target = DiffTarget::working_tree("a.txt".into(), DiffArea::Unstaged);
    store.dispatch(Msg::SelectDiff {
        repo_id,
        target: target.clone(),
    });
    super::wait_until("working tree comparison", || {
        let state = store.snapshot();
        let data = &state.repos[0].diff_state;
        data.diff_target.as_ref() == Some(&target)
            && data.diff.ready().is_some()
            && matches!(data.diff_file.ready(), Some(Some(_)))
    });
    let (view, cx) = GitCometView::open_test_window(cx, store, events);
    cx.simulate_resize(gpui::size(px(1600.), px(1000.)));
    cx.update(|_, app| {
        view.update(app, |view, cx| {
            view.set_diff_content_mode(DiffContentMode::Collapsed, cx);
        });
    });
    let main = diff_renderer(cx, &view);
    for host in ["main", "stash"] {
        let renderer = if host == "main" {
            main.clone()
        } else {
            open_named_stash(&view, cx, StashSeed::All);
            click_debug_selector(cx, "stash_file_0");
            wait_for_stash_control(cx, "stash_patch_4");
            cx.update(|window, app| view.read(app).diff_shortcut_target(window, app).unwrap())
        };
        for mode in [DiffViewMode::Inline, DiffViewMode::Split] {
            cx.update(|_, app| {
                renderer.update(app, |pane, cx| pane.set_diff_view_mode(mode, cx));
            });
            cx.run_until_parked();
            refresh_and_draw(cx);
            let scroll = cx.update(|_, app| {
                let pane = renderer.read(app);
                assert!(pane.is_collapsed_diff_projection_active());
                assert_eq!(pane.diff_nav_entries().len(), 300);
                pane.diff_scroll.0.borrow().base_handle.clone()
            });
            let mut timings = Vec::new();
            let mut allocations = 0;
            let position = scroll.bounds().center();
            for frame in 0..65 {
                let before = scroll.offset().y;
                let start = Instant::now();
                let (_, allocs) = crate::perf_alloc::measure_allocations(|| {
                    cx.simulate_event(gpui::ScrollEvent {
                        position,
                        delta: gpui::ScrollDelta::Pixels(point(px(0.), px(-120.))),
                        modifiers: gpui::Modifiers::default(),
                        touch_phase: gpui::TouchPhase::Moved,
                        ..Default::default()
                    });
                    cx.run_until_parked();
                    crate::view::test_support::redraw(cx);
                });
                let ms = start.elapsed().as_secs_f64() * 1000.;
                assert!(scroll.offset().y < before, "{host} {mode:?} frame {frame}");
                if frame >= 5 {
                    timings.push(ms);
                    allocations += allocs.alloc_ops;
                }
            }
            timings.sort_by(f64::total_cmp);
            eprintln!(
                "diff scroll host={host} mode={mode:?} viewport={:?} p50={:.3}ms p95={:.3}ms allocations={}",
                scroll.bounds().size,
                timings[29],
                timings[56],
                allocations / 60
            );
        }
    }
}

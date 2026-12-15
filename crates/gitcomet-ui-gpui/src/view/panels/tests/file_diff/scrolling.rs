use super::*;

#[gpui::test]
fn split_file_diff_multiline_search_preserves_blank_side_rows(cx: &mut gpui::TestAppContext) {
    let (store, events) = AppStore::new_test(Arc::new(TestBackend));
    let (view, cx) = cx.add_window_view(|window, cx| {
        super::super::GitCometView::new(store, events, None, window, cx)
    });

    let repo_id = gitcomet_state::model::RepoId(9140);
    let path = PathBuf::from("src/split_search.rs");
    let target = push_regular_diff_content_mode_state(
        cx,
        &view,
        repo_id,
        "split_search_blank_side_rows",
        path,
        "\
diff --git a/src/split_search.rs b/src/split_search.rs
index 1111111..2222222 100644
--- a/src/split_search.rs
+++ b/src/split_search.rs
@@ -1,2 +1,3 @@
 foo
+inserted
 bar
"
        .to_string(),
        "foo\nbar\n".to_string(),
        "foo\ninserted\nbar\n".to_string(),
    );

    wait_for_main_pane_condition(
        cx,
        &view,
        "split search file diff fixture activates",
        |pane| {
            pane.is_file_diff_view_active()
                && pane.file_diff_cache_inflight.is_none()
                && pane.file_diff_cache_target == Some(target.clone())
                && pane.file_diff_split_row_len() == 3
        },
        |pane| {
            (
                pane.diff_content_mode,
                pane.is_file_diff_view_active(),
                pane.file_diff_cache_inflight,
                pane.file_diff_cache_target.clone(),
                pane.file_diff_split_row_len(),
            )
        },
    );

    cx.update(|_window, app| {
        let diff_renderer = view.read(app).diff_renderer.clone();
        diff_renderer.update(app, |pane, _cx| {
            pane.diff_view = DiffViewMode::Split;
            pane.diff_search_active = true;

            pane.diff_search_query = "foo\nbar".into();
            pane.diff_search_recompute_matches();
            assert!(
                pane.diff_search_matches.is_empty(),
                "split search must not collapse a visible blank left cell between foo and bar"
            );

            pane.diff_search_query = "foo\n\nbar".into();
            pane.diff_search_recompute_matches();
            assert_eq!(
                pane.diff_search_matches.len(),
                1,
                "split search should match the visible left stream including the blank row"
            );
            let match_row = pane.diff_search_matches[0];
            assert_eq!(
                pane.diff_text_line_for_region(match_row, DiffTextRegion::SplitLeft)
                    .as_ref(),
                "foo"
            );
        });
    });
}

#[gpui::test]
fn short_split_diff_has_region_confined_below_eof_surfaces(cx: &mut gpui::TestAppContext) {
    let (store, events) = AppStore::new_test(Arc::new(TestBackend));
    let (view, cx) = cx.add_window_view(|window, cx| {
        super::super::GitCometView::new(store, events, None, window, cx)
    });

    let repo_id = gitcomet_state::model::RepoId(9141);
    let path = PathBuf::from("src/split_below_eof.rs");
    let target = push_regular_diff_content_mode_state(
        cx,
        &view,
        repo_id,
        "split_below_eof_surfaces",
        path,
        "\
diff --git a/src/split_below_eof.rs b/src/split_below_eof.rs
index 1111111..2222222 100644
--- a/src/split_below_eof.rs
+++ b/src/split_below_eof.rs
@@ -1,2 +1,2 @@
-old
+new
 tail
"
        .to_string(),
        "old\ntail\n".to_string(),
        "new\ntail\n".to_string(),
    );

    wait_for_main_pane_condition(
        cx,
        &view,
        "short split diff fixture activates",
        |pane| {
            pane.is_file_diff_view_active()
                && pane.file_diff_cache_inflight.is_none()
                && pane.file_diff_cache_target == Some(target.clone())
        },
        |pane| {
            (
                pane.is_file_diff_view_active(),
                pane.file_diff_cache_inflight,
                pane.file_diff_cache_target.clone(),
            )
        },
    );
    cx.update(|_window, app| {
        let pane = view.read(app).diff_renderer.clone();
        pane.update(app, |pane, cx| {
            pane.diff_view = DiffViewMode::Split;
            cx.notify();
        });
    });
    draw_and_drain_test_window(cx);

    let left = cx
        .debug_bounds("diff_text_empty_space_SplitLeft")
        .expect("short split diff left below-EOF surface");
    let right = cx
        .debug_bounds("diff_text_empty_space_SplitRight")
        .expect("short split diff right below-EOF surface");
    assert!(left.right() <= right.left());
    let left_row = wait_for_diff_text_click_position_for_offset_range(
        cx,
        &view,
        0,
        DiffTextRegion::SplitLeft,
        0..3,
        "split left row drag target",
    );

    cx.simulate_mouse_down(right.center(), MouseButton::Left, Modifiers::default());
    cx.simulate_mouse_move(left_row, Some(MouseButton::Left), Modifiers::default());
    cx.simulate_mouse_up(left_row, MouseButton::Left, Modifiers::default());
    cx.update(|_window, app| {
        let pane = view.read(app).diff_renderer.read(app);
        assert_eq!(
            pane.diff_text_anchor.map(|pos| pos.region),
            Some(DiffTextRegion::SplitRight)
        );
        assert_eq!(
            pane.diff_text_head.map(|pos| pos.region),
            Some(DiffTextRegion::SplitRight),
            "dragging into the other column must stay in the initiating region"
        );
    });
}

#[gpui::test]
fn diff_search_f3_continues_from_previous_location_after_patch_refresh(
    cx: &mut gpui::TestAppContext,
) {
    let (store, events) = AppStore::new_test(Arc::new(TestBackend));
    let (view, cx) = cx.add_window_view(|window, cx| {
        super::super::GitCometView::new(store, events, None, window, cx)
    });

    let repo_id = gitcomet_state::model::RepoId(9138);
    let workdir = std::env::temp_dir().join(format!(
        "gitcomet_ui_test_{}_search_refresh_position",
        std::process::id()
    ));
    let _ = std::fs::create_dir_all(&workdir);
    let path = std::path::PathBuf::from("src/search_refresh.rs");
    let target = gitcomet_core::domain::DiffTarget::working_tree(
        path.clone(),
        gitcomet_core::domain::DiffArea::Unstaged,
    );

    let push_patch = |cx: &mut gpui::VisualTestContext, diff_rev: u64, unified: &str| {
        let diff = gitcomet_core::domain::Diff::from_unified(target.clone(), unified);
        cx.update(|_window, app| {
            view.update(app, |this, cx| {
                let mut repo = opening_repo_state(repo_id, &workdir);
                set_test_file_status(
                    &mut repo,
                    path.clone(),
                    gitcomet_core::domain::FileStatusKind::Modified,
                    gitcomet_core::domain::DiffArea::Unstaged,
                );
                repo.diff_state.diff_target = Some(target.clone());
                repo.diff_state.diff_state_rev = diff_rev;
                repo.diff_state.diff_rev = diff_rev;
                repo.diff_state.diff = gitcomet_state::model::Loadable::Ready(Arc::new(diff));
                push_test_state(this, app_state_with_repo(repo, repo_id), cx);
            });
        });
    };

    let initial_unified = "\
diff --git a/src/search_refresh.rs b/src/search_refresh.rs
index 1111111..2222222 100644
--- a/src/search_refresh.rs
+++ b/src/search_refresh.rs
@@ -1,9 +1,9 @@
 context 0
-old first
+needle first
 context 1
-old second
+needle second
 context 2
-old current
+needle current
 context 3
-old next
+needle next
 context 4
";
    push_patch(cx, 1, initial_unified);
    wait_for_main_pane_condition(
        cx,
        &view,
        "initial patch diff for search refresh regression",
        |pane| pane.diff_cache_rev == 1 && pane.patch_diff_row_len() > 0,
        |pane| (pane.diff_cache_rev, pane.patch_diff_row_len()),
    );

    let previous_visible_ix = cx.update(|_window, app| {
        let diff_renderer = view.read(app).diff_renderer.clone();
        diff_renderer.update(app, |pane, _cx| {
            pane.diff_view = DiffViewMode::Inline;
            pane.diff_search_active = true;
            pane.diff_search_query = "needle".into();
            pane.diff_search_recompute_matches();
            assert_eq!(
                pane.diff_search_matches.len(),
                4,
                "initial fixture should expose four search matches"
            );
            pane.diff_search_match_ix = Some(2);
            pane.diff_search_matches[2]
        })
    });

    let refreshed_unified = "\
diff --git a/src/search_refresh.rs b/src/search_refresh.rs
index 1111111..3333333 100644
--- a/src/search_refresh.rs
+++ b/src/search_refresh.rs
@@ -1,8 +1,8 @@
 context 0
-old first
+needle first
 context 1
-old second
+needle second
 context 2
 context 3
-old next
+needle next
 context 4
";
    push_patch(cx, 2, refreshed_unified);
    cx.update(|_window, app| {
        let diff_renderer = view.read(app).diff_renderer.clone();
        diff_renderer.update(app, |pane, _cx| {
            pane.ensure_diff_visible_indices();
        });
    });
    wait_for_main_pane_condition(
        cx,
        &view,
        "refreshed patch diff preserves search cursor before F3",
        |pane| pane.diff_cache_rev == 2 && pane.diff_search_matches.len() == 3,
        |pane| {
            (
                pane.diff_cache_rev,
                pane.diff_visible_len(),
                pane.diff_search_matches.clone(),
                pane.diff_search_match_ix,
            )
        },
    );

    focus_diff_panel(cx, &view);
    cx.simulate_keystrokes("f3");
    draw_and_drain_test_window(cx);

    cx.update(|_window, app| {
        let pane = view.read(app).diff_renderer.read(app);
        let match_ix = pane
            .diff_search_match_ix
            .expect("F3 should leave an active search match");
        let active_visible_ix = pane.diff_search_matches[match_ix];
        let active_text = pane
            .diff_text_line_for_region(active_visible_ix, DiffTextRegion::Inline)
            .to_string();

        assert!(
            active_visible_ix > previous_visible_ix,
            "F3 should continue after the pre-refresh match row, got previous={previous_visible_ix}, active={active_visible_ix}, matches={:?}",
            pane.diff_search_matches
        );
        assert!(
            active_text.contains("needle next"),
            "F3 should land on the next later remaining match, got {active_text:?}"
        );
    });
}

#[gpui::test]
fn diff_search_refresh_scrolls_to_first_match_after_previous_zero_match_query(
    cx: &mut gpui::TestAppContext,
) {
    fn unified_with_replacement(replacement: &str) -> String {
        let mut unified = "\
diff --git a/src/search_refresh_scroll.rs b/src/search_refresh_scroll.rs
index 1111111..2222222 100644
--- a/src/search_refresh_scroll.rs
+++ b/src/search_refresh_scroll.rs
@@ -1,72 +1,72 @@
"
        .to_string();

        for ix in 0..72 {
            if ix == 60 {
                unified.push_str("-old focus line\n");
                unified.push('+');
                unified.push_str(replacement);
                unified.push('\n');
            } else {
                unified.push_str(&format!(" context {ix}\n"));
            }
        }

        unified
    }

    let (store, events) = AppStore::new_test(Arc::new(TestBackend));
    let (view, cx) = cx.add_window_view(|window, cx| {
        super::super::GitCometView::new(store, events, None, window, cx)
    });
    let repo_id = gitcomet_state::model::RepoId(9139);

    cx.simulate_resize(gpui::size(px(900.0), px(420.0)));
    push_file_patch_diff_state_with_rev(
        cx,
        &view,
        repo_id,
        "search_refresh_zero_previous_match",
        unified_with_replacement("fresh focus line"),
        1,
    );
    wait_for_main_pane_condition(
        cx,
        &view,
        "initial no-match file diff for search refresh regression",
        |pane| pane.file_diff_cache_rev == 1 && pane.diff_visible_len() > 0,
        |pane| (pane.file_diff_cache_rev, pane.diff_visible_len()),
    );

    cx.update(|_window, app| {
        let diff_renderer = view.read(app).diff_renderer.clone();
        diff_renderer.update(app, |pane, cx| {
            pane.diff_view = DiffViewMode::Inline;
            pane.diff_search_active = true;
            pane.diff_search_input.update(cx, |input, cx| {
                input.set_text("needle", cx);
            });
        });
    });
    wait_for_main_pane_condition(
        cx,
        &view,
        "the initial search finishes without matches",
        |pane| {
            pane.diff_search_query.as_ref() == "needle"
                && pane.diff_search_document.is_some()
                && !pane.diff_search_result_pending()
        },
        |pane| {
            (
                pane.diff_search_query.clone(),
                pane.diff_search_result_pending(),
            )
        },
    );
    cx.update(|_window, app| {
        let pane = view.read(app).diff_renderer.read(app);
        assert!(pane.diff_search_matches.is_empty());
        assert_eq!(pane.diff_search_match_ix, None);
    });

    push_file_patch_diff_state_with_rev(
        cx,
        &view,
        repo_id,
        "search_refresh_zero_previous_match",
        unified_with_replacement("needle focus line"),
        2,
    );
    wait_for_main_pane_condition(
        cx,
        &view,
        "refreshed file diff scrolls to first new search match",
        |pane| {
            let first_match = pane.diff_search_matches.first().copied();
            pane.file_diff_cache_rev == 2
                && pane.diff_search_matches.len() == 1
                && pane.diff_search_match_ix == Some(0)
                && pane.diff_selection_anchor == first_match
                && pane.diff_selection_range == first_match.map(|ix| (ix, ix))
                && pane.diff_scroll.0.borrow().base_handle.max_offset().y > px(0.0)
                && pane.diff_scroll.0.borrow().base_handle.offset().y < px(-1.0)
        },
        |pane| {
            (
                pane.file_diff_cache_rev,
                pane.diff_visible_len(),
                pane.diff_search_active,
                pane.diff_search_query.clone(),
                pane.diff_view,
                pane.diff_search_matches.clone(),
                pane.diff_search_match_ix,
                pane.diff_selection_anchor,
                pane.diff_selection_range,
                pane.diff_scroll.0.borrow().base_handle.offset(),
                pane.diff_scroll.0.borrow().base_handle.max_offset(),
            )
        },
    );
}

pub(super) fn push_file_patch_diff_state_with_rev(
    cx: &mut gpui::VisualTestContext,
    view: &gpui::Entity<super::super::GitCometView>,
    repo_id: gitcomet_state::model::RepoId,
    fixture_name: &str,
    unified: String,
    diff_rev: u64,
) -> gitcomet_core::domain::DiffTarget {
    cx.update(|_window, app| {
        view.update(app, |this, cx| {
            this.set_diff_view_mode(DiffViewMode::Inline, cx);
            this.set_diff_word_wrap(false, cx);
        });
    });
    let path = PathBuf::from(
        unified
            .lines()
            .find_map(|line| line.strip_prefix("+++ b/"))
            .expect("the fixture must contain a single file patch"),
    );
    let target = gitcomet_core::domain::DiffTarget::commit(
        gitcomet_core::domain::CommitId("deadbeef".into()),
        path.clone(),
    );
    let diff = gitcomet_core::domain::Diff::from_unified(target, &unified);
    let mut old_text = String::new();
    let mut new_text = String::new();
    // These fixtures include the complete file, so the patch also provides
    // the file contents needed by the full per-file diff view.
    for line in &diff.lines {
        use gitcomet_core::domain::DiffLineKind;
        match line.kind {
            DiffLineKind::Context | DiffLineKind::Remove => {
                old_text.push_str(&line.text[1..]);
                old_text.push('\n');
            }
            _ => {}
        }
        match line.kind {
            DiffLineKind::Context | DiffLineKind::Add => {
                new_text.push_str(&line.text[1..]);
                new_text.push('\n');
            }
            _ => {}
        }
    }

    let target = push_regular_diff_content_mode_state_with_rev(
        cx,
        view,
        repo_id,
        fixture_name,
        path,
        diff_rev,
        unified,
        old_text,
        new_text,
    );
    set_diff_content_mode_for_test(cx, view, DiffContentMode::Full);
    wait_for_main_pane_condition(
        cx,
        view,
        "file diff fixture ready",
        |pane| {
            pane.is_file_diff_view_active()
                && pane.file_diff_cache_rev == diff_rev
                && pane.file_diff_cache_inflight.is_none()
        },
        |pane| (pane.is_file_diff_view_active(), pane.file_diff_cache_rev),
    );

    target
}

fn activate_full_file_diff_horizontal_scroll_fixture(
    cx: &mut gpui::VisualTestContext,
    view: &gpui::Entity<super::super::GitCometView>,
    repo_id: gitcomet_state::model::RepoId,
    fixture_name: &str,
    diff_view: DiffViewMode,
) {
    let (unified, old_text, new_text) = if diff_view == DiffViewMode::Inline {
        build_full_file_inline_horizontal_scroll_fixture_texts()
    } else {
        build_collapsed_diff_horizontal_scroll_fixture_texts()
    };
    let target = push_regular_diff_content_mode_state(
        cx,
        view,
        repo_id,
        fixture_name,
        PathBuf::from("src/lib.rs"),
        unified,
        old_text,
        new_text,
    );

    set_diff_content_mode_for_test(cx, view, DiffContentMode::Full);
    cx.update(|_window, app| {
        let diff_renderer = view.read(app).diff_renderer.clone();
        diff_renderer.update(app, |pane, cx| {
            pane.diff_view = diff_view;
            cx.notify();
        });
    });
    draw_and_drain_test_window(cx);

    wait_for_main_pane_condition(
        cx,
        view,
        "full file diff horizontal overflow becomes available",
        |pane| {
            pane.is_file_diff_view_active()
                && pane.file_diff_cache_target == Some(target.clone())
                && match diff_view {
                    DiffViewMode::Inline => {
                        pane.diff_scroll.0.borrow().base_handle.max_offset().x > px(0.0)
                    }
                    DiffViewMode::Split => {
                        pane.diff_scroll.0.borrow().base_handle.max_offset().x > px(0.0)
                            && pane
                                .diff_split_right_scroll
                                .0
                                .borrow()
                                .base_handle
                                .max_offset()
                                .x
                                > px(0.0)
                    }
                }
        },
        |pane| {
            format!(
                "file_diff_active={} target={:?} left_offset={:?} left_max={:?} right_offset={:?} right_max={:?}",
                pane.is_file_diff_view_active(),
                pane.file_diff_cache_target,
                pane.diff_scroll.0.borrow().base_handle.offset(),
                pane.diff_scroll.0.borrow().base_handle.max_offset(),
                pane.diff_split_right_scroll.0.borrow().base_handle.offset(),
                pane.diff_split_right_scroll
                    .0
                    .borrow()
                    .base_handle
                    .max_offset(),
            )
        },
    );
}

#[allow(clippy::too_many_arguments)]
fn push_working_tree_full_file_horizontal_scroll_fixture_state(
    cx: &mut gpui::VisualTestContext,
    view: &gpui::Entity<super::super::GitCometView>,
    repo_id: gitcomet_state::model::RepoId,
    fixture_name: &str,
    area: gitcomet_core::domain::DiffArea,
    diff_view: DiffViewMode,
    diff_rev: u64,
    diff_file_rev: u64,
    patch_ready: bool,
    file_ready: bool,
) -> gitcomet_core::domain::DiffTarget {
    let (unified, old_text, new_text) = if diff_view == DiffViewMode::Inline {
        build_full_file_inline_horizontal_scroll_fixture_texts()
    } else {
        build_collapsed_diff_horizontal_scroll_fixture_texts()
    };
    let workdir = std::env::temp_dir().join(format!(
        "gitcomet_ui_test_{}_{}_unstaged_full_file_hscroll_root",
        std::process::id(),
        fixture_name
    ));
    let _ = std::fs::create_dir_all(&workdir);
    let path = PathBuf::from("src/lib.rs");
    let target = gitcomet_core::domain::DiffTarget::working_tree(path.clone(), area);
    let diff = gitcomet_core::domain::Diff::from_unified(target.clone(), &unified);
    let file_diff =
        gitcomet_core::domain::FileDiffText::new(path.clone(), Some(old_text), Some(new_text));

    cx.update(|_window, app| {
        view.update(app, |this, cx| {
            let mut repo = opening_repo_state(repo_id, &workdir);
            set_test_file_status(
                &mut repo,
                path.clone(),
                gitcomet_core::domain::FileStatusKind::Modified,
                area,
            );
            repo.diff_state.diff_target = Some(target.clone());
            repo.diff_state.diff_state_rev = diff_rev;
            repo.diff_state.diff_rev = diff_rev;
            repo.diff_state.diff = if patch_ready {
                gitcomet_state::model::Loadable::Ready(Arc::new(diff))
            } else {
                gitcomet_state::model::Loadable::Loading
            };
            repo.diff_state.diff_file_rev = diff_file_rev;
            repo.diff_state.diff_file = if file_ready {
                gitcomet_state::model::Loadable::Ready(Some(Arc::new(file_diff)))
            } else {
                gitcomet_state::model::Loadable::Loading
            };
            push_test_state(this, app_state_with_repo(repo, repo_id), cx);
        });
    });

    target
}

fn assert_diff_unmeasured_render_does_not_force_horizontal_scroll_restore(
    cx: &mut gpui::VisualTestContext,
    view: &gpui::Entity<super::super::GitCometView>,
    diff_view: DiffViewMode,
) {
    if diff_view == DiffViewMode::Split {
        set_diff_scroll_sync_for_test(cx, view, DiffScrollSync::None);
    }

    cx.update(|_window, app| {
        let diff_renderer = view.read(app).diff_renderer.clone();
        diff_renderer.update(app, |pane, _cx| {
            let left_handle = pane.diff_scroll.0.borrow().base_handle.clone();
            let left_offset = left_handle.offset();
            let left_max = left_handle.max_offset();
            left_handle.set_offset(point(-left_max.x.min(px(540.0)), left_offset.y));

            if diff_view == DiffViewMode::Split {
                let right_handle = pane.diff_split_right_scroll.0.borrow().base_handle.clone();
                let right_offset = right_handle.offset();
                let right_max = right_handle.max_offset();
                right_handle.set_offset(point(-right_max.x.min(px(920.0)), right_offset.y));
            }
        });
    });
    draw_and_drain_test_window(cx);

    let (left_before_x, right_before_x) = cx.update(|_window, app| {
        let pane = view.read(app).diff_renderer.read(app);
        let left_x: f32 = pane.diff_scroll.0.borrow().base_handle.offset().x.into();
        let right_x: f32 = pane
            .diff_split_right_scroll
            .0
            .borrow()
            .base_handle
            .offset()
            .x
            .into();
        (left_x, right_x)
    });
    assert!(
        left_before_x < 0.0,
        "test setup should scroll the left/inline diff horizontally, got {left_before_x}"
    );
    if diff_view == DiffViewMode::Split {
        assert!(
            right_before_x < 0.0,
            "test setup should scroll the split-right diff horizontally, got {right_before_x}"
        );
    }

    cx.update(|_window, app| {
        let diff_renderer = view.read(app).diff_renderer.clone();
        diff_renderer.update(app, |pane, cx| {
            pane.invalidate_font_metrics(cx);
            for handle in [&pane.diff_scroll, &pane.diff_split_right_scroll] {
                let mut state = handle.0.borrow_mut();
                state.last_item_size = None;
                let base_handle = state.base_handle.clone();
                drop(state);
                let offset = base_handle.offset();
                base_handle.set_offset(point(px(0.0), offset.y));
            }
        });
    });
    draw_and_drain_test_window(cx);

    let (left_after_x, right_after_x) = cx.update(|_window, app| {
        let pane = view.read(app).diff_renderer.read(app);
        let left_x: f32 = pane.diff_scroll.0.borrow().base_handle.offset().x.into();
        let right_x: f32 = pane
            .diff_split_right_scroll
            .0
            .borrow()
            .base_handle
            .offset()
            .x
            .into();
        (left_x, right_x)
    });

    assert!(
        left_after_x.abs() < 0.01,
        "unmeasured render should not force saved left/inline horizontal scroll back after the handle moves to zero (before={left_before_x}, after={left_after_x})"
    );
    if diff_view == DiffViewMode::Split {
        assert!(
            right_after_x.abs() < 0.01,
            "unmeasured render should not force saved split-right horizontal scroll back after the handle moves to zero (before={right_before_x}, after={right_after_x})"
        );
    }
}

fn assert_diff_unmeasured_render_keeps_horizontal_scroll_without_zero_frame(
    cx: &mut gpui::VisualTestContext,
    view: &gpui::Entity<super::super::GitCometView>,
    diff_view: DiffViewMode,
) {
    if diff_view == DiffViewMode::Split {
        set_diff_scroll_sync_for_test(cx, view, DiffScrollSync::None);
    }

    cx.update(|_window, app| {
        let diff_renderer = view.read(app).diff_renderer.clone();
        diff_renderer.update(app, |pane, _cx| {
            let left_handle = pane.diff_scroll.0.borrow().base_handle.clone();
            let left_offset = left_handle.offset();
            let left_max = left_handle.max_offset();
            left_handle.set_offset(point(-left_max.x.min(px(540.0)), left_offset.y));

            if diff_view == DiffViewMode::Split {
                let right_handle = pane.diff_split_right_scroll.0.borrow().base_handle.clone();
                let right_offset = right_handle.offset();
                let right_max = right_handle.max_offset();
                right_handle.set_offset(point(-right_max.x.min(px(920.0)), right_offset.y));
            }
        });
    });
    draw_and_drain_test_window(cx);

    let (left_before_x, right_before_x) = cx.update(|_window, app| {
        let pane = view.read(app).diff_renderer.read(app);
        let left_x: f32 = pane.diff_scroll.0.borrow().base_handle.offset().x.into();
        let right_x: f32 = pane
            .diff_split_right_scroll
            .0
            .borrow()
            .base_handle
            .offset()
            .x
            .into();
        (left_x, right_x)
    });
    assert!(
        left_before_x < 0.0,
        "test setup should scroll the left/inline diff horizontally, got {left_before_x}"
    );
    if diff_view == DiffViewMode::Split {
        assert!(
            right_before_x < 0.0,
            "test setup should scroll the split-right diff horizontally, got {right_before_x}"
        );
    }

    cx.update(|_window, app| {
        let diff_renderer = view.read(app).diff_renderer.clone();
        diff_renderer.update(app, |pane, cx| {
            for handle in [&pane.diff_scroll, &pane.diff_split_right_scroll] {
                handle.0.borrow_mut().last_item_size = None;
            }
            cx.notify();
        });
    });
    draw_and_drain_test_window(cx);

    let (left_after_x, right_after_x) = cx.update(|_window, app| {
        let pane = view.read(app).diff_renderer.read(app);
        let left_x: f32 = pane.diff_scroll.0.borrow().base_handle.offset().x.into();
        let right_x: f32 = pane
            .diff_split_right_scroll
            .0
            .borrow()
            .base_handle
            .offset()
            .x
            .into();
        (left_x, right_x)
    });

    assert!(
        (left_after_x - left_before_x).abs() < 0.01,
        "first unmeasured render should not zero left/inline horizontal scroll (before={left_before_x}, after={left_after_x})"
    );
    if diff_view == DiffViewMode::Split {
        assert!(
            (right_after_x - right_before_x).abs() < 0.01,
            "first unmeasured render should not zero split-right horizontal scroll (before={right_before_x}, after={right_after_x})"
        );
    }
}

fn assert_diff_horizontal_scroll_to_start_persists(
    cx: &mut gpui::VisualTestContext,
    view: &gpui::Entity<super::super::GitCometView>,
    diff_view: DiffViewMode,
) {
    if diff_view == DiffViewMode::Split {
        set_diff_scroll_sync_for_test(cx, view, DiffScrollSync::None);
    }

    cx.update(|_window, app| {
        let diff_renderer = view.read(app).diff_renderer.clone();
        diff_renderer.update(app, |pane, _cx| {
            let left_handle = pane.diff_scroll.0.borrow().base_handle.clone();
            let left_offset = left_handle.offset();
            let left_max = left_handle.max_offset();
            left_handle.set_offset(point(-left_max.x.min(px(540.0)), left_offset.y));

            if diff_view == DiffViewMode::Split {
                let right_handle = pane.diff_split_right_scroll.0.borrow().base_handle.clone();
                let right_offset = right_handle.offset();
                let right_max = right_handle.max_offset();
                right_handle.set_offset(point(-right_max.x.min(px(920.0)), right_offset.y));
            }
        });
    });
    draw_and_drain_test_window(cx);

    let (left_scrolled_x, right_scrolled_x) = cx.update(|_window, app| {
        let pane = view.read(app).diff_renderer.read(app);
        let left_x: f32 = pane.diff_scroll.0.borrow().base_handle.offset().x.into();
        let right_x: f32 = pane
            .diff_split_right_scroll
            .0
            .borrow()
            .base_handle
            .offset()
            .x
            .into();
        (left_x, right_x)
    });
    assert!(
        left_scrolled_x < 0.0,
        "test setup should scroll the left/inline diff horizontally, got {left_scrolled_x}"
    );
    if diff_view == DiffViewMode::Split {
        assert!(
            right_scrolled_x < 0.0,
            "test setup should scroll the split-right diff horizontally, got {right_scrolled_x}"
        );
    }

    cx.update(|_window, app| {
        let diff_renderer = view.read(app).diff_renderer.clone();
        diff_renderer.update(app, |pane, _cx| {
            for handle in [&pane.diff_scroll, &pane.diff_split_right_scroll] {
                let base_handle = handle.0.borrow().base_handle.clone();
                let offset = base_handle.offset();
                base_handle.set_offset(point(px(0.0), offset.y));
            }
        });
    });
    draw_and_drain_test_window(cx);
    cx.update(|_window, app| {
        let diff_renderer = view.read(app).diff_renderer.clone();
        diff_renderer.update(app, |_pane, cx| cx.notify());
    });
    draw_and_drain_test_window(cx);

    let (left_after_x, right_after_x) = cx.update(|_window, app| {
        let pane = view.read(app).diff_renderer.read(app);
        let left_x: f32 = pane.diff_scroll.0.borrow().base_handle.offset().x.into();
        let right_x: f32 = pane
            .diff_split_right_scroll
            .0
            .borrow()
            .base_handle
            .offset()
            .x
            .into();
        (left_x, right_x)
    });

    assert!(
        left_after_x.abs() < 0.01,
        "left/inline horizontal scroll should stay at start, got {left_after_x}"
    );
    if diff_view == DiffViewMode::Split {
        assert!(
            right_after_x.abs() < 0.01,
            "split-right horizontal scroll should stay at start, got {right_after_x}"
        );
    }
}

fn assert_diff_horizontal_scroll_range_stable_across_unmeasured_render(
    cx: &mut gpui::VisualTestContext,
    view: &gpui::Entity<super::super::GitCometView>,
    diff_view: DiffViewMode,
) {
    if diff_view == DiffViewMode::Split {
        set_diff_scroll_sync_for_test(cx, view, DiffScrollSync::None);
    }

    let (left_before_max, right_before_max) = cx.update(|_window, app| {
        let pane = view.read(app).diff_renderer.read(app);
        let left_max: f32 = pane
            .diff_scroll
            .0
            .borrow()
            .base_handle
            .max_offset()
            .x
            .into();
        let right_max: f32 = pane
            .diff_split_right_scroll
            .0
            .borrow()
            .base_handle
            .max_offset()
            .x
            .into();
        (left_max, right_max)
    });
    assert!(
        left_before_max > 0.0,
        "test setup should expose left/inline horizontal range, got {left_before_max}"
    );
    if diff_view == DiffViewMode::Split {
        assert!(
            right_before_max > 0.0,
            "test setup should expose split-right horizontal range, got {right_before_max}"
        );
    }

    cx.update(|_window, app| {
        let diff_renderer = view.read(app).diff_renderer.clone();
        diff_renderer.update(app, |pane, cx| {
            for handle in [&pane.diff_scroll, &pane.diff_split_right_scroll] {
                handle.0.borrow_mut().last_item_size = None;
            }
            cx.notify();
        });
    });
    draw_and_drain_test_window(cx);

    let (left_after_max, right_after_max) = cx.update(|_window, app| {
        let pane = view.read(app).diff_renderer.read(app);
        let left_max: f32 = pane
            .diff_scroll
            .0
            .borrow()
            .base_handle
            .max_offset()
            .x
            .into();
        let right_max: f32 = pane
            .diff_split_right_scroll
            .0
            .borrow()
            .base_handle
            .max_offset()
            .x
            .into();
        (left_max, right_max)
    });

    assert!(
        (left_after_max - left_before_max).abs() < 1.0,
        "left/inline horizontal range should not flicker across unmeasured render (before={left_before_max}, after={left_after_max})"
    );
    if diff_view == DiffViewMode::Split {
        assert!(
            (right_after_max - right_before_max).abs() < 1.0,
            "split-right horizontal range should not flicker across unmeasured render (before={right_before_max}, after={right_after_max})"
        );
    }
}

#[derive(Clone, Copy, Debug)]
struct DiffHorizontalScrollbarGeometry {
    label: &'static str,
    scrollbar_bounds: gpui::Bounds<Pixels>,
    viewport_bounds: gpui::Bounds<Pixels>,
    offset_x: f32,
}

fn pixel_delta(a: Pixels, b: Pixels) -> f32 {
    let delta: f32 = (a - b).into();
    delta.abs()
}

fn capture_diff_horizontal_scrollbar_geometry(
    cx: &mut gpui::VisualTestContext,
    view: &gpui::Entity<super::super::GitCometView>,
    diff_view: DiffViewMode,
) -> Vec<DiffHorizontalScrollbarGeometry> {
    match diff_view {
        DiffViewMode::Inline => {
            let scrollbar_bounds = debug_selector_bounds(cx, "diff_hscrollbar");
            let (viewport_bounds, offset_x) = cx.update(|_window, app| {
                let pane = view.read(app).diff_renderer.read(app);
                let state = pane.diff_scroll.0.borrow();
                let offset_x: f32 = state.base_handle.offset().x.into();
                (state.base_handle.bounds(), offset_x)
            });
            vec![DiffHorizontalScrollbarGeometry {
                label: "inline",
                scrollbar_bounds,
                viewport_bounds,
                offset_x,
            }]
        }
        DiffViewMode::Split => {
            let left_scrollbar_bounds = debug_selector_bounds(cx, "diff_split_left_hscrollbar");
            let right_scrollbar_bounds = debug_selector_bounds(cx, "diff_split_right_hscrollbar");
            let ((left_viewport_bounds, left_offset_x), (right_viewport_bounds, right_offset_x)) =
                cx.update(|_window, app| {
                    let pane = view.read(app).diff_renderer.read(app);
                    let left_state = pane.diff_scroll.0.borrow();
                    let left_offset_x: f32 = left_state.base_handle.offset().x.into();
                    let left = (left_state.base_handle.bounds(), left_offset_x);
                    drop(left_state);
                    let right_state = pane.diff_split_right_scroll.0.borrow();
                    let right_offset_x: f32 = right_state.base_handle.offset().x.into();
                    let right = (right_state.base_handle.bounds(), right_offset_x);
                    (left, right)
                });
            vec![
                DiffHorizontalScrollbarGeometry {
                    label: "split left",
                    scrollbar_bounds: left_scrollbar_bounds,
                    viewport_bounds: left_viewport_bounds,
                    offset_x: left_offset_x,
                },
                DiffHorizontalScrollbarGeometry {
                    label: "split right",
                    scrollbar_bounds: right_scrollbar_bounds,
                    viewport_bounds: right_viewport_bounds,
                    offset_x: right_offset_x,
                },
            ]
        }
    }
}

fn assert_scrollbar_geometry_matches_viewport(geometry: &[DiffHorizontalScrollbarGeometry]) {
    for sample in geometry {
        assert!(
            pixel_delta(
                sample.scrollbar_bounds.size.width,
                sample.viewport_bounds.size.width
            ) < 1.0,
            "{} horizontal scrollbar width should match viewport width (scrollbar={:?}, viewport={:?})",
            sample.label,
            sample.scrollbar_bounds,
            sample.viewport_bounds
        );
        assert!(
            pixel_delta(
                sample.scrollbar_bounds.left(),
                sample.viewport_bounds.left()
            ) < 1.0,
            "{} horizontal scrollbar left edge should match viewport left edge (scrollbar={:?}, viewport={:?})",
            sample.label,
            sample.scrollbar_bounds,
            sample.viewport_bounds
        );
        assert!(
            pixel_delta(
                sample.scrollbar_bounds.right(),
                sample.viewport_bounds.right()
            ) < 1.0,
            "{} horizontal scrollbar right edge should match viewport right edge (scrollbar={:?}, viewport={:?})",
            sample.label,
            sample.scrollbar_bounds,
            sample.viewport_bounds
        );
    }
}

fn assert_scrollbar_geometry_stays_stable(
    before: &[DiffHorizontalScrollbarGeometry],
    after: &[DiffHorizontalScrollbarGeometry],
) {
    assert_eq!(
        before.len(),
        after.len(),
        "geometry capture should keep the same number of scrollbars"
    );
    for (before, after) in before.iter().zip(after.iter()) {
        assert_eq!(before.label, after.label);
        assert!(
            pixel_delta(
                before.scrollbar_bounds.left(),
                after.scrollbar_bounds.left()
            ) < 1.0,
            "{} horizontal scrollbar left edge should not move across unmeasured render (before={:?}, after={:?})",
            before.label,
            before.scrollbar_bounds,
            after.scrollbar_bounds
        );
        assert!(
            pixel_delta(
                before.scrollbar_bounds.right(),
                after.scrollbar_bounds.right()
            ) < 1.0,
            "{} horizontal scrollbar right edge should not move across unmeasured render (before={:?}, after={:?})",
            before.label,
            before.scrollbar_bounds,
            after.scrollbar_bounds
        );
        assert!(
            pixel_delta(
                before.scrollbar_bounds.size.width,
                after.scrollbar_bounds.size.width
            ) < 1.0,
            "{} horizontal scrollbar width should not change across unmeasured render (before={:?}, after={:?})",
            before.label,
            before.scrollbar_bounds,
            after.scrollbar_bounds
        );
        assert!(
            (after.offset_x - before.offset_x).abs() < 0.01,
            "{} horizontal offset should not change across unmeasured render (before={}, after={})",
            before.label,
            before.offset_x,
            after.offset_x
        );
    }
}

fn assert_scrollbar_bounds_stay_stable(
    before: &[DiffHorizontalScrollbarGeometry],
    after: &[DiffHorizontalScrollbarGeometry],
) {
    assert_eq!(
        before.len(),
        after.len(),
        "geometry capture should keep the same number of scrollbars"
    );
    for (before, after) in before.iter().zip(after.iter()) {
        assert_eq!(before.label, after.label);
        assert!(
            pixel_delta(
                before.scrollbar_bounds.left(),
                after.scrollbar_bounds.left()
            ) < 1.0,
            "{} horizontal scrollbar left edge should not move (before={:?}, after={:?})",
            before.label,
            before.scrollbar_bounds,
            after.scrollbar_bounds
        );
        assert!(
            pixel_delta(
                before.scrollbar_bounds.right(),
                after.scrollbar_bounds.right()
            ) < 1.0,
            "{} horizontal scrollbar right edge should not move (before={:?}, after={:?})",
            before.label,
            before.scrollbar_bounds,
            after.scrollbar_bounds
        );
        assert!(
            pixel_delta(
                before.scrollbar_bounds.size.width,
                after.scrollbar_bounds.size.width
            ) < 1.0,
            "{} horizontal scrollbar width should not change (before={:?}, after={:?})",
            before.label,
            before.scrollbar_bounds,
            after.scrollbar_bounds
        );
    }
}

fn assert_diff_horizontal_scrollbar_bounds_stable_across_unmeasured_render(
    cx: &mut gpui::VisualTestContext,
    view: &gpui::Entity<super::super::GitCometView>,
    diff_view: DiffViewMode,
    sync_mode: DiffScrollSync,
) {
    if diff_view == DiffViewMode::Split {
        set_diff_scroll_sync_for_test(cx, view, sync_mode);
    }

    cx.simulate_resize(gpui::size(px(900.0), px(420.0)));
    draw_and_drain_test_window(cx);

    wait_for_main_pane_condition(
        cx,
        view,
        "diff horizontal overflow is available before geometry capture",
        |pane| {
            let left_max = pane.diff_scroll.0.borrow().base_handle.max_offset();
            let left_overflows = left_max.x > px(0.0);
            if diff_view == DiffViewMode::Inline {
                return left_overflows;
            }
            left_overflows
                && pane
                    .diff_split_right_scroll
                    .0
                    .borrow()
                    .base_handle
                    .max_offset()
                    .x
                    > px(0.0)
        },
        |pane| {
            format!(
                "left_offset={:?} left_max={:?} right_offset={:?} right_max={:?}",
                pane.diff_scroll.0.borrow().base_handle.offset(),
                pane.diff_scroll.0.borrow().base_handle.max_offset(),
                pane.diff_split_right_scroll.0.borrow().base_handle.offset(),
                pane.diff_split_right_scroll
                    .0
                    .borrow()
                    .base_handle
                    .max_offset(),
            )
        },
    );

    cx.update(|_window, app| {
        let diff_renderer = view.read(app).diff_renderer.clone();
        diff_renderer.update(app, |pane, _cx| {
            let left_handle = pane.diff_scroll.0.borrow().base_handle.clone();
            let left_offset = left_handle.offset();
            let left_max = left_handle.max_offset();
            left_handle.set_offset(point(-left_max.x.min(px(240.0)), left_offset.y));

            if diff_view == DiffViewMode::Split {
                let right_handle = pane.diff_split_right_scroll.0.borrow().base_handle.clone();
                let right_offset = right_handle.offset();
                let right_max = right_handle.max_offset();
                right_handle.set_offset(point(-right_max.x.min(px(360.0)), right_offset.y));
            }
        });
    });
    draw_and_drain_test_window(cx);

    let before = capture_diff_horizontal_scrollbar_geometry(cx, view, diff_view);
    assert_scrollbar_geometry_matches_viewport(&before);
    for sample in &before {
        assert!(
            sample.offset_x < 0.0,
            "{} test setup should start with a horizontal offset, got {}",
            sample.label,
            sample.offset_x
        );
    }

    cx.update(|_window, app| {
        let diff_renderer = view.read(app).diff_renderer.clone();
        diff_renderer.update(app, |pane, cx| {
            pane.invalidate_font_metrics(cx);
            pane.diff_scroll.0.borrow_mut().last_item_size = None;
            pane.diff_split_right_scroll.0.borrow_mut().last_item_size = None;
        });
    });
    draw_and_drain_test_window(cx);

    let after = capture_diff_horizontal_scrollbar_geometry(cx, view, diff_view);
    assert_scrollbar_geometry_matches_viewport(&after);
    assert_scrollbar_geometry_stays_stable(&before, &after);
}

fn assert_diff_horizontal_scrollbar_drag_keeps_range_stable(
    cx: &mut gpui::VisualTestContext,
    view: &gpui::Entity<super::super::GitCometView>,
    diff_view: DiffViewMode,
) {
    if diff_view == DiffViewMode::Split {
        set_diff_scroll_sync_for_test(cx, view, DiffScrollSync::None);
    }

    cx.simulate_resize(gpui::size(px(900.0), px(420.0)));
    draw_and_drain_test_window(cx);

    wait_for_main_pane_condition(
        cx,
        view,
        "diff horizontal overflow is available before scrollbar drag",
        |pane| {
            pane.diff_scroll.0.borrow().base_handle.max_offset().x > px(0.0)
                && (diff_view == DiffViewMode::Inline
                    || pane
                        .diff_split_right_scroll
                        .0
                        .borrow()
                        .base_handle
                        .max_offset()
                        .x
                        > px(0.0))
        },
        |pane| {
            format!(
                "left_offset={:?} left_max={:?} right_offset={:?} right_max={:?}",
                pane.diff_scroll.0.borrow().base_handle.offset(),
                pane.diff_scroll.0.borrow().base_handle.max_offset(),
                pane.diff_split_right_scroll.0.borrow().base_handle.offset(),
                pane.diff_split_right_scroll
                    .0
                    .borrow()
                    .base_handle
                    .max_offset(),
            )
        },
    );

    let before = capture_diff_horizontal_scrollbar_geometry(cx, view, diff_view);
    let (before_content_width, before_max_offset) = cx.update(|_window, app| {
        let pane = view.read(app).diff_renderer.read(app);
        let column = crate::view::panes::diff::helpers::state::DiffHorizontalScrollColumn::Primary;
        let content_width: f32 = pane.diff_horizontal_content_width_for_column(column).into();
        let max_offset: f32 = pane
            .diff_scroll
            .0
            .borrow()
            .base_handle
            .max_offset()
            .x
            .into();
        (content_width, max_offset)
    });
    assert!(
        before_max_offset > 0.0,
        "test setup should expose horizontal range before drag, got {before_max_offset}"
    );

    let scrollbar_bounds = before[0].scrollbar_bounds;
    let start = point(
        scrollbar_bounds.left() + px(12.0),
        scrollbar_bounds.center().y,
    );
    let end = point(
        (start.x + px(80.0)).min(scrollbar_bounds.right() - px(12.0)),
        start.y,
    );
    cx.simulate_mouse_move(start, None, Modifiers::default());
    cx.simulate_mouse_down(start, MouseButton::Left, Modifiers::default());
    cx.simulate_mouse_move(end, Some(MouseButton::Left), Modifiers::default());
    draw_and_drain_test_window(cx);
    cx.simulate_mouse_up(end, MouseButton::Left, Modifiers::default());
    draw_and_drain_test_window(cx);

    let after = capture_diff_horizontal_scrollbar_geometry(cx, view, diff_view);
    assert_scrollbar_bounds_stay_stable(&before, &after);

    let (after_content_width, after_max_offset, after_offset_x) = cx.update(|_window, app| {
        let pane = view.read(app).diff_renderer.read(app);
        let column = crate::view::panes::diff::helpers::state::DiffHorizontalScrollColumn::Primary;
        let content_width: f32 = pane.diff_horizontal_content_width_for_column(column).into();
        let state = pane.diff_scroll.0.borrow();
        let max_offset: f32 = state.base_handle.max_offset().x.into();
        let offset_x: f32 = state.base_handle.offset().x.into();
        (content_width, max_offset, offset_x)
    });

    assert!(
        (after_content_width - before_content_width).abs() < 1.0,
        "dragging the horizontal scrollbar should not change measured content width (before={before_content_width}, after={after_content_width})"
    );
    assert!(
        (after_max_offset - before_max_offset).abs() < 1.0,
        "dragging the horizontal scrollbar should not change horizontal range (before={before_max_offset}, after={after_max_offset})"
    );
    assert!(
        after_offset_x < 0.0,
        "dragging the horizontal scrollbar should move horizontally, got {after_offset_x}"
    );
}

#[gpui::test]
fn diff_vertical_scrollbar_gutter_stays_reserved_when_unmeasured(cx: &mut gpui::TestAppContext) {
    let (store, events) = AppStore::new_test(Arc::new(TestBackend));
    let (view, cx) = cx.add_window_view(|window, cx| {
        super::super::GitCometView::new(store, events, None, window, cx)
    });

    activate_full_file_diff_horizontal_scroll_fixture(
        cx,
        &view,
        gitcomet_state::model::RepoId(287),
        "diff_vertical_scrollbar_gutter_stays_reserved_when_unmeasured",
        DiffViewMode::Split,
    );
    set_diff_scroll_sync_for_test(cx, &view, DiffScrollSync::None);

    cx.update(|_window, app| {
        let diff_renderer = view.read(app).diff_renderer.clone();
        diff_renderer.update(app, |pane, _cx| {
            let gutter = components::Scrollbar::gutter(components::ScrollbarAxis::Vertical);
            pane.diff_scroll.0.borrow_mut().last_item_size = None;
            pane.diff_split_right_scroll.0.borrow_mut().last_item_size = None;

            let left_gutter = pane.diff_vertical_scrollbar_gutter_for_column(
                crate::view::panes::diff::helpers::state::DiffHorizontalScrollColumn::Primary,
                pane.diff_scroll.clone(),
            );
            let right_gutter = pane.diff_vertical_scrollbar_gutter_for_column(
                crate::view::panes::diff::helpers::state::DiffHorizontalScrollColumn::SplitRight,
                pane.diff_split_right_scroll.clone(),
            );

            assert_eq!(
                left_gutter, gutter,
                "unmeasured primary diff should keep reserved vertical gutter"
            );
            assert_eq!(
                right_gutter, gutter,
                "unmeasured split-right diff should keep reserved vertical gutter"
            );
        });
    });
}

fn assert_working_tree_full_file_diff_horizontal_scroll_stable_across_same_target_loading(
    cx: &mut gpui::VisualTestContext,
    view: &gpui::Entity<super::super::GitCometView>,
    repo_id: gitcomet_state::model::RepoId,
    fixture_name: &str,
    area: gitcomet_core::domain::DiffArea,
    diff_view: DiffViewMode,
    sync_mode: DiffScrollSync,
) {
    let target = push_working_tree_full_file_horizontal_scroll_fixture_state(
        cx,
        view,
        repo_id,
        fixture_name,
        area,
        diff_view,
        1,
        1,
        true,
        true,
    );
    if diff_view == DiffViewMode::Split {
        set_diff_scroll_sync_for_test(cx, view, sync_mode);
    }
    set_diff_content_mode_for_test(cx, view, DiffContentMode::Full);
    cx.update(|_window, app| {
        let diff_renderer = view.read(app).diff_renderer.clone();
        diff_renderer.update(app, |pane, cx| {
            pane.diff_view = diff_view;
            cx.notify();
        });
    });
    draw_and_drain_test_window(cx);

    wait_for_main_pane_condition(
        cx,
        view,
        "unstaged full-file diff horizontal overflow becomes available",
        |pane| {
            pane.is_file_diff_view_active()
                && pane.file_diff_cache_target == Some(target.clone())
                && pane.file_diff_cache_inflight.is_none()
                && match diff_view {
                    DiffViewMode::Inline => {
                        pane.diff_scroll.0.borrow().base_handle.max_offset().x > px(0.0)
                    }
                    DiffViewMode::Split => {
                        pane.diff_scroll.0.borrow().base_handle.max_offset().x > px(0.0)
                            && pane
                                .diff_split_right_scroll
                                .0
                                .borrow()
                                .base_handle
                                .max_offset()
                                .x
                                > px(0.0)
                    }
                }
        },
        |pane| {
            format!(
                "active={} target={:?} inflight={:?} left_offset={:?} left_max={:?} right_offset={:?} right_max={:?}",
                pane.is_file_diff_view_active(),
                pane.file_diff_cache_target,
                pane.file_diff_cache_inflight,
                pane.diff_scroll.0.borrow().base_handle.offset(),
                pane.diff_scroll.0.borrow().base_handle.max_offset(),
                pane.diff_split_right_scroll.0.borrow().base_handle.offset(),
                pane.diff_split_right_scroll
                    .0
                    .borrow()
                    .base_handle
                    .max_offset(),
            )
        },
    );

    cx.update(|_window, app| {
        let diff_renderer = view.read(app).diff_renderer.clone();
        diff_renderer.update(app, |pane, _cx| {
            let left_handle = pane.diff_scroll.0.borrow().base_handle.clone();
            let left_offset = left_handle.offset();
            let left_max = left_handle.max_offset();
            left_handle.set_offset(point(-left_max.x.min(px(360.0)), left_offset.y));

            if diff_view == DiffViewMode::Split {
                let right_handle = pane.diff_split_right_scroll.0.borrow().base_handle.clone();
                let right_offset = right_handle.offset();
                let right_max = right_handle.max_offset();
                right_handle.set_offset(point(-right_max.x.min(px(540.0)), right_offset.y));
            }
        });
    });
    draw_and_drain_test_window(cx);

    let (left_before_x, right_before_x, left_before_max, right_before_max, seq_before) =
        cx.update(|_window, app| {
            let pane = view.read(app).diff_renderer.read(app);
            (
                pane.diff_scroll.0.borrow().base_handle.offset().x,
                pane.diff_split_right_scroll
                    .0
                    .borrow()
                    .base_handle
                    .offset()
                    .x,
                pane.diff_scroll.0.borrow().base_handle.max_offset().x,
                pane.diff_split_right_scroll
                    .0
                    .borrow()
                    .base_handle
                    .max_offset()
                    .x,
                pane.file_diff_cache_seq,
            )
        });
    assert!(
        left_before_x < px(0.0),
        "test setup should scroll the left/inline diff horizontally, got {left_before_x:?}"
    );
    if diff_view == DiffViewMode::Split {
        assert!(
            right_before_x < px(0.0),
            "test setup should scroll split-right horizontally, got {right_before_x:?}"
        );
    }

    push_working_tree_full_file_horizontal_scroll_fixture_state(
        cx,
        view,
        repo_id,
        fixture_name,
        area,
        diff_view,
        2,
        2,
        false,
        false,
    );
    draw_and_drain_test_window(cx);

    let assert_stable = |cx: &mut gpui::VisualTestContext, label: &str, expected_rev: u64| {
        let (left_x, right_x, left_max, right_max, seq, cache_rev, active) =
            cx.update(|_window, app| {
                let pane = view.read(app).diff_renderer.read(app);
                (
                    pane.diff_scroll.0.borrow().base_handle.offset().x,
                    pane.diff_split_right_scroll
                        .0
                        .borrow()
                        .base_handle
                        .offset()
                        .x,
                    pane.diff_scroll.0.borrow().base_handle.max_offset().x,
                    pane.diff_split_right_scroll
                        .0
                        .borrow()
                        .base_handle
                        .max_offset()
                        .x,
                    pane.file_diff_cache_seq,
                    pane.file_diff_cache_rev,
                    pane.is_file_diff_view_active(),
                )
            });
        assert!(active, "{label}: file diff view should remain active");
        assert_eq!(
            cache_rev, expected_rev,
            "{label}: same-target cache rev should track the active refresh"
        );
        assert_eq!(
            seq, seq_before,
            "{label}: same-content refresh should not rebuild the file-diff cache"
        );
        assert!(
            (left_x - left_before_x).abs() < px(0.01),
            "{label}: left/inline horizontal offset should stay stable (before={left_before_x:?}, after={left_x:?})"
        );
        assert!(
            (left_max - left_before_max).abs() < px(1.0),
            "{label}: left/inline horizontal range should stay stable (before={left_before_max:?}, after={left_max:?})"
        );
        if diff_view == DiffViewMode::Split {
            assert!(
                (right_x - right_before_x).abs() < px(0.01),
                "{label}: split-right horizontal offset should stay stable (before={right_before_x:?}, after={right_x:?})"
            );
            assert!(
                (right_max - right_before_max).abs() < px(1.0),
                "{label}: split-right horizontal range should stay stable (before={right_before_max:?}, after={right_max:?})"
            );
        }
    };
    assert_stable(cx, "same-target loading redraw", 2);

    push_working_tree_full_file_horizontal_scroll_fixture_state(
        cx,
        view,
        repo_id,
        fixture_name,
        area,
        diff_view,
        2,
        2,
        true,
        true,
    );
    draw_and_drain_test_window(cx);
    assert_stable(cx, "same-target ready redraw", 2);
}

#[gpui::test]
fn full_file_diff_inline_unstaged_same_target_loading_preserves_horizontal_scroll(
    cx: &mut gpui::TestAppContext,
) {
    let (store, events) = AppStore::new_test(Arc::new(TestBackend));
    let (view, cx) = cx.add_window_view(|window, cx| {
        super::super::GitCometView::new(store, events, None, window, cx)
    });

    assert_working_tree_full_file_diff_horizontal_scroll_stable_across_same_target_loading(
        cx,
        &view,
        gitcomet_state::model::RepoId(912),
        "full_file_inline_unstaged_same_target_loading_hscroll",
        gitcomet_core::domain::DiffArea::Unstaged,
        DiffViewMode::Inline,
        DiffScrollSync::None,
    );
}

#[gpui::test]
fn full_file_diff_split_unstaged_same_target_loading_preserves_horizontal_scroll(
    cx: &mut gpui::TestAppContext,
) {
    let (store, events) = AppStore::new_test(Arc::new(TestBackend));
    let (view, cx) = cx.add_window_view(|window, cx| {
        super::super::GitCometView::new(store, events, None, window, cx)
    });

    assert_working_tree_full_file_diff_horizontal_scroll_stable_across_same_target_loading(
        cx,
        &view,
        gitcomet_state::model::RepoId(913),
        "full_file_split_unstaged_same_target_loading_hscroll",
        gitcomet_core::domain::DiffArea::Unstaged,
        DiffViewMode::Split,
        DiffScrollSync::None,
    );
}

#[gpui::test]
fn full_file_diff_split_staged_same_target_loading_preserves_horizontal_scroll(
    cx: &mut gpui::TestAppContext,
) {
    let (store, events) = AppStore::new_test(Arc::new(TestBackend));
    let (view, cx) = cx.add_window_view(|window, cx| {
        super::super::GitCometView::new(store, events, None, window, cx)
    });

    assert_working_tree_full_file_diff_horizontal_scroll_stable_across_same_target_loading(
        cx,
        &view,
        gitcomet_state::model::RepoId(914),
        "full_file_split_staged_same_target_loading_hscroll",
        gitcomet_core::domain::DiffArea::Staged,
        DiffViewMode::Split,
        DiffScrollSync::None,
    );
}

#[gpui::test]
fn full_file_diff_split_vertical_sync_same_target_loading_preserves_horizontal_scroll(
    cx: &mut gpui::TestAppContext,
) {
    let (store, events) = AppStore::new_test(Arc::new(TestBackend));
    let (view, cx) = cx.add_window_view(|window, cx| {
        super::super::GitCometView::new(store, events, None, window, cx)
    });

    assert_working_tree_full_file_diff_horizontal_scroll_stable_across_same_target_loading(
        cx,
        &view,
        gitcomet_state::model::RepoId(915),
        "full_file_split_vertical_sync_same_target_loading_hscroll",
        gitcomet_core::domain::DiffArea::Unstaged,
        DiffViewMode::Split,
        DiffScrollSync::Vertical,
    );
}

#[gpui::test]
fn collapsed_diff_split_same_target_loading_preserves_horizontal_scroll(
    cx: &mut gpui::TestAppContext,
) {
    let (store, events) = AppStore::new_test(Arc::new(TestBackend));
    let (view, cx) = cx.add_window_view(|window, cx| {
        super::super::GitCometView::new(store, events, None, window, cx)
    });

    let repo_id = gitcomet_state::model::RepoId(918);
    let fixture_name = "collapsed_split_same_target_loading_hscroll";
    let target = push_working_tree_full_file_horizontal_scroll_fixture_state(
        cx,
        &view,
        repo_id,
        fixture_name,
        gitcomet_core::domain::DiffArea::Unstaged,
        DiffViewMode::Split,
        1,
        1,
        true,
        true,
    );
    set_diff_scroll_sync_for_test(cx, &view, DiffScrollSync::None);
    set_diff_content_mode_for_test(cx, &view, DiffContentMode::Collapsed);
    cx.update(|_window, app| {
        let diff_renderer = view.read(app).diff_renderer.clone();
        diff_renderer.update(app, |pane, cx| {
            pane.diff_view = DiffViewMode::Split;
            cx.notify();
        });
    });
    draw_and_drain_test_window(cx);

    wait_for_main_pane_condition(
        cx,
        &view,
        "collapsed split horizontal overflow becomes available before loading refresh",
        |pane| {
            pane.rendered_diff_target() == Some(&target)
                && pane.is_collapsed_diff_projection_active()
                && pane.diff_scroll.0.borrow().base_handle.max_offset().x > px(0.0)
                && pane
                    .diff_split_right_scroll
                    .0
                    .borrow()
                    .base_handle
                    .max_offset()
                    .x
                    > px(0.0)
        },
        |pane| {
            format!(
                "collapsed_active={} diff_rev={} file_rev={} left_offset={:?} left_max={:?} right_offset={:?} right_max={:?}",
                pane.is_collapsed_diff_projection_active(),
                pane.diff_cache_rev,
                pane.file_diff_cache_rev,
                pane.diff_scroll.0.borrow().base_handle.offset(),
                pane.diff_scroll.0.borrow().base_handle.max_offset(),
                pane.diff_split_right_scroll.0.borrow().base_handle.offset(),
                pane.diff_split_right_scroll
                    .0
                    .borrow()
                    .base_handle
                    .max_offset(),
            )
        },
    );

    cx.update(|_window, app| {
        let diff_renderer = view.read(app).diff_renderer.clone();
        diff_renderer.update(app, |pane, _cx| {
            let left_handle = pane.diff_scroll.0.borrow().base_handle.clone();
            let left_offset = left_handle.offset();
            let left_max = left_handle.max_offset();
            left_handle.set_offset(point(-left_max.x.min(px(360.0)), left_offset.y));

            let right_handle = pane.diff_split_right_scroll.0.borrow().base_handle.clone();
            let right_offset = right_handle.offset();
            let right_max = right_handle.max_offset();
            right_handle.set_offset(point(-right_max.x.min(px(540.0)), right_offset.y));
        });
    });
    draw_and_drain_test_window(cx);

    let (left_before_x, right_before_x, left_before_max, right_before_max) =
        cx.update(|_window, app| {
            let pane = view.read(app).diff_renderer.read(app);
            (
                pane.diff_scroll.0.borrow().base_handle.offset().x,
                pane.diff_split_right_scroll
                    .0
                    .borrow()
                    .base_handle
                    .offset()
                    .x,
                pane.diff_scroll.0.borrow().base_handle.max_offset().x,
                pane.diff_split_right_scroll
                    .0
                    .borrow()
                    .base_handle
                    .max_offset()
                    .x,
            )
        });
    assert!(left_before_x < px(0.0));
    assert!(right_before_x < px(0.0));

    let assert_stable = |cx: &mut gpui::VisualTestContext, label: &str| {
        let (left_x, right_x, left_max, right_max, diff_rev, file_rev, active) =
            cx.update(|_window, app| {
                let pane = view.read(app).diff_renderer.read(app);
                (
                    pane.diff_scroll.0.borrow().base_handle.offset().x,
                    pane.diff_split_right_scroll
                        .0
                        .borrow()
                        .base_handle
                        .offset()
                        .x,
                    pane.diff_scroll.0.borrow().base_handle.max_offset().x,
                    pane.diff_split_right_scroll
                        .0
                        .borrow()
                        .base_handle
                        .max_offset()
                        .x,
                    pane.diff_cache_rev,
                    pane.file_diff_cache_rev,
                    pane.is_collapsed_diff_projection_active(),
                )
            });
        assert!(
            active,
            "{label}: collapsed projection should remain cache-active"
        );
        assert_eq!(diff_rev, 2, "{label}: patch cache rev should advance");
        assert_eq!(file_rev, 2, "{label}: file cache rev should advance");
        assert!(
            (left_x - left_before_x).abs() < px(0.01),
            "{label}: split-left offset should remain stable"
        );
        assert!(
            (right_x - right_before_x).abs() < px(0.01),
            "{label}: split-right offset should remain stable"
        );
        assert!(
            (left_max - left_before_max).abs() < px(1.0),
            "{label}: split-left range should remain stable"
        );
        assert!(
            (right_max - right_before_max).abs() < px(1.0),
            "{label}: split-right range should remain stable"
        );
    };

    push_working_tree_full_file_horizontal_scroll_fixture_state(
        cx,
        &view,
        repo_id,
        fixture_name,
        gitcomet_core::domain::DiffArea::Unstaged,
        DiffViewMode::Split,
        2,
        2,
        false,
        false,
    );
    draw_and_drain_test_window(cx);
    assert_stable(cx, "collapsed same-target loading redraw");

    push_working_tree_full_file_horizontal_scroll_fixture_state(
        cx,
        &view,
        repo_id,
        fixture_name,
        gitcomet_core::domain::DiffArea::Unstaged,
        DiffViewMode::Split,
        2,
        2,
        true,
        true,
    );
    draw_and_drain_test_window(cx);
    assert_stable(cx, "collapsed same-target ready redraw");
}

#[gpui::test]
fn collapsed_diff_split_horizontal_scrollbar_drag_keeps_range_stable(
    cx: &mut gpui::TestAppContext,
) {
    let (store, events) = AppStore::new_test(Arc::new(TestBackend));
    let (view, cx) = cx.add_window_view(|window, cx| {
        super::super::GitCometView::new(store, events, None, window, cx)
    });

    let (unified, old_text, new_text) = build_collapsed_diff_scroll_sync_fixture_texts();
    activate_collapsed_diff_fixture(
        cx,
        &view,
        gitcomet_state::model::RepoId(910),
        "collapsed_split_hscrollbar_drag_range_stable",
        DiffViewMode::Split,
        unified,
        old_text,
        new_text,
    );
    assert_diff_horizontal_scrollbar_drag_keeps_range_stable(cx, &view, DiffViewMode::Split);
}

#[gpui::test]
fn collapsed_diff_inline_horizontal_scrollbar_bounds_stable_across_unmeasured_render(
    cx: &mut gpui::TestAppContext,
) {
    let (store, events) = AppStore::new_test(Arc::new(TestBackend));
    let (view, cx) = cx.add_window_view(|window, cx| {
        super::super::GitCometView::new(store, events, None, window, cx)
    });

    let (unified, old_text, new_text) = build_collapsed_diff_scroll_sync_fixture_texts();
    activate_collapsed_diff_fixture(
        cx,
        &view,
        gitcomet_state::model::RepoId(905),
        "collapsed_inline_hscrollbar_bounds_stable_unmeasured",
        DiffViewMode::Inline,
        unified,
        old_text,
        new_text,
    );
    assert_diff_horizontal_scrollbar_bounds_stable_across_unmeasured_render(
        cx,
        &view,
        DiffViewMode::Inline,
        DiffScrollSync::None,
    );
}

#[gpui::test]
fn collapsed_diff_split_horizontal_scrollbar_bounds_stable_across_unmeasured_render(
    cx: &mut gpui::TestAppContext,
) {
    let (store, events) = AppStore::new_test(Arc::new(TestBackend));
    let (view, cx) = cx.add_window_view(|window, cx| {
        super::super::GitCometView::new(store, events, None, window, cx)
    });

    let (unified, old_text, new_text) = build_collapsed_diff_scroll_sync_fixture_texts();
    activate_collapsed_diff_fixture(
        cx,
        &view,
        gitcomet_state::model::RepoId(906),
        "collapsed_split_hscrollbar_bounds_stable_unmeasured",
        DiffViewMode::Split,
        unified,
        old_text,
        new_text,
    );
    assert_diff_horizontal_scrollbar_bounds_stable_across_unmeasured_render(
        cx,
        &view,
        DiffViewMode::Split,
        DiffScrollSync::None,
    );
}

#[gpui::test]
fn collapsed_diff_split_vertical_sync_horizontal_scrollbar_bounds_stable_across_unmeasured_render(
    cx: &mut gpui::TestAppContext,
) {
    let (store, events) = AppStore::new_test(Arc::new(TestBackend));
    let (view, cx) = cx.add_window_view(|window, cx| {
        super::super::GitCometView::new(store, events, None, window, cx)
    });

    let (unified, old_text, new_text) = build_collapsed_diff_scroll_sync_fixture_texts();
    activate_collapsed_diff_fixture(
        cx,
        &view,
        gitcomet_state::model::RepoId(907),
        "collapsed_split_vertical_sync_hscrollbar_bounds_stable_unmeasured",
        DiffViewMode::Split,
        unified,
        old_text,
        new_text,
    );
    assert_diff_horizontal_scrollbar_bounds_stable_across_unmeasured_render(
        cx,
        &view,
        DiffViewMode::Split,
        DiffScrollSync::Vertical,
    );
}

#[gpui::test]
fn collapsed_diff_split_scroll_sync_setting_controls_each_axis(cx: &mut gpui::TestAppContext) {
    let (store, events) = AppStore::new_test(Arc::new(TestBackend));
    let (view, cx) = cx.add_window_view(|window, cx| {
        super::super::GitCometView::new(store, events, None, window, cx)
    });

    let (unified, old_text, new_text) = build_collapsed_diff_scroll_sync_fixture_texts();
    activate_collapsed_diff_fixture(
        cx,
        &view,
        gitcomet_state::model::RepoId(908),
        "collapsed_split_scroll_sync_setting_controls_each_axis",
        DiffViewMode::Split,
        unified,
        old_text,
        new_text,
    );
    cx.simulate_resize(gpui::size(px(900.0), px(420.0)));
    draw_and_drain_test_window(cx);

    wait_for_main_pane_condition(
        cx,
        &view,
        "collapsed split diff exposes horizontal and vertical scroll ranges",
        |pane| {
            let left_max = uniform_list_max_offset(&pane.diff_scroll);
            let right_max = uniform_list_max_offset(&pane.diff_split_right_scroll);
            left_max.width > px(40.0)
                && right_max.width > px(40.0)
                && left_max.height > px(120.0)
                && right_max.height > px(120.0)
        },
        |pane| {
            format!(
                "left_offset={:?} right_offset={:?} left_max={:?} right_max={:?}",
                uniform_list_offset(&pane.diff_scroll),
                uniform_list_offset(&pane.diff_split_right_scroll),
                uniform_list_max_offset(&pane.diff_scroll),
                uniform_list_max_offset(&pane.diff_split_right_scroll),
            )
        },
    );

    for mode in ALL_DIFF_SCROLL_SYNC_MODES {
        set_diff_scroll_sync_for_test(cx, &view, mode);

        for axis in ScrollSyncAxis::ALL {
            let scrolled = axis.offset(px(40.0));
            cx.update(|_window, app| {
                let diff_renderer = view.read(app).diff_renderer.clone();
                diff_renderer.update(app, |pane, cx| {
                    reset_uniform_list_offsets(&[&pane.diff_scroll, &pane.diff_split_right_scroll]);
                    cx.notify();
                });
            });
            draw_and_drain_test_window(cx);
            cx.update(|_window, app| {
                let diff_renderer = view.read(app).diff_renderer.clone();
                diff_renderer.update(app, |pane, cx| {
                    set_uniform_list_offset(&pane.diff_scroll, scrolled);
                    cx.notify();
                });
            });
            draw_and_drain_test_window(cx);

            cx.update(|_window, app| {
                let pane = view.read(app).diff_renderer.read(app);
                let expected_right = if axis.includes(mode) {
                    axis.component(scrolled)
                } else {
                    px(0.0)
                };
                assert_eq!(
                    axis.component(uniform_list_offset(&pane.diff_scroll)),
                    axis.component(scrolled),
                    "collapsed split left should keep its {} offset in {:?} mode",
                    axis.label(),
                    mode,
                );
                assert_eq!(
                    axis.component(uniform_list_offset(&pane.diff_split_right_scroll)),
                    expected_right,
                    "collapsed split right should {} {} scrolling from the left column in {:?} mode",
                    if axis.includes(mode) { "sync" } else { "not sync" },
                    axis.label(),
                    mode,
                );
            });

            cx.update(|_window, app| {
                let diff_renderer = view.read(app).diff_renderer.clone();
                diff_renderer.update(app, |pane, cx| {
                    reset_uniform_list_offsets(&[&pane.diff_scroll, &pane.diff_split_right_scroll]);
                    cx.notify();
                });
            });
            draw_and_drain_test_window(cx);
            cx.update(|_window, app| {
                let diff_renderer = view.read(app).diff_renderer.clone();
                diff_renderer.update(app, |pane, cx| {
                    set_uniform_list_offset(&pane.diff_split_right_scroll, scrolled);
                    cx.notify();
                });
            });
            draw_and_drain_test_window(cx);

            cx.update(|_window, app| {
                let pane = view.read(app).diff_renderer.read(app);
                let expected_left = if axis.includes(mode) {
                    axis.component(scrolled)
                } else {
                    px(0.0)
                };
                assert_eq!(
                    axis.component(uniform_list_offset(&pane.diff_split_right_scroll)),
                    axis.component(scrolled),
                    "collapsed split right should keep its {} offset in {:?} mode",
                    axis.label(),
                    mode,
                );
                assert_eq!(
                    axis.component(uniform_list_offset(&pane.diff_scroll)),
                    expected_left,
                    "collapsed split left should {} {} scrolling from the right column in {:?} mode",
                    if axis.includes(mode) { "sync" } else { "not sync" },
                    axis.label(),
                    mode,
                );
            });
        }
    }
}

#[gpui::test]
fn full_file_diff_inline_unmeasured_render_does_not_force_horizontal_scroll_restore(
    cx: &mut gpui::TestAppContext,
) {
    let (store, events) = AppStore::new_test(Arc::new(TestBackend));
    let (view, cx) = cx.add_window_view(|window, cx| {
        super::super::GitCometView::new(store, events, None, window, cx)
    });

    activate_full_file_diff_horizontal_scroll_fixture(
        cx,
        &view,
        gitcomet_state::model::RepoId(271),
        "full_file_inline_unmeasured_render_no_forced_hscroll_restore",
        DiffViewMode::Inline,
    );
    assert_diff_unmeasured_render_does_not_force_horizontal_scroll_restore(
        cx,
        &view,
        DiffViewMode::Inline,
    );
}

#[gpui::test]
fn full_file_diff_split_unmeasured_render_does_not_force_horizontal_scroll_restore(
    cx: &mut gpui::TestAppContext,
) {
    let (store, events) = AppStore::new_test(Arc::new(TestBackend));
    let (view, cx) = cx.add_window_view(|window, cx| {
        super::super::GitCometView::new(store, events, None, window, cx)
    });

    activate_full_file_diff_horizontal_scroll_fixture(
        cx,
        &view,
        gitcomet_state::model::RepoId(272),
        "full_file_split_unmeasured_render_no_forced_hscroll_restore",
        DiffViewMode::Split,
    );
    assert_diff_unmeasured_render_does_not_force_horizontal_scroll_restore(
        cx,
        &view,
        DiffViewMode::Split,
    );
}

#[gpui::test]
fn full_file_diff_inline_unmeasured_render_does_not_zero_horizontal_scroll(
    cx: &mut gpui::TestAppContext,
) {
    let (store, events) = AppStore::new_test(Arc::new(TestBackend));
    let (view, cx) = cx.add_window_view(|window, cx| {
        super::super::GitCometView::new(store, events, None, window, cx)
    });

    activate_full_file_diff_horizontal_scroll_fixture(
        cx,
        &view,
        gitcomet_state::model::RepoId(275),
        "full_file_inline_unmeasured_render_does_not_zero_hscroll",
        DiffViewMode::Inline,
    );
    assert_diff_unmeasured_render_keeps_horizontal_scroll_without_zero_frame(
        cx,
        &view,
        DiffViewMode::Inline,
    );
}

#[gpui::test]
fn full_file_diff_split_unmeasured_render_does_not_zero_horizontal_scroll(
    cx: &mut gpui::TestAppContext,
) {
    let (store, events) = AppStore::new_test(Arc::new(TestBackend));
    let (view, cx) = cx.add_window_view(|window, cx| {
        super::super::GitCometView::new(store, events, None, window, cx)
    });

    activate_full_file_diff_horizontal_scroll_fixture(
        cx,
        &view,
        gitcomet_state::model::RepoId(276),
        "full_file_split_unmeasured_render_does_not_zero_hscroll",
        DiffViewMode::Split,
    );
    assert_diff_unmeasured_render_keeps_horizontal_scroll_without_zero_frame(
        cx,
        &view,
        DiffViewMode::Split,
    );
}

#[gpui::test]
fn full_file_diff_inline_scroll_to_start_persists(cx: &mut gpui::TestAppContext) {
    let (store, events) = AppStore::new_test(Arc::new(TestBackend));
    let (view, cx) = cx.add_window_view(|window, cx| {
        super::super::GitCometView::new(store, events, None, window, cx)
    });

    activate_full_file_diff_horizontal_scroll_fixture(
        cx,
        &view,
        gitcomet_state::model::RepoId(279),
        "full_file_inline_scroll_to_start_persists",
        DiffViewMode::Inline,
    );
    assert_diff_horizontal_scroll_to_start_persists(cx, &view, DiffViewMode::Inline);
}

#[gpui::test]
fn full_file_diff_split_scroll_to_start_persists(cx: &mut gpui::TestAppContext) {
    let (store, events) = AppStore::new_test(Arc::new(TestBackend));
    let (view, cx) = cx.add_window_view(|window, cx| {
        super::super::GitCometView::new(store, events, None, window, cx)
    });

    activate_full_file_diff_horizontal_scroll_fixture(
        cx,
        &view,
        gitcomet_state::model::RepoId(280),
        "full_file_split_scroll_to_start_persists",
        DiffViewMode::Split,
    );
    assert_diff_horizontal_scroll_to_start_persists(cx, &view, DiffViewMode::Split);
}

#[gpui::test]
fn full_file_diff_inline_horizontal_range_stable_across_unmeasured_render(
    cx: &mut gpui::TestAppContext,
) {
    let (store, events) = AppStore::new_test(Arc::new(TestBackend));
    let (view, cx) = cx.add_window_view(|window, cx| {
        super::super::GitCometView::new(store, events, None, window, cx)
    });

    activate_full_file_diff_horizontal_scroll_fixture(
        cx,
        &view,
        gitcomet_state::model::RepoId(283),
        "full_file_inline_horizontal_range_stable_unmeasured",
        DiffViewMode::Inline,
    );
    assert_diff_horizontal_scroll_range_stable_across_unmeasured_render(
        cx,
        &view,
        DiffViewMode::Inline,
    );
}

#[gpui::test]
fn full_file_diff_split_horizontal_range_stable_across_unmeasured_render(
    cx: &mut gpui::TestAppContext,
) {
    let (store, events) = AppStore::new_test(Arc::new(TestBackend));
    let (view, cx) = cx.add_window_view(|window, cx| {
        super::super::GitCometView::new(store, events, None, window, cx)
    });

    activate_full_file_diff_horizontal_scroll_fixture(
        cx,
        &view,
        gitcomet_state::model::RepoId(284),
        "full_file_split_horizontal_range_stable_unmeasured",
        DiffViewMode::Split,
    );
    assert_diff_horizontal_scroll_range_stable_across_unmeasured_render(
        cx,
        &view,
        DiffViewMode::Split,
    );
}

fn assert_collapsed_diff_trailing_down_button_clickable_above_hscrollbar(
    cx: &mut gpui::VisualTestContext,
    view: &gpui::Entity<super::super::GitCometView>,
    repo_id: gitcomet_state::model::RepoId,
    fixture_name: &str,
    diff_view: DiffViewMode,
) {
    let (unified, old_text, new_text) = build_collapsed_diff_trailing_hscroll_fixture_texts();
    activate_collapsed_diff_fixture(
        cx,
        view,
        repo_id,
        fixture_name,
        diff_view,
        unified,
        old_text,
        new_text,
    );
    if diff_view == DiffViewMode::Split {
        set_diff_scroll_sync_for_test(cx, view, DiffScrollSync::None);
    }

    wait_for_main_pane_condition(
        cx,
        view,
        "collapsed trailing hunk horizontal overflow becomes available",
        |pane| match diff_view {
            DiffViewMode::Inline => {
                pane.diff_scroll.0.borrow().base_handle.max_offset().x > px(0.0)
            }
            DiffViewMode::Split => {
                pane.diff_scroll.0.borrow().base_handle.max_offset().x > px(0.0)
                    && pane
                        .diff_split_right_scroll
                        .0
                        .borrow()
                        .base_handle
                        .max_offset()
                        .x
                        > px(0.0)
            }
        },
        |pane| {
            format!(
                "left_offset={:?} left_max={:?} right_offset={:?} right_max={:?}",
                pane.diff_scroll.0.borrow().base_handle.offset(),
                pane.diff_scroll.0.borrow().base_handle.max_offset(),
                pane.diff_split_right_scroll.0.borrow().base_handle.offset(),
                pane.diff_split_right_scroll
                    .0
                    .borrow()
                    .base_handle
                    .max_offset(),
            )
        },
    );

    let (hunk_src_ix, trailing_visible_ix, hidden_down_before) = cx.update(|_window, app| {
        let pane = view.read(app).diff_renderer.read(app);
        let trailing_visible_ix = pane
            .diff_visible_len()
            .checked_sub(1)
            .expect("expected at least one collapsed diff row");
        match pane.collapsed_visible_row(trailing_visible_ix) {
            Some(
                crate::view::panes::diff::helpers::state::CollapsedDiffVisibleRow::HunkHeader {
                    src_ix,
                    expansion_kind:
                        crate::view::panes::diff::helpers::state::CollapsedDiffExpansionKind::Down,
                    display_src_ix: None,
                    hidden_rows,
                },
            ) => (src_ix, trailing_visible_ix, hidden_rows),
            row => panic!("expected trailing collapsed down hunk header, got {row:?}"),
        }
    });

    cx.update(|_window, app| {
        let diff_renderer = view.read(app).diff_renderer.clone();
        diff_renderer.update(app, |pane, _cx| {
            pane.scroll_diff_to_item_strict(trailing_visible_ix, gpui::ScrollStrategy::Bottom);
        });
    });
    draw_and_drain_test_window(cx);

    let down_selector = match diff_view {
        DiffViewMode::Inline => "collapsed_diff_inline_hunk_down",
        DiffViewMode::Split => "collapsed_diff_split_left_hunk_down",
    };
    let down_bounds = cx
        .debug_bounds(down_selector)
        .unwrap_or_else(|| panic!("expected `{down_selector}` bounds"));
    let scrollbar_top = cx.update(|_window, app| {
        let pane = view.read(app).diff_renderer.read(app);
        pane.diff_scroll.0.borrow().base_handle.bounds().bottom()
            - components::Scrollbar::gutter(components::ScrollbarAxis::Horizontal)
    });
    assert!(
        down_bounds.center().y < scrollbar_top,
        "collapsed trailing down button center should be above the horizontal scrollbar (button={down_bounds:?}, scrollbar_top={scrollbar_top:?})"
    );

    simulate_counted_click(cx, down_bounds.center(), 1);
    draw_and_drain_test_window(cx);

    cx.update(|_window, app| {
        let pane = view.read(app).diff_renderer.read(app);
        assert!(
            pane.collapsed_diff_hidden_down_rows(hunk_src_ix) < hidden_down_before,
            "clicking the trailing collapsed hunk down button should reveal context"
        );
        assert_eq!(pane.diff_selection_anchor, None);
        assert_eq!(pane.diff_selection_range, None);
    });
}

#[gpui::test]
fn collapsed_diff_inline_trailing_down_button_stays_above_hscrollbar(
    cx: &mut gpui::TestAppContext,
) {
    let (store, events) = AppStore::new_test(Arc::new(TestBackend));
    let (view, cx) = cx.add_window_view(|window, cx| {
        super::super::GitCometView::new(store, events, None, window, cx)
    });

    assert_collapsed_diff_trailing_down_button_clickable_above_hscrollbar(
        cx,
        &view,
        gitcomet_state::model::RepoId(262),
        "collapsed_inline_trailing_hscroll",
        DiffViewMode::Inline,
    );
}

#[gpui::test]
fn collapsed_diff_split_trailing_down_button_stays_above_hscrollbar(cx: &mut gpui::TestAppContext) {
    let (store, events) = AppStore::new_test(Arc::new(TestBackend));
    let (view, cx) = cx.add_window_view(|window, cx| {
        super::super::GitCometView::new(store, events, None, window, cx)
    });

    assert_collapsed_diff_trailing_down_button_clickable_above_hscrollbar(
        cx,
        &view,
        gitcomet_state::model::RepoId(263),
        "collapsed_split_trailing_hscroll",
        DiffViewMode::Split,
    );
}

#[gpui::test]
fn collapsed_diff_inline_reveal_buttons_expand_context_without_creating_selection(
    cx: &mut gpui::TestAppContext,
) {
    let (store, events) = AppStore::new_test(Arc::new(TestBackend));
    let (view, cx) = cx.add_window_view(|window, cx| {
        super::super::GitCometView::new(store, events, None, window, cx)
    });

    let repo_id = gitcomet_state::model::RepoId(193);
    let (unified, old_text, new_text) = build_collapsed_diff_fixture_texts();
    activate_collapsed_diff_fixture(
        cx,
        &view,
        repo_id,
        "collapsed_inline_buttons",
        DiffViewMode::Inline,
        unified,
        old_text,
        new_text,
    );

    let (hunk_src_ix, visible_before, hidden_up_before, hidden_down_before) =
        cx.update(|_window, app| {
            let pane = view.read(app).diff_renderer.read(app);
            let hunk = pane
                .collapsed_diff_hunks
                .first()
                .copied()
                .expect("expected collapsed inline fixture to expose one hunk");
            (
                hunk.src_ix,
                pane.diff_visible_len(),
                pane.collapsed_diff_hidden_up_rows(hunk.src_ix),
                pane.collapsed_diff_hidden_down_rows(hunk.src_ix),
            )
        });

    assert!(
        hidden_up_before >= 20 && hidden_down_before >= 20,
        "fixture should expose enough hidden context for inline reveal buttons"
    );

    let up_click = debug_selector_center(cx, "collapsed_diff_inline_hunk_up");
    simulate_counted_click(cx, up_click, 1);
    draw_and_drain_test_window(cx);

    cx.update(|_window, app| {
        let pane = view.read(app).diff_renderer.read(app);
        assert_eq!(
            pane.diff_visible_len(),
            visible_before + 20,
            "clicking the inline reveal-up gutter button should add 20 visible rows"
        );
        assert_eq!(
            pane.collapsed_diff_hidden_up_rows(hunk_src_ix),
            hidden_up_before - 20,
            "clicking the inline reveal-up gutter button should reduce the hidden-up budget by 20 rows"
        );
        assert_eq!(pane.diff_selection_anchor, None);
        assert_eq!(pane.diff_selection_range, None);
        assert_eq!(pane.diff_text_anchor, None);
        assert_eq!(pane.diff_text_head, None);
    });

    let down_click = debug_selector_center(cx, "collapsed_diff_inline_hunk_down");
    simulate_counted_click(cx, down_click, 1);
    draw_and_drain_test_window(cx);

    cx.update(|_window, app| {
        let pane = view.read(app).diff_renderer.read(app);
        assert_eq!(
            pane.diff_visible_len(),
            visible_before + 40,
            "clicking the inline reveal-down gutter button should add another 20 visible rows"
        );
        assert_eq!(
            pane.collapsed_diff_hidden_down_rows(hunk_src_ix),
            hidden_down_before - 20,
            "clicking the inline reveal-down gutter button should reduce the hidden-down budget by 20 rows"
        );
        assert_eq!(pane.diff_selection_anchor, None);
        assert_eq!(pane.diff_selection_range, None);
        assert_eq!(pane.diff_text_anchor, None);
        assert_eq!(pane.diff_text_head, None);
    });
}

#[gpui::test]
fn collapsed_diff_split_reveal_buttons_expand_context_without_creating_selection(
    cx: &mut gpui::TestAppContext,
) {
    let (store, events) = AppStore::new_test(Arc::new(TestBackend));
    let (view, cx) = cx.add_window_view(|window, cx| {
        super::super::GitCometView::new(store, events, None, window, cx)
    });

    let repo_id = gitcomet_state::model::RepoId(194);
    let (unified, old_text, new_text) = build_collapsed_diff_fixture_texts();
    activate_collapsed_diff_fixture(
        cx,
        &view,
        repo_id,
        "collapsed_split_buttons",
        DiffViewMode::Split,
        unified,
        old_text,
        new_text,
    );

    let (hunk_src_ix, visible_before, hidden_up_before, hidden_down_before) =
        cx.update(|_window, app| {
            let pane = view.read(app).diff_renderer.read(app);
            let hunk = pane
                .collapsed_diff_hunks
                .first()
                .copied()
                .expect("expected collapsed split fixture to expose one hunk");
            (
                hunk.src_ix,
                pane.diff_visible_len(),
                pane.collapsed_diff_hidden_up_rows(hunk.src_ix),
                pane.collapsed_diff_hidden_down_rows(hunk.src_ix),
            )
        });

    assert!(
        hidden_up_before >= 20 && hidden_down_before >= 20,
        "fixture should expose enough hidden context for split reveal buttons"
    );

    let up_click = debug_selector_center(cx, "collapsed_diff_split_left_hunk_up");
    simulate_counted_click(cx, up_click, 1);
    draw_and_drain_test_window(cx);

    cx.update(|_window, app| {
        let pane = view.read(app).diff_renderer.read(app);
        assert_eq!(
            pane.diff_visible_len(),
            visible_before + 20,
            "clicking the split reveal-up gutter button should add 20 visible rows"
        );
        assert_eq!(
            pane.collapsed_diff_hidden_up_rows(hunk_src_ix),
            hidden_up_before - 20,
            "clicking the split reveal-up gutter button should reduce the hidden-up budget by 20 rows"
        );
        assert_eq!(pane.diff_selection_anchor, None);
        assert_eq!(pane.diff_selection_range, None);
        assert_eq!(pane.diff_text_anchor, None);
        assert_eq!(pane.diff_text_head, None);
    });

    let down_click = debug_selector_center(cx, "collapsed_diff_split_left_hunk_down");
    simulate_counted_click(cx, down_click, 1);
    draw_and_drain_test_window(cx);

    cx.update(|_window, app| {
        let pane = view.read(app).diff_renderer.read(app);
        assert_eq!(
            pane.diff_visible_len(),
            visible_before + 40,
            "clicking the split reveal-down gutter button should add another 20 visible rows"
        );
        assert_eq!(
            pane.collapsed_diff_hidden_down_rows(hunk_src_ix),
            hidden_down_before - 20,
            "clicking the split reveal-down gutter button should reduce the hidden-down budget by 20 rows"
        );
        assert_eq!(pane.diff_selection_anchor, None);
        assert_eq!(pane.diff_selection_range, None);
        assert_eq!(pane.diff_text_anchor, None);
        assert_eq!(pane.diff_text_head, None);
    });
}

#[gpui::test]
fn collapsed_diff_split_reveal_arrows_show_directional_tooltips(cx: &mut gpui::TestAppContext) {
    let (store, events) = AppStore::new_test(Arc::new(TestBackend));
    let (view, cx) = cx.add_window_view(|window, cx| {
        super::super::GitCometView::new(store, events, None, window, cx)
    });

    let repo_id = gitcomet_state::model::RepoId(203);
    let (unified, old_text, new_text) = build_collapsed_diff_fixture_texts();
    activate_collapsed_diff_fixture(
        cx,
        &view,
        repo_id,
        "collapsed_split_reveal_arrow_tooltips",
        DiffViewMode::Split,
        unified,
        old_text,
        new_text,
    );

    let up_hover = debug_selector_center(cx, "collapsed_diff_split_left_hunk_up");
    cx.simulate_mouse_move(up_hover, None, Modifiers::default());
    crate::view::test_support::wait_for_native_tooltip(cx);
    assert_eq!(
        crate::view::test_support::tooltip_text(cx, &view),
        Some("Show hidden lines above".into())
    );

    let down_hover = debug_selector_center(cx, "collapsed_diff_split_left_hunk_down");
    cx.simulate_mouse_move(down_hover, None, Modifiers::default());
    crate::view::test_support::wait_for_native_tooltip(cx);
    assert_eq!(
        crate::view::test_support::tooltip_text(cx, &view),
        Some("Show hidden lines below".into())
    );
}

#[gpui::test]
fn collapsed_diff_inline_up_reveal_keeps_header_above_revealed_context(
    cx: &mut gpui::TestAppContext,
) {
    let (store, events) = AppStore::new_test(Arc::new(TestBackend));
    let (view, cx) = cx.add_window_view(|window, cx| {
        super::super::GitCometView::new(store, events, None, window, cx)
    });

    let repo_id = gitcomet_state::model::RepoId(199);
    let (unified, old_text, new_text) = build_collapsed_diff_fixture_texts();
    activate_collapsed_diff_fixture(
        cx,
        &view,
        repo_id,
        "collapsed_inline_anchor_up",
        DiffViewMode::Inline,
        unified,
        old_text,
        new_text,
    );
    cx.simulate_resize(gpui::size(px(900.0), px(420.0)));
    draw_and_drain_test_window(cx);

    let (hunk_src_ix, hunk_base_row_start) = cx.update(|_window, app| {
        let pane = view.read(app).diff_renderer.read(app);
        pane.collapsed_diff_hunks
            .first()
            .map(|hunk| (hunk.src_ix, hunk.base_row_start))
            .expect("expected collapsed inline fixture to expose one hunk")
    });
    reveal_collapsed_diff_hunk_side_fully(cx, &view, hunk_src_ix, false);

    wait_for_main_pane_condition(
        cx,
        &view,
        "collapsed inline reveal-up anchor becomes scrollable",
        |pane| pane.diff_scroll.0.borrow().base_handle.max_offset().y > px(0.0),
        |pane| {
            format!(
                "offset={:?} max_offset={:?}",
                pane.diff_scroll.0.borrow().base_handle.offset(),
                pane.diff_scroll.0.borrow().base_handle.max_offset(),
            )
        },
    );

    let hunk_visible_ix = cx.update(|_window, app| {
        let pane = view.read(app).diff_renderer.read(app);
        collapsed_hunk_visible_ix_for_src_ix(pane, hunk_src_ix)
    });
    scroll_collapsed_visible_ix_to_center(cx, &view, hunk_visible_ix);

    let scroll_y_before = diff_scroll_offset_y(cx, &view);
    let header_top_before =
        diff_text_hitbox_top_for_visible_ix(cx, &view, hunk_visible_ix, DiffTextRegion::Inline);
    let hunk_first_visible_ix_before = cx.update(|_window, app| {
        let pane = view.read(app).diff_renderer.read(app);
        collapsed_file_row_visible_ix(pane, hunk_base_row_start)
    });

    let up_click = debug_selector_center(cx, "collapsed_diff_inline_hunk_up");
    simulate_counted_click(cx, up_click, 1);
    draw_and_drain_test_window(cx);

    let hunk_visible_ix_after = cx.update(|_window, app| {
        let pane = view.read(app).diff_renderer.read(app);
        let visible_ix = collapsed_hunk_visible_ix_for_src_ix(pane, hunk_src_ix);
        assert!(
            matches!(
                pane.collapsed_visible_row(visible_ix),
                Some(crate::view::panes::diff::helpers::state::CollapsedDiffVisibleRow::HunkHeader { .. })
            ),
            "expected the hunk header to remain visible after a partial upward reveal"
        );
        assert!(
            matches!(
                pane.collapsed_visible_row(visible_ix + 1),
                Some(crate::view::panes::diff::helpers::state::CollapsedDiffVisibleRow::FileRow { row_ix })
                    if row_ix < hunk_base_row_start
            ),
            "expected newly revealed upward context to appear below the collapsed hunk header"
        );
        visible_ix
    });
    let hunk_first_visible_ix_after = cx.update(|_window, app| {
        let pane = view.read(app).diff_renderer.read(app);
        collapsed_file_row_visible_ix(pane, hunk_base_row_start)
    });
    let header_top_after = diff_text_hitbox_top_for_visible_ix(
        cx,
        &view,
        hunk_visible_ix_after,
        DiffTextRegion::Inline,
    );
    let scroll_y_after = diff_scroll_offset_y(cx, &view);

    assert!(
        (scroll_y_after - scroll_y_before).abs() < 0.01,
        "expected reveal-up to keep the inline diff scroll offset unchanged (before={scroll_y_before}, after={scroll_y_after})"
    );
    assert_eq!(
        hunk_visible_ix_after, hunk_visible_ix,
        "expected the collapsed inline hunk header to stay at the hidden-context boundary"
    );
    assert!(
        (header_top_after - header_top_before).abs() < 0.01,
        "expected the collapsed inline hunk header to remain visually fixed while revealed context is inserted below it (before={header_top_before}, after={header_top_after})"
    );
    assert!(
        hunk_first_visible_ix_after > hunk_first_visible_ix_before,
        "expected the hunk body to move down below newly revealed upward context (before={hunk_first_visible_ix_before}, after={hunk_first_visible_ix_after})"
    );
}

#[gpui::test]
fn collapsed_diff_split_up_reveal_keeps_header_above_revealed_context(
    cx: &mut gpui::TestAppContext,
) {
    let (store, events) = AppStore::new_test(Arc::new(TestBackend));
    let (view, cx) = cx.add_window_view(|window, cx| {
        super::super::GitCometView::new(store, events, None, window, cx)
    });

    let repo_id = gitcomet_state::model::RepoId(202);
    let (unified, old_text, new_text) = build_collapsed_diff_fixture_texts();
    activate_collapsed_diff_fixture(
        cx,
        &view,
        repo_id,
        "collapsed_split_anchor_up",
        DiffViewMode::Split,
        unified,
        old_text,
        new_text,
    );
    cx.simulate_resize(gpui::size(px(900.0), px(420.0)));
    draw_and_drain_test_window(cx);
    set_diff_scroll_sync_for_test(cx, &view, DiffScrollSync::None);

    let (hunk_src_ix, hunk_base_row_start) = cx.update(|_window, app| {
        let pane = view.read(app).diff_renderer.read(app);
        pane.collapsed_diff_hunks
            .first()
            .map(|hunk| (hunk.src_ix, hunk.base_row_start))
            .expect("expected collapsed split fixture to expose one hunk")
    });
    reveal_collapsed_diff_hunk_side_fully(cx, &view, hunk_src_ix, false);

    wait_for_main_pane_condition(
        cx,
        &view,
        "collapsed split reveal-up anchor becomes scrollable",
        |pane| {
            pane.diff_scroll.0.borrow().base_handle.max_offset().y > px(0.0)
                && pane
                    .diff_split_right_scroll
                    .0
                    .borrow()
                    .base_handle
                    .max_offset()
                    .y
                    > px(0.0)
        },
        |pane| {
            format!(
                "left_offset={:?} left_max={:?} right_offset={:?} right_max={:?}",
                pane.diff_scroll.0.borrow().base_handle.offset(),
                pane.diff_scroll.0.borrow().base_handle.max_offset(),
                pane.diff_split_right_scroll.0.borrow().base_handle.offset(),
                pane.diff_split_right_scroll
                    .0
                    .borrow()
                    .base_handle
                    .max_offset(),
            )
        },
    );

    let hunk_visible_ix = cx.update(|_window, app| {
        let pane = view.read(app).diff_renderer.read(app);
        collapsed_hunk_visible_ix_for_src_ix(pane, hunk_src_ix)
    });
    scroll_collapsed_visible_ix_to_center(cx, &view, hunk_visible_ix);

    let left_scroll_y_before = diff_scroll_offset_y(cx, &view);
    let right_scroll_y_before = diff_split_right_scroll_offset_y(cx, &view);
    let left_top_before =
        diff_text_hitbox_top_for_visible_ix(cx, &view, hunk_visible_ix, DiffTextRegion::SplitLeft);
    let right_top_before =
        diff_text_hitbox_top_for_visible_ix(cx, &view, hunk_visible_ix, DiffTextRegion::SplitRight);
    let hunk_first_visible_ix_before = cx.update(|_window, app| {
        let pane = view.read(app).diff_renderer.read(app);
        collapsed_file_row_visible_ix(pane, hunk_base_row_start)
    });

    let up_click = debug_selector_center(cx, "collapsed_diff_split_left_hunk_up");
    simulate_counted_click(cx, up_click, 1);
    draw_and_drain_test_window(cx);

    let hunk_visible_ix_after = cx.update(|_window, app| {
        let pane = view.read(app).diff_renderer.read(app);
        let visible_ix = collapsed_hunk_visible_ix_for_src_ix(pane, hunk_src_ix);
        assert!(
            matches!(
                pane.collapsed_visible_row(visible_ix),
                Some(crate::view::panes::diff::helpers::state::CollapsedDiffVisibleRow::HunkHeader { .. })
            ),
            "expected the split hunk header to remain visible after a partial upward reveal"
        );
        assert!(
            matches!(
                pane.collapsed_visible_row(visible_ix + 1),
                Some(crate::view::panes::diff::helpers::state::CollapsedDiffVisibleRow::FileRow { row_ix })
                    if row_ix < hunk_base_row_start
            ),
            "expected newly revealed split upward context to appear below the collapsed hunk header"
        );
        visible_ix
    });
    let hunk_first_visible_ix_after = cx.update(|_window, app| {
        let pane = view.read(app).diff_renderer.read(app);
        collapsed_file_row_visible_ix(pane, hunk_base_row_start)
    });
    let left_top_after = diff_text_hitbox_top_for_visible_ix(
        cx,
        &view,
        hunk_visible_ix_after,
        DiffTextRegion::SplitLeft,
    );
    let right_top_after = diff_text_hitbox_top_for_visible_ix(
        cx,
        &view,
        hunk_visible_ix_after,
        DiffTextRegion::SplitRight,
    );
    let left_scroll_y_after = diff_scroll_offset_y(cx, &view);
    let right_scroll_y_after = diff_split_right_scroll_offset_y(cx, &view);

    assert!(
        (left_scroll_y_after - left_scroll_y_before).abs() < 0.01,
        "expected reveal-up to keep the split-left scroll offset unchanged (before={left_scroll_y_before}, after={left_scroll_y_after})"
    );
    assert!(
        (right_scroll_y_after - right_scroll_y_before).abs() < 0.01,
        "expected reveal-up to keep the split-right scroll offset unchanged (before={right_scroll_y_before}, after={right_scroll_y_after})"
    );
    assert_eq!(
        hunk_visible_ix_after, hunk_visible_ix,
        "expected the collapsed split hunk header to stay at the hidden-context boundary"
    );
    assert!(
        (left_top_after - left_top_before).abs() < 0.01,
        "expected the split-left collapsed hunk header to remain visually fixed while revealed context is inserted below it (before={left_top_before}, after={left_top_after})"
    );
    assert!(
        (right_top_after - right_top_before).abs() < 0.01,
        "expected the split-right collapsed hunk header to remain visually fixed while revealed context is inserted below it (before={right_top_before}, after={right_top_after})"
    );
    assert!(
        hunk_first_visible_ix_after > hunk_first_visible_ix_before,
        "expected the split hunk body to move down below newly revealed upward context (before={hunk_first_visible_ix_before}, after={hunk_first_visible_ix_after})"
    );
}

#[gpui::test]
fn collapsed_diff_split_down_before_reveal_moves_both_columns_without_vertical_sync(
    cx: &mut gpui::TestAppContext,
) {
    let (store, events) = AppStore::new_test(Arc::new(TestBackend));
    let (view, cx) = cx.add_window_view(|window, cx| {
        super::super::GitCometView::new(store, events, None, window, cx)
    });

    let repo_id = gitcomet_state::model::RepoId(200);
    let (unified, old_text, new_text) = build_collapsed_diff_long_gap_fixture_texts();
    activate_collapsed_diff_fixture(
        cx,
        &view,
        repo_id,
        "collapsed_split_anchor_down_before",
        DiffViewMode::Split,
        unified,
        old_text,
        new_text,
    );
    set_diff_scroll_sync_for_test(cx, &view, DiffScrollSync::None);

    let second_hunk_src_ix = cx.update(|_window, app| {
        let pane = view.read(app).diff_renderer.read(app);
        pane.collapsed_diff_hunks
            .get(1)
            .map(|hunk| hunk.src_ix)
            .expect("expected long-gap fixture to expose a second collapsed hunk")
    });
    reveal_collapsed_diff_hunk_side_fully(cx, &view, second_hunk_src_ix, false);

    wait_for_main_pane_condition(
        cx,
        &view,
        "collapsed split down-before anchor becomes scrollable",
        |pane| {
            pane.diff_scroll.0.borrow().base_handle.max_offset().y > px(0.0)
                && pane
                    .diff_split_right_scroll
                    .0
                    .borrow()
                    .base_handle
                    .max_offset()
                    .y
                    > px(0.0)
        },
        |pane| {
            format!(
                "left_offset={:?} left_max={:?} right_offset={:?} right_max={:?}",
                pane.diff_scroll.0.borrow().base_handle.offset(),
                pane.diff_scroll.0.borrow().base_handle.max_offset(),
                pane.diff_split_right_scroll.0.borrow().base_handle.offset(),
                pane.diff_split_right_scroll
                    .0
                    .borrow()
                    .base_handle
                    .max_offset(),
            )
        },
    );

    let target_visible_ix = cx.update(|_window, app| {
        let pane = view.read(app).diff_renderer.read(app);
        collapsed_hunk_visible_ix_for_src_ix(pane, second_hunk_src_ix)
    });
    scroll_collapsed_visible_ix_to_center(cx, &view, target_visible_ix);

    let left_scroll_y_before = diff_scroll_offset_y(cx, &view);
    let right_scroll_y_before = diff_split_right_scroll_offset_y(cx, &view);
    let left_top_before = diff_text_hitbox_top_for_visible_ix(
        cx,
        &view,
        target_visible_ix,
        DiffTextRegion::SplitLeft,
    );
    let right_top_before = diff_text_hitbox_top_for_visible_ix(
        cx,
        &view,
        target_visible_ix,
        DiffTextRegion::SplitRight,
    );

    cx.update(|_window, app| {
        let diff_renderer = view.read(app).diff_renderer.clone();
        diff_renderer.update(app, |pane, cx| {
            pane.collapsed_diff_reveal_hunk_down_before(second_hunk_src_ix, cx);
        });
    });
    draw_and_drain_test_window(cx);

    let target_visible_ix_after = cx.update(|_window, app| {
        let pane = view.read(app).diff_renderer.read(app);
        let visible_ix = collapsed_hunk_visible_ix_for_src_ix(pane, second_hunk_src_ix);
        assert!(
            matches!(
                pane.collapsed_visible_row(visible_ix),
                Some(crate::view::panes::diff::helpers::state::CollapsedDiffVisibleRow::HunkHeader { .. })
            ),
            "expected the second collapsed hunk header to remain visible after a partial down-before reveal"
        );
        visible_ix
    });
    let left_top_after = diff_text_hitbox_top_for_visible_ix(
        cx,
        &view,
        target_visible_ix_after,
        DiffTextRegion::SplitLeft,
    );
    let right_top_after = diff_text_hitbox_top_for_visible_ix(
        cx,
        &view,
        target_visible_ix_after,
        DiffTextRegion::SplitRight,
    );
    let left_scroll_y_after = diff_scroll_offset_y(cx, &view);
    let right_scroll_y_after = diff_split_right_scroll_offset_y(cx, &view);

    assert!(
        (left_scroll_y_after - left_scroll_y_before).abs() < 0.01,
        "expected down-before reveal to keep the split-left scroll offset unchanged (before={left_scroll_y_before}, after={left_scroll_y_after})"
    );
    assert!(
        (right_scroll_y_after - right_scroll_y_before).abs() < 0.01,
        "expected down-before reveal to keep the split-right scroll offset unchanged (before={right_scroll_y_before}, after={right_scroll_y_after})"
    );
    assert!(
        left_top_after > left_top_before,
        "expected the split-left collapsed hunk header to move down during down-before reveal (before={left_top_before}, after={left_top_after})"
    );
    assert!(
        right_top_after > right_top_before,
        "expected the split-right collapsed hunk header to move down during down-before reveal (before={right_top_before}, after={right_top_after})"
    );
}

#[gpui::test]
fn collapsed_diff_short_gap_merge_moves_following_file_row(cx: &mut gpui::TestAppContext) {
    let (store, events) = AppStore::new_test(Arc::new(TestBackend));
    let (view, cx) = cx.add_window_view(|window, cx| {
        super::super::GitCometView::new(store, events, None, window, cx)
    });

    let repo_id = gitcomet_state::model::RepoId(201);
    let (unified, old_text, new_text) = build_collapsed_diff_short_gap_fixture_texts();
    activate_collapsed_diff_fixture(
        cx,
        &view,
        repo_id,
        "collapsed_short_gap_anchor",
        DiffViewMode::Inline,
        unified,
        old_text,
        new_text,
    );

    let second_hunk_src_ix = cx.update(|_window, app| {
        let pane = view.read(app).diff_renderer.read(app);
        pane.collapsed_diff_hunks
            .get(1)
            .map(|hunk| hunk.src_ix)
            .expect("expected short-gap fixture to expose a second collapsed hunk")
    });
    reveal_collapsed_diff_hunk_side_fully(cx, &view, second_hunk_src_ix, false);

    wait_for_main_pane_condition(
        cx,
        &view,
        "collapsed short-gap merge becomes scrollable",
        |pane| pane.diff_scroll.0.borrow().base_handle.max_offset().y > px(0.0),
        |pane| {
            format!(
                "offset={:?} max_offset={:?}",
                pane.diff_scroll.0.borrow().base_handle.offset(),
                pane.diff_scroll.0.borrow().base_handle.max_offset(),
            )
        },
    );

    let (target_visible_ix, tracked_row_ix) = cx.update(|_window, app| {
        let pane = view.read(app).diff_renderer.read(app);
        let visible_ix = collapsed_hunk_visible_ix_for_src_ix(pane, second_hunk_src_ix);
        let row_ix = match pane.collapsed_visible_row(visible_ix + 1) {
            Some(crate::view::panes::diff::helpers::state::CollapsedDiffVisibleRow::FileRow {
                row_ix,
            }) => row_ix,
            other => panic!("expected a file row after the short-gap header, got {other:?}"),
        };
        (visible_ix, row_ix)
    });
    scroll_collapsed_visible_ix_to_center(cx, &view, target_visible_ix);

    let tracked_visible_ix_before = cx.update(|_window, app| {
        let pane = view.read(app).diff_renderer.read(app);
        collapsed_file_row_visible_ix(pane, tracked_row_ix)
    });
    let scroll_y_before = diff_scroll_offset_y(cx, &view);
    let row_top_before = diff_text_hitbox_top_for_visible_ix(
        cx,
        &view,
        tracked_visible_ix_before,
        DiffTextRegion::Inline,
    );

    cx.update(|_window, app| {
        let diff_renderer = view.read(app).diff_renderer.clone();
        diff_renderer.update(app, |pane, cx| {
            pane.collapsed_diff_reveal_hunk_short(second_hunk_src_ix, cx);
        });
    });
    draw_and_drain_test_window(cx);

    let tracked_visible_ix_after = cx.update(|_window, app| {
        let pane = view.read(app).diff_renderer.read(app);
        collapsed_file_row_visible_ix(pane, tracked_row_ix)
    });
    let row_top_after = diff_text_hitbox_top_for_visible_ix(
        cx,
        &view,
        tracked_visible_ix_after,
        DiffTextRegion::Inline,
    );
    let scroll_y_after = diff_scroll_offset_y(cx, &view);

    assert!(
        (scroll_y_after - scroll_y_before).abs() < 0.01,
        "expected short-gap merge to keep the inline diff scroll offset unchanged (before={scroll_y_before}, after={scroll_y_after})"
    );
    assert!(
        row_top_after > row_top_before,
        "expected the first visible row after a short-gap merge to move down when rows are inserted before it (before={row_top_before}, after={row_top_after})"
    );
}

/// The annotation column is painted before the text, so the horizontal range
/// has to include it: a line overflowing by less than the column's width used
/// to get no scrollbar, and the end of a longer one was out of reach.
fn assert_annotation_widens_horizontal_range(
    cx: &mut gpui::TestAppContext,
    repo_id: gitcomet_state::model::RepoId,
    diff_view: DiffViewMode,
) {
    let (store, events) = AppStore::new_test(Arc::new(TestBackend));
    let (view, cx) = cx.add_window_view(|window, cx| {
        super::super::GitCometView::new(store, events, None, window, cx)
    });
    let target = push_working_tree_full_file_horizontal_scroll_fixture_state(
        cx,
        &view,
        repo_id,
        &format!("annotate_hscroll_{diff_view:?}"),
        gitcomet_core::domain::DiffArea::Unstaged,
        diff_view,
        1,
        1,
        true,
        true,
    );
    set_diff_content_mode_for_test(cx, &view, DiffContentMode::Full);
    cx.update(|_window, app| {
        let diff_renderer = view.read(app).diff_renderer.clone();
        diff_renderer.update(app, |pane, cx| {
            pane.diff_view = diff_view;
            pane.annotate_enabled = true;
            cx.notify();
        });
    });
    draw_and_drain_test_window(cx);
    wait_for_main_pane_condition(
        cx,
        &view,
        "annotated full-file diff overflows",
        |pane| {
            pane.is_file_diff_view_active()
                && pane.file_diff_cache_target == Some(target.clone())
                && pane.file_diff_cache_inflight.is_none()
                && pane.diff_scroll.0.borrow().base_handle.max_offset().x > px(0.0)
        },
        |pane| {
            format!(
                "active={} target={:?} left_max={:?}",
                pane.is_file_diff_view_active(),
                pane.file_diff_cache_target,
                pane.diff_scroll.0.borrow().base_handle.max_offset(),
            )
        },
    );
    draw_and_drain_test_window(cx);

    let (content, annotation, viewport, max_x) = cx.update(|_window, app| {
        let percent = crate::ui_scale::UiScale::current(app).percent();
        let pane = view.read(app).diff_renderer.read(app);
        assert!(pane.annotation_active(), "{diff_view:?}: blame is on");
        let handle = pane.diff_scroll.0.borrow().base_handle.clone();
        (
            pane.diff_horizontal_content_width_for_column(
                crate::view::panes::diff::helpers::state::DiffHorizontalScrollColumn::Primary,
            ),
            pane.annotate_column_width_px(percent),
            handle.bounds().size.width,
            handle.max_offset().x,
        )
    });
    assert!(
        content > px(0.0) && viewport > px(0.0) && annotation > px(0.0),
        "{diff_view:?}: measured (content {content:?}, viewport {viewport:?}, annotation {annotation:?})"
    );
    assert!(
        max_x + viewport >= content + annotation - px(1.0),
        "{diff_view:?}: the range must reach the end of the longest line past the annotation \
         column (max offset {max_x:?}, viewport {viewport:?}, content {content:?}, annotation {annotation:?})"
    );
}

#[gpui::test]
fn inline_annotate_widens_the_horizontal_range(cx: &mut gpui::TestAppContext) {
    assert_annotation_widens_horizontal_range(
        cx,
        gitcomet_state::model::RepoId(970),
        DiffViewMode::Inline,
    );
}

#[gpui::test]
fn split_annotate_widens_the_horizontal_range(cx: &mut gpui::TestAppContext) {
    assert_annotation_widens_horizontal_range(
        cx,
        gitcomet_state::model::RepoId(980),
        DiffViewMode::Split,
    );
}

// The change is on the first line, so loading does not scroll to it.
fn tall_split_diff_unified() -> String {
    let mut unified = "\
diff --git a/src/paging.rs b/src/paging.rs
index 1111111..2222222 100644
--- a/src/paging.rs
+++ b/src/paging.rs
@@ -1,200 +1,200 @@
-old first line
+new first line
"
    .to_string();
    for ix in 1..200 {
        unified.push_str(&format!(" context {ix}\n"));
    }
    unified
}

/// A split diff taller than the pane, focused, with scroll sync off so each
/// column moves only when written to.
fn show_focused_tall_split_diff(
    cx: &mut gpui::VisualTestContext,
    view: &gpui::Entity<super::super::GitCometView>,
    repo_id: gitcomet_state::model::RepoId,
    fixture_name: &str,
) {
    cx.simulate_resize(gpui::size(px(900.0), px(420.0)));
    push_file_patch_diff_state_with_rev(
        cx,
        view,
        repo_id,
        fixture_name,
        tall_split_diff_unified(),
        1,
    );
    set_diff_scroll_sync_for_test(cx, view, DiffScrollSync::None);
    cx.update(|window, app| {
        view.update(app, |this, cx| {
            this.set_diff_view_mode(DiffViewMode::Split, cx)
        });
        let diff_renderer = view.read(app).diff_renderer.clone();
        diff_renderer.update(app, |pane, cx| {
            window.focus(&pane.diff_panel_focus_handle, cx)
        });
    });
    wait_for_main_pane_condition(
        cx,
        view,
        "both split columns overflow vertically",
        |pane| {
            pane.diff_view == DiffViewMode::Split
                && uniform_list_max_offset(&pane.diff_scroll).height > px(0.0)
                && uniform_list_max_offset(&pane.diff_split_right_scroll).height > px(0.0)
        },
        |pane| {
            (
                pane.diff_view,
                uniform_list_max_offset(&pane.diff_scroll),
                uniform_list_max_offset(&pane.diff_split_right_scroll),
            )
        },
    );
}

#[gpui::test]
fn page_keys_scroll_both_columns_of_a_split_diff(cx: &mut gpui::TestAppContext) {
    let (store, events) = AppStore::new_test(Arc::new(TestBackend));
    let (view, cx) = cx.add_window_view(|window, cx| {
        super::super::GitCometView::new(store, events, None, window, cx)
    });
    show_focused_tall_split_diff(
        cx,
        &view,
        gitcomet_state::model::RepoId(9171),
        "page_keys_split",
    );

    cx.simulate_keystrokes("pagedown");
    draw_and_drain_test_window(cx);
    let (left, right, page) = cx.update(|_, app| {
        let pane = view.read(app).diff_renderer.read(app);
        let left = pane.diff_scroll.0.borrow().base_handle.clone();
        (
            left.offset().y,
            uniform_list_offset(&pane.diff_split_right_scroll).y,
            left.bounds().size.height * 0.9,
        )
    });
    assert_eq!(
        left, -page,
        "PageDown moves the primary column by 90% of its height"
    );
    assert_eq!(
        right, left,
        "the other column moves with it, scroll sync off"
    );

    cx.simulate_keystrokes("pageup");
    draw_and_drain_test_window(cx);
    cx.update(|_, app| {
        let pane = view.read(app).diff_renderer.read(app);
        assert_eq!(uniform_list_offset(&pane.diff_scroll).y, px(0.0));
        assert_eq!(
            uniform_list_offset(&pane.diff_split_right_scroll).y,
            px(0.0)
        );
    });
}

#[gpui::test]
fn a_restored_review_position_puts_both_columns_back(cx: &mut gpui::TestAppContext) {
    let (store, events) = AppStore::new_test(Arc::new(TestBackend));
    let (view, cx) = cx.add_window_view(|window, cx| {
        super::super::GitCometView::new(store, events, None, window, cx)
    });
    show_focused_tall_split_diff(
        cx,
        &view,
        gitcomet_state::model::RepoId(9172),
        "review_position_split",
    );

    let remembered = point(px(0.0), px(-240.0));
    cx.update(|_, app| {
        let diff_renderer = view.read(app).diff_renderer.clone();
        diff_renderer.update(app, |pane, _| {
            set_uniform_list_offset(&pane.diff_scroll, remembered);
            pane.remember_review_position();
            reset_uniform_list_offsets(&[&pane.diff_scroll, &pane.diff_split_right_scroll]);

            assert!(pane.restore_review_position());
            assert_eq!(uniform_list_offset(&pane.diff_scroll), remembered);
            assert_eq!(
                uniform_list_offset(&pane.diff_split_right_scroll),
                remembered
            );
        });
    });
}

const FILE_LINES: usize = 120;

fn fixture_text(first_line: &str) -> String {
    std::iter::once(first_line.to_string())
        .chain((2..=FILE_LINES).map(|n| format!("let value_{n} = {n};")))
        .map(|line| format!("{line}\n"))
        .collect()
}

struct AddedFileEnd {
    last_row_bottom: Pixels,
    body_bottom: Pixels,
    horizontal_range: Pixels,
}

fn show_added_file_scrolled_to_its_end(
    cx: &mut gpui::VisualTestContext,
    view: &gpui::Entity<super::super::GitCometView>,
    repo_id: gitcomet_state::model::RepoId,
    fixture_name: &str,
    diff_view: DiffViewMode,
    first_line: &str,
) -> AddedFileEnd {
    let new_text = fixture_text(first_line);
    let added: String = new_text.lines().map(|line| format!("+{line}\n")).collect();
    let unified = format!(
        "\
diff --git a/src/added.rs b/src/added.rs
new file mode 100644
index 0000000..2222222
--- /dev/null
+++ b/src/added.rs
@@ -0,0 +1,{FILE_LINES} @@
{added}"
    );
    let target = push_regular_diff_content_mode_state(
        cx,
        view,
        repo_id,
        fixture_name,
        PathBuf::from("src/added.rs"),
        unified,
        String::new(),
        new_text,
    );
    set_diff_content_mode_for_test(cx, view, DiffContentMode::Full);
    cx.update(|_window, app| {
        let diff_renderer = view.read(app).diff_renderer.clone();
        diff_renderer.update(app, |pane, cx| {
            pane.diff_view = diff_view;
            cx.notify();
        });
    });
    wait_for_main_pane_condition(
        cx,
        view,
        "the added file's rows are built",
        |pane| {
            pane.is_file_diff_view_active()
                && pane.file_diff_cache_target == Some(target.clone())
                && pane.diff_visible_len() == FILE_LINES
        },
        |pane| {
            (
                pane.is_file_diff_view_active(),
                pane.file_diff_cache_target.clone(),
                pane.diff_visible_len(),
            )
        },
    );

    let last_ix = FILE_LINES - 1;
    cx.update(|_window, app| {
        let diff_renderer = view.read(app).diff_renderer.clone();
        diff_renderer.update(app, |pane, cx| {
            pane.scroll_diff_to_item_strict(last_ix, gpui::ScrollStrategy::Bottom);
            cx.notify();
        });
    });
    draw_and_drain_test_window(cx);
    draw_and_drain_test_window(cx);

    let region = match diff_view {
        DiffViewMode::Inline => DiffTextRegion::Inline,
        DiffViewMode::Split => DiffTextRegion::SplitRight,
    };
    let (last_row_bottom, horizontal_range) = cx.update(|_window, app| {
        let pane = view.read(app).diff_renderer.read(app);
        let row = pane
            .diff_text_hitboxes
            .get(&(last_ix, region))
            .unwrap_or_else(|| panic!("the last row ({last_ix}, {region:?}) is painted"));
        let handle = match diff_view {
            DiffViewMode::Inline => &pane.diff_scroll,
            DiffViewMode::Split => &pane.diff_split_right_scroll,
        };
        (
            row.bounds.bottom(),
            handle.0.borrow().base_handle.max_offset().x,
        )
    });
    AddedFileEnd {
        last_row_bottom,
        body_bottom: debug_selector_bounds(cx, "diff_body_container").bottom(),
        horizontal_range,
    }
}

fn assert_added_file_that_fits_reaches_the_bottom_of_the_diff(
    cx: &mut gpui::TestAppContext,
    repo_id: gitcomet_state::model::RepoId,
    diff_view: DiffViewMode,
) {
    let (store, events) = AppStore::new_test(Arc::new(TestBackend));
    let (view, cx) = cx.add_window_view(|window, cx| {
        super::super::GitCometView::new(store, events, None, window, cx)
    });
    let end = show_added_file_scrolled_to_its_end(
        cx,
        &view,
        repo_id,
        &format!("added_file_fits_{diff_view:?}"),
        diff_view,
        "let value_1 = 1;",
    );

    assert_eq!(
        end.horizontal_range,
        px(0.0),
        "{diff_view:?}: every line fits, so there is nothing to scroll sideways"
    );
    assert!(
        pixel_delta(end.last_row_bottom, end.body_bottom) < 1.0,
        "{diff_view:?}: the last row ends at {:?}, leaving a strip above the diff's bottom at {:?}",
        end.last_row_bottom,
        end.body_bottom
    );
}

#[gpui::test]
fn inline_added_file_that_fits_reaches_the_bottom_of_the_diff(cx: &mut gpui::TestAppContext) {
    assert_added_file_that_fits_reaches_the_bottom_of_the_diff(
        cx,
        gitcomet_state::model::RepoId(7311),
        DiffViewMode::Inline,
    );
}

#[gpui::test]
fn split_added_file_that_fits_reaches_the_bottom_of_the_diff(cx: &mut gpui::TestAppContext) {
    assert_added_file_that_fits_reaches_the_bottom_of_the_diff(
        cx,
        gitcomet_state::model::RepoId(7312),
        DiffViewMode::Split,
    );
}

fn assert_added_file_too_wide_keeps_its_last_row_above_the_scrollbar(
    cx: &mut gpui::TestAppContext,
    repo_id: gitcomet_state::model::RepoId,
    diff_view: DiffViewMode,
    scrollbar: &'static str,
) {
    let (store, events) = AppStore::new_test(Arc::new(TestBackend));
    let (view, cx) = cx.add_window_view(|window, cx| {
        super::super::GitCometView::new(store, events, None, window, cx)
    });
    let end = show_added_file_scrolled_to_its_end(
        cx,
        &view,
        repo_id,
        &format!("added_file_too_wide_{diff_view:?}"),
        diff_view,
        &format!("let wide = \"{}\";", "inline_payload_".repeat(180)),
    );

    assert!(
        end.horizontal_range > px(0.0),
        "{diff_view:?}: the first line is wider than the pane"
    );
    let scrollbar_top = debug_selector_bounds(cx, scrollbar).top();
    assert!(
        pixel_delta(end.last_row_bottom, scrollbar_top) < 1.0,
        "{diff_view:?}: the last row ends at {:?}, not just above the scrollbar at {scrollbar_top:?}",
        end.last_row_bottom
    );
}

#[gpui::test]
fn inline_added_file_too_wide_keeps_its_last_row_above_the_scrollbar(
    cx: &mut gpui::TestAppContext,
) {
    assert_added_file_too_wide_keeps_its_last_row_above_the_scrollbar(
        cx,
        gitcomet_state::model::RepoId(7313),
        DiffViewMode::Inline,
        "diff_hscrollbar",
    );
}

#[gpui::test]
fn split_added_file_too_wide_keeps_its_last_row_above_the_scrollbar(cx: &mut gpui::TestAppContext) {
    assert_added_file_too_wide_keeps_its_last_row_above_the_scrollbar(
        cx,
        gitcomet_state::model::RepoId(7314),
        DiffViewMode::Split,
        "diff_split_right_hscrollbar",
    );
}

#[gpui::test]
fn split_file_too_wide_only_on_its_old_side_keeps_both_columns_level_above_the_scrollbar(
    cx: &mut gpui::TestAppContext,
) {
    let (store, events) = AppStore::new_test(Arc::new(TestBackend));
    let (view, cx) = cx.add_window_view(|window, cx| {
        super::super::GitCometView::new(store, events, None, window, cx)
    });
    let wide = format!("let wide = \"{}\";", "inline_payload_".repeat(180));
    let target = push_regular_diff_content_mode_state(
        cx,
        &view,
        gitcomet_state::model::RepoId(7315),
        "split_old_side_too_wide",
        PathBuf::from("src/narrowed.rs"),
        format!(
            "\
diff --git a/src/narrowed.rs b/src/narrowed.rs
index 1111111..2222222 100644
--- a/src/narrowed.rs
+++ b/src/narrowed.rs
@@ -1,2 +1,2 @@
-{wide}
+let value_1 = 1;
 let value_2 = 2;
"
        ),
        fixture_text(&wide),
        fixture_text("let value_1 = 1;"),
    );
    set_diff_content_mode_for_test(cx, &view, DiffContentMode::Full);
    cx.update(|_window, app| {
        let diff_renderer = view.read(app).diff_renderer.clone();
        diff_renderer.update(app, |pane, cx| {
            pane.diff_view = DiffViewMode::Split;
            cx.notify();
        });
    });
    wait_for_main_pane_condition(
        cx,
        &view,
        "the old side's wide line overflows its column",
        |pane| {
            pane.is_file_diff_view_active()
                && pane.file_diff_cache_target == Some(target.clone())
                && pane.diff_visible_len() >= FILE_LINES
                && pane.diff_scroll.0.borrow().base_handle.max_offset().x > px(0.0)
        },
        |pane| {
            (
                pane.is_file_diff_view_active(),
                pane.diff_visible_len(),
                pane.diff_scroll.0.borrow().base_handle.max_offset(),
                pane.diff_split_right_scroll
                    .0
                    .borrow()
                    .base_handle
                    .max_offset(),
            )
        },
    );

    let last_ix = cx.update(|_window, app| {
        let diff_renderer = view.read(app).diff_renderer.clone();
        diff_renderer.update(app, |pane, cx| {
            let last_ix = pane.diff_visible_len() - 1;
            pane.scroll_diff_to_item_strict(last_ix, gpui::ScrollStrategy::Bottom);
            cx.notify();
            last_ix
        })
    });
    draw_and_drain_test_window(cx);
    draw_and_drain_test_window(cx);

    let (old_bottom, new_bottom, new_range) = cx.update(|_window, app| {
        let pane = view.read(app).diff_renderer.read(app);
        let bottom = |region: DiffTextRegion| {
            pane.diff_text_hitboxes
                .get(&(last_ix, region))
                .unwrap_or_else(|| panic!("the last row ({last_ix}, {region:?}) is painted"))
                .bounds
                .bottom()
        };
        (
            bottom(DiffTextRegion::SplitLeft),
            bottom(DiffTextRegion::SplitRight),
            pane.diff_split_right_scroll
                .0
                .borrow()
                .base_handle
                .max_offset()
                .x,
        )
    });
    assert_eq!(new_range, px(0.0), "the new side fits its column");
    let scrollbar_top = debug_selector_bounds(cx, "diff_split_left_hscrollbar").top();
    assert!(
        pixel_delta(old_bottom, scrollbar_top) < 1.0,
        "the old side's last row ends at {old_bottom:?}, not just above its scrollbar at {scrollbar_top:?}"
    );
    assert!(
        pixel_delta(new_bottom, old_bottom) < 1.0,
        "the new side's last row ends at {new_bottom:?}, not level with the old side's at {old_bottom:?}"
    );
}

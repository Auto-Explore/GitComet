use super::*;
use crate::view::GitCometView;
use crate::view::test_support::{diff_renderer, marker_tick_centers};
use gitcomet_ui_kit::test_support::{TestWindows as _, VisualTestContext};
use gpui::{Entity, Modifiers, MouseButton, TestAppContext, point};

const BASE: &str = "conflict_base_scrollbar";
const LOCAL: &str = "conflict_ours_scrollbar";
const REMOTE: &str = "conflict_theirs_scrollbar";
const SHARED: &str = "conflict_resolver_diff_scrollbar";
const LEFT: &str = "conflict_diff_left_scrollbar";
const RIGHT: &str = "conflict_diff_right_scrollbar";

fn sparse_merge(
    cx: &mut TestAppContext,
) -> (
    tempfile::TempDir,
    Entity<GitCometView>,
    &mut VisualTestContext,
) {
    use std::fmt::Write;
    let (store, events) = AppStore::new_test(Arc::new(TestBackend));
    let (view, cx) = cx.open_view(|window, cx| GitCometView::new(store, events, None, window, cx));
    let dir = tempfile::tempdir().unwrap();
    let path = std::path::Path::new("source.txt");
    let (mut base, mut local, mut remote, mut current) =
        (String::new(), String::new(), String::new(), String::new());
    for row in 0..8200 {
        let line = format!("source line {row}");
        let ours = format!("local line {row}");
        let theirs = format!("remote line {row}");
        writeln!(base, "{line}").unwrap();
        let change = matches!(row, 36 | 4000 | 7700);
        let left = if change || matches!(row, 3 | 800) {
            &ours
        } else {
            &line
        };
        let right = if change || matches!(row, 9 | 5000) {
            &theirs
        } else {
            &line
        };
        writeln!(local, "{left}").unwrap();
        writeln!(remote, "{right}").unwrap();
        if change {
            writeln!(
                current,
                "<<<<<<< ours\n{ours}\n=======\n{theirs}\n>>>>>>> theirs"
            )
            .unwrap();
        } else {
            writeln!(current, "{}", if left == &line { right } else { left }).unwrap();
        }
    }
    std::fs::write(dir.path().join(path), &current).unwrap();
    super::navigation_and_search::seed_unresolved_conflict_state(
        cx,
        &view,
        gitcomet_state::model::RepoId(201),
        dir.path(),
        path,
        &base,
        &local,
        &remote,
        &current,
    );
    let pane = diff_renderer(cx, &view);
    cx.update(|window, app| {
        window.activate_window();
        pane.update(app, |pane, cx| {
            pane.conflict_resolver_set_view_mode(ConflictResolverViewMode::ThreeWay, cx);
            if pane.conflict_resolver.collapse_context {
                pane.conflict_resolver_toggle_collapse_context(cx);
            }
            cx.notify();
        });
    });
    wait_for_main_pane_condition_with_timeout(
        cx,
        &view,
        "merge marker geometry",
        BACKGROUND_SYNTAX_MAIN_PANE_WAIT_TIMEOUT,
        |pane| {
            pane.marker_spans().is_some_and(|spans| spans.len() == 7)
                && pane.conflict_resolver.three_way_visible_len() == 8200
                && scroll_handle_max_offset(&pane.conflict_resolved_output_editor_scroll).height
                    > px(400.)
        },
        |pane| {
            format!(
                "rows={} output={:?} targets={:?} edits={:?}",
                pane.conflict_resolver.three_way_visible_len(),
                scroll_handle_max_offset(&pane.conflict_resolved_output_editor_scroll),
                pane.conflict_resolver.nav_targets,
                pane.marker_spans()
            )
        },
    );
    set_diff_scroll_sync_for_test(cx, &view, DiffScrollSync::None);
    pane.update(cx, |pane, cx| {
        reset_conflict_scroll_matrix_offsets(pane);
        cx.notify();
    });
    draw_and_drain_test_window(cx);
    (dir, view, cx)
}

fn edge(cx: &mut VisualTestContext, id: &'static str, below: bool) {
    let bar = cx.debug_bounds(id).unwrap();
    cx.simulate_click(
        point(
            bar.left() + px(15.),
            if below {
                bar.bottom() - px(6.)
            } else {
                bar.top() + px(6.)
            },
        ),
        Modifiers::default(),
    );
    draw_and_drain_test_window(cx);
    draw_and_drain_test_window(cx);
}

#[gpui::test]
fn independent_merge_scrolls_and_conflict_navigation_reach_the_correct_panes(
    cx: &mut TestAppContext,
) {
    let (_dir, view, cx) = sparse_merge(cx);
    let pane = diff_renderer(cx, &view);
    for id in [BASE, LOCAL, REMOTE] {
        assert_eq!(cx.debug_bounds(id).unwrap().size.width, px(20.));
        assert_eq!(marker_tick_centers(cx, id).len(), 3, "{id}");
    }
    assert!(cx.debug_bounds(SHARED).is_none());
    let local = cx.debug_bounds(LOCAL).unwrap();
    let before = read_conflict_scroll_snapshot(cx, &view);
    cx.simulate_click(
        point(local.left() + px(10.), local.bottom() - px(20.)),
        Modifiers::default(),
    );
    draw_and_drain_test_window(cx);
    let moved = read_conflict_scroll_snapshot(cx, &view);
    assert!(moved.ours < before.ours);
    assert_eq!(
        moved,
        ConflictScrollSnapshot {
            ours: moved.ours,
            ..before
        }
    );
    let ticks = marker_tick_centers(cx, REMOTE);
    cx.simulate_click(ticks[0], Modifiers::default());
    draw_and_drain_test_window(cx);
    let local_change = read_conflict_scroll_snapshot(cx, &view);
    assert!(local_change.ours > moved.ours);
    assert_eq!(local_change.output, moved.output);
    cx.update(|_, app| {
        assert_eq!(
            pane.read(app).conflict_resolver.selected_nav_target_index(),
            Some(0)
        )
    });
    edge(cx, REMOTE, true);
    let jumped = read_conflict_scroll_snapshot(cx, &view);
    assert!(
        jumped.base < px(-50_000.) && jumped.output < px(-50_000.),
        "{jumped:?}"
    );
    assert_eq!(jumped.base, jumped.ours);
    assert_eq!(jumped.base, jumped.theirs);
    cx.update(|_, app| {
        let state = &pane.read(app).conflict_resolver;
        assert_eq!(state.selected_nav_target_index(), Some(4));
        assert_eq!(state.active_conflict, Some(1));
    });
    edge(cx, BASE, false);
    cx.update(|_, app| assert_eq!(pane.read(app).conflict_resolver.active_conflict, Some(0)));
    let back = read_conflict_scroll_snapshot(cx, &view);
    assert!(
        back.base > jumped.base && back.output > jumped.output,
        "{back:?}"
    );
    let tick = *marker_tick_centers(cx, LOCAL).last().unwrap();
    cx.simulate_click(tick, Modifiers::default());
    draw_and_drain_test_window(cx);
    cx.update(|_, app| assert_eq!(pane.read(app).conflict_resolver.active_conflict, Some(0)));
}

fn assert_source_headers_aligned(
    cx: &mut VisualTestContext,
    view: &Entity<GitCometView>,
    three_way: bool,
) {
    let source = if three_way {
        "conflict_header_base"
    } else {
        "conflict_header_ours"
    };
    let renderer = diff_renderer(cx, view);
    let columns = cx.update(|_, app| {
        let pane = renderer.read(app);
        let bounds =
            |scroll: &gpui::UniformListScrollHandle| scroll.0.borrow().base_handle.bounds();
        [
            (source, bounds(&pane.conflict_resolver_diff_scroll)),
            (
                "conflict_header_ours",
                bounds(&pane.conflict_preview_ours_scroll),
            ),
            (
                "conflict_header_theirs",
                bounds(&pane.conflict_preview_theirs_scroll),
            ),
        ]
    });
    let shared = cx.debug_bounds(SHARED);
    for (ix, (name, body)) in columns.into_iter().enumerate() {
        if ix == 1 && !three_way {
            continue;
        }
        let label = cx.debug_bounds(name).expect("source header");
        assert!(
            (label.left() - body.left()).abs() <= px(1.),
            "{label:?} {body:?}"
        );
        if shared.is_some() {
            assert!(
                (label.right() - body.right()).abs() <= px(1.),
                "{label:?} {body:?}"
            );
        }
    }
}

#[gpui::test]
fn merge_maps_follow_two_and_three_way_scrollbars_and_release_their_gutters(
    cx: &mut TestAppContext,
) {
    let (_dir, view, cx) = sparse_merge(cx);
    let pane = diff_renderer(cx, &view);
    let right = cx.debug_bounds(REMOTE).unwrap().right();
    assert_source_headers_aligned(cx, &view, true);
    set_diff_scroll_sync_for_test(cx, &view, DiffScrollSync::Vertical);
    assert_source_headers_aligned(cx, &view, true);
    for id in [BASE, LOCAL, REMOTE] {
        assert!(cx.debug_bounds(id).is_none());
    }
    let shared = cx.debug_bounds(SHARED).unwrap();
    assert_eq!(shared.size.width, px(20.));
    assert_eq!(shared.right(), right);
    let start = point(shared.left() + px(10.), shared.top() + px(24.));
    let bottom = point(start.x, shared.bottom());
    cx.simulate_mouse_down(start, MouseButton::Left, Modifiers::default());
    cx.simulate_mouse_move(bottom, Some(MouseButton::Left), Modifiers::default());
    draw_and_drain_test_window(cx);
    let moved = read_conflict_scroll_snapshot(cx, &view);
    assert!(moved.base < px(0.), "{moved:?}");
    assert_eq!((moved.base, moved.base), (moved.ours, moved.theirs));
    cx.advance_clock(std::time::Duration::from_millis(32));
    cx.update(|window, app| window.run_next_frame_callbacks(app));
    cx.run_until_parked();
    let held = read_conflict_scroll_snapshot(cx, &view);
    assert!(held.base < moved.base);
    assert_eq!((held.base, held.base), (held.ours, held.theirs));
    assert_eq!(held.output, moved.output);
    cx.simulate_mouse_up(bottom, MouseButton::Left, Modifiers::default());
    pane.update(cx, |pane, cx| {
        pane.conflict_resolver_set_view_mode(ConflictResolverViewMode::TwoWayDiff, cx)
    });
    draw_and_drain_test_window(cx);
    assert_eq!(cx.debug_bounds(SHARED).unwrap().size.width, px(20.));
    assert_source_headers_aligned(cx, &view, false);
    set_diff_scroll_sync_for_test(cx, &view, DiffScrollSync::Horizontal);
    assert_source_headers_aligned(cx, &view, false);
    assert!(cx.debug_bounds(SHARED).is_none());
    for id in [LEFT, RIGHT] {
        assert_eq!(cx.debug_bounds(id).unwrap().size.width, px(20.));
    }
    let with_map = cx.update(|_, app| {
        pane.read(app)
            .conflict_resolver_diff_scroll
            .0
            .borrow()
            .base_handle
            .bounds()
            .size
            .width
    });
    cx.update(|_, app| gitcomet_ui_kit::globals::set(app, crate::session_ui::ShowMarkerMap(false)));
    draw_and_drain_test_window(cx);
    assert_source_headers_aligned(cx, &view, false);
    for id in [LEFT, RIGHT] {
        assert_eq!(cx.debug_bounds(id).unwrap().size.width, px(16.));
    }
    cx.update(|_, app| {
        let pane = pane.read(app);
        assert!(pane.marker_spans().is_none());
        let plain = pane
            .conflict_resolver_diff_scroll
            .0
            .borrow()
            .base_handle
            .bounds()
            .size
            .width;
        // The 16px scrollbar takes the 20px map's place.
        assert_eq!(plain, with_map + px(20.) - px(16.));
    });
}

#[gpui::test]
fn warmed_merge_maps_reuse_the_projection_without_allocations(cx: &mut TestAppContext) {
    crate::perf_alloc::in_allocation_test_process(
        concat!(
            module_path!(),
            "::warmed_merge_maps_reuse_the_projection_without_allocations"
        ),
        || {
            let (_dir, view, cx) = sparse_merge(cx);
            let pane = diff_renderer(cx, &view);
            edge(cx, REMOTE, true);
            cx.update(|_, app| pane.read(app).assert_merge_map_allocations());
        },
    );
}

#[gpui::test]
fn resolving_and_folding_changes_refreshes_the_map_and_cancels_stale_clicks(
    cx: &mut TestAppContext,
) {
    let (_dir, view, cx) = sparse_merge(cx);
    let pane = diff_renderer(cx, &view);
    let bar = cx.debug_bounds(BASE).unwrap();
    let dot = point(bar.left() + px(15.), bar.bottom() - px(6.));
    cx.simulate_mouse_down(dot, MouseButton::Left, Modifiers::default());
    pane.update(cx, |pane, cx| {
        pane.conflict_resolver_pick_at(1, crate::view::conflict_resolver::ConflictChoice::Ours, cx);
        pane.conflict_jump_to_nav_target(2, cx);
    });
    draw_and_drain_test_window(cx);
    draw_and_drain_test_window(cx);
    let before = read_conflict_scroll_snapshot(cx, &view);
    cx.simulate_mouse_up(dot, MouseButton::Left, Modifiers::default());
    draw_and_drain_test_window(cx);
    assert_eq!(read_conflict_scroll_snapshot(cx, &view), before);
    edge(cx, BASE, true);
    cx.update(|_, app| {
        let state = &pane.read(app).conflict_resolver;
        assert!(!state.nav_targets[4].unresolved);
        assert_eq!(state.selected_nav_target_index(), Some(6));
    });
    pane.update(cx, |pane, cx| {
        pane.conflict_resolver_toggle_hide_resolved(cx);
        pane.conflict_resolver_toggle_collapse_context(cx);
    });
    draw_and_drain_test_window(cx);
    draw_and_drain_test_window(cx);
    cx.update(|_, app| {
        let pane = pane.read(app);
        let state = &pane.conflict_resolver;
        let edits = pane.marker_spans().unwrap();
        assert_eq!(edits.len(), 7);
        assert!(edits[6].first < 100);
        for (marker, conflict) in [(2, 0), (4, 1), (6, 2)] {
            assert_eq!(
                Some(edits[marker].first),
                state.visible_index_for_conflict(conflict)
            );
        }
    });
}

#[gpui::test]
fn read_only_conflict_comparisons_use_the_split_row_projection(cx: &mut TestAppContext) {
    let (store, events) = AppStore::new_test(Arc::new(TestBackend));
    let (view, cx) = cx.open_view(|window, cx| GitCometView::new(store, events, None, window, cx));
    let repo_id = gitcomet_state::model::RepoId(202);
    let fixture = SyntheticLargeConflictFixture::new("compare_markers", "compare.txt", 1000, 12);
    fixture.write();
    view.update(cx, |this, cx| {
        let repo = conflict_compare_repo_state(
            repo_id,
            &fixture.workdir,
            &fixture.file_rel,
            &fixture.base_text,
            &fixture.ours_text,
            &fixture.theirs_text,
            &fixture.current_text,
        );
        push_test_state(this, app_state_with_repo(repo, repo_id), cx);
    });
    wait_for_main_pane_condition(
        cx,
        &view,
        "read-only compare markers",
        |pane| pane.marker_spans().is_some_and(|spans| spans.len() == 12),
        |pane| {
            format!(
                "rows={} edits={:?}",
                pane.conflict_resolver.two_way_split_visible_len(),
                pane.marker_spans()
            )
        },
    );
    draw_and_drain_test_window(cx);
    let id = "conflict_compare_scrollbar";
    let bar = cx.debug_bounds(id).unwrap();
    assert_eq!(bar.size.width, px(20.));
    let pane = diff_renderer(cx, &view);
    let last = cx.update(|_, app| {
        let pane = pane.read(app);
        let state = &pane.conflict_resolver;
        let projection = state.two_way_split_projection().unwrap();
        let edits = pane.marker_spans().unwrap();
        for (i, marker) in edits.iter().enumerate() {
            assert_eq!(projection.visible_index_for_conflict(i), Some(marker.first));
        }
        edits.last().unwrap().top
    });
    let ticks = marker_tick_centers(cx, id);
    assert_eq!(ticks.len(), 12);
    cx.simulate_click(*ticks.last().unwrap(), Modifiers::default());
    draw_and_drain_test_window(cx);
    cx.update(|_, app| {
        let pane = pane.read(app);
        let offset = -uniform_list_offset(&pane.diff_scroll).y;
        assert!(offset > px(0.));
        let position = last - offset;
        assert!(
            position >= px(0.) && position < bar.size.height,
            "last marker at {position:?} outside viewport"
        );
    });
}

#[gpui::test]
fn clicking_a_reopened_automatic_change_selects_its_plan_block_for_the_next_pick(
    cx: &mut TestAppContext,
) {
    let (_dir, view, cx) = sparse_merge(cx);
    let pane = diff_renderer(cx, &view);
    pane.update(cx, |pane, cx| {
        pane.conflict_jump_to_nav_target(0, cx);
        assert!(pane.conflict_resolver.active_conflict.is_none());
        assert_eq!(pane.conflict_resolver.selected_nav_target_index(), Some(0));
        pane.conflict_resolver_unresolve_active_conflict(cx);
    });
    publish_conflict_actions(cx, &view);
    pane.update(cx, |pane, cx| {
        let target = &pane.conflict_resolver.nav_targets[0];
        assert!(target.unresolved);
        assert_eq!(target.display_conflict_index, Some(0));
        pane.conflict_jump_to_nav_target(2, cx);
        assert_eq!(pane.conflict_resolver.active_conflict, Some(1));
        reset_conflict_scroll_matrix_offsets(pane);
        cx.notify();
    });
    draw_and_drain_test_window(cx);
    let tick = marker_tick_centers(cx, BASE)[0];
    cx.simulate_click(tick, Modifiers::default());
    draw_and_drain_test_window(cx);
    pane.update(cx, |pane, cx| {
        assert_eq!(pane.conflict_resolver.selected_nav_target_index(), Some(0));
        assert_eq!(pane.conflict_resolver.active_conflict, Some(0));
        pane.conflict_resolver_pick_active_conflict(
            crate::view::conflict_resolver::ConflictChoice::Theirs,
            cx,
        );
        assert!(!pane.conflict_resolver.nav_targets[0].unresolved);
        assert!(pane.conflict_resolver.nav_targets[2].unresolved);
    });
    publish_conflict_actions(cx, &view);
    cx.update(|_, app| {
        let targets = &pane.read(app).conflict_resolver.nav_targets;
        assert!(!targets[0].unresolved);
        assert_eq!(targets[0].display_conflict_index, None);
        assert!(targets[2].unresolved);
        assert_eq!(targets[2].display_conflict_index, Some(0));
    });
}

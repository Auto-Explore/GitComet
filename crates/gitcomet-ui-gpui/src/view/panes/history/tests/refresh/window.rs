use super::*;
use gitcomet_core::history_index::{HISTORY_BLOCK_SIZE as BLOCK, HistoryRange};

fn graph_bytes(rows: &[history_graph::GraphRow]) -> usize {
    std::mem::size_of_val(rows)
        + rows
            .iter()
            .map(|row| {
                [&row.lanes_now, &row.lanes_next]
                    .into_iter()
                    .filter(|lanes| lanes.spilled())
                    .map(|lanes| lanes.capacity() * std::mem::size_of::<history_graph::LanePaint>())
                    .sum::<usize>()
            })
            .sum::<usize>()
}

#[gpui::test]
fn indexed_window_shares_only_displayed_geometry_when_text_arrives_late(
    cx: &mut gpui::TestAppContext,
) {
    const WIDTH: usize = 32;
    const BOUNDARY: usize = 3 * BLOCK;
    const DISPLAY: std::ops::Range<usize> = 2 * BLOCK..4 * BLOCK;
    let (index, commits) = indexed_fixture_with_width(6 * BLOCK, WIDTH, false);
    let (view, cx, mut state, store) =
        mount(cx, Arc::new(log_page(commits[..BLOCK].to_vec(), None)));
    install_index(&mut state, index.clone());
    let load = |state: &mut AppState, start| {
        let indexed = &mut state.repos[0].history_state.indexed;
        indexed.range_index = Some(index.clone());
        indexed.ranges.insert(
            start,
            Arc::new(HistoryRange {
                body_previews: None,
                snapshot: index.snapshot.clone(),
                start,
                commits: commits[start..start + BLOCK].to_vec(),
            }),
        );
        indexed.rev += 1;
    };
    for start in [0, BLOCK, 2 * BLOCK, 4 * BLOCK] {
        load(&mut state, start);
    }
    let publish = |cx: &mut gpui::VisualTestContext, state: &AppState| {
        let snapshot = Arc::new(state.clone());
        store.replace_snapshot_for_test(snapshot.clone());
        set_history_view_state_for_tests(cx, &view, snapshot);
    };
    publish(cx, &state);
    wait_until(cx, "indexed viewport", |cx| {
        cx.debug_bounds("indexed_history_viewport").is_some()
    });
    let history = cx.update(|_, app| view.read(app).main_pane.read(app).history_view.clone());
    cx.update(|window, app| {
        history.update(app, |history, cx| {
            history.history_highlight_commit_chain = true;
            let mut scroll = history.scroll_interaction.borrow_mut();
            let logical = scroll.logical.as_mut().unwrap();
            let top = history.indexed.plan.list_ix_for_visible(BOUNDARY - 8);
            logical.viewport = logical.height * 39.0;
            logical.set_position(top as f64 * logical.height);
            assert_eq!(logical.visible_range().len(), 40);
            drop(scroll);
            history.prepare_indexed_window(cx);
        });
        window.refresh();
        let _ = window.draw(app);
    });
    let current = |cx: &mut gpui::VisualTestContext| {
        cx.update(|_, app| history.read(app).indexed.window.clone())
    };
    wait_until(cx, "block boundary without text", |cx| {
        current(cx).is_some_and(|window| {
            window.start == DISPLAY.start
                && window.loaded.len() == DISPLAY.len()
                && window.loaded[BLOCK - 1]
                && !window.loaded[BLOCK]
        })
    });
    let first = current(cx).unwrap();
    assert!(!first.cache.base.row_vms[BLOCK - 1].author_run_interior);
    load(&mut state, BOUNDARY);
    publish(cx, &state);
    wait_until(cx, "late text and author initials", |cx| {
        current(cx).is_some_and(|window| {
            window.start == DISPLAY.start
                && window.loaded.len() == DISPLAY.len()
                && window.loaded.iter().all(|loaded| *loaded)
        })
    });
    let hydrated = current(cx).unwrap();
    assert!(
        hydrated
            .cache
            .base
            .row_vms
            .iter()
            .all(|row| row.author_run_interior)
    );
    let graph = cx.update(|_, app| {
        history
            .read(app)
            .indexed
            .presentation
            .as_ref()
            .unwrap()
            .graph
            .clone()
    });
    let cached = graph.cached_rows_for_test();
    let rows = &hydrated.cache.base.graph_rows;
    eprintln!(
        "painted={} retained={} displayed={} duplicate={} reused={}",
        cached.len(),
        graph_bytes(&cached),
        graph_bytes(rows),
        !Arc::ptr_eq(&cached, rows),
        Arc::ptr_eq(&first.cache.base.graph_rows, rows)
    );
    assert_eq!(cached.len(), DISPLAY.len());
    assert!(Arc::ptr_eq(&cached, rows));
    assert!(Arc::ptr_eq(&first.cache.base.graph_rows, rows));
    state.repos[0].history_state.selected_commit = Some(commits[BOUNDARY].id.clone());
    state.repos[0].history_state.selected_commit_rev += 1;
    publish(cx, &state);
    wait_until(cx, "selected lane after hydration", |cx| {
        current(cx).is_some_and(|window| window.selected_lane.is_some())
    });
    let selected = current(cx).unwrap();
    assert!(Arc::ptr_eq(&selected.cache.base.graph_rows, rows));
    let full = graph
        .window(0..commits.len(), &CancellationToken::new())
        .unwrap();
    assert_eq!(rows.as_ref(), &full.rows[DISPLAY]);
    assert_eq!(selected.labels.as_ref(), &full.labels[DISPLAY]);
    let lane = &selected.selected_lane.as_ref().unwrap().lane;
    for ix in [BLOCK - WIDTH, BLOCK, BLOCK + WIDTH] {
        assert_eq!(
            lane.primary_at(ix, rows[ix].node_col),
            Some(rows[ix].node_color_ix)
        );
    }
}

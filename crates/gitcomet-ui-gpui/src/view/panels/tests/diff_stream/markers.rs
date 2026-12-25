use super::*;
use gitcomet_core::domain::{Diff, FileDiffText};
use gitcomet_ui_kit::test_support::{TestWindows as _, VisualTestContext};
use gpui::{Entity, TestAppContext};

mod drag;
mod loading;

/// The content the map last drew: its start and its span.
pub(super) fn map_window(
    cx: &mut VisualTestContext,
    view: &Entity<GitCometView>,
) -> (gpui::Pixels, gpui::Pixels) {
    cx.update(|_, app| {
        view.read(app)
            .main_pane
            .read(app)
            .diff_stream
            .read(app)
            .map_window()
    })
    .unwrap()
}

/// Where the map draws content `offset` down the stream, as a fraction of
/// its track.
pub(super) fn map_fraction(
    cx: &mut VisualTestContext,
    view: &Entity<GitCometView>,
    offset: gpui::Pixels,
) -> f32 {
    let (start, span) = map_window(cx, view);
    (offset - start) / span
}

pub(super) fn painted_markers(cx: &mut VisualTestContext) -> Vec<f32> {
    let bar = cx.debug_bounds("diff_stream_scrollbar").unwrap();
    crate::view::test_support::marker_tick_centers(cx, "diff_stream_scrollbar")
        .into_iter()
        .map(|tick| (tick.y - bar.top() - px(12.)) / (bar.size.height - px(24.)))
        .collect()
}

fn mapped_viewports(cx: &mut TestAppContext, files: usize) -> f32 {
    let (view, cx) = viewport::files(cx, files);
    let viewport = cx.debug_bounds("diff_stream").unwrap().size.height;
    let (_, span) = map_window(cx, &view);
    span / viewport
}

#[gpui::test]
fn a_mid_sized_stream_maps_the_square_root_of_its_files_in_viewports(cx: &mut TestAppContext) {
    let mapped = mapped_viewports(cx, 49);
    assert!((mapped - 7.).abs() < 0.01, "{mapped}");
}

#[gpui::test]
fn a_large_stream_maps_at_most_ten_viewports(cx: &mut TestAppContext) {
    let mapped = mapped_viewports(cx, 248);
    assert!((mapped - 10.).abs() < 0.01, "{mapped}");
}

#[gpui::test]
fn one_sided_sections_get_a_background_only_in_mixed_lists(cx: &mut TestAppContext) {
    let (view, cx) = viewport::files(cx, 12);
    let paths = (0..12)
        .map(|ix| format!("dir/{ix:04}.txt"))
        .collect::<Vec<_>>();
    for kind in [FileStatusKind::Added, FileStatusKind::Deleted] {
        let mut state = previews::counted_stream(&paths, kind, 120);
        apply_state(cx, &view, state.clone());
        draw_and_drain_test_window(cx);
        assert_eq!(
            cx.debug_bounds("diff_stream_scrollbar").unwrap().size.width,
            px(16.)
        );
        let Loadable::Ready(status) = &mut Arc::make_mut(&mut state).repos[0].status else {
            unreachable!()
        };
        Arc::make_mut(&mut Arc::make_mut(status).unstaged)[11].kind = FileStatusKind::Modified;
        apply_state(cx, &view, state);
        draw_and_drain_test_window(cx);
        let bar = cx.debug_bounds("diff_stream_scrollbar").unwrap();
        assert_eq!(bar.size.width, px(36.));
        cx.update(|window, app| {
            let _ = window.draw(app);
            let scale = window.scale_factor();
            let colors = view.read(app).theme.colors.diff;
            let mut color = if kind == FileStatusKind::Added {
                colors.added.foreground
            } else {
                colors.removed.foreground
            };
            color.a = 0.3;
            assert!(
                gitcomet_ui_kit::test_support::painted_quads(window)
                    .iter()
                    .any(|quad| {
                        quad.background == color.into()
                            && quad.bounds.size.width.0 == 12. * scale
                            && quad.bounds.left().0 >= f32::from(bar.left()) * scale
                            && quad.bounds.size.height.0 > 2. * scale
                    })
            );
        });
        assert!(painted_markers(cx).is_empty());
    }
}

fn load_edit(
    cx: &mut VisualTestContext,
    view: &Entity<GitCometView>,
    path: &str,
    count: usize,
    edit: usize,
) {
    load_edits(cx, view, path, count, &[edit]);
}

pub(super) fn load_edits(
    cx: &mut VisualTestContext,
    view: &Entity<GitCometView>,
    path: &str,
    count: usize,
    edits: &[usize],
) {
    use std::fmt::Write;
    let mut old = String::new();
    let mut new = String::new();
    let mut patch = format!("diff --git a/{path} b/{path}\n--- a/{path}\n+++ b/{path}\n");
    let mut changed = edits.iter().copied().peekable();
    for row in 0..count {
        writeln!(old, "row {row}").unwrap();
        if changed.next_if_eq(&row).is_some() {
            let line = row + 1;
            writeln!(new, "row {row} edited").unwrap();
            writeln!(
                patch,
                "@@ -{line} +{line} @@\n-row {row}\n+row {row} edited"
            )
            .unwrap();
        } else {
            writeln!(new, "row {row}").unwrap();
        }
    }
    assert!(changed.next().is_none());
    previews::load_section(cx, view, path, |diff| {
        diff.diff = Loadable::Ready(Arc::new(Diff::from_unified(
            diff.diff_target.clone().unwrap(),
            &patch,
        )));
        diff.diff_file = Loadable::Ready(Some(Arc::new(FileDiffText::new(
            path.into(),
            Some(old),
            Some(new),
        ))));
    });
}

fn sparse(cx: &mut TestAppContext) -> (Entity<GitCometView>, &mut VisualTestContext) {
    let (view, cx) = viewport::files(cx, 817);
    cx.update(|window, app| {
        window.activate_window();
        view.update(app, |root, cx| {
            root.set_diff_view_mode(DiffViewMode::Split, cx)
        })
    });
    load_edits(cx, &view, "dir/0000.txt", 14160, &[150, 3378, 3410, 13200]);
    wait_until(cx, "long file measured", |cx| {
        stream_scroll(cx, &view).1[1] > px(200_000.)
    });
    let pitch = cx.update(|window, app| {
        let renderer = renderers_of(&view, app)[0].clone();
        renderer.update(app, |pane, cx| pane.stream_section_row_pitch(window, cx))
    });
    let height = cx.debug_bounds("diff_stream").unwrap().size.height;
    scroll_stream_to(cx, &view, pitch * 3378. - height * 0.5);
    (view, cx)
}

fn tick_location(cx: &mut VisualTestContext, fraction: f32) -> gpui::Point<gpui::Pixels> {
    let bar = cx.debug_bounds("diff_stream_scrollbar").unwrap();
    point(
        bar.left() + px(10.),
        bar.top() + px(12.) + (bar.size.height - px(24.)) * fraction,
    )
}

#[gpui::test]
fn the_map_separates_sparse_edits_and_reaches_distant_edits_on_each_edge(cx: &mut TestAppContext) {
    let (view, cx) = sparse(cx);
    let ticks = painted_markers(cx);
    assert_eq!(ticks.len(), 2, "{ticks:?}");
    let first = tick_location(cx, ticks[0]);
    let second = tick_location(cx, ticks[1]);
    assert!(second.y - first.y > px(10.));
    let bar = cx.debug_bounds("diff_stream_scrollbar").unwrap();
    let jump = |cx: &mut VisualTestContext, at, expected| {
        cx.simulate_click(at, Modifiers::default());
        draw_and_drain_test_window(cx);
        let row = cx.update(|_, app| renderers_of(&view, app)[0].read(app).diff_selection_anchor);
        assert_eq!(row, Some(expected));
    };
    jump(cx, second, 3410);
    let top = stream_scroll(cx, &view).0;
    cx.simulate_click(
        point(bar.left() + px(6.), bar.bottom() - px(6.)),
        Modifiers::default(),
    );
    draw_and_drain_test_window(cx);
    assert_eq!(stream_scroll(cx, &view).0, top);
    jump(
        cx,
        point(bar.left() + px(15.), bar.bottom() - px(6.)),
        13200,
    );
    assert!(stream_scroll(cx, &view).0 > top + px(100_000.));
    jump(cx, point(bar.left() + px(15.), bar.top() + px(6.)), 3410);
    assert_eq!(stream_scroll(cx, &view).0, top);
}

#[gpui::test]
fn a_frame_drag_uses_the_initial_mapping_and_a_blank_click_centers_the_location(
    cx: &mut TestAppContext,
) {
    let (view, cx) = sparse(cx);
    let bar = cx.debug_bounds("diff_stream_scrollbar").unwrap();
    let top = stream_scroll(cx, &view).0;
    let frame = tick_location(cx, 0.5);
    let viewport = bar.size.height;
    let track = viewport - px(24.);
    let (_, span) = map_window(cx, &view);
    // Each pixel of the track stands for the same content throughout the drag.
    let moved = |dy: f32| span * (px(dy) / track);
    cx.simulate_mouse_down(frame, gpui::MouseButton::Left, Modifiers::default());
    for dy in [8., 24., 48.] {
        cx.simulate_mouse_move(
            frame + point(px(0.), px(dy)),
            Some(gpui::MouseButton::Left),
            Modifiers::default(),
        );
        draw_and_drain_test_window(cx);
        assert!((stream_scroll(cx, &view).0 - top - moved(dy)).abs() <= px(1.));
    }
    cx.simulate_mouse_up(
        frame + point(px(0.), px(48.)),
        gpui::MouseButton::Left,
        Modifiers::default(),
    );
    draw_and_drain_test_window(cx);
    assert!((stream_scroll(cx, &view).0 - top - moved(48.)).abs() <= px(1.));
    let (start, span) = map_window(cx, &view);
    let blank = tick_location(cx, 0.25);
    cx.simulate_click(blank, Modifiers::default());
    draw_and_drain_test_window(cx);
    let expected = start + span * 0.25 - viewport * 0.5;
    assert!((stream_scroll(cx, &view).0 - expected).abs() < px(1.));
    assert!(cx.update(|_, app| {
        renderers_of(&view, app)[0]
            .read(app)
            .diff_selection_anchor
            .is_none()
    }));
}

#[gpui::test]
fn a_list_change_cancels_a_minimap_press(cx: &mut TestAppContext) {
    let (view, cx) = viewport::files(cx, 3);
    load_edit(cx, &view, "dir/0001.txt", 250, 12);
    wait_until(cx, "middle file loaded", |cx| {
        let (_, tops) = stream_scroll(cx, &view);
        tops[2] - tops[1] > px(4000.)
    });
    let (_, tops) = stream_scroll(cx, &view);
    scroll_stream_to(cx, &view, tops[1] + px(1000.));
    let at = tick_location(cx, 0.75);
    cx.simulate_mouse_down(at, gpui::MouseButton::Left, Modifiers::default());
    let mut state = (*cx.update(|_, app| view.read(app).store.snapshot())).clone();
    let Loadable::Ready(status) = &mut state.repos[0].status else {
        unreachable!()
    };
    Arc::make_mut(&mut Arc::make_mut(status).unstaged).remove(0);
    apply_state(cx, &view, Arc::new(state));
    draw_and_drain_test_window(cx);
    assert_eq!(stream_scroll(cx, &view).0, px(1000.));
    cx.simulate_mouse_up(at, gpui::MouseButton::Left, Modifiers::default());
    draw_and_drain_test_window(cx);
    assert_eq!(stream_scroll(cx, &view).0, px(1000.));
}

#[gpui::test]
fn warmed_stream_minimap_is_allocation_free(cx: &mut TestAppContext) {
    crate::perf_alloc::in_allocation_test_process(
        concat!(module_path!(), "::warmed_stream_minimap_is_allocation_free"),
        || {
            let (view, cx) = sparse(cx);
            cx.update(|_, app| {
                let stream = view.read(app).main_pane.read(app).diff_stream.clone();
                stream.read(app).assert_minimap_allocations(app);
                stream.update(app, |s, cx| s.assert_source_index_allocations(cx));
                view.update(app, |root, cx| {
                    root.set_diff_content_mode(DiffContentMode::Collapsed, cx)
                });
            });
            wait_until(cx, "collapsed ticks", |cx| painted_markers(cx).len() == 4);
            cx.update(|_, app| {
                let stream = view.read(app).main_pane.read(app).diff_stream.clone();
                stream.update(app, |s, cx| s.assert_source_index_allocations(cx));
            });
        },
    );
}

#[gpui::test]
fn measuring_markdown_blocks_updates_edit_positions_without_allocating(cx: &mut TestAppContext) {
    crate::perf_alloc::in_allocation_test_process(
        concat!(
            module_path!(),
            "::measuring_markdown_blocks_updates_edit_positions_without_allocating"
        ),
        || {
            gitcomet_ui_kit::test_support::use_real_text_backend(cx);
            let dir = tempfile::tempdir().unwrap();
            let paths = ["notes.md".into()];
            let old = (0..400)
                .map(|i| format!("Paragraph {i}.\n\n"))
                .collect::<String>();
            let (view, cx) = changed_files(cx, dir.path(), &paths, &old, |_| {
                old.replace("Paragraph 0.", "New first.")
                    .replace("Paragraph 350.", "Late edit.")
            });
            wait_for_stream(cx, &view, "a rendered Markdown comparison", |cx| {
                stream_scroll(cx, &view).1[1] > px(8_000.) && painted_markers(cx).len() >= 2
            });
            cx.update(|_, app| {
                let stream = view.read(app).main_pane.read(app).diff_stream.clone();
                stream.update(app, |s, cx| s.assert_markdown_minimap_allocations(cx));
            });
        },
    );
}

#[gpui::test]
fn dense_edits_share_ticks_without_losing_navigation_stops(cx: &mut TestAppContext) {
    let (view, cx) = viewport::files(cx, 1);
    let edits = (0..1000).step_by(2).collect::<Vec<_>>();
    load_edits(cx, &view, "dir/0000.txt", 1000, &edits);
    wait_until(cx, "dense edits", |cx| painted_markers(cx).len() > 50);
    let ticks = painted_markers(cx);
    let height = cx
        .debug_bounds("diff_stream_scrollbar")
        .unwrap()
        .size
        .height
        - px(24.);
    assert!(ticks.len() as f32 <= height / px(4.));
    assert!(
        ticks
            .windows(2)
            .all(|pair| height * (pair[1] - pair[0]) >= px(3.))
    );
    assert_eq!(
        cx.update(|_, app| renderers_of(&view, app)[0]
            .read(app)
            .diff_nav_entries()
            .len()),
        500
    );
}

#[gpui::test]
fn local_map_tracks_both_content_modes_and_same_height_edits(cx: &mut TestAppContext) {
    let (view, cx) = viewport::files(cx, 2);
    cx.update(|_, app| {
        view.update(app, |root, cx| {
            root.set_diff_view_mode(DiffViewMode::Split, cx)
        })
    });
    let second = "dir/0001.txt";
    load_edit(cx, &view, "dir/0000.txt", 6, 2);
    load_edit(cx, &view, second, 90, 75);
    wait_until(cx, "both edits ready", |cx| painted_markers(cx).len() == 2);
    let (_, tops) = stream_scroll(cx, &view);
    let bar = cx.debug_bounds("diff_stream_scrollbar").unwrap();
    assert_eq!(bar.size.width, px(36.));
    cx.update(|_, app| {
        for pane in renderers_of(&view, app) {
            assert!(pane.read(app).marker_spans().is_none());
        }
    });
    let heading = cx
        .debug_bounds("diff_stream_selected_heading")
        .unwrap()
        .size
        .height;
    let start = |ix: usize, row: f32, count: f32| {
        let body = tops[ix] + heading;
        (body + (tops[ix + 1] - body) * (row / count)) / tops[2]
    };
    let first = painted_markers(cx);
    assert_eq!(first.len(), 2, "{first:?}");
    assert!((first[0] - start(0, 2., 6.)).abs() < 0.005);
    assert!((first[1] - start(1, 75., 90.)).abs() < 0.005);
    load_edit(cx, &view, second, 90, 14);
    wait_until(cx, "the second marker moves with the edit", |cx| {
        let markers = painted_markers(cx);
        markers.len() == 2 && (markers[1] - start(1, 14., 90.)).abs() < 0.005
    });
    assert_eq!(stream_scroll(cx, &view).1, tops);
    sections::choose_heading_action(cx, "diff_stream_section_collapsed_0");
    wait_until(cx, "both Collapsed and Full edits", |cx| {
        painted_markers(cx).len() == 2
    });
    sections::choose_heading_action(cx, "diff_stream_section_full_0");
    wait_until(cx, "both Full edits", |cx| painted_markers(cx).len() == 2);
    cx.update(|_, app| {
        view.update(app, |root, cx| {
            root.set_diff_view_mode(DiffViewMode::Inline, cx)
        })
    });
    wait_until(cx, "one marker per inline replacement", |cx| {
        painted_markers(cx).len() == 2
    });
    let at = painted_markers(cx)[1];
    let at = tick_location(cx, at);
    cx.simulate_click(at, Modifiers::default());
    wait_for_viewed_file(
        cx,
        &view,
        Some(Path::new(second)),
        None,
        "adjacent edit selected",
    );
    assert!(cx.update(|_, app| {
        let stream = view.read(app).main_pane.read(app).diff_stream.read(app);
        let renderer = stream.viewed_text_renderer().unwrap();
        let pane = renderer.read(app);
        pane.diff_selection_anchor == pane.diff_nav_entries().first().copied()
            && pane.live_focused_change_block().is_some()
    }));
}

#[gpui::test]
fn collapsed_stream_maps_only_changes_and_follows_expansion(cx: &mut TestAppContext) {
    let (view, cx) = viewport::files(cx, 1);
    cx.update(|_, app| {
        view.update(app, |root, cx| {
            root.set_diff_view_mode(DiffViewMode::Split, cx);
            root.set_diff_content_mode(DiffContentMode::Collapsed, cx);
        })
    });
    let changes = (1..=35).map(|row| row * 50).collect::<Vec<_>>();
    load_edits(cx, &view, "dir/0000.txt", 1800, &changes);
    wait_until(cx, "one marker per collapsed hunk", |cx| {
        painted_markers(cx).len() == changes.len()
    });
    let first = painted_markers(cx)[0];
    let pane = cx.update(|_, app| renderers_of(&view, app)[0].clone());
    cx.update(|_, app| {
        pane.update(app, |pane, cx| {
            let header = pane.collapsed_diff_hunks[0].src_ix;
            assert!(pane.collapsed_diff_hidden_up_rows(header) > 0);
            pane.collapsed_diff_reveal_hunk_up(header, cx);
        })
    });
    wait_until(cx, "new context moves the first change", |cx| {
        let ticks = painted_markers(cx);
        ticks.len() == changes.len() && ticks[0] > first + 0.02
    });
    let tick = *painted_markers(cx).last().unwrap();
    let at = tick_location(cx, tick);
    cx.simulate_click(at, Modifiers::default());
    draw_and_drain_test_window(cx);
    cx.update(|_, app| {
        let pane = pane.read(app);
        let last = pane.collapsed_change_blocks().pop().unwrap();
        assert_eq!(pane.diff_selection_anchor, Some(last.start));
        assert_eq!(pane.diff_focused_change_block.as_ref().unwrap().rows, last);
        assert!(pane.diff_selection_range.is_none());
    });
}

#[gpui::test]
fn wrapping_repositions_edits_and_unloading_drops_their_markers(cx: &mut TestAppContext) {
    let (view, cx) = viewport::files(cx, 12);
    let path = "dir/0000.txt";
    let start = format!("{}\n", "wide line ".repeat(70)).repeat(10);
    let end = "narrow\n".repeat(40);
    previews::load_section(cx, &view, path, |diff| {
        diff.diff_file = Loadable::Ready(Some(Arc::new(FileDiffText::new(
            path.into(),
            Some(format!("{start}old\n{end}")),
            Some(format!("{start}new\n{end}")),
        ))));
    });
    wait_until(cx, "unwrapped markers", |cx| {
        !painted_markers(cx).is_empty()
    });
    draw_and_drain_test_window(cx);
    let (_, unwrapped_tops) = stream_scroll(cx, &view);
    let before = painted_markers(cx);
    cx.update(|_, app| view.update(app, |root, cx| root.set_diff_word_wrap(true, cx)));
    draw_and_drain_test_window(cx);
    let after = painted_markers(cx);
    assert!(
        after[0] > before[0] * 1.5,
        "before {before:?}, after {after:?}"
    );
    cx.update(|_, app| view.update(app, |root, cx| root.set_diff_word_wrap(false, cx)));
    draw_and_drain_test_window(cx);
    let (_, now) = stream_scroll(cx, &view);
    assert_eq!(now[1], unwrapped_tops[1]);
    assert_eq!(painted_markers(cx), before);
    cx.update(|_, app| view.update(app, |root, cx| root.set_diff_word_wrap(true, cx)));
    draw_and_drain_test_window(cx);
    let (_, tops) = stream_scroll(cx, &view);
    scroll_stream_to(cx, &view, tops[9]);
    assert!(cx.update(|_, app| {
        view.read(app)
            .main_pane
            .read(app)
            .diff_stream
            .read(app)
            .loaded_sections()
            .iter()
            .all(|(ix, _)| *ix != 0)
    }));
    assert!(painted_markers(cx).is_empty());
    let paths = (0..12)
        .map(|ix| format!("dir/{ix:04}.txt"))
        .collect::<Vec<_>>();
    let counted = previews::counted_stream(&paths, FileStatusKind::Modified, 1);
    let mut state = (*cx.update(|_, app| view.read(app).store.snapshot())).clone();
    state.repos[0].uncommitted_line_stats = counted.repos[0].uncommitted_line_stats.clone();
    apply_state(cx, &view, Arc::new(state));
    assert_eq!(
        stream_scroll(cx, &view).1[1],
        tops[1],
        "measured height survives late line counts"
    );
    assert!(painted_markers(cx).is_empty());
    cx.update(|_, app| {
        view.update(app, |root, cx| {
            root.set_diff_show_line_numbers(!root.diff_show_line_numbers, cx)
        })
    });
    draw_and_drain_test_window(cx);
    assert!(
        painted_markers(cx).is_empty(),
        "the old wrap width is stale"
    );
}

#[gpui::test]
fn replacing_wrapped_rows_repositions_an_edit_without_changing_the_height(cx: &mut TestAppContext) {
    let (view, cx) = viewport::files(cx, 2);
    cx.update(|_, app| view.update(app, |root, cx| root.set_diff_word_wrap(true, cx)));
    let wide = format!("{}\n", "wide line ".repeat(80)).repeat(15);
    let narrow = "narrow\n".repeat(15);
    let replace = |cx: &mut VisualTestContext, before: &str, after: &str| {
        let path = "dir/0000.txt";
        previews::load_section(cx, &view, path, |diff| {
            diff.diff_file = Loadable::Ready(Some(Arc::new(FileDiffText::new(
                path.into(),
                Some(format!("{before}old\n{after}")),
                Some(format!("{before}new\n{after}")),
            ))));
        });
    };
    replace(cx, &wide, &narrow);
    wait_until(cx, "wrapped lines before the edit", |cx| {
        painted_markers(cx)
            .first()
            .is_some_and(|start| *start > 0.6)
    });
    let height = stream_scroll(cx, &view).1[1];
    replace(cx, &narrow, &wide);
    wait_until(cx, "wrapped lines after the edit", |cx| {
        painted_markers(cx)
            .first()
            .is_some_and(|start| *start < 0.3)
    });
    assert_eq!(stream_scroll(cx, &view).1[1], height);
}

#[gpui::test]
fn an_offscreen_markdown_neighbor_reflows_with_the_pane_and_split_divider(cx: &mut TestAppContext) {
    gitcomet_ui_kit::test_support::use_real_text_backend(cx);
    let dir = tempfile::tempdir().unwrap();
    let paths = ["a.txt".into(), "b.md".into()];
    let old = (0..60)
        .map(|i| format!("Paragraph {i}. {}\n\n", "a wide paragraph ".repeat(24)))
        .collect::<String>();
    let (view, cx) = changed_files(cx, dir.path(), &paths, &old, |_| {
        old.replace("Paragraph 0.", "A new beginning.")
    });
    let height = |cx: &mut VisualTestContext| {
        let (_, tops) = stream_scroll(cx, &view);
        tops[2] - tops[1]
    };
    cx.simulate_resize(gpui::size(px(1910.), px(690.)));
    wait_for_stream(cx, &view, "both comparisons", |cx| {
        stream_scroll(cx, &view).1[1] > px(2000.) && height(cx) > px(4000.)
    });
    let (_, tops) = stream_scroll(cx, &view);
    scroll_stream_to(cx, &view, tops[1]);
    wait_until(cx, "measured Markdown", |cx| {
        cx.debug_bounds("diff_markdown_preview_document").is_some()
    });
    scroll_stream_to(cx, &view, px(0.));
    assert!(cx.debug_bounds("diff_markdown_preview_document").is_none());
    let wide = height(cx);
    cx.simulate_resize(gpui::size(px(1250.), px(690.)));
    for _ in 0..4 {
        draw_and_drain_test_window(cx);
    }
    let narrow = height(cx);
    assert!(
        narrow > wide + px(1000.),
        "wide {wide:?}, narrow {narrow:?}"
    );
    cx.update(|_, app| {
        renderers_of(&view, app)[0].update(app, |pane, cx| {
            pane.diff_split_ratio = 0.2;
            cx.notify();
        });
    });
    for _ in 0..4 {
        draw_and_drain_test_window(cx);
    }
    let asymmetric = height(cx);
    assert!(
        asymmetric > narrow + px(1000.),
        "even {narrow:?}, asymmetric {asymmetric:?}"
    );
    assert_eq!(stream_scroll(cx, &view).0, px(0.));
}

#[gpui::test]
fn rendered_markdown_markers_follow_the_drawn_block_in_a_later_section(cx: &mut TestAppContext) {
    gitcomet_ui_kit::test_support::use_real_text_backend(cx);
    let (store, events) = AppStore::new_test(Arc::new(TestBackend));
    let (view, cx) = cx.open_view(|window, cx| GitCometView::new(store, events, None, window, cx));
    let path = "notes.md";
    apply_state(
        cx,
        &view,
        stream_state(&["first.png".into(), path.into()], "first.png"),
    );
    cx.update(|_, app| {
        view.update(app, |root, cx| {
            root.set_diff_content_mode(DiffContentMode::Full, cx);
            root.set_diff_view_mode(DiffViewMode::Split, cx);
            root.set_diff_word_wrap(false, cx);
        })
    });
    let intro = "# Header\n\n| item | count |\n|---|---|\n| a | 1 |\n\n";
    let replace = |cx: &mut VisualTestContext, tail: &str| {
        previews::load_section(cx, &view, path, |diff| {
            diff.diff_file = Loadable::Ready(Some(Arc::new(FileDiffText::new(
                path.into(),
                Some(format!("{intro}{tail}\n")),
                Some(format!("{intro}An insertion.\n\n{tail}\n")),
            ))));
        });
    };
    replace(cx, "Short ending.");
    wait_until(cx, "rendered Markdown markers below the viewport", |cx| {
        let (_, tops) = stream_scroll(cx, &view);
        let heading = map_fraction(cx, &view, tops[1]);
        painted_markers(cx)
            .first()
            .is_some_and(|start| *start > heading)
    });
    let (_, short) = stream_scroll(cx, &view);
    let before = painted_markers(cx)[0];
    replace(
        cx,
        &"a paragraph long enough to wrap across many lines ".repeat(120),
    );
    wait_until(
        cx,
        "taller offscreen document with an earlier marker",
        |cx| {
            let (_, tops) = stream_scroll(cx, &view);
            tops[2] > short[2] + px(400.)
                && painted_markers(cx)
                    .first()
                    .is_some_and(|start| *start < before - 0.1)
        },
    );
    assert_eq!(stream_scroll(cx, &view).0, px(0.));
    let tick = painted_markers(cx)[0];
    let at = tick_location(cx, tick);
    cx.simulate_click(at, Modifiers::default());
    wait_for_viewed_file(
        cx,
        &view,
        Some(Path::new(path)),
        None,
        "adjacent Markdown edit",
    );
    assert!(cx.update(|_, app| {
        let stream = view.read(app).main_pane.read(app).diff_stream.read(app);
        let renderer = stream.viewed_text_renderer().unwrap();
        let pane = renderer.read(app);
        pane.diff_selection_anchor.is_some()
            && pane.diff_selection_anchor == pane.diff_nav_entries().first().copied()
    }));
    let (_, tops) = stream_scroll(cx, &view);
    scroll_stream_to(cx, &view, tops[1]);
    let check = |cx: &mut VisualTestContext| {
        wait_until(cx, "the rendered edit and scrollbar mark align", |cx| {
            let Some(edit) = cx.debug_bounds("markdown_preview_block_change_bar") else {
                return false;
            };
            let stream = cx.debug_bounds("diff_stream").unwrap();
            let (top, _) = stream_scroll(cx, &view);
            let actual = map_fraction(cx, &view, edit.top() - stream.top() + top);
            let markers = painted_markers(cx);
            markers.len() == 1 && (markers[0] - actual).abs() < 0.015
        });
    };
    check(cx);
    cx.update(|_, app| {
        view.update(app, |root, cx| {
            root.set_diff_view_mode(DiffViewMode::Inline, cx)
        })
    });
    check(cx);
    cx.simulate_resize(gpui::size(px(1320.), px(650.)));
    check(cx);
    cx.simulate_resize(gpui::size(px(1850.), px(650.)));
    check(cx);
    let rendered = painted_markers(cx)[0];
    let (_, tops) = stream_scroll(cx, &view);
    scroll_stream_to(cx, &view, tops[1] + px(42.));
    sections::choose_heading_action(cx, "diff_stream_pinned_source_1");
    wait_until(cx, "source markers replace the rendered block", |cx| {
        cx.debug_bounds("diff_markdown_preview_document").is_none()
            && painted_markers(cx)
                .first()
                .is_some_and(|start| (*start - rendered).abs() > 0.1)
    });
}

pub(super) fn changed_files<'a>(
    cx: &'a mut TestAppContext,
    root: &Path,
    paths: &[String],
    old: &str,
    new_contents: impl Fn(&str) -> String,
) -> (Entity<GitCometView>, &'a mut VisualTestContext) {
    use crate::test_support::git;
    use gitcomet_core::services::GitBackend;

    git(root, &["init", "-q", "-b", "main"]);
    git(root, &["config", "user.email", "t@example.com"]);
    git(root, &["config", "user.name", "T"]);
    git(root, &["config", "core.autocrlf", "false"]);
    for path in paths {
        std::fs::write(root.join(path), old).unwrap();
    }
    git(root, &["add", "."]);
    git(root, &["commit", "-q", "-m", "init"]);
    for path in paths {
        std::fs::write(root.join(path), new_contents(path)).unwrap();
    }

    let repo = gitcomet_git_gix::GixBackend.open(root).unwrap();
    let (store, events) = AppStore::new_test(Arc::new(TestBackend));
    store.disable_repo_monitors_for_test();
    let (view, cx) =
        cx.open_view(|window, cx| GitCometView::new(store.clone(), events, None, window, cx));
    let mut state = (*previews::counted_stream(paths, FileStatusKind::Modified, 1)).clone();
    state.repos[0].spec = repo.spec().clone();
    cx.update(|_, app| {
        view.update(app, |root, cx| {
            root.set_diff_content_mode(DiffContentMode::Full, cx);
            root.set_diff_view_mode(DiffViewMode::Split, cx);
            root.set_diff_word_wrap(false, cx);
        })
    });
    let state = Arc::new(state);
    store.replace_snapshot_for_test(Arc::clone(&state));
    store.insert_repo_for_test(state.repos[0].id, repo);
    apply_state(cx, &view, state);
    (view, cx)
}

#[gpui::test]
fn nearby_edits_are_indexed_before_their_files_need_syntax(cx: &mut TestAppContext) {
    let dir = tempfile::tempdir().unwrap();
    let paths = ["a.rs".into(), "b.rs".into(), "c.rs".into()];
    let old = (0..100)
        .map(|i| format!("fn example_{i}() {{}}\n"))
        .collect::<String>();
    let (view, cx) = changed_files(cx, dir.path(), &paths, &old, |path| {
        old.replace(
            "fn example_10() {}",
            &format!("fn example_10() {{ /* {path} */ }}"),
        )
    });
    let settled_syntax = |cx: &mut VisualTestContext, ix: usize| {
        cx.update(|_, app| {
            let renderers = renderers_of(&view, app);
            let pane = renderers[ix].read(app);
            if pane.file_diff_resident_syntax_inflight
                || !pane.file_diff_click_syntax_inflight.is_empty()
                || !pane.file_diff_side_syntax_deferred.is_empty()
            {
                return None;
            }
            Some(
                [DiffTextRegion::SplitLeft, DiffTextRegion::SplitRight].map(|side| {
                    pane.file_diff_split_prepared_syntax_document(side)
                        .is_some()
                }),
            )
        })
    };
    wait_for_stream(cx, &view, "three ticks and the first comparison", |cx| {
        painted_markers(cx).len() == 3 && settled_syntax(cx, 0) == Some([true; 2])
    });
    assert_eq!(settled_syntax(cx, 1), Some([false; 2]));
    assert_eq!(settled_syntax(cx, 2), Some([false; 2]));
    let (_, tops) = stream_scroll(cx, &view);
    scroll_stream_to(cx, &view, tops[1]);
    wait_for_stream(cx, &view, "syntax on both sides after scrolling", |cx| {
        settled_syntax(cx, 1) == Some([true; 2])
    });
    assert_eq!(settled_syntax(cx, 2), Some([false; 2]));
    cx.update(|_, app| {
        view.update(app, |root, cx| {
            root.set_diff_view_mode(DiffViewMode::Inline, cx)
        });
    });
    let (_, tops) = stream_scroll(cx, &view);
    scroll_stream_to(cx, &view, tops[2]);
    wait_for_stream(cx, &view, "the inline renderer needs both sides", |cx| {
        settled_syntax(cx, 2) == Some([true; 2])
    });
}

#[gpui::test]
fn full_stream_loads_only_nearby_files_until_search_or_navigation(cx: &mut TestAppContext) {
    let dir = tempfile::tempdir().unwrap();
    let paths = (0..40)
        .map(|ix| format!("file_{ix:02}.txt"))
        .collect::<Vec<_>>();
    let old = (0..90).map(|i| format!("line {i}\n")).collect::<String>();
    let (view, cx) = changed_files(cx, dir.path(), &paths, &old, |_| {
        old.replace("line 6\n", "needle\n")
    });
    let stream = cx.update(|_, app| view.read(app).main_pane.read(app).diff_stream.clone());
    let live = |cx: &mut VisualTestContext| cx.update(|_, app| stream.read(app).loaded_sections());
    let initial = live(cx);
    assert_eq!(initial.len(), 3);
    wait_for_stream(cx, &view, "nearby comparisons ready", |cx| {
        assert_eq!(live(cx), initial);
        painted_markers(cx).len() == 3
    });
    draw_and_drain_test_window(cx);
    assert_eq!(live(cx), initial);
    assert_eq!(
        selected_path(cx, &view).as_deref(),
        Some(Path::new(&paths[0]))
    );
    search::search_stream(cx, &view, "needle", Default::default());
    let peak = search::wait_for_search(cx, &view, paths.len());
    assert!(peak > initial.len() && peak <= initial.len() + 8);
    draw_and_drain_test_window(cx);
    assert_eq!(live(cx), initial);
    let (_, tops) = stream_scroll(cx, &view);
    scroll_stream_to(cx, &view, tops[30]);
    let loaded = live(cx);
    assert!(loaded.iter().any(|(ix, _)| *ix == 30));
    assert!(loaded.iter().all(|(ix, _)| (28..=32).contains(ix)));
}

#[gpui::test]
fn adjacent_wrapped_files_keep_their_tab_width_when_scrolled_into_view(cx: &mut TestAppContext) {
    let dir = tempfile::tempdir().unwrap();
    std::fs::write(
        dir.path().join(".gitattributes"),
        "2.txt whitespace=tabwidth=8\n",
    )
    .unwrap();
    let paths = (0..3).map(|i| format!("{i}.txt")).collect::<Vec<_>>();
    let wide = format!("{}\n", "a\tb\t".repeat(120)).repeat(9);
    let old = format!("old\n{wide}{}case only\n", "short\n".repeat(75));
    let (view, cx) = changed_files(cx, dir.path(), &paths, &old, |_| {
        old.replace("old\n", &format!("{}\n", "new ".repeat(180)))
            .replace("case only", "Case Only")
    });
    for layout in [DiffViewMode::Split, DiffViewMode::Inline] {
        cx.update(|_, app| {
            view.update(app, |root, cx| {
                root.set_diff_view_mode(layout, cx);
                root.set_diff_tab_size(2, cx);
                root.set_diff_case_mode(crate::view::DiffCaseMode::Ignore, cx);
                root.set_diff_word_wrap(true, cx);
            })
        });
        wait_for_stream(cx, &view, "nearby wrapped comparisons", |cx| {
            cx.update(|_, app| {
                renderers_of(&view, app).iter().all(|pane| {
                    let pane = pane.read(app);
                    pane.diff_view == layout && pane.diff_wrap_visible_rows.len() > 100
                })
            })
        });
        let (_, tops) = stream_scroll(cx, &view);
        assert_eq!(tops[1], tops[2] - tops[1], "{tops:?}");
        assert!(tops[3] - tops[2] > tops[1], "{tops:?}");
        scroll_stream_to(cx, &view, tops[2]);
        assert_eq!(stream_scroll(cx, &view).1, tops);
        scroll_stream_to(cx, &view, px(0.));
    }
}

#[gpui::test]
fn detecting_an_image_removes_the_map_even_when_the_section_height_is_unchanged(
    cx: &mut TestAppContext,
) {
    let (store, events) = AppStore::new_test(Arc::new(TestBackend));
    let (view, cx) = cx.open_view(|window, cx| GitCometView::new(store, events, None, window, cx));
    let path = "first";
    apply_state(
        cx,
        &view,
        stream_state(&[path.into(), "second.png".into()], path),
    );
    cx.update(|_, app| {
        view.update(app, |root, cx| {
            root.set_diff_content_mode(DiffContentMode::Full, cx)
        })
    });
    load_edit(cx, &view, path, 40, 4);
    wait_until(cx, "one text comparison", |cx| {
        painted_markers(cx).len() == 1
    });
    let measured = stream_scroll(cx, &view).1[1];
    let mut size = cx.update(|window, _| window.viewport_size());
    size.height += measured - cx.debug_bounds("diff_stream").unwrap().size.height;
    cx.simulate_resize(size);
    draw_and_drain_test_window(cx);
    assert_eq!(
        cx.debug_bounds("diff_stream").unwrap().size.height,
        measured
    );
    assert_eq!(
        cx.debug_bounds("diff_stream_scrollbar").unwrap().size.width,
        px(36.)
    );
    previews::load_section(cx, &view, path, |diff| {
        diff.content_image_target = diff.diff_target.clone();
        diff.diff_file_image =
            Loadable::Ready(Some(Arc::new(gitcomet_core::domain::FileDiffImage {
                path: path.into(),
                old: Some(previews::png()),
                new: Some(previews::png()),
                ..Default::default()
            })));
    });
    assert_eq!(stream_scroll(cx, &view).1[1], measured);
    assert_eq!(
        cx.debug_bounds("diff_stream_scrollbar").unwrap().size.width,
        px(16.)
    );
}

#[gpui::test]
fn an_unloaded_extensionless_file_detects_replaced_content_on_return(cx: &mut TestAppContext) {
    let dir = tempfile::tempdir().unwrap();
    let paths = (0..12)
        .map(|ix| format!("file_{ix:02}"))
        .collect::<Vec<_>>();
    let old = (0..90).map(|i| format!("line {i}\n")).collect::<String>();
    let new = old.replace("line 6\n", "changed\n");
    let (view, cx) = changed_files(cx, dir.path(), &paths, &old, |_| new.clone());
    wait_for_stream(cx, &view, "source edits", |cx| {
        painted_markers(cx).len() == 3
    });
    let reload = |cx: &mut VisualTestContext, contents: &[u8]| {
        let (_, tops) = stream_scroll(cx, &view);
        scroll_stream_to(cx, &view, tops[8]);
        std::fs::write(dir.path().join(&paths[0]), contents).unwrap();
        change_state(cx, &view, |state| {
            state.repos[0].worktree_change_rev += 1;
            state.repos[0].worktree_changed_paths =
                gitcomet_state::msg::ChangedPaths::known(vec![paths[0].clone().into()]);
        });
        assert!(cx.update(|_, app| {
            view.read(app)
                .main_pane
                .read(app)
                .diff_stream
                .read(app)
                .loaded_sections()
                .iter()
                .all(|(ix, _)| *ix != 0)
        }));
        assert_ne!(
            stream_scroll(cx, &view).1[1],
            cx.debug_bounds("diff_stream").unwrap().size.height,
            "a stale picture must lose its viewport while it is still unloaded"
        );
        scroll_stream_to(cx, &view, px(0.));
    };
    reload(cx, &previews::png());
    wait_for_stream(cx, &view, "extensionless picture", |cx| {
        let (_, tops) = stream_scroll(cx, &view);
        tops[1] == cx.debug_bounds("diff_stream").unwrap().size.height
    });
    reload(cx, new.as_bytes());
    wait_for_stream(cx, &view, "source height returns", |cx| {
        let (_, tops) = stream_scroll(cx, &view);
        tops[1] > cx.debug_bounds("diff_stream").unwrap().size.height
            && painted_markers(cx).len() == 3
    });
}

#[gpui::test]
fn missing_contents_do_not_mark_a_patch_hidden_by_a_notice(cx: &mut TestAppContext) {
    let (view, cx) = viewport::files(cx, 12);
    let path = "dir/0000.txt";
    load_edit(cx, &view, path, 90, 8);
    wait_until(cx, "first edit", |cx| !painted_markers(cx).is_empty());
    let patch = format!(
        "diff --git a/{path} b/{path}\n--- a/{path}\n+++ b/{path}\n@@ -1 +1 @@\n-old\n+new\n"
    );
    previews::load_section(cx, &view, path, |diff| {
        diff.diff = Loadable::Ready(Arc::new(Diff::from_unified(
            diff.diff_target.clone().unwrap(),
            &patch,
        )));
        diff.diff_file = Loadable::Ready(None);
    });
    assert!(painted_markers(cx).is_empty());
}

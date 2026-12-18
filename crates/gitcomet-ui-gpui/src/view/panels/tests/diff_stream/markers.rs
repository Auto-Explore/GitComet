use super::*;
use gitcomet_core::domain::{Diff, FileDiffText};
use gpui::{Entity, TestAppContext, VisualTestContext};

fn painted_markers(cx: &mut VisualTestContext) -> Vec<f32> {
    let bar = cx.debug_bounds("diff_stream_scrollbar").unwrap();
    cx.update(|window, app| {
        let _ = window.draw(app);
        let scale = window.scale_factor();
        let mut positions = window
            .painted_quads()
            .into_iter()
            .filter(|quad| {
                let x = quad.bounds.left().0 / scale;
                x >= f32::from(bar.left())
                    && x < f32::from(bar.right())
                    && quad.bounds.size.width.0 == 2. * scale
            })
            .map(|quad| {
                (quad.bounds.top().0 / scale - f32::from(bar.top()) - 4.)
                    / (f32::from(bar.size.height) - 8.)
            })
            .collect::<Vec<_>>();
        positions.sort_by(f32::total_cmp);
        positions.dedup();
        positions
    })
}

fn load_edit(
    cx: &mut VisualTestContext,
    view: &Entity<GitCometView>,
    path: &str,
    count: usize,
    edit: usize,
) {
    let old = (0..count)
        .map(|ix| format!("row {ix}\n"))
        .collect::<String>();
    let new = old.replace(&format!("row {edit}\n"), &format!("row {edit} edited\n"));
    let line = edit + 1;
    let patch = format!(
        "diff --git a/{path} b/{path}\n--- a/{path}\n+++ b/{path}\n@@ -{line} +{line} @@\n-row {edit}\n+row {edit} edited\n"
    );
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

#[gpui::test]
fn shared_scrollbar_tracks_full_sections_and_same_height_edits(cx: &mut TestAppContext) {
    let (view, cx) = viewport::files(cx, 2);
    cx.update(|_, app| {
        view.update(app, |root, cx| {
            root.set_diff_view_mode(DiffViewMode::Split, cx)
        })
    });
    let second = "dir/0001.txt";
    load_edit(cx, &view, "dir/0000.txt", 6, 2);
    load_edit(cx, &view, second, 90, 75);
    wait_until(cx, "both edits ready", |cx| {
        cx.update(|_, app| {
            renderers_of(&view, app)
                .iter()
                .filter(|pane| !pane.read(app).diff_scrollbar_markers_cache.is_empty())
                .count()
                == 2
        })
    });
    let (_, tops) = stream_scroll(cx, &view);
    cx.update(|_, app| {
        for pane in renderers_of(&view, app) {
            let pane = pane.read(app);
            assert_eq!(pane.diff_view, DiffViewMode::Split);
            assert_eq!(
                pane.diff_scrollbar_markers_cache.len(),
                1,
                "{:?}",
                pane.diff_scrollbar_markers_cache
            );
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
    assert!((first[0] - start(0, 2., 6.)).abs() < 0.003);
    assert!((first[1] - start(1, 75., 90.)).abs() < 0.003);
    load_edit(cx, &view, second, 90, 14);
    wait_until(cx, "the second marker moves with the edit", |cx| {
        let markers = painted_markers(cx);
        markers.len() == 2 && (markers[1] - start(1, 14., 90.)).abs() < 0.003
    });
    assert_eq!(stream_scroll(cx, &view).1, tops);
    sections::choose_heading_action(cx, "diff_stream_section_collapsed_0");
    assert_eq!(painted_markers(cx).len(), 1);
    sections::choose_heading_action(cx, "diff_stream_section_full_0");
    assert_eq!(painted_markers(cx).len(), 2);
    cx.update(|_, app| {
        view.update(app, |root, cx| {
            root.set_diff_view_mode(DiffViewMode::Inline, cx)
        })
    });
    wait_until(cx, "both removed and added inline rows are marked", |cx| {
        painted_markers(cx).len() == 4
    });
}

#[gpui::test]
fn wrapping_repositions_markers_and_scrolling_preserves_them(cx: &mut TestAppContext) {
    let (view, cx) = viewport::files(cx, 12);
    let path = "dir/0000.txt";
    let start = format!("{}\n", "wide line ".repeat(70)).repeat(30);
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
    let before = painted_markers(cx);
    cx.update(|_, app| view.update(app, |root, cx| root.set_diff_word_wrap(true, cx)));
    draw_and_drain_test_window(cx);
    let after = painted_markers(cx);
    assert!(
        after[0] > before[0] * 1.5,
        "before {before:?}, after {after:?}"
    );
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
    assert_eq!(painted_markers(cx), after);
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
    assert!(!painted_markers(cx).is_empty());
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
    let (_, tops) = stream_scroll(cx, &view);
    replace(cx, &narrow, &wide);
    wait_until(cx, "wrapped lines after the edit", |cx| {
        painted_markers(cx)
            .first()
            .is_some_and(|start| *start < 0.3)
    });
    assert_eq!(stream_scroll(cx, &view).1, tops);
}

#[gpui::test]
fn rendered_markdown_markers_follow_the_drawn_block_in_a_later_section(cx: &mut TestAppContext) {
    gitcomet_ui_kit::test_support::use_real_text_backend(cx);
    let (store, events) = AppStore::new_test(Arc::new(TestBackend));
    let (view, cx) =
        cx.add_window_view(|window, cx| GitCometView::new(store, events, None, window, cx));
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
        painted_markers(cx)
            .first()
            .is_some_and(|start| *start > tops[1] / tops[2])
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
    let (_, tops) = stream_scroll(cx, &view);
    scroll_stream_to(cx, &view, tops[1]);
    let check = |cx: &mut VisualTestContext| {
        wait_until(cx, "the rendered edit and scrollbar mark align", |cx| {
            let Some(edit) = cx.debug_bounds("markdown_preview_block_change_bar") else {
                return false;
            };
            let stream = cx.debug_bounds("diff_stream").unwrap();
            let (top, tops) = stream_scroll(cx, &view);
            let actual = (edit.top() - stream.top() + top) / tops[2];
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

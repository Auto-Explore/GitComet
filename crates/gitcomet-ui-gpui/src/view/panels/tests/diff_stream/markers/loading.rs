use super::*;
use gitcomet_ui_kit::test_support::VisualTestContext;
use gpui::{Bounds, Pixels};

/// The scrollbar thumb as painted: the 6px-wide bar in the gutter beside the map.
fn painted_thumb(cx: &mut VisualTestContext) -> Bounds<Pixels> {
    let bar = cx.debug_bounds("diff_stream_scrollbar").unwrap();
    cx.update(|window, app| {
        let _ = window.draw(app);
        let scale = window.scale_factor();
        let thumbs = gitcomet_ui_kit::test_support::painted_quads(window)
            .into_iter()
            .filter(|quad| {
                let x = quad.bounds.left().0 / scale;
                x >= f32::from(bar.right()) - 16.
                    && x < f32::from(bar.right())
                    && quad.bounds.size.width.0 == 6. * scale
                    && quad.bounds.size.height.0 >= 24. * scale
            })
            .map(|quad| {
                let b = quad.bounds;
                Bounds::new(
                    point(px(b.left().0 / scale), px(b.top().0 / scale)),
                    gpui::size(px(b.size.width.0 / scale), px(b.size.height.0 / scale)),
                )
            })
            .collect::<Vec<_>>();
        assert_eq!(thumbs.len(), 1, "{thumbs:?}");
        thumbs[0]
    })
}

#[gpui::test]
fn revealing_the_first_edit_leaves_room_to_scroll_past_it(cx: &mut TestAppContext) {
    let dir = tempfile::tempdir().unwrap();
    let paths = ["a.txt".into(), "b.txt".into()];
    let old = (0..1000).map(|i| format!("row {i}\n")).collect::<String>();
    let (view, cx) = changed_files(cx, dir.path(), &paths, &old, |_| {
        old.replace("row 500\n", "edited\n")
    });
    wait_for_stream(cx, &view, "the first edit", |cx| {
        stream_scroll(cx, &view).0 > px(8000.)
    });
    let bar = cx.debug_bounds("diff_stream_scrollbar").unwrap();
    assert!(painted_thumb(cx).bottom() < bar.bottom() - px(8.));
}

#[gpui::test]
fn an_edit_clamped_to_the_old_end_allows_scrolling_when_the_next_file_grows(
    cx: &mut TestAppContext,
) {
    let (view, cx) = viewport::files(cx, 2);
    load_edit(cx, &view, "dir/0000.txt", 1000, 999);
    wait_until(cx, "first edit", |cx| {
        stream_scroll(cx, &view).0 > px(8000.)
    });
    let bar = cx.debug_bounds("diff_stream_scrollbar").unwrap();
    assert!(painted_thumb(cx).bottom() >= bar.bottom() - px(8.));
    load_edit(cx, &view, "dir/0001.txt", 1000, 999);
    wait_until(cx, "second file", |cx| {
        let (_, tops) = stream_scroll(cx, &view);
        tops[2] - tops[1] > px(10000.)
    });
    assert!(painted_thumb(cx).bottom() < bar.bottom() - px(8.));
}

#[gpui::test]
fn files_loading_around_the_viewport_move_neither_the_thumb_nor_the_map(cx: &mut TestAppContext) {
    let (view, cx) = viewport::files(cx, 200);
    let (_, tops) = stream_scroll(cx, &view);
    scroll_stream_to(cx, &view, tops[100]);
    load_edit(cx, &view, "dir/0100.txt", 12, 6);
    wait_until(cx, "the viewed file's edit is mapped", |cx| {
        painted_markers(cx).len() == 1
    });
    let thumb = painted_thumb(cx);
    let tick = painted_markers(cx)[0];
    // Each file loads far taller than its estimate: one above the viewport,
    // which moves the offset under the anchored content, and one below it,
    // which lengthens the list.
    for path in ["dir/0098.txt", "dir/0103.txt"] {
        let before = stream_scroll(cx, &view).1;
        load_edit(cx, &view, path, 400, 399);
        wait_until(cx, "the file is measured", |cx| {
            *stream_scroll(cx, &view).1.last().unwrap() > *before.last().unwrap()
        });
        assert_eq!(painted_thumb(cx), thumb, "{path}");
        assert!(
            painted_markers(cx)
                .iter()
                .any(|at| (at - tick).abs() < 1e-4),
            "{path}: {tick} not in {:?}",
            painted_markers(cx)
        );
    }
}

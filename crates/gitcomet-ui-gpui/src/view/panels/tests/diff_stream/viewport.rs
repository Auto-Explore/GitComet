use super::previews::load_section;
use super::{
    AppStore, DiffContentMode, GitCometView, Loadable, TestBackend, apply_state,
    draw_and_drain_test_window, scroll_stream_to, stream_scroll, stream_state, wait_until,
};
use gitcomet_core::domain::FileDiffText;
use gitcomet_ui_kit::test_support::{TestWindows as _, VisualTestContext};
use gpui::{Entity, Modifiers, MouseButton, TestAppContext, point, px};
use std::rc::Rc;
use std::sync::Arc;

pub(super) fn files(
    cx: &mut TestAppContext,
    count: usize,
) -> (Entity<GitCometView>, &mut VisualTestContext) {
    let (store, events) = AppStore::new_test(Arc::new(TestBackend));
    let (view, cx) = GitCometView::open_test_window(cx, store, events);
    let paths = (0..count)
        .map(|ix| format!("dir/{ix:04}.txt"))
        .collect::<Vec<_>>();
    apply_state(cx, &view, stream_state(&paths, &paths[0]));
    cx.update(|_, app| {
        view.update(app, |root, cx| {
            root.set_diff_content_mode(DiffContentMode::Full, cx);
            root.set_diff_word_wrap(false, cx);
        })
    });
    draw_and_drain_test_window(cx);
    (view, cx)
}

fn tall_file(cx: &mut VisualTestContext, view: &Entity<GitCometView>, path: &str) {
    let body = "unchanged line\n".repeat(900);
    load_section(cx, view, path, |diff| {
        diff.diff_file = Loadable::Ready(Some(Arc::new(FileDiffText::new(
            path.into(),
            Some(format!("{body}old\n")),
            Some(format!("{body}new\n")),
        ))));
    });
}

#[gpui::test]
fn end_follows_the_last_file_as_it_loads_until_the_next_scroll(cx: &mut TestAppContext) {
    let (view, cx) = files(cx, 40);
    cx.update(|_, app| {
        let stream = view.read(app).main_pane.read(app).diff_stream.clone();
        stream.update(app, |stream, cx| assert!(stream.scroll_key("end", cx)));
    });
    draw_and_drain_test_window(cx);
    assert_follows_last_file(cx, &view);
}

fn load_tall_last_file(cx: &mut VisualTestContext, view: &Entity<GitCometView>) {
    tall_file(cx, view, "dir/0039.txt");
    wait_until(cx, "height of the last file", |cx| {
        let (_, tops) = stream_scroll(cx, view);
        tops[40] - tops[39] > px(10000.)
    });
}

fn assert_follows_last_file(cx: &mut VisualTestContext, view: &Entity<GitCometView>) {
    load_tall_last_file(cx, view);
    let (top, tops) = stream_scroll(cx, view);
    let viewport = cx.debug_bounds("diff_stream").unwrap().size.height;
    assert!((top + viewport - tops[40]).abs() <= px(1.0));
    cx.update(|_, app| {
        let stream = view.read(app).main_pane.read(app).diff_stream.clone();
        stream.update(app, |stream, cx| assert!(stream.scroll_key("pagedown", cx)));
    });
    draw_and_drain_test_window(cx);
    assert_eq!(stream_scroll(cx, view).0, top);
    scroll_stream_to(cx, view, top - px(200.0));
    assert_eq!(stream_scroll(cx, view).0, top - px(200.0));
}

#[gpui::test]
fn a_taller_viewport_keeps_the_scroll_anchor_while_files_load(cx: &mut TestAppContext) {
    let (view, cx) = files(cx, 40);
    cx.simulate_resize(gpui::size(px(1250.), px(720.)));
    draw_and_drain_test_window(cx);
    let viewport = cx.debug_bounds("diff_stream").unwrap().size.height;
    let (_, tops) = stream_scroll(cx, &view);
    let top = tops[40] - viewport - px(20.);
    let file = tops.partition_point(|&heading| heading <= top) - 1;
    let offset = top - tops[file];
    scroll_stream_to(cx, &view, top);
    assert_eq!(stream_scroll(cx, &view).0, top);

    // The pane can grow when the viewed file's controls disappear during a read.
    cx.simulate_resize(gpui::size(px(1250.), px(800.)));
    draw_and_drain_test_window(cx);
    assert!(stream_scroll(cx, &view).0 < top);
    load_tall_last_file(cx, &view);
    // Files above the viewport may have changed height too.
    let (now, tops) = stream_scroll(cx, &view);
    assert_eq!(now - tops[file], offset);
}

#[gpui::test]
fn dragging_to_the_bottom_follows_the_last_file_as_it_loads(cx: &mut TestAppContext) {
    let (view, cx) = files(cx, 40);
    let bar = cx.debug_bounds("diff_stream_scrollbar").unwrap();
    let start = point(bar.right() - px(8.), bar.top() + px(8.));
    let end = point(start.x, bar.bottom());
    cx.simulate_mouse_down(start, MouseButton::Left, Modifiers::default());
    cx.simulate_mouse_move(end, Some(MouseButton::Left), Modifiers::default());
    draw_and_drain_test_window(cx);
    cx.simulate_mouse_up(end, MouseButton::Left, Modifiers::default());
    draw_and_drain_test_window(cx);
    assert_follows_last_file(cx, &view);
}

#[gpui::test]
fn clicking_the_bottom_of_the_track_follows_the_last_file_as_it_loads(cx: &mut TestAppContext) {
    let (view, cx) = files(cx, 40);
    let bar = cx.debug_bounds("diff_stream_scrollbar").unwrap();
    // GPUI rounds the scroll limit to two decimals, but the list keeps the
    // full content height. Exercise a click on a fractional last pixel.
    cx.update(|_, app| {
        let stream = view.read(app).main_pane.read(app).diff_stream.read(app);
        let list = stream.list_scroll_handle();
        let mut state = list.0.borrow_mut();
        state.last_item_size.as_mut().unwrap().contents.height += px(0.003);
    });
    let end = point(bar.right() - px(8.), bar.bottom() - px(6.));
    cx.simulate_mouse_down(end, MouseButton::Left, Modifiers::default());
    cx.simulate_mouse_up(end, MouseButton::Left, Modifiers::default());
    draw_and_drain_test_window(cx);
    assert_follows_last_file(cx, &view);
}

#[gpui::test]
fn an_empty_result_replaces_the_old_files_height(cx: &mut TestAppContext) {
    let (view, cx) = files(cx, 6);
    tall_file(cx, &view, "dir/0000.txt");
    wait_until(cx, "height of the old text", |cx| {
        stream_scroll(cx, &view).1[1] > px(10000.0)
    });
    let previous = stream_scroll(cx, &view).1[1];
    load_section(cx, &view, "dir/0000.txt", |diff| {
        diff.diff_file = Loadable::Loading;
    });
    assert_eq!(stream_scroll(cx, &view).1[1], previous);
    load_section(cx, &view, "dir/0000.txt", |diff| {
        diff.diff_file = Loadable::Ready(None);
    });
    let viewport = cx.debug_bounds("diff_stream").unwrap().size.height;
    assert!(stream_scroll(cx, &view).1[1] < viewport);
}

#[gpui::test]
fn hiding_the_map_preserves_markdown_height_and_clears_it_on_missing_content(
    cx: &mut TestAppContext,
) {
    gitcomet_ui_kit::test_support::use_real_text_backend(cx);
    let (store, events) = AppStore::new_test(Arc::new(TestBackend));
    let (view, cx) = cx.open_view(|window, cx| GitCometView::new(store, events, None, window, cx));
    let path = "notes.md";
    apply_state(cx, &view, stream_state(&[path.into()], path));
    cx.update(|_, app| {
        gitcomet_ui_kit::globals::set(app, crate::session_ui::ShowMarkerMap(false));
        view.update(app, |root, cx| {
            root.set_diff_content_mode(DiffContentMode::Full, cx)
        });
    });
    let text = (0..500)
        .map(|row| format!("A paragraph {row}.\n\n"))
        .collect::<String>();
    load_section(cx, &view, path, |diff| {
        diff.diff_file = Loadable::Ready(Some(Arc::new(FileDiffText::new(
            path.into(),
            Some(format!("before\n\n{text}")),
            Some(format!("after\n\n{text}")),
        ))));
    });
    assert_eq!(
        cx.update(|_, app| view
            .read(app)
            .main_pane
            .read(app)
            .diff_stream
            .read(app)
            .section_keys()),
        [std::path::PathBuf::from(path)]
    );
    wait_until(cx, "height of rendered document", |cx| {
        stream_scroll(cx, &view).1[1] > px(10000.)
    });
    load_section(cx, &view, path, |diff| {
        diff.diff_file = Loadable::Ready(None)
    });
    let viewport = cx.debug_bounds("diff_stream").unwrap().size.height;
    assert!(stream_scroll(cx, &view).1[1] < viewport);
}

#[gpui::test]
fn wrapping_remeasures_lines_before_the_end_of_the_section(cx: &mut TestAppContext) {
    let (view, cx) = files(cx, 6);
    let line = "long line ".repeat(45);
    let body = format!("{line}\n").repeat(35);
    load_section(cx, &view, "dir/0000.txt", |diff| {
        diff.diff_file = Loadable::Ready(Some(Arc::new(FileDiffText::new(
            "dir/0000.txt".into(),
            Some(format!("{body}old\n")),
            Some(format!("{body}new\n")),
        ))));
    });
    wait_until(cx, "unwrapped text", |cx| {
        stream_scroll(cx, &view).1[1] > px(650.0)
    });
    let height = stream_scroll(cx, &view).1[1];
    let pitch = cx.update(|window, app| {
        let stream = view.read(app).main_pane.read(app).diff_stream.read(app);
        let renderer = stream.loaded_renderers()[0].clone();
        renderer.update(app, |pane, cx| pane.stream_section_row_pitch(window, cx))
    });
    let before = pitch * 10.0 + px(3.0);
    scroll_stream_to(cx, &view, before);
    assert_eq!(stream_scroll(cx, &view).0, before);
    cx.update(|_, app| view.update(app, |root, cx| root.set_diff_word_wrap(true, cx)));
    draw_and_drain_test_window(cx);
    let (wrapped_top, tops) = stream_scroll(cx, &view);
    assert!(tops[1] > height * 2.0);
    assert!(wrapped_top > before * 2.0);
    let row = cx.update(|_, app| {
        let stream = view.read(app).main_pane.read(app).diff_stream.read(app);
        stream.loaded_renderers()[0]
            .read(app)
            .diff_visual_ix_for_source_visible_ix(10)
    });
    assert_eq!(wrapped_top, pitch * row as f32 + px(3.0));
    cx.update(|_, app| view.update(app, |root, cx| root.set_diff_word_wrap(false, cx)));
    draw_and_drain_test_window(cx);
    assert_eq!(stream_scroll(cx, &view).0, before);
}

#[gpui::test]
fn scrolling_a_large_list_reuses_unchanged_section_positions(cx: &mut TestAppContext) {
    let (view, cx) = files(cx, 813);
    let (_, positions) = stream_scroll(cx, &view);
    let target = positions[670] + px(42.0);
    scroll_stream_to(cx, &view, target);
    let (top, after) = stream_scroll(cx, &view);
    assert_eq!(top, target);
    assert!(Rc::ptr_eq(&positions, &after));
    cx.update(|_, app| {
        let stream = view.read(app).main_pane.read(app).diff_stream.read(app);
        let loaded = stream.loaded_sections();
        let first = loaded.iter().min_by_key(|(_, view)| view.0).unwrap();
        assert_eq!(first.0, 670, "load the visible file before the margins");
        assert!(loaded.iter().all(|(ix, _)| ix.abs_diff(670) < 10));
    });
}

#[gpui::test]
fn dragging_across_many_files_loads_only_on_pause_or_release(cx: &mut TestAppContext) {
    let (view, cx) = files(cx, 817);
    let bar = cx.debug_bounds("diff_stream_scrollbar").unwrap();
    let start = point(bar.right() - px(8.0), bar.top() + px(8.0));
    let middle = point(start.x, bar.center().y);
    let end = point(middle.x, bar.bottom() - px(8.0));
    let loaded = |cx: &mut VisualTestContext| {
        cx.update(|_, app| {
            view.read(app)
                .main_pane
                .read(app)
                .diff_stream
                .read(app)
                .loaded_sections()
        })
    };
    let initial = loaded(cx);
    cx.simulate_mouse_down(start, MouseButton::Left, Modifiers::default());
    cx.simulate_mouse_move(middle, Some(MouseButton::Left), Modifiers::default());
    draw_and_drain_test_window(cx);
    let (top, heights) = stream_scroll(cx, &view);
    assert!(top > heights[380] && top < heights[440]);
    assert_eq!(loaded(cx), initial, "a passing file should start no reads");

    cx.advance_clock(std::time::Duration::from_millis(180));
    cx.update(|window, app| window.run_next_frame_callbacks(app));
    draw_and_drain_test_window(cx);
    let paused = loaded(cx);
    assert!(paused.iter().any(|(ix, _)| (380..440).contains(ix)));
    cx.simulate_mouse_move(end, Some(MouseButton::Left), Modifiers::default());
    draw_and_drain_test_window(cx);
    assert_eq!(loaded(cx), paused);
    cx.simulate_mouse_up(end, MouseButton::Left, Modifiers::default());
    draw_and_drain_test_window(cx);
    assert!(loaded(cx).iter().any(|(ix, _)| *ix == 816));
}

#[gpui::test]
fn pending_history_waits_for_current_rows_and_yields_to_manual_scroll(cx: &mut TestAppContext) {
    let (view, cx) = files(cx, 12);
    let path = "dir/0000.txt";
    tall_file(cx, &view, path);
    wait_until(cx, "measured first section", |cx| {
        stream_scroll(cx, &view).1[1] > px(10000.)
    });
    let stream = cx.update(|_, app| view.read(app).main_pane.read(app).diff_stream.clone());
    let saved = px(3819.);
    scroll_stream_to(cx, &view, saved);
    let position = cx.update(|_, app| stream.read(app).capture_viewport(app).unwrap());
    for interrupted in [false, true] {
        load_section(cx, &view, path, |diff| diff.diff_file = Loadable::Loading);
        scroll_stream_to(cx, &view, px(1197.));
        cx.update(|_, app| {
            stream.update(app, |stream, cx| {
                stream.restore_viewport(position.clone(), cx);
            })
        });
        draw_and_drain_test_window(cx);
        assert_eq!(
            stream_scroll(cx, &view).0,
            px(0.),
            "only the heading while loading"
        );
        let manual = px(841.);
        if interrupted {
            scroll_stream_to(cx, &view, manual);
        }
        tall_file(cx, &view, path);
        wait_until(cx, "new rows for the section", |cx| {
            cx.update(|_, app| stream.read(app).file_is_loaded(&position.target, app))
        });
        draw_and_drain_test_window(cx);
        assert_eq!(
            stream_scroll(cx, &view).0,
            if interrupted { manual } else { saved }
        );
    }
}

#[gpui::test]
fn restoring_an_expanded_long_file_keeps_other_files_deferred(cx: &mut TestAppContext) {
    use gitcomet_core::domain::FileStatusKind;
    let (store, events) = AppStore::new_test(Arc::new(TestBackend));
    let (view, cx) = GitCometView::open_test_window(cx, store, events);
    let list = super::previews::counted_stream(
        &["large.rs".into(), "other.rs".into()],
        FileStatusKind::Modified,
        5_001,
    );
    apply_state(
        cx,
        &view,
        super::previews::counted_stream(&["large.rs".into()], FileStatusKind::Modified, 5_001),
    );
    draw_and_drain_test_window(cx);
    super::sections::choose_heading_action(cx, "diff_stream_card_action");
    let stream = cx.update(|_, app| view.read(app).main_pane.read(app).diff_stream.clone());
    let saved = cx.update(|_, app| stream.read(app).capture_viewport(app).unwrap());
    assert_eq!(
        saved.target.file_path(),
        Some(std::path::Path::new("large.rs"))
    );
    apply_state(cx, &view, super::single_file_state());
    apply_state(cx, &view, list);
    draw_and_drain_test_window(cx);
    assert!(cx.update(|_, app| stream.read(app).loaded_sections().is_empty()));
    cx.update(|_, app| stream.update(app, |stream, cx| stream.restore_viewport(saved, cx)));
    draw_and_drain_test_window(cx);
    let loaded = cx.update(|_, app| stream.read(app).loaded_sections());
    assert_eq!(
        loaded.iter().map(|(index, _)| *index).collect::<Vec<_>>(),
        [0]
    );
}

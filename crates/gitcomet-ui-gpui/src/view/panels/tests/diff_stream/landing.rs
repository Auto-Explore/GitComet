use super::markers::{changed_files, load_edits, painted_markers};
use super::*;
use crate::view::test_support::click_with;
use gitcomet_core::domain::FileDiffText;
use gitcomet_ui_kit::test_support::{TestWindows as _, VisualTestContext};
use gpui::{Entity, TestAppContext};

fn select(cx: &mut VisualTestContext, view: &Entity<GitCometView>, path: &str) {
    let store = cx.update(|_, app| view.read(app).store.clone());
    let request = store.snapshot().repos[0].diff_state.selection_request_rev;
    store.dispatch(Msg::SelectDiff {
        repo_id: store.snapshot().repos[0].id,
        target: DiffTarget::working_tree(path.into(), DiffArea::Unstaged),
    });
    wait_for_stream(cx, view, "a new file request", |cx| {
        cx.update(|_, app| {
            view.read(app).state.repos[0]
                .diff_state
                .selection_request_rev
                != request
        })
    });
}

#[gpui::test]
fn the_first_draw_loads_the_requested_file_without_reading_the_start_of_the_list(
    cx: &mut TestAppContext,
) {
    let (store, events) = AppStore::new_test(Arc::new(TestBackend));
    let (view, cx) = cx.open_view(|window, cx| GitCometView::new(store, events, None, window, cx));
    let paths = (0..100)
        .map(|i| format!("file_{i:03}.txt"))
        .collect::<Vec<_>>();
    let opened = std::rc::Rc::new(std::cell::Cell::new(0));
    let _watch = cx.update(|_, app| {
        view.update(app, |root, cx| {
            root.set_diff_content_mode(DiffContentMode::Full, cx);
        });
        let opened = opened.clone();
        app.observe_new::<crate::view::panes::diff::DiffRenderer>(move |_, _, _| {
            opened.set(opened.get() + 1);
        })
    });
    apply_state(cx, &view, stream_state(&paths, &paths[75]));
    let loaded = cx.update(|_, app| {
        view.read(app)
            .main_pane
            .read(app)
            .diff_stream
            .read(app)
            .loaded_sections()
    });
    assert!(loaded.iter().any(|&(ix, _)| ix == 75), "{loaded:?}");
    assert!(loaded.iter().all(|&(ix, _)| ix >= 73), "{loaded:?}");
    assert_eq!(opened.get(), loaded.len(), "{loaded:?}");
}

#[gpui::test]
fn full_selection_reveals_the_first_edit_once_without_selecting_it(cx: &mut TestAppContext) {
    let dir = tempfile::tempdir().unwrap();
    let paths = (0..10).map(|i| format!("{i}.txt")).collect::<Vec<_>>();
    let old = (0..5000).map(|i| format!("row {i}\n")).collect::<String>();
    let (view, cx) = changed_files(cx, dir.path(), &paths, &old, |_| {
        old.replace("row 1510\n", "first\n")
            .replace("row 4210\n", "second\n")
    });
    let focus = cx.update(|window, app| {
        let handle = app.focus_handle();
        window.focus(&handle, app);
        handle
    });
    let check = |cx: &mut VisualTestContext, ix: usize| {
        wait_for_stream(cx, &view, "the selected comparison", |cx| {
            let (_, tops) = stream_scroll(cx, &view);
            tops[ix + 1] - tops[ix] > px(40_000.)
        });
        draw_and_drain_test_window(cx);
        let (top, tops) = stream_scroll(cx, &view);
        let pitch = cx.update(|window, app| {
            assert!(focus.is_focused(window));
            let stream = view.read(app).main_pane.read(app).diff_stream.read(app);
            let renderer = stream.viewed_text_renderer().unwrap();
            let pane = renderer.read(app);
            assert!(pane.diff_selection_anchor.is_none());
            assert!(pane.diff_selection_range.is_none());
            assert!(pane.diff_focused_change_block.is_none());
            renderer.update(app, |pane, cx| pane.stream_section_row_pitch(window, cx))
        });
        let stream = cx.debug_bounds("diff_stream").unwrap();
        let first = tops[ix] + pitch * 1510. - top;
        assert!(
            first > stream.size.height * 0.3 && first < stream.size.height * 0.6,
            "first edit with context in file {ix}, offset {first:?}"
        );
        let pinned = cx.debug_bounds("diff_stream_pinned_heading").unwrap();
        assert_eq!(pinned.top(), stream.top());
        assert_eq!(
            selected_path(cx, &view).as_deref(),
            Some(Path::new(&paths[ix]))
        );
        assert_eq!(painted_markers(cx).len(), 1);
    };
    check(cx, 0);
    select(cx, &view, &paths[7]);
    check(cx, 7);
    let (_, tops) = stream_scroll(cx, &view);
    scroll_stream_to(cx, &view, tops[7] + px(640.));
    sync_store_snapshot(cx, &view);
    let (top, tops) = stream_scroll(cx, &view);
    assert_eq!(top, tops[7] + px(640.));
    select(cx, &view, &paths[7]);
    check(cx, 7);
}

fn toggle_marker_map(
    cx: &mut VisualTestContext,
    view: &Entity<GitCometView>,
    menu: PopoverKind,
    was_enabled: bool,
) {
    let host = cx.update(|window, app| {
        let host = view.read(app).popover_host.clone();
        host.update(app, |host, cx| {
            let model = host.context_menu_model(&menu, cx).unwrap();
            assert!(model.items.iter().any(|item| matches!(
                item,
                ContextMenuItem::Entry { label, icon, action, disabled_reason: None, .. }
                    if label.as_ref() == "Show marker map"
                        && icon.is_some() == was_enabled
                        && matches!(
                            action.as_ref(),
                            ContextMenuAction::SetShowMarkerMap { enabled: next } if *next != was_enabled
                        )
            )));
            host.open_popover_at(menu, gpui::point(px(72.), px(72.)), window, cx);
        });
        host
    });
    draw_and_drain_test_window(cx);
    click_with(cx, "context_menu_show_marker_map", Default::default());
    cx.update(|_, app| {
        assert!(host.read(app).is_open());
        assert_eq!(
            crate::view::preferences::patch::last_queued(app),
            &gitcomet_state::session::UiSettings {
                show_marker_map: Some(!was_enabled),
                ..Default::default()
            }
        );
        host.update(app, |host, cx| host.close_popover(cx));
    });
    draw_and_drain_test_window(cx);
}

#[gpui::test]
fn both_cogs_share_the_marker_map_and_hiding_it_preserves_first_edit_reveal(
    cx: &mut TestAppContext,
) {
    let mut second_app = cx.clone();
    let (view, cx) = viewport::files(cx, 12);
    let (other, second) = viewport::files(&mut second_app, 12);
    let path = "dir/0001.txt";
    let width =
        |cx: &mut VisualTestContext| cx.debug_bounds("diff_stream_scrollbar").unwrap().size.width;
    assert_eq!(width(cx), px(36.));
    assert_eq!(width(second), px(36.));
    toggle_marker_map(cx, &view, PopoverKind::DiffMenu, true);
    assert_eq!(width(cx), px(16.));
    assert_eq!(width(second), px(16.));
    previews::load_section(cx, &view, path, |diff| diff.diff_file = Loadable::Loading);
    select(cx, &view, path);
    load_edits(cx, &view, path, 1800, &[1200]);
    wait_for_stream(cx, &view, "first edit without a map", |cx| {
        let (top, tops) = stream_scroll(cx, &view);
        top > tops[1] + px(20_000.)
    });
    let before = stream_scroll(cx, &view).0;
    assert_eq!(width(cx), px(16.));
    toggle_marker_map(second, &other, PopoverKind::MergetoolSettingsMenu, false);
    assert_eq!(width(second), px(36.));
    assert_eq!(width(cx), px(36.));
    assert_eq!(painted_markers(cx).len(), 1);
    assert_eq!(stream_scroll(cx, &view).0, before);
}

#[gpui::test]
fn scrolling_while_the_requested_file_loads_cancels_the_reveal(cx: &mut TestAppContext) {
    let (view, cx) = viewport::files(cx, 12);
    let path = "dir/0001.txt";
    previews::load_section(cx, &view, path, |diff| diff.diff_file = Loadable::Loading);
    select(cx, &view, path);
    let (_, tops) = stream_scroll(cx, &view);
    scroll_stream_to(cx, &view, tops[1] + px(63.));
    load_edits(cx, &view, path, 1800, &[1200]);
    wait_until(cx, "the new file height", |cx| {
        let (_, tops) = stream_scroll(cx, &view);
        tops[2] - tops[1] > px(30_000.)
    });
    let (top, tops) = stream_scroll(cx, &view);
    assert_eq!(top, tops[1] + px(63.));
    select(cx, &view, path);
    assert!(stream_scroll(cx, &view).0 > tops[1] + px(20_000.));
}

#[gpui::test]
fn selecting_a_different_file_from_the_editor_reveals_its_first_edit(cx: &mut TestAppContext) {
    let dir = tempfile::tempdir().unwrap();
    let paths = ["a.txt".into(), "b.txt".into()];
    let old = (0..1600).map(|i| format!("row {i}\n")).collect::<String>();
    let (view, cx) = changed_files(cx, dir.path(), &paths, &old, |_| {
        old.replace("row 610\n", "first\n")
    });
    let store = cx.update(|_, app| view.read(app).store.clone());
    let repo_id = store.snapshot().repos[0].id;
    wait_for_stream(cx, &view, "first comparison", |cx| {
        stream_scroll(cx, &view).0 > px(10_000.)
    });
    store.dispatch(Msg::OpenFileEditor {
        repo_id,
        path: paths[0].clone().into(),
    });
    wait_for_stream(cx, &view, "editor suspended the stream", |_| {
        let state = store.snapshot();
        state.repos[0].diff_state.edit_mode && state.repos[0].diff_sessions.is_empty()
    });
    select(cx, &view, &paths[1]);
    wait_for_stream(cx, &view, "second file ready", |cx| {
        !painted_markers(cx).is_empty()
    });
    let (top, tops) = stream_scroll(cx, &view);
    assert!(top > tops[1] + px(10_000.), "{top:?}, {tops:?}");
}

#[gpui::test]
fn a_new_request_for_the_same_file_supersedes_a_pending_review_step(cx: &mut TestAppContext) {
    let (view, cx) = viewport::files(cx, 4);
    let path = "dir/0000.txt";
    previews::load_section(cx, &view, path, |diff| diff.diff_file = Loadable::Loading);
    select(cx, &view, "dir/0001.txt");
    let stream = cx.update(|_, app| view.read(app).main_pane.read(app).diff_stream.clone());
    cx.update(|_, app| stream.update(app, |s, cx| assert!(s.step_file(-1, true, cx))));
    wait_for_viewed_file(cx, &view, Some(Path::new(path)), Some(0), "step back");
    select(cx, &view, path);
    load_edits(cx, &view, path, 1800, &[600, 1500]);
    wait_until(cx, "measured comparison", |cx| {
        stream_scroll(cx, &view).1[1] > px(30_000.)
    });
    let top = stream_scroll(cx, &view).0;
    assert!(
        top > px(10_000.) && top < px(15_000.),
        "first edit at {top:?}"
    );
    assert!(cx.update(|_, app| {
        renderers_of(&view, app)[0]
            .read(app)
            .diff_selection_anchor
            .is_none()
    }));
}

#[gpui::test]
fn manual_navigation_before_placement_supersedes_the_selection(cx: &mut TestAppContext) {
    let (view, cx) = viewport::files(cx, 12);
    let mut state = (*cx.update(|_, app| view.read(app).store.snapshot())).clone();
    let request = &mut state.repos[0].diff_state;
    request.selection_request_rev += 1;
    request.diff_target = Some(DiffTarget::working_tree(
        "dir/0006.txt".into(),
        DiffArea::Unstaged,
    ));
    let state = Arc::new(state);
    cx.update(|_, app| {
        let root = view.read(app);
        root.store.replace_snapshot_for_test(state.clone());
        let stream = root.main_pane.read(app).diff_stream.clone();
        stream.update(app, |s, cx| {
            s.set_state(state, cx);
            assert!(s.scroll_key("home", cx));
        });
    });
    draw_and_drain_test_window(cx);
    assert_eq!(stream_scroll(cx, &view).0, px(0.));
}

#[gpui::test]
fn review_and_search_keep_their_own_destinations(cx: &mut TestAppContext) {
    let dir = tempfile::tempdir().unwrap();
    let paths = ["a.txt".into(), "b.txt".into()];
    let old = (0..1600).map(|i| format!("row {i}\n")).collect::<String>();
    let (view, cx) = changed_files(cx, dir.path(), &paths, &old, |path| {
        let last = if path == "b.txt" { "needle" } else { "last" };
        old.replace("row 610\n", "first\n")
            .replace("row 1300\n", &format!("{last}\n"))
    });
    let stream = cx.update(|_, app| view.read(app).main_pane.read(app).diff_stream.clone());
    wait_for_stream(cx, &view, "both long files", |cx| {
        let (_, tops) = stream_scroll(cx, &view);
        tops[1] > px(30_000.) && tops[2] - tops[1] > px(30_000.)
    });
    select(cx, &view, "b.txt");
    cx.update(|_, app| stream.update(app, |s, cx| assert!(s.step_file(-1, true, cx))));
    wait_for_stream(cx, &view, "previous file's last change", |cx| {
        let (top, tops) = stream_scroll(cx, &view);
        top > px(26_000.)
            && top < tops[1]
            && cx.update(|_, app| {
                renderers_of(&view, app)[0].read(app).diff_selection_anchor == Some(1300)
            })
    });
    search::search_stream(cx, &view, "needle", Default::default());
    search::wait_for_search(cx, &view, 2);
    cx.update(|_, app| stream.update(app, |s, cx| s.step_search(true, cx)));
    wait_for_stream(cx, &view, "search result in the next file", |cx| {
        let (top, tops) = stream_scroll(cx, &view);
        top > tops[1] + px(26_000.)
    });
}

#[gpui::test]
fn a_late_edit_in_the_opening_code_fence_is_visible(cx: &mut TestAppContext) {
    gitcomet_ui_kit::test_support::use_real_text_backend(cx);
    let dir = tempfile::tempdir().unwrap();
    let paths = ["code.md".into()];
    let code = (0..180).map(|i| format!("value {i}\n")).collect::<String>();
    let old = format!("```text\n{code}```\n");
    let (view, cx) = changed_files(cx, dir.path(), &paths, &old, |_| {
        old.replace("value 135\n", "updated\n")
    });
    for mode in [DiffViewMode::Split, DiffViewMode::Inline] {
        cx.update(|_, app| view.update(app, |root, cx| root.set_diff_view_mode(mode, cx)));
        wait_for_stream(cx, &view, "code preview", |cx| {
            stream_scroll(cx, &view).1[1] > px(3000.)
                && cx.debug_bounds("diff_markdown_preview_document").is_some()
        });
        scroll_stream_to(cx, &view, px(0.));
        select(cx, &view, &paths[0]);
        draw_and_drain_test_window(cx);
        let row = cx.debug_bounds("markdown_preview_row_box_135").unwrap();
        let stream = cx.debug_bounds("diff_stream").unwrap();
        assert!(
            row.top() > stream.top() + px(40.) && row.bottom() < stream.bottom(),
            "{mode:?} row {row:?}"
        );
    }
}

#[gpui::test]
fn selecting_a_rendered_document_shows_the_changed_block(cx: &mut TestAppContext) {
    gitcomet_ui_kit::test_support::use_real_text_backend(cx);
    let (store, events) = AppStore::new_test(Arc::new(TestBackend));
    let (view, cx) = cx.open_view(|window, cx| GitCometView::new(store, events, None, window, cx));
    let path = "notes.md";
    apply_state(cx, &view, stream_state(&[path.into()], path));
    cx.update(|_, app| {
        view.update(app, |root, cx| {
            root.set_diff_content_mode(DiffContentMode::Full, cx)
        })
    });
    let old = (0..400)
        .map(|i| format!("Paragraph {i}.\n\n"))
        .collect::<String>();
    let new = old.replace("Paragraph 280.", "A new sentence.");
    previews::load_section(cx, &view, path, |diff| {
        diff.diff_file = Loadable::Ready(Some(Arc::new(FileDiffText::new(
            path.into(),
            Some(old),
            Some(new),
        ))));
    });
    for layout in [DiffViewMode::Split, DiffViewMode::Inline] {
        cx.update(|_, app| view.update(app, |root, cx| root.set_diff_view_mode(layout, cx)));
        scroll_stream_to(cx, &view, px(0.));
        wait_until(cx, "the long document", |cx| {
            stream_scroll(cx, &view).1[1] > px(8_000.)
        });
        select(cx, &view, path);
        wait_until(
            cx,
            "the changed Markdown block below the pinned heading",
            |cx| {
                let Some(edit) = cx.debug_bounds("markdown_preview_block_change_bar") else {
                    return false;
                };
                let stream = cx.debug_bounds("diff_stream").unwrap();
                cx.debug_bounds("diff_stream_pinned_heading")
                    .is_some_and(|heading| {
                        edit.top() > heading.bottom() && edit.bottom() < stream.bottom()
                    })
            },
        );
        assert!(!painted_markers(cx).is_empty());
    }
}

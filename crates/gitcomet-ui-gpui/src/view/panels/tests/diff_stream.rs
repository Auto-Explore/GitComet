//! The diff stream in the main pane.

use super::shortcuts::{app_state_with_active_repo, apply_state, sync_store_snapshot, wait_until};
use super::*;
use gitcomet_core::domain::{DiffArea, DiffTarget, FileStatus, FileStatusKind, RepoStatus};
use gitcomet_state::model::{DiffSelectionMode, Loadable, RepoId, StreamScope};

mod ownership;
mod search;
mod sections;

/// A repository whose unstaged files are `paths`, shown as a stream from `selected`.
fn stream_state(paths: &[String], selected: &str) -> Arc<AppState> {
    let mut repo = opening_repo_state(RepoId(7101), Path::new("/tmp/gitcomet_stream_view"));
    repo.open = Loadable::Ready(());
    repo.status = Loadable::Ready(
        RepoStatus {
            staged: Arc::default(),
            unstaged: Arc::new(
                paths
                    .iter()
                    .map(|path| FileStatus {
                        path: path.into(),
                        kind: FileStatusKind::Modified,
                        conflict: None,
                    })
                    .collect(),
            ),
        }
        .into(),
    );
    repo.diff_state.diff_target = Some(DiffTarget::working_tree(
        selected.into(),
        DiffArea::Unstaged,
    ));
    repo.diff_state.stream_scope = Some(StreamScope::Worktree {
        area: DiffArea::Unstaged,
    });
    let mut state = (*app_state_with_active_repo(repo)).clone();
    state.diff_selection_mode = DiffSelectionMode::Stream;
    Arc::new(state)
}

#[gpui::test]
fn the_stream_stacks_the_list_and_loads_only_the_files_near_the_viewport(
    cx: &mut gpui::TestAppContext,
) {
    let (store, events) = AppStore::new_test(Arc::new(TestBackend));
    let (view, cx) = cx.add_window_view(|window, cx| {
        super::super::GitCometView::new(store, events, None, window, cx)
    });
    let paths: Vec<String> = (0..40).map(|ix| format!("file_{ix:02}.rs")).collect();

    apply_state(cx, &view, stream_state(&paths, "file_00.rs"));
    draw_and_drain_test_window(cx);

    assert!(
        cx.debug_bounds("diff_stream").is_some(),
        "the main pane shows the stream"
    );
    let (keys, loaded) = cx.update(|_, app| {
        let stream = view.read(app).main_pane.read(app).diff_stream.read(app);
        (stream.section_keys(), stream.loaded_sections())
    });
    assert_eq!(
        keys,
        paths
            .iter()
            .map(std::path::PathBuf::from)
            .collect::<Vec<_>>()
    );
    assert_eq!(loaded.first().map(|(ix, _)| *ix), Some(0));
    assert!(
        loaded.len() < paths.len(),
        "only the files near the viewport load: {loaded:?}"
    );
    let sessions = cx.update(|_, app| {
        let state = view.read(app).store.snapshot();
        state.repos[0]
            .diff_sessions
            .keys()
            .copied()
            .collect::<Vec<_>>()
    });
    for (_, session) in &loaded {
        assert!(
            sessions.contains(session),
            "a loaded section reads its own session"
        );
    }
    assert_eq!(sessions.len(), loaded.len());
}

#[gpui::test]
fn turning_the_stream_off_closes_its_sessions(cx: &mut gpui::TestAppContext) {
    let (store, events) = AppStore::new_test(Arc::new(TestBackend));
    let (view, cx) = cx.add_window_view(|window, cx| {
        super::super::GitCometView::new(store, events, None, window, cx)
    });
    let paths: Vec<String> = (0..10).map(|ix| format!("file_{ix:02}.rs")).collect();
    apply_state(cx, &view, stream_state(&paths, "file_00.rs"));
    draw_and_drain_test_window(cx);
    let sessions = |cx: &mut gpui::VisualTestContext| {
        cx.update(|_, app| view.read(app).store.snapshot().repos[0].diff_sessions.len())
    };
    assert!(sessions(cx) > 0, "the stream opened sessions");

    // The store's own state, so the sessions it opened are still in it.
    let mut off = (*cx.update(|_, app| view.read(app).store.snapshot())).clone();
    off.diff_selection_mode = DiffSelectionMode::Single;
    off.repos[0].diff_state.stream_scope = None;
    apply_state(cx, &view, Arc::new(off));
    draw_and_drain_test_window(cx);

    assert_eq!(sessions(cx), 0, "every stream session is closed");
}

#[gpui::test]
fn the_menu_toggle_turns_the_stream_on_and_remembers_it(cx: &mut gpui::TestAppContext) {
    let (store, events) = AppStore::new_test(Arc::new(TestBackend));
    let (view, cx) = cx.add_window_view(|window, cx| {
        super::super::GitCometView::new(store, events, None, window, cx)
    });
    let paths: Vec<String> = (0..3).map(|ix| format!("file_{ix:02}.rs")).collect();
    let mut single = (*stream_state(&paths, "file_00.rs")).clone();
    single.diff_selection_mode = DiffSelectionMode::Single;
    apply_state(cx, &view, Arc::new(single));

    cx.update(|window, app| {
        view.update(app, |this, cx| {
            this.popover_host.update(cx, |host, cx| {
                host.context_menu_activate_action(
                    ContextMenuAction::SetDiffStream { on: true },
                    window,
                    cx,
                );
            });
        });
    });
    wait_until(cx, "the store streams the diff", |cx| {
        cx.update(|_, app| {
            view.read(app).store.snapshot().diff_selection_mode == DiffSelectionMode::Stream
        })
    });

    let remembered = cx.update(|_, app| view.read(app).ui_model.read(app).preferences.diff.stream);
    assert!(
        remembered,
        "the toggle is saved with the window's preferences"
    );
}

#[gpui::test]
fn the_stream_scrolls_between_the_panes_header_and_bottom_bar(cx: &mut gpui::TestAppContext) {
    let (store, events) = AppStore::new_test(Arc::new(TestBackend));
    let (view, cx) = cx.add_window_view(|window, cx| {
        super::super::GitCometView::new(store, events, None, window, cx)
    });
    let paths: Vec<String> = (0..40).map(|ix| format!("file_{ix:02}.rs")).collect();
    apply_state(cx, &view, stream_state(&paths, "file_00.rs"));
    draw_and_drain_test_window(cx);

    let bounds = |cx: &mut gpui::VisualTestContext, selector: &'static str| {
        cx.debug_bounds(selector)
            .unwrap_or_else(|| panic!("{selector} is drawn with the stream on"))
    };
    let header = bounds(cx, "diff_file_header");
    let bar = bounds(cx, "diff_bottom_bar");
    let stream = bounds(cx, "diff_stream");
    assert!(
        header.bottom() <= stream.top() && stream.bottom() <= bar.top(),
        "only the content area streams: header {header:?}, stream {stream:?}, bar {bar:?}"
    );
    for control in ["diff_inline", "diff_split", "diff_action_menu"] {
        bounds(cx, control);
    }
    bounds(cx, "diff_stream_title");
    let scrollbar = bounds(cx, "diff_stream_scrollbar");
    assert!(
        scrollbar.right() <= stream.right() && scrollbar.size.height > gpui::px(0.0),
        "the stream shows its scrollbar: {scrollbar:?}"
    );
    assert_eq!(
        diff_bar_position(cx, &view).as_deref(),
        Some("1 of 40 files")
    );
}

#[gpui::test]
fn the_top_files_heading_stays_pinned_until_the_next_one_pushes_it_out(
    cx: &mut gpui::TestAppContext,
) {
    let (store, events) = AppStore::new_test(Arc::new(TestBackend));
    let (view, cx) = cx.add_window_view(|window, cx| {
        super::super::GitCometView::new(store, events, None, window, cx)
    });
    let paths: Vec<String> = (0..40).map(|ix| format!("file_{ix:02}.rs")).collect();
    apply_state(cx, &view, stream_state(&paths, "file_00.rs"));
    draw_and_drain_test_window(cx);
    let scroll_to = |cx: &mut gpui::VisualTestContext, top: gpui::Pixels| {
        cx.update(|_, app| {
            let stream = view.read(app).main_pane.read(app).diff_stream.clone();
            stream.update(app, |stream, cx| stream.scroll_to(top, cx));
        });
        draw_and_drain_test_window(cx);
    };
    let second_top = cx.update(|_, app| {
        let stream = view.read(app).main_pane.read(app).diff_stream.read(app);
        stream.section_tops()[1]
    });
    let stream = cx.debug_bounds("diff_stream").expect("the stream");

    // Inside the first file: its heading sits at the top of the stream.
    scroll_to(cx, gpui::px(10.0));
    let pinned = cx
        .debug_bounds("diff_stream_pinned_heading")
        .expect("a pinned heading while scrolled into a file");
    assert_eq!(pinned.top(), stream.top());

    // The second file's heading has arrived: it pushes the first one up.
    let overlap = pinned.size.height / 2.0;
    scroll_to(cx, second_top - overlap);
    let pushed = cx
        .debug_bounds("diff_stream_pinned_heading")
        .expect("the heading on its way out");
    assert_eq!(pushed.bottom(), stream.top() + overlap);

    // Past the boundary the second file's heading is the pinned one.
    scroll_to(cx, second_top + gpui::px(10.0));
    let next = cx
        .debug_bounds("diff_stream_pinned_heading")
        .expect("the next file's heading");
    assert_eq!(next.top(), stream.top());
}

/// The stream's scroll position and section tops.
fn stream_scroll(
    cx: &mut gpui::VisualTestContext,
    view: &gpui::Entity<super::super::GitCometView>,
) -> (gpui::Pixels, std::rc::Rc<[gpui::Pixels]>) {
    cx.update(|_, app| {
        let stream = view.read(app).main_pane.read(app).diff_stream.read(app);
        (stream.scroll_top(), stream.section_tops())
    })
}

fn scroll_stream_to(
    cx: &mut gpui::VisualTestContext,
    view: &gpui::Entity<super::super::GitCometView>,
    top: gpui::Pixels,
) {
    cx.update(|_, app| {
        let stream = view.read(app).main_pane.read(app).diff_stream.clone();
        stream.update(app, |stream, cx| stream.scroll_to(top, cx));
    });
    draw_and_drain_test_window(cx);
}

#[gpui::test]
fn selecting_a_file_scrolls_the_stream_to_it_once(cx: &mut gpui::TestAppContext) {
    let (store, events) = AppStore::new_test(Arc::new(TestBackend));
    let (view, cx) = cx.add_window_view(|window, cx| {
        super::super::GitCometView::new(store, events, None, window, cx)
    });
    let paths: Vec<String> = (0..40).map(|ix| format!("file_{ix:02}.rs")).collect();
    apply_state(cx, &view, stream_state(&paths, "file_00.rs"));
    draw_and_drain_test_window(cx);
    assert_eq!(stream_scroll(cx, &view).0, gpui::px(0.0));

    // A click in the file list: a new target under a new request.
    let mut clicked = (*stream_state(&paths, "file_08.rs")).clone();
    clicked.repos[0].diff_state.selection_request_rev = 1;
    let clicked = Arc::new(clicked);
    apply_state(cx, &view, clicked.clone());
    draw_and_drain_test_window(cx);
    let (top, tops) = stream_scroll(cx, &view);
    assert_eq!(top, tops[8], "the clicked file's heading is at the top");

    // The same request does not pull the stream back after a scroll.
    scroll_stream_to(cx, &view, tops[8] + gpui::px(10.0));
    apply_state(cx, &view, clicked);
    draw_and_drain_test_window(cx);
    assert_eq!(stream_scroll(cx, &view).0, tops[8] + gpui::px(10.0));
}

#[gpui::test]
fn scrolling_moves_the_selection_to_the_file_at_the_top(cx: &mut gpui::TestAppContext) {
    let (store, events) = AppStore::new_test(Arc::new(TestBackend));
    let (view, cx) = cx.add_window_view(|window, cx| {
        super::super::GitCometView::new(store, events, None, window, cx)
    });
    let paths: Vec<String> = (0..40).map(|ix| format!("file_{ix:02}.rs")).collect();
    apply_state(cx, &view, stream_state(&paths, "file_00.rs"));
    draw_and_drain_test_window(cx);
    let (_, tops) = stream_scroll(cx, &view);

    // The file a click left selected in the list gives way to the scroll.
    let repo_id = RepoId(7101);
    cx.update(|_, app| {
        let details = view.read(app).details_pane.clone();
        details.update(app, |pane, _| {
            pane.status_multi_selection.insert(
                repo_id,
                crate::view::StatusMultiSelection {
                    unstaged: vec!["file_00.rs".into()],
                    ..Default::default()
                },
            );
        });
    });

    let scrolled = tops[5] + gpui::px(10.0);
    scroll_stream_to(cx, &view, scrolled);
    let fifth = DiffTarget::working_tree("file_05.rs".into(), DiffArea::Unstaged);
    wait_until(cx, "the store selects the top file", |cx| {
        cx.update(|_, app| {
            view.read(app).store.snapshot().repos[0]
                .diff_state
                .diff_target
                .as_ref()
                == Some(&fifth)
        })
    });
    draw_and_drain_test_window(cx);
    let state = cx.update(|_, app| view.read(app).store.snapshot());
    assert_eq!(
        state.repos[0].diff_state.selection_request_rev, 0,
        "the stream's own report is not a request to scroll"
    );
    assert_eq!(stream_scroll(cx, &view).0, scrolled, "and scrolls nothing");
    let still_selected = cx.update(|_, app| {
        view.read(app)
            .details_pane
            .read(app)
            .status_multi_selection
            .contains_key(&repo_id)
    });
    assert!(
        !still_selected,
        "the list highlights the file at the top, not the clicked one"
    );
}

#[gpui::test]
fn the_stream_holds_its_place_when_a_file_above_leaves(cx: &mut gpui::TestAppContext) {
    let (store, events) = AppStore::new_test(Arc::new(TestBackend));
    let (view, cx) = cx.add_window_view(|window, cx| {
        super::super::GitCometView::new(store, events, None, window, cx)
    });
    let paths: Vec<String> = (0..40).map(|ix| format!("file_{ix:02}.rs")).collect();
    apply_state(cx, &view, stream_state(&paths, "file_00.rs"));
    draw_and_drain_test_window(cx);
    let (_, tops) = stream_scroll(cx, &view);
    scroll_stream_to(cx, &view, tops[5] + gpui::px(10.0));

    // file_02 is staged away: file_05 is now the fifth section. The store's
    // own state, so the repository and its stream stay the same ones.
    let mut fewer = (*cx.update(|_, app| view.read(app).store.snapshot())).clone();
    let Loadable::Ready(status) = &fewer.repos[0].status else {
        panic!("the stream's repository has a status");
    };
    let status = RepoStatus::clone(status);
    fewer.repos[0].status = Loadable::Ready(
        RepoStatus {
            unstaged: Arc::new(
                status
                    .unstaged
                    .iter()
                    .filter(|file| file.path != Path::new("file_02.rs"))
                    .cloned()
                    .collect(),
            ),
            ..status
        }
        .into(),
    );
    apply_state(cx, &view, Arc::new(fewer));
    draw_and_drain_test_window(cx);

    let (top, tops) = stream_scroll(cx, &view);
    assert_eq!(
        top,
        tops[4] + gpui::px(10.0),
        "the same line of file_05 is still at the top"
    );
}

fn press_key(cx: &mut gpui::VisualTestContext, keystroke: &str) {
    cx.simulate_keystrokes(keystroke);
    draw_and_drain_test_window(cx);
}

fn selected_path(
    cx: &mut gpui::VisualTestContext,
    view: &gpui::Entity<super::super::GitCometView>,
) -> Option<std::path::PathBuf> {
    cx.update(|_, app| {
        view.read(app).store.snapshot().repos[0]
            .diff_state
            .diff_target
            .as_ref()
            .and_then(|target| target.file_path())
            .map(std::path::PathBuf::from)
    })
}

#[gpui::test]
fn file_and_change_keys_move_the_stream(cx: &mut gpui::TestAppContext) {
    let (store, events) = AppStore::new_test(Arc::new(TestBackend));
    let (view, cx) = cx.add_window_view(|window, cx| {
        super::super::GitCometView::new(store, events, None, window, cx)
    });
    let paths: Vec<String> = (0..40).map(|ix| format!("file_{ix:02}.rs")).collect();
    apply_state(cx, &view, stream_state(&paths, "file_00.rs"));
    draw_and_drain_test_window(cx);
    cx.update(|window, app| {
        let handle = view
            .read(app)
            .diff_renderer
            .read(app)
            .diff_panel_focus_handle
            .clone();
        window.focus(&handle, app);
    });
    let (_, tops) = stream_scroll(cx, &view);
    // The key's file is selected, and the stream has scrolled to it.
    let wait_for = |cx: &mut gpui::VisualTestContext, ix: usize, why: &'static str| {
        let path = std::path::PathBuf::from(&paths[ix]);
        wait_until(cx, why, |cx| {
            // The fixture's view takes the store's state when asked.
            sync_store_snapshot(cx, &view);
            // Heights settle as files load, so the tops are read afresh.
            let (top, tops) = stream_scroll(cx, &view);
            selected_path(cx, &view).as_ref() == Some(&path) && top == tops[ix]
        });
    };

    press_key(cx, "f4");
    wait_for(cx, 1, "F4 selects the next file and scrolls to it");
    press_key(cx, "f7");
    wait_for(
        cx,
        2,
        "F7 past a file's last change crosses into the next file",
    );
    press_key(cx, "shift-f7");
    wait_for(cx, 1, "Shift-F7 crosses into the previous file");
    press_key(cx, "f1");
    wait_for(cx, 0, "F1 selects the previous file and scrolls to it");

    // PageDown pages the stream, not a single file.
    press_key(cx, "pagedown");
    assert!(stream_scroll(cx, &view).0 > tops[0]);
}

#[gpui::test]
fn the_headers_layout_toggle_reaches_every_live_file(cx: &mut gpui::TestAppContext) {
    let (store, events) = AppStore::new_test(Arc::new(TestBackend));
    let (view, cx) = cx.add_window_view(|window, cx| {
        super::super::GitCometView::new(store, events, None, window, cx)
    });
    let paths: Vec<String> = (0..40).map(|ix| format!("file_{ix:02}.rs")).collect();
    apply_state(cx, &view, stream_state(&paths, "file_00.rs"));
    draw_and_drain_test_window(cx);
    let layouts = |cx: &mut gpui::VisualTestContext| {
        cx.update(|_, app| {
            let stream = view.read(app).main_pane.read(app).diff_stream.read(app);
            stream
                .loaded_renderers()
                .iter()
                .map(|renderer| renderer.read(app).diff_view)
                .collect::<Vec<_>>()
        })
    };
    let live = layouts(cx);
    assert!(live.len() > 1, "several files are live: {live:?}");

    for mode in [DiffViewMode::Split, DiffViewMode::Inline] {
        cx.update(|_, app| view.update(app, |this, cx| this.set_diff_view_mode(mode, cx)));
        draw_and_drain_test_window(cx);
        let live = layouts(cx);
        assert!(
            !live.is_empty() && live.iter().all(|layout| *layout == mode),
            "every live file is laid out {mode:?}: {live:?}"
        );
    }
}

#[gpui::test]
fn edit_is_on_each_files_heading_and_blame_reaches_every_live_file(cx: &mut gpui::TestAppContext) {
    let (store, events) = AppStore::new_test(Arc::new(TestBackend));
    let (view, cx) = cx.add_window_view(|window, cx| {
        super::super::GitCometView::new(store, events, None, window, cx)
    });
    let paths: Vec<String> = (0..40).map(|ix| format!("file_{ix:02}.rs")).collect();
    apply_state(cx, &view, stream_state(&paths, "file_00.rs"));
    draw_and_drain_test_window(cx);

    // One file is edited at a time, so the shared header offers no Edit.
    assert!(cx.debug_bounds("diff_edit").is_none());
    let edit = cx
        .debug_bounds("diff_stream_file_edit")
        .expect("a file's heading has its own Edit");
    cx.simulate_click(edit.center(), gpui::Modifiers::default());
    wait_until(cx, "the file opens in the editor", |cx| {
        cx.update(|_, app| {
            view.read(app).store.snapshot().repos[0]
                .diff_state
                .edit_mode
        })
    });

    // Blame in the header is every live file's annotation column.
    apply_state(cx, &view, stream_state(&paths, "file_00.rs"));
    draw_and_drain_test_window(cx);
    cx.update(|_, app| view.update(app, |this, cx| this.set_annotate_enabled(true, cx)));
    draw_and_drain_test_window(cx);
    let annotated = cx.update(|_, app| {
        let stream = view.read(app).main_pane.read(app).diff_stream.read(app);
        stream
            .loaded_renderers()
            .iter()
            .map(|renderer| renderer.read(app).annotate_enabled)
            .collect::<Vec<_>>()
    });
    assert!(
        !annotated.is_empty() && annotated.iter().all(|on| *on),
        "every live file shows blame: {annotated:?}"
    );
}

#[gpui::test]
fn pressing_in_a_file_below_the_top_selects_that_file(cx: &mut gpui::TestAppContext) {
    let (store, events) = AppStore::new_test(Arc::new(TestBackend));
    let (view, cx) = cx.add_window_view(|window, cx| {
        super::super::GitCometView::new(store, events, None, window, cx)
    });
    let paths: Vec<String> = (0..40).map(|ix| format!("file_{ix:02}.rs")).collect();
    apply_state(cx, &view, stream_state(&paths, "file_00.rs"));
    draw_and_drain_test_window(cx);
    let (_, tops) = stream_scroll(cx, &view);
    let stream = cx.debug_bounds("diff_stream").expect("the stream");

    // Inside the second file, with the first still at the top: the bottom
    // bar's Stage must act on the file being worked in.
    let inside_second = gpui::point(
        stream.left() + gpui::px(200.0),
        stream.top() + (tops[1] + tops[2]) / 2.0,
    );
    cx.simulate_mouse_down(
        inside_second,
        gpui::MouseButton::Left,
        gpui::Modifiers::default(),
    );
    cx.simulate_mouse_up(
        inside_second,
        gpui::MouseButton::Left,
        gpui::Modifiers::default(),
    );
    wait_until(cx, "the pressed file is selected", |cx| {
        selected_path(cx, &view).as_deref() == Some(Path::new("file_01.rs"))
    });
    assert_eq!(stream_scroll(cx, &view).0, gpui::px(0.0), "nothing scrolls");
}

#[gpui::test]
fn space_in_a_focused_file_stages_without_closing_or_retargeting_the_stream(
    cx: &mut gpui::TestAppContext,
) {
    let (store, events) = AppStore::new_test(Arc::new(TestBackend));
    let (view, cx) = cx.add_window_view(|window, cx| {
        super::super::GitCometView::new(store, events, None, window, cx)
    });
    let paths: Vec<String> = (0..40).map(|ix| format!("file_{ix:02}.rs")).collect();
    apply_state(cx, &view, stream_state(&paths, "file_00.rs"));
    draw_and_drain_test_window(cx);
    let (_, tops) = stream_scroll(cx, &view);
    let stream = cx.debug_bounds("diff_stream").expect("the stream");
    let session_targets = |cx: &mut gpui::VisualTestContext| {
        cx.update(|_, app| {
            let state = view.read(app).store.snapshot();
            let mut targets: Vec<_> = state.repos[0]
                .diff_sessions
                .values()
                .map(|session| session.target.clone())
                .collect();
            targets.sort_by_key(|target| target.file_path().map(std::path::PathBuf::from));
            targets
        })
    };
    assert!(!session_targets(cx).is_empty(), "the stream has sessions");

    // Keyboard focus inside the second file, then Space.
    let inside_second = gpui::point(
        stream.left() + gpui::px(200.0),
        stream.top() + (tops[1] + tops[2]) / 2.0,
    );
    cx.simulate_click(inside_second, gpui::Modifiers::default());
    wait_until(cx, "the pressed file is selected", |cx| {
        sync_store_snapshot(cx, &view);
        selected_path(cx, &view).as_deref() == Some(Path::new("file_01.rs"))
    });
    press_key(cx, "space");
    sync_store_snapshot(cx, &view);

    let state = cx.update(|_, app| view.read(app).store.snapshot());
    assert!(
        state.repos[0].diff_state.stream_scope.is_some(),
        "staging does not end the stream"
    );
    // How many sessions are open follows the heights; what each one shows
    // must not: the pressed file keeps its session, and no two show one file.
    let mut targets = session_targets(cx);
    let open = targets.len();
    targets.dedup();
    let pressed = DiffTarget::working_tree("file_01.rs".into(), DiffArea::Unstaged);
    assert!(
        open > 0 && targets.len() == open && targets.contains(&pressed),
        "no file of the stream turns into its neighbour: {targets:?}"
    );
    assert!(
        cx.debug_bounds("diff_stream").is_some() && cx.debug_bounds("diff_bottom_bar").is_some(),
        "the stream and its bar are still drawn"
    );
}

#[gpui::test]
fn the_file_that_takes_a_staged_files_place_becomes_the_viewed_one(cx: &mut gpui::TestAppContext) {
    let (store, events) = AppStore::new_test(Arc::new(TestBackend));
    let (view, cx) = cx.add_window_view(|window, cx| {
        super::super::GitCometView::new(store, events, None, window, cx)
    });
    let paths: Vec<String> = (0..40).map(|ix| format!("file_{ix:02}.rs")).collect();
    apply_state(cx, &view, stream_state(&paths, "file_00.rs"));
    draw_and_drain_test_window(cx);
    let (_, tops) = stream_scroll(cx, &view);
    let stream = cx.debug_bounds("diff_stream").expect("the stream");
    let inside_second = gpui::point(
        stream.left() + gpui::px(200.0),
        stream.top() + (tops[1] + tops[2]) / 2.0,
    );
    cx.simulate_click(inside_second, gpui::Modifiers::default());
    wait_until(cx, "the pressed file is selected", |cx| {
        sync_store_snapshot(cx, &view);
        selected_path(cx, &view).as_deref() == Some(Path::new("file_01.rs"))
    });

    // file_01 is staged: it leaves the list and the selection is cleared.
    let mut staged = (*cx.update(|_, app| view.read(app).store.snapshot())).clone();
    let Loadable::Ready(status) = &staged.repos[0].status else {
        panic!("the stream's repository has a status");
    };
    let status = RepoStatus::clone(status);
    staged.repos[0].status = Loadable::Ready(
        RepoStatus {
            unstaged: Arc::new(
                status
                    .unstaged
                    .iter()
                    .filter(|file| file.path != Path::new("file_01.rs"))
                    .cloned()
                    .collect(),
            ),
            ..status
        }
        .into(),
    );
    staged.repos[0].diff_state.diff_target = None;
    apply_state(cx, &view, Arc::new(staged));
    wait_until(cx, "the file now in its place is selected", |cx| {
        sync_store_snapshot(cx, &view);
        selected_path(cx, &view).as_deref() == Some(Path::new("file_02.rs"))
    });
    assert_eq!(stream_scroll(cx, &view).0, gpui::px(0.0), "the place holds");
}

#[gpui::test]
fn a_file_keeps_its_height_after_it_unloads(cx: &mut gpui::TestAppContext) {
    let (store, events) = AppStore::new_test(Arc::new(TestBackend));
    let (view, cx) = cx.add_window_view(|window, cx| {
        super::super::GitCometView::new(store, events, None, window, cx)
    });
    let paths: Vec<String> = (0..40).map(|ix| format!("file_{ix:02}.rs")).collect();
    apply_state(cx, &view, stream_state(&paths, "file_00.rs"));
    // The first files load (to nothing, in this fixture) and are measured.
    wait_until(cx, "the first file is measured", |cx| {
        sync_store_snapshot(cx, &view);
        let (_, tops) = stream_scroll(cx, &view);
        tops[1] - tops[0] < tops[39] - tops[38]
    });
    let (_, loaded) = stream_scroll(cx, &view);

    // Far enough that the first files leave the loaded window.
    scroll_stream_to(cx, &view, loaded[30]);
    let live = cx.update(|_, app| {
        let stream = view.read(app).main_pane.read(app).diff_stream.read(app);
        stream.loaded_sections()
    });
    assert!(
        live.iter().all(|(ix, _)| *ix > 5),
        "the first files unloaded: {live:?}"
    );
    let (_, after) = stream_scroll(cx, &view);
    assert_eq!(
        after[..4],
        loaded[..4],
        "an unloaded file stays as tall as it was drawn"
    );
}

#[gpui::test]
fn the_selected_files_heading_wears_the_file_lists_selected_fill(cx: &mut gpui::TestAppContext) {
    let (store, events) = AppStore::new_test(Arc::new(TestBackend));
    let (view, cx) = cx.add_window_view(|window, cx| {
        super::super::GitCometView::new(store, events, None, window, cx)
    });
    let paths: Vec<String> = (0..40).map(|ix| format!("file_{ix:02}.rs")).collect();
    apply_state(cx, &view, stream_state(&paths, "file_00.rs"));
    draw_and_drain_test_window(cx);
    let stream = cx.debug_bounds("diff_stream").expect("the stream");
    let (_, tops) = stream_scroll(cx, &view);

    let first = cx
        .debug_bounds("diff_stream_selected_heading")
        .expect("the selected file's heading is marked");
    assert_eq!(first.top(), stream.top(), "file_00 is selected and first");

    // The selection moves to the file pressed; so does the marked heading.
    let inside_second = gpui::point(
        stream.left() + gpui::px(200.0),
        stream.top() + (tops[1] + tops[2]) / 2.0,
    );
    cx.simulate_click(inside_second, gpui::Modifiers::default());
    wait_until(cx, "the second file's heading is the selected one", |cx| {
        sync_store_snapshot(cx, &view);
        let (_, tops) = stream_scroll(cx, &view);
        cx.debug_bounds("diff_stream_selected_heading")
            .is_some_and(|heading| heading.top() == stream.top() + tops[1])
    });
}

#[gpui::test]
fn a_dragged_divider_and_the_tab_size_reach_every_live_file(cx: &mut gpui::TestAppContext) {
    let (store, events) = AppStore::new_test(Arc::new(TestBackend));
    let (view, cx) = cx.add_window_view(|window, cx| {
        super::super::GitCometView::new(store, events, None, window, cx)
    });
    let paths: Vec<String> = (0..40).map(|ix| format!("file_{ix:02}.rs")).collect();
    apply_state(cx, &view, stream_state(&paths, "file_00.rs"));
    draw_and_drain_test_window(cx);
    let live = cx.update(|_, app| renderers_of(&view, app));
    assert!(live.len() > 1, "several files are live");

    // One file's divider is dragged: the stream gives its ratio to the rest.
    cx.update(|_, app| {
        live[1].update(app, |pane, cx| {
            pane.diff_split_ratio = 0.3;
            cx.notify();
        })
    });
    draw_and_drain_test_window(cx);
    draw_and_drain_test_window(cx);
    let ratios: Vec<f32> = cx.update(|_, app| {
        renderers_of(&view, app)
            .iter()
            .map(|renderer| renderer.read(app).diff_split_ratio)
            .collect()
    });
    assert!(
        ratios.iter().all(|ratio| *ratio == 0.3),
        "every live file splits where the dragged one does: {ratios:?}"
    );

    // Files that load later split there too, and do not reset the rest.
    let (_, tops) = stream_scroll(cx, &view);
    scroll_stream_to(cx, &view, tops[25]);
    draw_and_drain_test_window(cx);
    let ratios: Vec<f32> = cx.update(|_, app| {
        renderers_of(&view, app)
            .iter()
            .map(|renderer| renderer.read(app).diff_split_ratio)
            .collect()
    });
    assert!(
        !ratios.is_empty() && ratios.iter().all(|ratio| *ratio == 0.3),
        "a newly loaded file keeps the dragged ratio: {ratios:?}"
    );

    cx.update(|_, app| view.update(app, |this, cx| this.set_diff_tab_size(2, cx)));
    draw_and_drain_test_window(cx);
    let tabs: Vec<u8> = cx.update(|_, app| {
        renderers_of(&view, app)
            .iter()
            .map(|renderer| renderer.read(app).default_tab_size)
            .collect()
    });
    assert!(
        !tabs.is_empty() && tabs.iter().all(|size| *size == 2),
        "every live file takes the new tab size: {tabs:?}"
    );
}

fn renderers_of(
    view: &gpui::Entity<super::super::GitCometView>,
    app: &gpui::App,
) -> Vec<gpui::Entity<crate::view::panes::diff::DiffRenderer>> {
    view.read(app)
        .main_pane
        .read(app)
        .diff_stream
        .read(app)
        .loaded_renderers()
}

#[gpui::test]
fn a_conflicted_file_is_a_card_with_resolve_not_a_loaded_diff(cx: &mut gpui::TestAppContext) {
    let (store, events) = AppStore::new_test(Arc::new(TestBackend));
    let (view, cx) = cx.add_window_view(|window, cx| {
        super::super::GitCometView::new(store, events, None, window, cx)
    });
    let paths: Vec<String> = (0..6).map(|ix| format!("file_{ix:02}.rs")).collect();
    let mut state = (*stream_state(&paths, "file_00.rs")).clone();
    state.repos[0].status = Loadable::Ready(
        RepoStatus {
            staged: Arc::default(),
            unstaged: Arc::new(
                paths
                    .iter()
                    .map(|path| FileStatus {
                        path: path.into(),
                        kind: if path == "file_01.rs" {
                            FileStatusKind::Conflicted
                        } else {
                            FileStatusKind::Modified
                        },
                        conflict: None,
                    })
                    .collect(),
            ),
        }
        .into(),
    );
    apply_state(cx, &view, Arc::new(state));
    draw_and_drain_test_window(cx);

    let conflicted = DiffTarget::working_tree("file_01.rs".into(), DiffArea::Unstaged);
    let loads_it = cx.update(|_, app| {
        view.read(app).store.snapshot().repos[0]
            .diff_sessions
            .values()
            .any(|session| session.target == conflicted)
    });
    assert!(!loads_it, "the conflicted file opens no diff session");
    assert!(cx.debug_bounds("diff_stream_card").is_some());

    let resolve = cx
        .debug_bounds("diff_stream_card_action")
        .expect("the card offers Resolve");
    cx.simulate_click(resolve.center(), gpui::Modifiers::default());
    wait_until(cx, "the merge tool takes the conflicted file", |cx| {
        let state = cx.update(|_, app| view.read(app).store.snapshot());
        let diff = &state.repos[0].diff_state;
        diff.diff_target.as_ref() == Some(&conflicted) && diff.stream_scope.is_none()
    });
}

#[gpui::test]
fn search_opens_over_the_stream_and_reads_every_file_a_few_at_a_time(
    cx: &mut gpui::TestAppContext,
) {
    let (store, events) = AppStore::new_test(Arc::new(TestBackend));
    let (view, cx) = cx.add_window_view(|window, cx| {
        super::super::GitCometView::new(store, events, None, window, cx)
    });
    let paths: Vec<String> = (0..16).map(|ix| format!("file_{ix:02}.rs")).collect();
    apply_state(cx, &view, stream_state(&paths, "file_00.rs"));
    draw_and_drain_test_window(cx);
    // Ctrl/Cmd+F's route: the pane's search, over the stream.
    let opened = cx.update(|window, app| {
        let main_pane = view.read(app).main_pane.clone();
        main_pane.update(app, |pane, cx| pane.open_search_for_active_view(window, cx))
    });
    assert!(opened, "the stream can be searched");
    cx.update(|_, app| {
        let renderer = view.read(app).diff_renderer.clone();
        renderer.update(app, |pane, cx| {
            pane.diff_search_query = "needle".into();
            cx.notify();
        });
    });

    // Every file is read, though only the ones near the viewport stay loaded.
    let most_live = std::cell::Cell::new(0);
    wait_until(cx, "the search reads every file", |cx| {
        sync_store_snapshot(cx, &view);
        cx.update(|_, app| {
            let stream = view.read(app).main_pane.read(app).diff_stream.read(app);
            most_live.set(most_live.get().max(stream.loaded_renderers().len()));
            stream.search_progress() == Some((paths.len(), true))
        })
    });
    // The window plus the one file being read, never the whole list.
    let most_live = most_live.get();
    assert!(
        most_live < paths.len(),
        "the files are read a few at a time: {most_live} live of {}",
        paths.len()
    );
    let label = cx.update(|_, app| {
        let stream = view.read(app).main_pane.read(app).diff_stream.read(app);
        stream.search_status(app).label().to_string()
    });
    assert_eq!(label, "No matches", "nothing in this fixture has content");
}

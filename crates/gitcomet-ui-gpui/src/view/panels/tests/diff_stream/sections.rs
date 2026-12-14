//! The stream's sections: their sessions, keys, display and headings.

use super::ownership::commit_stream_state;
use super::*;
use crate::view::test_support::repo_ops_rev;
use gitcomet_core::domain::{CommitDetails, CommitFileChange};

/// A session closed and opened again under one id starts its generations
/// over, so a late reply to the first could pass for the second's. A section
/// that scrolls away and back reads a session under a new id.
#[gpui::test]
fn a_section_that_loads_again_reads_a_new_session(cx: &mut gpui::TestAppContext) {
    let (store, events) = AppStore::new_test(Arc::new(TestBackend));
    let (view, cx) = cx.add_window_view(|window, cx| {
        super::super::super::GitCometView::new(store, events, None, window, cx)
    });
    let paths: Vec<String> = (0..40).map(|ix| format!("file_{ix:02}.rs")).collect();
    apply_state(cx, &view, stream_state(&paths, "file_00.rs"));
    draw_and_drain_test_window(cx);
    let session_of_first = |cx: &mut gpui::VisualTestContext| {
        cx.update(|_, app| {
            let stream = view.read(app).main_pane.read(app).diff_stream.read(app);
            stream
                .loaded_sections()
                .into_iter()
                .find(|(ix, _)| *ix == 0)
                .map(|(_, session)| session)
        })
    };
    let first = session_of_first(cx).expect("the first file is loaded");
    let (_, tops) = stream_scroll(cx, &view);

    scroll_stream_to(cx, &view, tops[30]);
    assert_eq!(session_of_first(cx), None, "the first file unloaded");
    scroll_stream_to(cx, &view, gpui::px(0.0));
    let again = session_of_first(cx).expect("the first file loaded again");

    assert_ne!(again, first, "its session is a new one");
    let open = cx.update(|_, app| {
        let state = view.read(app).store.snapshot();
        let sessions = &state.repos[0].diff_sessions;
        (sessions.contains_key(&first), sessions.contains_key(&again))
    });
    assert_eq!(open, (false, true));
}

/// Selects the second file and gives its section the keyboard focus, as a
/// press in its rows does. Returns the file's target.
fn focus_second_file(
    cx: &mut gpui::VisualTestContext,
    view: &gpui::Entity<super::super::super::GitCometView>,
) -> DiffTarget {
    let (_, tops) = stream_scroll(cx, view);
    let stream = cx.debug_bounds("diff_stream").expect("the stream");
    let inside_second = gpui::point(
        stream.left() + gpui::px(200.0),
        stream.top() + (tops[1] + tops[2]) / 2.0,
    );
    cx.simulate_click(inside_second, gpui::Modifiers::default());
    wait_until(cx, "the pressed file is selected", |cx| {
        sync_store_snapshot(cx, view);
        selected_path(cx, view).as_deref() == Some(Path::new("file_01.rs"))
    });
    let target = DiffTarget::working_tree("file_01.rs".into(), DiffArea::Unstaged);
    let focused = cx.update(|window, app| {
        let section = renderers_of(view, app)
            .into_iter()
            .find(|renderer| renderer.read(app).rendered_diff_target() == Some(&target))
            .expect("the second file's section is loaded");
        let focus = section.read(app).diff_panel_focus_handle.clone();
        window.focus(&focus, app);
        focus
    });
    draw_and_drain_test_window(cx);
    assert!(
        cx.update(|window, _| focused.is_focused(window)),
        "the section holds the keyboard focus"
    );
    target
}

/// Every open session's target, sorted by path.
fn session_targets(
    cx: &mut gpui::VisualTestContext,
    view: &gpui::Entity<super::super::super::GitCometView>,
) -> Vec<DiffTarget> {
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
}

/// The store has taken a stage (or any other local action) since `before`.
fn wait_for_stage(
    cx: &mut gpui::VisualTestContext,
    view: &gpui::Entity<super::super::super::GitCometView>,
    before: u64,
) {
    wait_until(cx, "the store to take the stage", |cx| {
        repo_ops_rev(view, cx, RepoId(7101)) > before
    });
}

/// Space in a focused section is the pane's Stage. Run on the section it
/// selected the next file into the section's own session; the pane's flow
/// stages and leaves the stream in place.
#[gpui::test]
fn space_in_a_focused_file_stages_without_closing_or_retargeting_the_stream(
    cx: &mut gpui::TestAppContext,
) {
    let (store, events) = AppStore::new_test(Arc::new(TestBackend));
    let (view, cx) = cx.add_window_view(|window, cx| {
        super::super::super::GitCometView::new(store, events, None, window, cx)
    });
    let paths: Vec<String> = (0..40).map(|ix| format!("file_{ix:02}.rs")).collect();
    apply_state(cx, &view, stream_state(&paths, "file_00.rs"));
    draw_and_drain_test_window(cx);
    let pressed = focus_second_file(cx, &view);
    let before = repo_ops_rev(&view, cx, RepoId(7101));

    press_key(cx, "space");
    wait_for_stage(cx, &view, before);
    sync_store_snapshot(cx, &view);

    let state = cx.update(|_, app| view.read(app).store.snapshot());
    assert!(
        state.repos[0].diff_state.stream_scope.is_some(),
        "staging does not end the stream"
    );
    let mut targets = session_targets(cx, &view);
    let open = targets.len();
    targets.dedup();
    assert!(
        open > 0 && targets.len() == open && targets.contains(&pressed),
        "no file of the stream turns into its neighbour: {targets:?}"
    );
    assert!(
        cx.debug_bounds("diff_stream").is_some() && cx.debug_bounds("diff_bottom_bar").is_some(),
        "the stream and its bar are still drawn"
    );
}

/// Ctrl/Cmd+S in a focused section is the pane's Stage, as Space is. Run on
/// the section it selected the next file into the section's own session,
/// leaving a neighbour's content under the pressed file's heading.
#[gpui::test]
fn the_stage_chord_in_a_focused_file_does_not_retarget_its_section(cx: &mut gpui::TestAppContext) {
    let (store, events) = AppStore::new_test(Arc::new(TestBackend));
    let (view, cx) = cx.add_window_view(|window, cx| {
        super::super::super::GitCometView::new(store, events, None, window, cx)
    });
    let paths: Vec<String> = (0..40).map(|ix| format!("file_{ix:02}.rs")).collect();
    apply_state(cx, &view, stream_state(&paths, "file_00.rs"));
    draw_and_drain_test_window(cx);
    let pressed = focus_second_file(cx, &view);
    let before = repo_ops_rev(&view, cx, RepoId(7101));

    press_key(cx, "ctrl-s");
    wait_for_stage(cx, &view, before);
    sync_store_snapshot(cx, &view);

    let mut targets = session_targets(cx, &view);
    let open = targets.len();
    targets.dedup();
    assert!(
        open > 0 && targets.len() == open && targets.contains(&pressed),
        "no file of the stream turns into its neighbour: {targets:?}"
    );
}

/// Escape in a focused section with no search open moves the focus to the
/// file list, as it does from the single-file diff, and keeps the stream.
#[gpui::test]
fn escape_in_a_focused_file_moves_to_the_file_list(cx: &mut gpui::TestAppContext) {
    let (store, events) = AppStore::new_test(Arc::new(TestBackend));
    let (view, cx) = cx.add_window_view(|window, cx| {
        super::super::super::GitCometView::new(store, events, None, window, cx)
    });
    let paths: Vec<String> = (0..40).map(|ix| format!("file_{ix:02}.rs")).collect();
    apply_state(cx, &view, stream_state(&paths, "file_00.rs"));
    draw_and_drain_test_window(cx);
    let pressed = focus_second_file(cx, &view);

    press_key(cx, "escape");
    sync_store_snapshot(cx, &view);

    let diff_state =
        cx.update(|_, app| view.read(app).store.snapshot().repos[0].diff_state.clone());
    assert!(diff_state.stream_scope.is_some(), "the stream stays");
    assert_eq!(
        diff_state.diff_target,
        Some(pressed),
        "the file stays selected"
    );
    let diff_focused = cx.update(|window, app| {
        view.read(app)
            .diff_renderer
            .read(app)
            .diff_panel_focus_handle
            .contains_focused(window, app)
    });
    assert!(!diff_focused, "the focus left the diff for the file list");
}

/// Alt+S/Alt+I and Alt+B in a focused section are the pane's: run on the
/// section they changed only that section, and the pane put it back.
#[gpui::test]
fn the_layout_and_blame_chords_in_a_focused_file_reach_every_file(cx: &mut gpui::TestAppContext) {
    let (store, events) = AppStore::new_test(Arc::new(TestBackend));
    let (view, cx) = cx.add_window_view(|window, cx| {
        super::super::super::GitCometView::new(store, events, None, window, cx)
    });
    let paths: Vec<String> = (0..40).map(|ix| format!("file_{ix:02}.rs")).collect();
    apply_state(cx, &view, stream_state(&paths, "file_00.rs"));
    draw_and_drain_test_window(cx);
    focus_second_file(cx, &view);
    // The pane's setting, then every live section's.
    let layouts = |cx: &mut gpui::VisualTestContext| {
        cx.update(|_, app| {
            let pane = view.read(app).diff_renderer.read(app).diff_view;
            let sections: Vec<_> = renderers_of(&view, app)
                .iter()
                .map(|renderer| renderer.read(app).diff_view)
                .collect();
            (pane, sections)
        })
    };
    let blame = |cx: &mut gpui::VisualTestContext| {
        cx.update(|_, app| {
            let pane = view.read(app).diff_renderer.read(app).annotate_enabled;
            let sections: Vec<_> = renderers_of(&view, app)
                .iter()
                .map(|renderer| renderer.read(app).annotate_enabled)
                .collect();
            (pane, sections)
        })
    };

    let (start, _) = layouts(cx);
    let (key, mode) = if start == DiffViewMode::Split {
        ("alt-i", DiffViewMode::Inline)
    } else {
        ("alt-s", DiffViewMode::Split)
    };
    press_key(cx, key);
    draw_and_drain_test_window(cx);
    let (pane, sections) = layouts(cx);
    assert!(
        pane == mode && !sections.is_empty() && sections.iter().all(|layout| *layout == mode),
        "{key} lays out the pane and every live file {mode:?}: {pane:?} {sections:?}"
    );

    let (was, _) = blame(cx);
    press_key(cx, "alt-b");
    draw_and_drain_test_window(cx);
    let (pane, sections) = blame(cx);
    assert!(
        pane != was && !sections.is_empty() && sections.iter().all(|on| *on == pane),
        "Alt+B turns blame {} in the pane and every live file: {pane} {sections:?}",
        if was { "off" } else { "on" }
    );
}

/// Alt+E in a focused section opens the pane's editor on the viewed file. A
/// section's own editor would unload as it scrolls away.
#[gpui::test]
fn the_editor_chord_in_a_focused_file_opens_the_panes_editor(cx: &mut gpui::TestAppContext) {
    let (store, events) = AppStore::new_test(Arc::new(TestBackend));
    let (view, cx) = cx.add_window_view(|window, cx| {
        super::super::super::GitCometView::new(store, events, None, window, cx)
    });
    let paths: Vec<String> = (0..40).map(|ix| format!("file_{ix:02}.rs")).collect();
    apply_state(cx, &view, stream_state(&paths, "file_00.rs"));
    draw_and_drain_test_window(cx);
    focus_second_file(cx, &view);

    press_key(cx, "alt-e");

    wait_until(cx, "the pane's editor to open", |cx| {
        cx.update(|_, app| {
            view.read(app).store.snapshot().repos[0]
                .diff_state
                .edit_mode
        })
    });
    let editing_sessions = cx.update(|_, app| {
        view.read(app).store.snapshot().repos[0]
            .diff_sessions
            .values()
            .filter(|session| session.edit_mode)
            .count()
    });
    assert_eq!(
        editing_sessions, 0,
        "no section opened an editor of its own"
    );
}

#[gpui::test]
fn whitespace_markers_and_scroll_sync_reach_every_live_file(cx: &mut gpui::TestAppContext) {
    let (store, events) = AppStore::new_test(Arc::new(TestBackend));
    let (view, cx) = cx.add_window_view(|window, cx| {
        super::super::super::GitCometView::new(store, events, None, window, cx)
    });
    let paths: Vec<String> = (0..40).map(|ix| format!("file_{ix:02}.rs")).collect();
    apply_state(cx, &view, stream_state(&paths, "file_00.rs"));
    draw_and_drain_test_window(cx);
    let settings = |cx: &mut gpui::VisualTestContext| -> Vec<(bool, DiffScrollSync)> {
        cx.update(|_, app| {
            renderers_of(&view, app)
                .iter()
                .map(|renderer| {
                    let pane = renderer.read(app);
                    (pane.reveal_whitespace_chars, pane.diff_scroll_sync)
                })
                .collect()
        })
    };
    let before = settings(cx);
    assert!(before.len() > 1, "several files are live");
    let (revealed, sync) = before[0];
    let next_sync = if sync == DiffScrollSync::None {
        DiffScrollSync::Both
    } else {
        DiffScrollSync::None
    };

    cx.update(|_, app| {
        view.update(app, |this, cx| {
            this.set_diff_reveal_whitespace_chars(!revealed, cx);
            this.set_diff_scroll_sync(next_sync, cx);
        })
    });
    draw_and_drain_test_window(cx);

    let after = settings(cx);
    assert!(
        !after.is_empty() && after.iter().all(|live| *live == (!revealed, next_sync)),
        "every live file takes the new settings: {after:?}"
    );
}

/// Edit is offered by the single-file control's rules: not for a picture,
/// and for a commit's file, which has a working-tree copy to edit.
#[gpui::test]
fn a_heading_offers_edit_where_the_single_file_view_would(cx: &mut gpui::TestAppContext) {
    let (store, events) = AppStore::new_test(Arc::new(TestBackend));
    let (view, cx) = cx.add_window_view(|window, cx| {
        super::super::super::GitCometView::new(store, events, None, window, cx)
    });

    let pictures = vec!["photo.png".to_string()];
    apply_state(cx, &view, stream_state(&pictures, "photo.png"));
    draw_and_drain_test_window(cx);
    assert!(cx.debug_bounds("diff_stream").is_some());
    assert!(
        cx.debug_bounds("diff_stream_file_edit").is_none(),
        "a picture has no text to edit"
    );

    // An SVG is a picture while it shows rendered, and text as its source,
    // as in the single-file view.
    let drawings = vec!["logo.svg".to_string()];
    apply_state(cx, &view, stream_state(&drawings, "logo.svg"));
    draw_and_drain_test_window(cx);
    assert!(
        cx.debug_bounds("diff_stream_file_edit").is_none(),
        "a rendered SVG is a picture"
    );
    cx.update(|_, app| {
        let section = renderers_of(&view, app)
            .into_iter()
            .next()
            .expect("the SVG's section is loaded");
        section.update(app, |pane, cx| {
            pane.rendered_preview_modes
                .set(RenderedPreviewKind::Svg, RenderedPreviewMode::Source);
            cx.notify();
        });
    });
    draw_and_drain_test_window(cx);
    assert!(
        cx.debug_bounds("diff_stream_file_edit").is_some(),
        "an SVG shown as source can be edited"
    );

    let committed = vec!["lib.rs".to_string()];
    apply_state(cx, &view, commit_stream_state(&committed, "lib.rs"));
    draw_and_drain_test_window(cx);
    assert!(cx.debug_bounds("diff_stream").is_some());
    assert!(
        cx.debug_bounds("diff_stream_file_edit").is_some(),
        "a commit's file is edited in the working tree"
    );
}

/// `DiffTarget` equality leaves the rename source out. A list refresh that
/// turns an added file into a rename must still retarget its live session,
/// or it keeps reading the old side from the wrong path.
#[gpui::test]
fn a_changed_rename_source_retargets_the_live_session(cx: &mut gpui::TestAppContext) {
    let (store, events) = AppStore::new_test(Arc::new(TestBackend));
    let (view, cx) = cx.add_window_view(|window, cx| {
        super::super::super::GitCometView::new(store, events, None, window, cx)
    });
    let paths = vec!["new.rs".to_string(), "other.rs".to_string()];
    apply_state(cx, &view, commit_stream_state(&paths, "new.rs"));
    draw_and_drain_test_window(cx);
    let old_side = |cx: &mut gpui::VisualTestContext| {
        cx.update(|_, app| {
            view.read(app).store.snapshot().repos[0]
                .diff_sessions
                .values()
                .find(|session| session.target.file_path() == Some(Path::new("new.rs")))
                .map(|session| session.target.old_file_path().map(std::path::PathBuf::from))
        })
    };
    assert_eq!(old_side(cx), Some(None), "a session reads new.rs as added");

    // The same commit, now listing new.rs as renamed from old.rs.
    let mut renamed = (*cx.update(|_, app| view.read(app).store.snapshot())).clone();
    let Loadable::Ready(details) = &renamed.repos[0].history_state.commit_details else {
        panic!("the commit's details are loaded");
    };
    let mut details = CommitDetails::clone(details);
    let mut change = CommitFileChange::new("new.rs".into(), FileStatusKind::Renamed);
    change.old_path = Some("old.rs".into());
    details.files[0] = change;
    renamed.repos[0].history_state.commit_details = Loadable::Ready(Arc::new(details));
    apply_state(cx, &view, Arc::new(renamed));

    wait_until(cx, "the session to read the rename's old side", |cx| {
        old_side(cx) == Some(Some("old.rs".into()))
    });
}

#[gpui::test]
fn horizontal_scrollbars_follow_the_visible_part_of_a_long_diff(cx: &mut gpui::TestAppContext) {
    use gitcomet_core::domain::{Diff, FileDiffText};
    use gpui::{Modifiers, MouseButton, point, px};

    let (store, events) = AppStore::new_test(Arc::new(TestBackend));
    let (view, cx) = cx.add_window_view(|window, cx| {
        super::super::super::GitCometView::new(store, events, None, window, cx)
    });
    let path = "wide.txt";
    apply_state(
        cx,
        &view,
        stream_state(&[path.into(), "z.txt".into()], path),
    );
    draw_and_drain_test_window(cx);
    let mut state = cx.update(|_, app| (*view.read(app).store.snapshot()).clone());
    let session = Arc::make_mut(&mut state.repos[0].diff_sessions)
        .values_mut()
        .find(|session| session.target.file_path() == Some(Path::new(path)))
        .unwrap();
    let old = "old wide line ".repeat(48);
    let new = "new wide line ".repeat(48);
    let patch = format!(
        "diff --git a/{path} b/{path}\n--- a/{path}\n+++ b/{path}\n@@ -1,80 +1,80 @@\n{}{}",
        format!("-{old}\n").repeat(80),
        format!("+{new}\n").repeat(80)
    );
    session.rev += 1;
    let diff = &mut session.diff_state;
    diff.diff_state_rev += 1;
    diff.diff_rev += 1;
    diff.diff_file_rev += 1;
    diff.diff = Loadable::Ready(Arc::new(Diff::from_unified(session.target.clone(), &patch)));
    diff.diff_file = Loadable::Ready(Some(Arc::new(FileDiffText::new(
        path.into(),
        Some(format!("{old}\n").repeat(80)),
        Some(format!("{new}\n").repeat(80)),
    ))));
    apply_state(cx, &view, Arc::new(state));
    for (mode, selector) in [
        (DiffViewMode::Inline, "diff_hscrollbar"),
        (DiffViewMode::Split, "diff_split_right_hscrollbar"),
    ] {
        cx.update(|_, app| {
            view.update(app, |this, cx| {
                this.set_diff_view_mode(mode, cx);
                this.set_diff_word_wrap(false, cx);
            })
        });
        let renderer = cx.update(|_, app| renderers_of(&view, app)[0].clone());
        let handle = cx.update(|_, app| {
            let pane = renderer.read(app);
            let scroll = if mode == DiffViewMode::Inline {
                &pane.diff_scroll
            } else {
                &pane.diff_split_right_scroll
            };
            scroll.0.borrow().base_handle.clone()
        });
        wait_until(cx, "the file scrolls horizontally", |_| {
            handle.max_offset().x > px(0.0)
        });
        // The test backend's repository error otherwise covers the thumb.
        cx.update(|_, app| crate::view::test_support::dismiss_error_toasts(&view, app));
        scroll_stream_to(cx, &view, px(240.0));
        draw_and_drain_test_window(cx);
        let stream = cx.debug_bounds("diff_stream").unwrap();
        let bar = cx
            .debug_bounds(selector)
            .expect("horizontal scrollbar in the visible part of the diff");
        assert!(
            bar.bottom() <= stream.bottom() && bar.top() >= stream.top(),
            "{bar:?} in {stream:?}"
        );
        if mode == DiffViewMode::Split {
            let left = cx
                .debug_bounds("diff_split_left_hscrollbar")
                .expect("left scrollbar");
            assert!(left.right() <= bar.left());
        }
        let top = stream_scroll(cx, &view).0;
        let before = handle.offset().x;
        assert!(top > px(0.0));
        let start = point(bar.left() + px(10.0), bar.center().y);
        let end = point(start.x + px(60.0), start.y);
        cx.simulate_mouse_move(start, None, Modifiers::default());
        cx.simulate_mouse_down(start, MouseButton::Left, Modifiers::default());
        cx.simulate_mouse_move(end, Some(MouseButton::Left), Modifiers::default());
        draw_and_drain_test_window(cx);
        cx.simulate_mouse_up(end, MouseButton::Left, Modifiers::default());
        draw_and_drain_test_window(cx);
        assert!(handle.offset().x < before, "the drag scrolls {mode:?}");
        let (after, tops) = stream_scroll(cx, &view);
        assert_eq!(after, top);
        scroll_stream_to(cx, &view, tops[1] - px(180.0));
        draw_and_drain_test_window(cx);
        let bar = cx
            .debug_bounds(selector)
            .expect("scrollbar at the file end");
        let (after, tops) = stream_scroll(cx, &view);
        let next_heading = stream.top() + tops[1] - after;
        assert!(
            bar.bottom() <= next_heading + px(1.0),
            "the track stays with its file"
        );
        assert!(
            bar.top() >= handle.bounds().bottom() - px(1.0),
            "the last row stays above the scrollbar: {bar:?} vs {:?}",
            handle.bounds()
        );
    }
    cx.update(|_, app| view.update(app, |this, cx| this.set_diff_word_wrap(true, cx)));
    draw_and_drain_test_window(cx);
    assert!(cx.debug_bounds("diff_split_left_hscrollbar").is_none());
    assert!(cx.debug_bounds("diff_split_right_hscrollbar").is_none());
}

/// Ignore case in the header is every live file's comparison.
#[gpui::test]
fn ignore_case_applies_to_every_live_file(cx: &mut gpui::TestAppContext) {
    use crate::view::DiffCaseMode;

    let (store, events) = AppStore::new_test(Arc::new(TestBackend));
    let (view, cx) = cx.add_window_view(|window, cx| {
        super::super::super::GitCometView::new(store, events, None, window, cx)
    });
    let paths: Vec<String> = (0..4).map(|ix| format!("file_{ix:02}.rs")).collect();
    apply_state(cx, &view, stream_state(&paths, "file_00.rs"));
    draw_and_drain_test_window(cx);

    cx.update(|_, app| {
        view.update(app, |this, cx| {
            this.set_diff_case_mode(DiffCaseMode::Ignore, cx)
        })
    });
    draw_and_drain_test_window(cx);

    let modes = cx.update(|_, app| {
        renderers_of(&view, app)
            .iter()
            .map(|renderer| renderer.read(app).diff_case_mode)
            .collect::<Vec<_>>()
    });
    assert!(
        !modes.is_empty() && modes.iter().all(|mode| *mode == DiffCaseMode::Ignore),
        "every live file ignores case: {modes:?}"
    );
}

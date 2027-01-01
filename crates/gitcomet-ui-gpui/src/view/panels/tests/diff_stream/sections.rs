//! The stream's sections: their sessions, keys, display and headings.

use super::ownership::commit_stream_state;
use super::*;
use crate::view::test_support::{path_menu_edit_enabled, repo_ops_rev};
use gitcomet_core::domain::{CommitDetails, CommitFileChange};

/// A session closed and opened again under one id starts its generations
/// over, so a late reply to the first could pass for the second's. A section
/// that scrolls away and back reads a session under a new id.
#[gpui::test]
fn a_section_that_loads_again_reads_a_new_session(cx: &mut gpui::TestAppContext) {
    let (store, events) = AppStore::new_test(Arc::new(TestBackend));
    let (view, cx) = super::super::super::GitCometView::open_test_window(cx, store, events);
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
    drain_store_worker(&view, cx);
    let open = cx.update(|_, app| {
        let state = view.read(app).store.snapshot();
        let sessions = &state.repos[0].diff_sessions;
        (sessions.contains_key(&first), sessions.contains_key(&again))
    });
    assert_eq!(open, (false, true));
}

#[gpui::test]
fn a_tab_size_chosen_through_the_section_survives_unloading(cx: &mut gpui::TestAppContext) {
    let (store, events) = AppStore::new_test(Arc::new(TestBackend));
    let (view, cx) = GitCometView::open_test_window(cx, store, events);
    let paths: Vec<_> = (0..40).map(|ix| format!("file_{ix:02}.rs")).collect();
    apply_state(cx, &view, stream_state(&paths, &paths[0]));
    let viewed = |cx: &mut gpui::VisualTestContext| {
        drain_store_worker(&view, cx);
        sync_store_snapshot(cx, &view);
        cx.update(|_, app| {
            view.read(app)
                .main_pane
                .read(app)
                .diff_stream
                .read(app)
                .viewed_text_renderer()
                .unwrap()
        })
    };
    let first = viewed(cx);
    cx.update(|_, app| first.update(app, |pane, _| pane.set_tab_size_override(Some(8))));
    let (_, tops) = stream_scroll(cx, &view);
    scroll_stream_to(cx, &view, tops[30]);
    let other = viewed(cx);
    cx.update(|_, app| {
        assert!(!renderers_of(&view, app).contains(&first));
        assert_ne!(
            other.read(app).effective_tab_size().1,
            "Chosen for this file"
        );
    });
    scroll_stream_to(cx, &view, gpui::px(0.0));
    let reopened = viewed(cx);
    assert_ne!(first, reopened);
    cx.update(|_, app| {
        assert_eq!(
            reopened.read(app).effective_tab_size(),
            (8, "Chosen for this file")
        );
    });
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
    let target = DiffTarget::working_tree("file_01.rs".into(), DiffArea::Unstaged);
    wait_for_viewed_file(
        cx,
        view,
        target.file_path(),
        None,
        "the pressed file is selected",
    );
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
    let (view, cx) = super::super::super::GitCometView::open_test_window(cx, store, events);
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
    let (view, cx) = super::super::super::GitCometView::open_test_window(cx, store, events);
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
    let (view, cx) = super::super::super::GitCometView::open_test_window(cx, store, events);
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

#[gpui::test]
fn layout_and_blame_shortcuts_apply_only_to_the_viewed_file(cx: &mut gpui::TestAppContext) {
    let (store, events) = AppStore::new_test(Arc::new(TestBackend));
    let (view, cx) = super::super::super::GitCometView::open_test_window(cx, store, events);
    let paths: Vec<String> = (0..40).map(|ix| format!("file_{ix:02}.rs")).collect();
    apply_state(cx, &view, stream_state(&paths, "file_00.rs"));
    draw_and_drain_test_window(cx);
    focus_second_file(cx, &view);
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
    assert_eq!(pane, start);
    assert_eq!(sections[1], mode);
    assert_eq!(sections.iter().filter(|layout| **layout == mode).count(), 1);

    let (was, _) = blame(cx);
    press_key(cx, "alt-b");
    draw_and_drain_test_window(cx);
    let (pane, sections) = blame(cx);
    assert_eq!(pane, was);
    assert!(sections[1]);
    assert_eq!(sections.iter().filter(|on| **on).count(), 1);
    press_key(cx, "alt-b");
    assert!(blame(cx).1.iter().all(|on| !*on));
}

#[gpui::test]
fn file_headings_copy_the_absolute_path_even_when_clipped_or_pinned(cx: &mut gpui::TestAppContext) {
    let (store, events) = AppStore::new_test(Arc::new(TestBackend));
    let (view, cx) = GitCometView::open_test_window(cx, store, events);
    let paths = [
        "a/mod.rs".to_string(),
        "b/a/long/path/with/a/longer/name/than/the/available/space/Résumé 2.rs".into(),
        "c.rs".into(),
        "d.rs".into(),
    ];
    apply_state(cx, &view, stream_state(&paths, &paths[0]));
    cx.simulate_resize(gpui::size(px(920.0), px(900.0)));
    for ui_font_size_px in [14, 24] {
        cx.update(|_, app| {
            gitcomet_ui_kit::globals::set(
                app,
                crate::appearance::Appearance {
                    density: crate::appearance::UiDensity::Spacious,
                    ui_font_size_px,
                    ..Default::default()
                },
            );
            view.update(app, |this, cx| this.notify_font_preferences_changed(cx));
        });
        draw_and_drain_test_window(cx);
        let stream = cx.debug_bounds("diff_stream").unwrap();
        let copy = cx.debug_bounds("diff_stream_section_copy_1").unwrap();
        let menu = cx.debug_bounds("diff_stream_section_view_1").unwrap();
        assert!(
            copy.left() > stream.left() + stream.size.width / 3.0,
            "leave room for the name before {copy:?} in {stream:?} at {ui_font_size_px}px"
        );
        assert!(copy.right() <= menu.left());
    }
    let root = std::env::temp_dir().join("gitcomet_stream_view");
    let expected = |ix: usize| {
        root.join(paths[ix].replace('/', std::path::MAIN_SEPARATOR_STR))
            .display()
            .to_string()
    };
    let copy = cx.debug_bounds("diff_stream_section_copy_1").unwrap();
    cx.simulate_click(copy.center(), Modifiers::default());
    draw_and_drain_test_window(cx);
    assert_eq!(
        cx.read_from_clipboard()
            .and_then(|item| item.text())
            .as_deref(),
        Some(expected(1).as_str())
    );
    assert_eq!(
        selected_path(cx, &view).as_deref(),
        Some(Path::new("a/mod.rs"))
    );

    cx.simulate_resize(gpui::size(px(1680.0), px(900.0)));
    draw_and_drain_test_window(cx);
    scroll_stream_to(cx, &view, px(75.0));
    let pinned = cx.debug_bounds("diff_stream_pinned_heading").unwrap();
    let copy = cx.debug_bounds("diff_stream_pinned_copy_0").unwrap();
    assert!(pinned.contains(&copy.center()));
    assert!(copy.right() < pinned.left() + pinned.size.width / 4.0);
    cx.simulate_click(copy.center(), Modifiers::default());
    assert_eq!(
        cx.read_from_clipboard()
            .and_then(|item| item.text())
            .as_deref(),
        Some(expected(0).as_str())
    );
    cx.update(|_, app| {
        let notices = view.read(app).toast_host.read(app).toasts_for_tests(app);
        assert_eq!(
            notices,
            vec![
                (
                    components::ToastKind::Success,
                    "Absolute path copied to clipboard".to_owned()
                );
                2
            ]
        );
    });
}

fn heading_background(
    cx: &mut gpui::VisualTestContext,
    heading: gpui::Bounds<gpui::Pixels>,
) -> gpui::Background {
    cx.update(|window, app| {
        let _ = window.draw(app);
        let scale = window.scale_factor();
        let mut bands = window.painted_quads().into_iter().filter(|quad| {
            (quad.bounds.top().0 - f32::from(heading.top()) * scale).abs() <= 1.0
                && (quad.bounds.size.width.0 - f32::from(heading.size.width) * scale).abs() <= 1.0
                && (quad.bounds.size.height.0 - f32::from(heading.size.height) * scale).abs() <= 1.0
        });
        let body = bands.next().expect("file heading");
        let border = bands
            .find(|quad| quad.border_widths.top.0 > 0.0)
            .expect("heading dividers");
        assert_eq!(border.border_widths.top.0, scale);
        assert_eq!(border.border_widths.bottom.0, scale);
        assert_eq!(border.border_widths.left.0, 0.0);
        assert_eq!(border.border_widths.right.0, 0.0);
        body.background
    })
}

#[gpui::test]
fn compact_file_headings_have_thin_dividers_and_only_the_selection_is_tinted(
    cx: &mut gpui::TestAppContext,
) {
    let (store, events) = AppStore::new_test(Arc::new(TestBackend));
    let (view, cx) = GitCometView::open_test_window(cx, store, events);
    apply_state(
        cx,
        &view,
        stream_state(&["a.rs".into(), "b.rs".into()], "a.rs"),
    );
    draw_and_drain_test_window(cx);
    let first = cx.debug_bounds("diff_stream_selected_heading").unwrap();
    let mut second = first;
    second.origin.y += stream_scroll(cx, &view).1[1];
    let toolbar = cx.debug_bounds("diff_file_header").unwrap();
    let stage = cx.debug_bounds("diff_stream_section_stage_0").unwrap();
    assert!(first.size.height < toolbar.size.height);
    assert!(stage.top() > first.top() && stage.bottom() < first.bottom());
    let theme = cx.update(|_, app| renderers_of(&view, app)[0].read(app).theme);
    let canvas = theme.colors.surface.canvas;
    let selected = crate::view::rows::selected_file_row_bg(theme, canvas);
    assert_eq!(heading_background(cx, first), selected.into());
    assert_eq!(heading_background(cx, second), canvas.into());
}

#[gpui::test]
fn file_headings_keep_fading_when_pinned_and_settle_immediately_with_reduced_motion(
    cx: &mut gpui::TestAppContext,
) {
    let (store, events) = AppStore::new_test(Arc::new(TestBackend));
    let (view, cx) = GitCometView::open_test_window(cx, store, events);
    let paths = (0..10)
        .map(|ix| format!("file_{ix}.rs"))
        .collect::<Vec<_>>();
    let mut state = stream_state(&paths, &paths[0]);
    apply_state(cx, &view, state.clone());
    draw_and_drain_test_window(cx);
    let first = cx.debug_bounds("diff_stream_selected_heading").unwrap();
    let mut second = first;
    let offset = stream_scroll(cx, &view).1[1];
    second.origin.y += offset;
    let active = heading_background(cx, first);
    let idle = heading_background(cx, second);
    crate::ui_runtime::with_override(crate::ui_runtime::UiRuntime::live(), || {
        cx.update(|_, app| app.set_reduce_motion(false));
        Arc::make_mut(&mut state).repos[0].diff_state.diff_target = Some(DiffTarget::working_tree(
            paths[1].clone().into(),
            DiffArea::Unstaged,
        ));
        apply_state(cx, &view, state.clone());
        assert_eq!(
            cx.debug_bounds("diff_stream_selected_heading").unwrap(),
            second
        );
        assert_eq!(heading_background(cx, second), idle);
        cx.executor()
            .advance_clock(std::time::Duration::from_millis(60));
        cx.update(|window, app| window.simulate_next_frame(app));
        let entering = heading_background(cx, second);
        let leaving = heading_background(cx, first);
        for color in [entering, leaving] {
            assert_ne!(color, active);
            assert_ne!(color, idle);
        }

        scroll_stream_to(cx, &view, offset + px(42.0));
        let pinned = cx.debug_bounds("diff_stream_pinned_heading").unwrap();
        assert_eq!(heading_background(cx, pinned), entering);
        cx.executor()
            .advance_clock(std::time::Duration::from_millis(160));
        cx.update(|window, app| window.simulate_next_frame(app));
        assert_eq!(heading_background(cx, pinned), active);

        cx.update(|_, app| app.set_reduce_motion(true));
        Arc::make_mut(&mut state).repos[0].diff_state.diff_target = Some(DiffTarget::working_tree(
            paths[2].clone().into(),
            DiffArea::Unstaged,
        ));
        apply_state(cx, &view, state);
        assert_eq!(heading_background(cx, pinned), idle);
    });
}

pub(super) fn choose_heading_action(cx: &mut gpui::VisualTestContext, id: &'static str) {
    let button = cx.debug_bounds(id).unwrap_or_else(|| panic!("{id}"));
    cx.simulate_click(button.center(), Modifiers::default());
    draw_and_drain_test_window(cx);
}

#[gpui::test]
fn file_heading_choices_survive_unloading_and_the_pinned_heading_can_change_them(
    cx: &mut gpui::TestAppContext,
) {
    let (store, events) = AppStore::new_test(Arc::new(TestBackend));
    let (view, cx) = GitCometView::open_test_window(cx, store, events);
    let paths: Vec<_> = (0..40).map(|ix| format!("file_{ix:02}.rs")).collect();
    apply_state(cx, &view, stream_state(&paths, &paths[0]));
    cx.update(|_, app| {
        view.update(app, |root, cx| {
            root.set_diff_view_mode(DiffViewMode::Split, cx);
            root.set_diff_content_mode(DiffContentMode::Full, cx);
        })
    });
    draw_and_drain_test_window(cx);
    choose_heading_action(cx, "diff_stream_section_inline_1");
    choose_heading_action(cx, "diff_stream_section_collapsed_1");
    choose_heading_action(cx, "diff_stream_section_blame_1");
    assert!(
        cx.read_from_clipboard()
            .and_then(|item| item.text())
            .is_none()
    );
    let choices = |cx: &mut gpui::VisualTestContext| {
        cx.update(|_, app| {
            renderers_of(&view, app)
                .iter()
                .take(3)
                .map(|renderer| {
                    let pane = renderer.read(app);
                    (
                        pane.diff_view,
                        pane.diff_content_mode,
                        pane.annotate_enabled,
                    )
                })
                .collect::<Vec<_>>()
        })
    };
    let default = (DiffViewMode::Split, DiffContentMode::Full, false);
    let changed = (DiffViewMode::Inline, DiffContentMode::Collapsed, true);
    assert_eq!(choices(cx), [default, changed, default]);
    cx.update(|_, app| {
        renderers_of(&view, app)[1].update(app, |pane, cx| {
            pane.annotate_column_width = 385.0;
            cx.notify();
        });
    });
    let (_, tops) = stream_scroll(cx, &view);
    scroll_stream_to(cx, &view, tops[30]);
    assert_eq!(choices(cx), [default; 3]);
    scroll_stream_to(cx, &view, tops[1] + px(10.0));
    assert_eq!(choices(cx), [default, changed, default]);
    cx.update(|_, app| {
        let panes = renderers_of(&view, app);
        assert_eq!(panes[1].read(app).annotate_column_width, 385.0);
        assert_ne!(panes[0].read(app).annotate_column_width, 385.0);
    });
    choose_heading_action(cx, "diff_stream_pinned_full_1");
    choose_heading_action(cx, "diff_stream_pinned_split_1");
    choose_heading_action(cx, "diff_stream_pinned_blame_1");
    assert_eq!(choices(cx), [default; 3]);
}

#[gpui::test]
fn the_header_and_cog_reset_only_the_chosen_default_including_unloaded_files(
    cx: &mut gpui::TestAppContext,
) {
    let (store, events) = AppStore::new_test(Arc::new(TestBackend));
    let (view, cx) = GitCometView::open_test_window(cx, store, events);
    let paths: Vec<_> = (0..40).map(|ix| format!("file_{ix:02}.rs")).collect();
    apply_state(cx, &view, stream_state(&paths, &paths[0]));
    let choices = |cx: &mut gpui::VisualTestContext| {
        cx.update(|_, app| {
            renderers_of(&view, app)
                .iter()
                .take(2)
                .map(|renderer| {
                    let pane = renderer.read(app);
                    (pane.diff_view, pane.diff_content_mode)
                })
                .collect::<Vec<_>>()
        })
    };
    use DiffContentMode::{Collapsed, Full};
    use DiffViewMode::{Inline, Split};

    choose_heading_action(cx, "diff_full");
    choose_heading_action(cx, "diff_split");
    choose_heading_action(cx, "diff_stream_section_inline_1");
    choose_heading_action(cx, "diff_stream_section_collapsed_1");
    assert_eq!(choices(cx), [(Split, Full), (Inline, Collapsed)]);

    let (_, tops) = stream_scroll(cx, &view);
    scroll_stream_to(cx, &view, tops[30]);
    assert_eq!(choices(cx), [(Split, Full); 2]);
    choose_heading_action(cx, "diff_split");
    scroll_stream_to(cx, &view, px(0.));
    assert_eq!(choices(cx), [(Split, Full), (Split, Collapsed)]);

    choose_heading_action(cx, "diff_stream_section_inline_1");
    choose_heading_action(cx, "diff_action_menu");
    choose_heading_action(cx, "diff_menu_full");
    assert_eq!(choices(cx), [(Split, Full), (Inline, Full)]);
    choose_heading_action(cx, "diff_action_menu");
    choose_heading_action(cx, "diff_menu_inline");
    assert_eq!(choices(cx), [(Inline, Full); 2]);
    choose_heading_action(cx, "diff_collapsed");
    assert_eq!(choices(cx), [(Inline, Collapsed); 2]);
    cx.update(|_, app| {
        let defaults = &view.read(app).ui_model.read(app).preferences.diff;
        assert_eq!(
            (defaults.view_mode, defaults.content_mode),
            (Inline, Collapsed)
        );
    });
}

#[gpui::test]
fn closing_the_editor_restores_file_choices_only_in_the_same_stream(cx: &mut gpui::TestAppContext) {
    let (store, events) = AppStore::new_test(Arc::new(TestBackend));
    let (view, cx) =
        cx.add_window_view(|window, cx| GitCometView::new(store.clone(), events, None, window, cx));
    let paths = ["first.rs".to_string(), "second.rs".into()];
    let state = stream_state(&paths, &paths[0]);
    let repo_id = state.repos[0].id;
    apply_state(cx, &view, state);
    draw_and_drain_test_window(cx);
    let layouts = |cx: &mut gpui::VisualTestContext| {
        cx.update(|_, app| {
            renderers_of(&view, app)
                .iter()
                .map(|renderer| renderer.read(app).diff_view)
                .collect::<Vec<_>>()
        })
    };
    choose_heading_action(cx, "diff_stream_section_inline_0");
    let choices = [DiffViewMode::Inline, DiffViewMode::Split];
    assert_eq!(layouts(cx), choices);
    choose_heading_action(cx, "diff_stream_section_path_0");
    choose_heading_action(cx, "context_menu_edit_file");
    wait_until(cx, "editor opened", |_| {
        store.snapshot().repos[0].diff_state.edit_mode
    });
    apply_state(cx, &view, store.snapshot());
    wait_until(cx, "stream sessions closed", |_| {
        store.snapshot().repos[0].diff_sessions.is_empty()
    });
    assert!(layouts(cx).is_empty());

    store.dispatch(Msg::ExitDiffEditMode { repo_id });
    wait_until(cx, "editor closed", |_| {
        !store.snapshot().repos[0].diff_state.edit_mode
    });
    apply_state(cx, &view, store.snapshot());
    draw_and_drain_test_window(cx);
    assert_eq!(layouts(cx), choices);

    apply_state(cx, &view, stream_state(&paths, &paths[0]));
    draw_and_drain_test_window(cx);
    assert_eq!(layouts(cx), [DiffViewMode::Split; 2]);
}

/// Alt+E in a focused section opens the pane's editor on the viewed file. A
/// section's own editor would unload as it scrolls away.
#[gpui::test]
fn the_editor_chord_in_a_focused_file_opens_the_panes_editor(cx: &mut gpui::TestAppContext) {
    let (store, events) = AppStore::new_test(Arc::new(TestBackend));
    let (view, cx) = super::super::super::GitCometView::open_test_window(cx, store, events);
    let paths: Vec<String> = (0..40).map(|ix| format!("file_{ix:02}.rs")).collect();
    apply_state(cx, &view, stream_state(&paths, "file_00.rs"));
    draw_and_drain_test_window(cx);
    focus_second_file(cx, &view);

    cx.update(|window, app| {
        let section = renderers_of(&view, app)[1].clone();
        for chord in ["ctrl-e", "cmd-e"] {
            let key = gpui::Keystroke::parse(chord).unwrap();
            let handled = section.update(app, |pane, cx| {
                pane.extension_editor_available = true;
                pane.handle_diff_shortcut(&key, window, cx)
            });
            assert!(!handled, "{chord} must reach the enclosing pane");
        }
    });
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
    let (view, cx) = super::super::super::GitCometView::open_test_window(cx, store, events);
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

#[gpui::test]
fn a_deleted_worktree_file_cannot_open_an_empty_editor(cx: &mut gpui::TestAppContext) {
    let (store, events) = AppStore::new_test(Arc::new(TestBackend));
    let (view, cx) = super::super::super::GitCometView::open_test_window(cx, store, events);
    let pane = diff_renderer(cx, &view);
    for mode in [DiffSelectionMode::Stream, DiffSelectionMode::Single] {
        let mut state = stream_state(&["gone.rs".into()], "gone.rs");
        let snapshot = Arc::make_mut(&mut state);
        snapshot.diff_selection_mode = mode;
        let repo = &mut snapshot.repos[0];
        if mode == DiffSelectionMode::Single {
            repo.diff_state.stream_scope = None;
        }
        let Loadable::Ready(status) = &mut repo.status else {
            unreachable!()
        };
        Arc::make_mut(&mut Arc::make_mut(status).unstaged)[0].kind = FileStatusKind::Deleted;
        apply_state(cx, &view, state);
        draw_and_drain_test_window(cx);
        let path = if mode == DiffSelectionMode::Stream {
            "diff_stream_section_path_0"
        } else {
            "diff_title_text"
        };
        assert!(!path_menu_edit_enabled(cx, &view, path));
        cx.update(|window, app| {
            let pane = pane.read(app);
            assert!(
                pane.editable_path_for_current_target(app).is_none(),
                "{mode:?}"
            );
            let focus = pane.diff_panel_focus_handle.clone();
            window.focus(&focus, app);
        });
        press_key(cx, "alt-e");
        cx.update(|_, app| {
            assert!(
                !view.read(app).store.snapshot().repos[0]
                    .diff_state
                    .edit_mode
            );
        });
    }
}

#[gpui::test]
fn a_deferred_file_can_only_be_edited_after_show_diff(cx: &mut gpui::TestAppContext) {
    let (store, events) = AppStore::new_test(Arc::new(TestBackend));
    let (view, cx) = GitCometView::open_test_window(cx, store, events);
    apply_state(
        cx,
        &view,
        super::previews::counted_stream(&["large.rs".into()], FileStatusKind::Modified, 5_001),
    );
    draw_and_drain_test_window(cx);
    let renderer = diff_renderer(cx, &view);
    let editable = |cx: &mut gpui::VisualTestContext| {
        cx.update(|_, app| {
            renderer
                .read(app)
                .editable_path_for_current_target(app)
                .is_some()
        })
    };
    assert!(cx.debug_bounds("diff_stream_card").is_some());
    assert!(!path_menu_edit_enabled(
        cx,
        &view,
        "diff_stream_section_path_0"
    ));
    assert!(!editable(cx));
    choose_heading_action(cx, "diff_stream_card_action");
    assert!(cx.debug_bounds("diff_stream_card").is_none());
    assert!(path_menu_edit_enabled(
        cx,
        &view,
        "diff_stream_section_path_0"
    ));
    assert!(editable(cx));
}

/// Edit is offered by the single-file control's rules: not for a picture,
/// and for a commit's file, which has a working-tree copy to edit.
#[gpui::test]
fn a_heading_offers_edit_where_the_single_file_view_would(cx: &mut gpui::TestAppContext) {
    let (store, events) = AppStore::new_test(Arc::new(TestBackend));
    let (view, cx) = super::super::super::GitCometView::open_test_window(cx, store, events);

    let pane = diff_renderer(cx, &view);
    let pictures = vec!["photo.png".to_string()];
    apply_state(cx, &view, stream_state(&pictures, "photo.png"));
    draw_and_drain_test_window(cx);
    assert!(cx.debug_bounds("diff_stream").is_some());
    assert!(
        !path_menu_edit_enabled(cx, &view, "diff_stream_section_path_0"),
        "a picture has no text to edit"
    );

    // An SVG is a picture while it shows rendered, and text as its source,
    // as in the single-file view.
    let drawings = vec!["logo.svg".to_string()];
    apply_state(cx, &view, stream_state(&drawings, "logo.svg"));
    draw_and_drain_test_window(cx);
    assert!(
        !path_menu_edit_enabled(cx, &view, "diff_stream_section_path_0"),
        "a rendered SVG is a picture"
    );
    cx.update(|_, app| {
        assert!(
            pane.read(app)
                .editable_path_for_current_target(app)
                .is_none()
        );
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
        path_menu_edit_enabled(cx, &view, "diff_stream_section_path_0"),
        "an SVG shown as source can be edited"
    );
    cx.update(|_, app| {
        assert_eq!(
            pane.read(app).editable_path_for_current_target(app),
            Some(Path::new("logo.svg"))
        );
    });

    let committed = vec!["lib.rs".to_string()];
    apply_state(cx, &view, commit_stream_state(&committed, "lib.rs"));
    draw_and_drain_test_window(cx);
    assert!(cx.debug_bounds("diff_stream").is_some());
    assert!(
        path_menu_edit_enabled(cx, &view, "diff_stream_section_path_0"),
        "a commit's file is edited in the working tree"
    );
}

#[gpui::test]
fn a_copy_keeps_its_source_side_and_layout_controls(cx: &mut gpui::TestAppContext) {
    let (store, events) = AppStore::new_test(Arc::new(TestBackend));
    let (view, cx) = GitCometView::open_test_window(cx, store, events);
    let mut state = commit_stream_state(&["copy.rs".into(), "new.rs".into()], "copy.rs");
    let repo = &mut Arc::make_mut(&mut state).repos[0];
    let Loadable::Ready(details) = &mut repo.history_state.commit_details else {
        unreachable!();
    };
    let details = Arc::make_mut(details);
    details.files[0] = CommitFileChange::new("copy.rs".into(), FileStatusKind::Added)
        .with_old_path(Some("source.rs".into()));
    details.files[1].kind = FileStatusKind::Added;
    let copy = DiffTarget::commit_change(details.id.clone(), &details.files[0]);
    repo.diff_state.diff_target = Some(copy.clone());
    assert_eq!(repo.one_sided_change_side(&copy), None);
    apply_state(cx, &view, state);
    draw_and_drain_test_window(cx);
    assert!(cx.debug_bounds("diff_stream_section_inline_0").is_some());
    assert!(cx.debug_bounds("diff_stream_section_inline_1").is_none());
}

/// `DiffTarget` equality leaves the rename source out. A list refresh that
/// turns an added file into a rename must still retarget its live session,
/// or it keeps reading the old side from the wrong path.
#[gpui::test]
fn a_changed_rename_source_retargets_the_live_session(cx: &mut gpui::TestAppContext) {
    let (store, events) = AppStore::new_test(Arc::new(TestBackend));
    let (view, cx) = super::super::super::GitCometView::open_test_window(cx, store, events);
    let paths = vec!["new.rs".to_string(), "other.rs".to_string()];
    apply_state(cx, &view, commit_stream_state(&paths, "new.rs"));
    drain_store_worker(&view, cx);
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
fn collapsed_hunks_scroll_within_the_file_under_a_fixed_stream_heading(
    cx: &mut gpui::TestAppContext,
) {
    use gitcomet_core::domain::{Diff, FileDiffText};
    use gpui::{point, px};

    let (store, events) = AppStore::new_test(Arc::new(TestBackend));
    let (view, cx) =
        cx.add_window_view(|window, cx| GitCometView::new(store, events, None, window, cx));
    let path = "src/lib.rs";
    apply_state(
        cx,
        &view,
        stream_state(&[path.into(), "z.txt".into()], path),
    );
    cx.update(|_, app| {
        view.update(app, |root, cx| {
            root.set_diff_content_mode(DiffContentMode::Collapsed, cx);
            root.set_diff_view_mode(DiffViewMode::Split, cx);
            root.set_diff_scroll_sync(DiffScrollSync::Both, cx);
            root.set_diff_word_wrap(false, cx);
        });
    });
    let (patch, old, new) =
        super::super::file_diff::build_collapsed_diff_horizontal_scroll_fixture_texts();
    previews::load_section(cx, &view, path, |diff| {
        let target = diff.diff_target.clone().unwrap();
        diff.diff = Loadable::Ready(Arc::new(Diff::from_unified(target, &patch)));
        diff.diff_file = Loadable::Ready(Some(Arc::new(FileDiffText::new(
            path.into(),
            Some(old),
            Some(new),
        ))));
    });
    let scroll = cx.update(|_, app| {
        renderers_of(&view, app)[0]
            .read(app)
            .diff_scroll
            .0
            .borrow()
            .base_handle
            .clone()
    });
    wait_until(cx, "horizontal overflow in the first file", |_| {
        scroll.max_offset().x > px(100.)
    });
    let heading = cx.debug_bounds("diff_stream_selected_heading").unwrap();
    let positions = |cx: &mut gpui::VisualTestContext| {
        [
            "collapsed_diff_split_left_hunk_shell",
            "collapsed_diff_split_right_hunk_shell",
        ]
        .map(|id| cx.debug_bounds(id).unwrap().left())
    };
    let before = positions(cx);
    scroll.set_offset(point(px(-100.), px(0.)));
    draw_and_drain_test_window(cx);
    assert_eq!(
        cx.debug_bounds("diff_stream_selected_heading").unwrap(),
        heading
    );
    assert_eq!(positions(cx), before.map(|x| x - px(100.)));
    cx.update(|_, app| view.update(app, |root, cx| root.set_diff_word_wrap(true, cx)));
    draw_and_drain_test_window(cx);
    assert_eq!(positions(cx), before);
    assert!(cx.debug_bounds("diff_split_left_hscrollbar").is_none());
    assert!(cx.debug_bounds("diff_split_right_hscrollbar").is_none());
}

#[gpui::test]
fn horizontal_scrollbars_follow_the_visible_part_of_a_long_diff(cx: &mut gpui::TestAppContext) {
    use gitcomet_core::domain::{Diff, FileDiffText};
    use gpui::{Modifiers, MouseButton, point, px};

    let (store, events) = AppStore::new_test(Arc::new(TestBackend));
    let (view, cx) = super::super::super::GitCometView::open_test_window(cx, store, events);
    let path = "wide.txt";
    apply_state(
        cx,
        &view,
        stream_state(&[path.into(), "z.txt".into()], path),
    );
    let old = "old wide line ".repeat(48);
    let new = "new wide line ".repeat(48);
    let patch = format!(
        "diff --git a/{path} b/{path}\n--- a/{path}\n+++ b/{path}\n@@ -1,80 +1,80 @@\n{}{}",
        format!("-{old}\n").repeat(80),
        format!("+{new}\n").repeat(80)
    );
    previews::load_section(cx, &view, path, |diff| {
        let target = diff.diff_target.clone().unwrap();
        diff.diff = Loadable::Ready(Arc::new(Diff::from_unified(target, &patch)));
        diff.diff_file = Loadable::Ready(Some(Arc::new(FileDiffText::new(
            path.into(),
            Some(format!("{old}\n").repeat(80)),
            Some(format!("{new}\n").repeat(80)),
        ))));
    });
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
        wheel_over_stream(cx, bar.center());
        assert!(stream_scroll(cx, &view).0 > after);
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
    let (view, cx) = super::super::super::GitCometView::open_test_window(cx, store, events);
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
            .map(|renderer| renderer.read(app).diff_comparison.case)
            .collect::<Vec<_>>()
    });
    assert!(
        !modes.is_empty() && modes.iter().all(|mode| *mode == DiffCaseMode::Ignore),
        "every live file ignores case: {modes:?}"
    );
}

#[gpui::test]
fn the_stream_cog_compares_layout_and_shows_one_lens_for_the_active_file(
    cx: &mut gpui::TestAppContext,
) {
    use crate::view::DiffLayoutMode;
    use crate::view::test_support::click_with;

    let (store, events) = AppStore::new_test(Arc::new(TestBackend));
    let (view, cx) = GitCometView::open_test_window(cx, store, events);
    cx.simulate_resize(gpui::size(px(1100.), px(800.)));
    cx.update(|_, app| {
        view.update(app, |root, cx| {
            root.set_diff_view_mode(DiffViewMode::Split, cx);
            root.set_diff_content_mode(DiffContentMode::Full, cx);
        });
    });
    let paths = ["first.rs".to_owned(), "second.rs".to_owned()];
    apply_state(cx, &view, stream_state(&paths, &paths[0]));
    super::markers::load_edits(cx, &view, &paths[0], 40, &[2]);
    wait_for_stream(cx, &view, "the first file's text", |cx| {
        cx.update(|_, app| {
            let stream = view.read(app).main_pane.read(app).diff_stream.read(app);
            stream
                .viewed_text_renderer()
                .is_some_and(|renderer| renderer.read(app).lists_file_diff_rows())
        })
    });
    assert!(cx.debug_bounds("diff_lens").is_none());
    focus_diff_panel(cx, &view);
    for button in [
        "diff_action_menu",
        "context_menu_ignore_layout_changes",
        "context_menu_show_diff_lens",
    ] {
        click_with(cx, button, Default::default());
        draw_and_drain_test_window(cx);
    }
    press_key(cx, "escape");
    wait_for_stream(cx, &view, "the lens below the stream", |cx| {
        cx.debug_bounds("diff_lens").is_some()
    });
    let viewport = cx.debug_bounds("diff_stream").unwrap();
    let lens = cx.debug_bounds("diff_lens").unwrap();
    assert_eq!(viewport.bottom(), lens.top());
    cx.update(|_, app| {
        let renderers = renderers_of(&view, app);
        assert_eq!(renderers.len(), 2);
        for renderer in renderers {
            let pane = renderer.read(app);
            assert_eq!(pane.diff_comparison.layout, DiffLayoutMode::Ignore);
            assert!(pane.diff_lens.enabled);
        }
    });
    focus_diff_panel(cx, &view);
    press_key(cx, "f7");
    wait_for_stream(cx, &view, "the focused edit in the lens", |cx| {
        cx.debug_bounds("diff_lens_text").is_some()
    });
    cx.update(|_, app| {
        view.update(app, |root, cx| {
            root.set_diff_view_mode(DiffViewMode::Inline, cx)
        });
    });
    draw_and_drain_test_window(cx);
    assert!(cx.debug_bounds("diff_lens").is_none());
}

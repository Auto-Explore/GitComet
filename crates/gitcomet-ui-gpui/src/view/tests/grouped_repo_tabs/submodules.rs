use super::*;

fn with_submodules() -> AppState {
    let mut state = interleaved();
    for (id, path, parents) in [
        (4, "/work/project/syntax_test", vec!["/work/project"]),
        (5, "/work/feature/syntax_test", vec!["/work/feature"]),
        (6, "/work/feature/ui-kit", vec!["/work/feature"]),
        (
            7,
            "/work/feature/ui-kit/Wide-Widgets",
            vec!["/work/feature/ui-kit", "/work/feature"],
        ),
    ] {
        let mut repo = checkout(id, path, "HEAD", path);
        repo.superprojects = parents.into_iter().map(PathBuf::from).collect();
        state.repos.push(repo);
    }
    state.git_runtime = available_git_runtime_state();
    state
}

fn visible(cx: &mut gpui::VisualTestContext, expected: &[u64]) {
    let mut tabs = [
        "repo_tab_1",
        "repo_tab_2",
        "repo_tab_3",
        "repo_tab_4",
        "repo_tab_5",
        "repo_tab_6",
        "repo_tab_7",
    ]
    .into_iter()
    .enumerate()
    .filter_map(|(ix, selector)| {
        cx.debug_bounds(selector)
            .map(|bounds| ((ix + 1) as u64, bounds))
    })
    .collect::<Vec<_>>();
    tabs.sort_by(|a, b| a.1.left().partial_cmp(&b.1.left()).unwrap());
    assert_eq!(tabs.iter().map(|(id, _)| *id).collect::<Vec<_>>(), expected);
    for pair in tabs.windows(2) {
        assert!(pair[0].1.right() <= pair[1].1.left(), "overlap {pair:?}");
    }
}

#[gpui::test]
fn workspace_group_count_includes_attached_submodules_without_creating_extra_groups(
    cx: &mut gpui::TestAppContext,
) {
    use std::ops::Deref;
    let paths = [
        "/work/feature/ui-kit/Wide-Widgets",
        "/work/project",
        "/other/project",
        "/other/project/lib",
        "/work/feature",
        "/work/project/syntax_test",
        "/work/feature/unavailable",
    ]
    .map(PathBuf::from);
    let backend = Arc::new(LocationBackend {
        unavailable: Some(paths[6].clone()),
        ..Default::default()
    });
    backend.gitlinks.lock().unwrap().extend([
        paths[0].clone(),
        paths[0].parent().unwrap().into(),
        paths[3].clone(),
        paths[5].clone(),
        paths[6].clone(),
    ]);
    let workspace = session::Workspace::new(paths.to_vec());
    let id = workspace.id;
    let handle = cx.update(|app| {
        crate::app::install_app_shortcuts_for_test(app, backend);
        crate::workspaces::initialize_for_test(app, vec![workspace]);
        settings_window::open_settings_window_to_workspace(app, id);
        app.windows()
            .into_iter()
            .find_map(|window| window.downcast::<settings_window::SettingsWindowView>())
            .unwrap()
    });
    let mut settings = gpui::VisualTestContext::from_window(*handle.deref(), cx);
    settings.simulate_resize(gpui::size(px(960.), px(1640.)));
    settings.run_until_parked();
    test_support::redraw(&mut settings);
    assert!(settings.debug_bounds("submodule_cube_WW").is_some());
    assert!(
        settings
            .debug_bounds("workspace_tab_group_0_count_5")
            .is_some()
    );
    assert!(settings.debug_bounds("workspace_tab_group_1").is_none());
}

#[gpui::test]
fn collapse_preserves_the_path_to_the_active_submodule_and_hides_siblings(
    cx: &mut gpui::TestAppContext,
) {
    let (store, events) = AppStore::new_test(Arc::new(TestBackend));
    let (view, cx) =
        cx.add_window_view(|window, cx| GitCometView::new(store, events, None, window, cx));
    cx.simulate_resize(gpui::size(px(1780.), px(840.)));
    let mut state = with_submodules();
    state.active_repo = Some(RepoId(7));
    publish_tabs(&view, state.clone(), cx);
    visible(cx, &[1, 4, 3, 5, 6, 7, 2]);
    assert_eq!(
        cx.debug_bounds("submodule_cube_WW"),
        cx.debug_bounds("repo_tab_initials_7")
    );
    click_debug_selector(cx, "repo_tab_group_1");
    test_support::redraw(cx);
    assert!(cx.debug_bounds("repo_tab_group_count_1").is_some());
    visible(cx, &[3, 6, 7, 2]);
    for (active, expected) in [
        (5, &[3, 5, 2][..]),
        (3, &[3, 2][..]),
        (2, &[2][..]),
        (4, &[1, 4, 2][..]),
    ] {
        state.active_repo = Some(RepoId(active));
        publish_tabs(&view, state.clone(), cx);
        visible(cx, expected);
    }
    state.repo_tab_mode = gitcomet_state::model::RepoTabMode::Flat;
    publish_tabs(&view, state, cx);
    visible(cx, &[1, 2, 3, 4, 5, 6, 7]);
    assert!(cx.debug_bounds("repo_tab_group_1").is_none());
    assert!(cx.debug_bounds("submodule_cube_UK").is_some());
}

#[gpui::test]
fn attached_submodule_colors_follow_the_parent_worktree_until_selected(
    cx: &mut gpui::TestAppContext,
) {
    use crate::view::lane_colors::{
        BranchLaneColors, LaneFocus, LaneSelection, LaneTone, lane_rgba,
    };
    use gitcomet_ui_kit::test_support::{color_close, painted_fills_inside};
    let (store, events) = AppStore::new_test(Arc::new(TestBackend));
    let (view, cx) =
        cx.add_window_view(|window, cx| GitCometView::new(store, events, None, window, cx));
    cx.simulate_resize(gpui::size(px(1780.), px(840.)));
    let mut state = with_submodules();
    state.repos[4].detached_head_commit = Some(CommitId("abcdef1234567890".into()));
    let own_lane = BranchLaneColors::for_repo(&state.repos[4])
        .current_worktree(&state.repos[4])
        .unwrap();
    let colors = BranchLaneColors::for_repo(&state.repos[2]);
    for theme in [AppTheme::gitcomet_dark(), AppTheme::gitcomet_light()] {
        cx.update(|window, app| {
            crate::theme::set_window_theme(app, window.window_handle().window_id(), theme)
        });
        state.active_repo = Some(RepoId(5));
        publish_tabs(&view, state.clone(), cx);
        assert_inactive_mark(cx, "repo_tab_initials_1", Some(colors.branch("dev")));
        assert_inactive_mark(cx, "repo_tab_initials_4", Some(colors.branch("dev")));
        for id in [
            "repo_tab_initials_3",
            "repo_tab_initials_6",
            "repo_tab_initials_7",
        ] {
            assert_inactive_mark(cx, id, Some(colors.branch("feat/header")));
        }
        for (focus, tone) in [
            (LaneFocus::Unknown, LaneTone::Washed),
            (LaneFocus::Lane(own_lane), LaneTone::Full),
        ] {
            cx.update(|_, app| {
                let lanes = view.read(app).ui_model.read(app).selected_lanes.clone();
                lanes.update(app, |lanes, cx| {
                    lanes.set(
                        RepoId(5),
                        LaneSelection {
                            focus,
                            ..Default::default()
                        },
                    );
                    cx.notify();
                });
            });
            test_support::redraw(cx);
            let expected = crate::theme::with_alpha(
                lane_rgba(theme, own_lane, tone),
                if theme.is_dark { 0.28 } else { 0.18 },
            );
            let fills = painted_fills_inside(cx, "repo_tab_initials_5");
            assert!(
                fills.iter().any(|fill| color_close(*fill, expected)),
                "active cube expected {expected:?}, got {fills:?}"
            );
        }
        state.active_repo = Some(RepoId(2));
        publish_tabs(&view, state.clone(), cx);
        assert_inactive_mark(cx, "repo_tab_initials_5", None);
        state.active_repo = Some(RepoId(3));
        publish_tabs(&view, state.clone(), cx);
        assert_inactive_mark(
            cx,
            "repo_tab_initials_5",
            Some(colors.branch("feat/header")),
        );
    }
}

#[gpui::test]
fn drag_moves_parent_subtrees_and_never_promotes_a_submodule(cx: &mut gpui::TestAppContext) {
    let (store, events) = AppStore::new_test(Arc::new(TestBackend));
    let (view, cx) =
        cx.add_window_view(|window, cx| GitCometView::new(store.clone(), events, None, window, cx));
    cx.simulate_resize(gpui::size(px(1780.), px(840.)));
    activate_with_reduced_motion(cx);
    store.replace_snapshot_for_test(Arc::new(with_submodules()));
    sync_view_snapshot(cx, &view);
    let branch = cx.debug_bounds("repo_tab_3").unwrap();
    let child = cx.debug_bounds("repo_tab_7").unwrap();
    let end = gpui::point(branch.center().x - px(36.0), branch.center().y);
    hold_tab_at(cx, "repo_tab_3", end);
    test_support::redraw(cx);
    let shift = cx.debug_bounds("repo_tab_3").unwrap().left() - branch.left();
    assert!(shift < px(-20.0));
    assert_eq!(
        cx.debug_bounds("repo_tab_7").unwrap().left(),
        child.left() + shift
    );
    cx.simulate_mouse_up(end, gpui::MouseButton::Left, gpui::Modifiers::default());
    test_support::redraw(cx);
    for source in ["repo_tab_3", "repo_tab_6"] {
        let next = cx.debug_bounds("repo_tab_2").unwrap().center();
        hold_tab_at(cx, source, next);
        test_support::redraw(cx);
        assert_eq!(
            cx.debug_bounds("repo_tab_7").unwrap().right(),
            child.right()
        );
        cx.simulate_mouse_up(next, gpui::MouseButton::Left, gpui::Modifiers::default());
        test_support::redraw(cx);
    }
    for (source, target, fraction, expected) in [
        ("repo_tab_6", "repo_tab_5", 0.1, [1, 4, 3, 6, 7, 5, 2]),
        ("repo_tab_3", "repo_tab_1", 0.1, [3, 6, 7, 5, 1, 4, 2]),
        ("repo_tab_5", "repo_tab_2", 0.9, [3, 6, 7, 5, 1, 4, 2]),
        ("repo_tab_4", "repo_tab_7", 0.1, [3, 6, 7, 5, 1, 4, 2]),
        ("repo_tab_5", "repo_tab_6", 0.1, [3, 5, 6, 7, 1, 4, 2]),
    ] {
        drag_tab(cx, source, target, fraction);
        test_support::drain_store_worker(&view, cx);
        sync_view_snapshot(cx, &view);
        visible(cx, &expected);
        assert_eq!(store.snapshot().repo_tab_order(), expected.map(RepoId));
    }
}

#[gpui::test]
fn close_group_lists_hidden_submodules_and_checks_each_checkout(cx: &mut gpui::TestAppContext) {
    let (store, events) = AppStore::new_test(Arc::new(TestBackend));
    let (view, cx) =
        cx.add_window_view(|window, cx| GitCometView::new(store.clone(), events, None, window, cx));
    let mut state = with_submodules();
    state.active_repo = Some(RepoId(2));
    store.replace_snapshot_for_test(Arc::new(state.clone()));
    sync_view_snapshot(cx, &view);
    click_debug_selector(cx, "repo_tab_group_1");
    test_support::redraw(cx);
    visible(cx, &[2]);
    middle_click_header(cx);
    for id in [
        "repo_group_close_tab_1",
        "repo_group_close_tab_4",
        "repo_group_close_tab_3",
        "repo_group_close_tab_5",
        "repo_group_close_tab_6",
        "repo_group_close_tab_7",
    ] {
        assert!(cx.debug_bounds(id).is_some(), "missing {id}");
    }
    assert!(cx.debug_bounds("submodule_cube_UK").is_some());
    state.repos[6].push_in_flight = 1;
    store.replace_snapshot_for_test(Arc::new(state.clone()));
    click_debug_selector(cx, "repo_group_close_confirm");
    test_support::redraw(cx);
    assert!(cx.debug_bounds("close_guard_reasons").is_some());
    click_debug_selector(cx, "close_guard_cancel");
    test_support::drain_store_worker(&view, cx);
    assert_eq!(store.snapshot().repos.len(), 7);
    state.repos[6].push_in_flight = 0;
    store.replace_snapshot_for_test(Arc::new(state.clone()));
    sync_view_snapshot(cx, &view);
    middle_click_header(cx);
    state.repos[5].superprojects = Arc::default();
    store.replace_snapshot_for_test(Arc::new(state));
    click_debug_selector(cx, "repo_group_close_confirm");
    test_support::drain_store_worker(&view, cx);
    assert_eq!(store.snapshot().repos.len(), 7);
    sync_view_snapshot(cx, &view);
    middle_click_header(cx);
    click_debug_selector(cx, "repo_group_close_confirm");
    test_support::drain_store_worker(&view, cx);
    assert_eq!(store.snapshot().repo_tab_order(), [2, 6, 7].map(RepoId));
}

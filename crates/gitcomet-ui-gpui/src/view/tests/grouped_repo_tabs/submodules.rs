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
    assert!(settings.debug_bounds("submodule_badge_WW").is_some());
    assert!(
        settings
            .debug_bounds("workspace_tab_group_0_count_5")
            .is_some()
    );
    assert!(settings.debug_bounds("workspace_tab_group_1").is_none());
}

#[gpui::test]
fn newly_attached_submodule_has_its_own_space_in_the_first_frame(cx: &mut gpui::TestAppContext) {
    let (store, events) = AppStore::new_test(Arc::new(TestBackend));
    let (view, cx) =
        cx.add_window_view(|window, cx| GitCometView::new(store, events, None, window, cx));
    cx.simulate_resize(gpui::size(px(1780.), px(840.)));
    let mut attached = with_submodules();
    for (already_open, active) in [(false, 4), (true, 4), (true, 1)] {
        attached.active_repo = Some(RepoId(active));
        let mut initial = attached.clone();
        if already_open {
            initial.repos[3].superprojects = Arc::default();
        } else {
            initial.active_repo = Some(RepoId(1));
            initial.repos.remove(3);
        }
        activate_with_reduced_motion(cx);
        publish_tabs(&view, initial, cx);
        cx.update(|_, app| {
            app.set_reduce_motion(false);
            view.update(app, |view, cx| {
                test_support::push_test_state(view, Arc::new(attached.clone()), cx)
            });
        });
        test_support::redraw(cx);
        visible(cx, &[1, 4, 3, 5, 6, 7, 2]);
    }
}

fn worktree_links(
    cx: &mut gpui::VisualTestContext,
) -> Vec<(gpui::Pixels, gpui::Pixels, gpui::Rgba)> {
    let bottom = cx.debug_bounds("repo_tab_2").unwrap().bottom();
    cx.update(|window, _| {
        let scale = window.scale_factor();
        let mut lines = window
            .painted_quads()
            .into_iter()
            .filter_map(|quad| {
                let rect = quad.bounds.intersect(&quad.content_mask.bounds);
                let left = px(rect.origin.x.0 / scale);
                let width = px(rect.size.width.0 / scale);
                let top = px(rect.origin.y.0 / scale);
                let height = px(rect.size.height.0 / scale);
                if top < bottom - px(8.) || top >= bottom || height != px(2.) || width < px(90.) {
                    return None;
                }
                let color = gitcomet_ui_kit::test_support::solid_color(&quad.background)?;
                Some((left, left + width, color))
            })
            .collect::<Vec<_>>();
        lines.sort_by(|a, b| a.0.partial_cmp(&b.0).unwrap());
        lines
    })
}

#[gpui::test]
fn submodule_connections_start_and_stop_at_the_owning_worktree(cx: &mut gpui::TestAppContext) {
    let (store, events) = AppStore::new_test(Arc::new(TestBackend));
    let (view, cx) =
        cx.add_window_view(|window, cx| GitCometView::new(store, events, None, window, cx));
    cx.simulate_resize(gpui::size(px(1780.), px(840.)));
    let mut state = with_submodules();
    state.active_repo = Some(RepoId(7));
    publish_tabs(&view, state.clone(), cx);
    let spans = |cx: &mut gpui::VisualTestContext, expected: &[(&'static str, &'static str)]| {
        let lines = worktree_links(cx);
        assert_eq!(lines.len(), expected.len(), "{lines:?}");
        for ((left, right, _), (parent, last)) in lines.into_iter().zip(expected) {
            let first = cx.debug_bounds(parent).unwrap();
            let last = cx.debug_bounds(last).unwrap();
            assert!(first.left() < left && left < first.center().x);
            assert!(last.center().x < right && right < last.right());
        }
    };
    spans(
        cx,
        &[("repo_tab_1", "repo_tab_4"), ("repo_tab_3", "repo_tab_7")],
    );
    assert!(cx.debug_bounds("repo_tab_separator_after_1").is_none());
    assert!(cx.debug_bounds("repo_tab_separator_after_4").is_some());
    assert!(cx.debug_bounds("repo_tab_separator_after_5").is_none());

    click_debug_selector(cx, "repo_tab_group_1");
    test_support::redraw(cx);
    spans(cx, &[("repo_tab_3", "repo_tab_7")]);
    state.active_repo = Some(RepoId(3));
    publish_tabs(&view, state.clone(), cx);
    spans(cx, &[]);
    state.repo_tab_mode = gitcomet_state::model::RepoTabMode::Flat;
    publish_tabs(&view, state.clone(), cx);
    spans(cx, &[]);

    state.repo_tab_mode = gitcomet_state::model::RepoTabMode::Grouped;
    state.repos.retain(|repo| matches!(repo.id.0, 1 | 2 | 4));
    state.active_repo = Some(RepoId(2));
    publish_tabs(&view, state.clone(), cx);
    assert!(cx.debug_bounds("repo_tab_group_1").is_none());
    spans(cx, &[("repo_tab_1", "repo_tab_4")]);
    let theme = cx.update(|_, app| AppTheme::current(app));
    assert!(gitcomet_ui_kit::test_support::color_close(
        worktree_links(cx)[0].2,
        crate::theme::with_alpha(theme.colors.foreground.secondary, 0.5)
    ));
    state.repos.remove(0);
    publish_tabs(&view, state, cx);
    spans(cx, &[]);
    assert!(cx.debug_bounds("submodule_badge_ST").is_some());
}

#[gpui::test]
fn dragging_a_child_keeps_the_line_in_place_and_dragging_its_parent_moves_it(
    cx: &mut gpui::TestAppContext,
) {
    let (store, events) = AppStore::new_test(Arc::new(TestBackend));
    let (view, cx) =
        cx.add_window_view(|window, cx| GitCometView::new(store, events, None, window, cx));
    cx.simulate_resize(gpui::size(px(1780.), px(840.)));
    activate_with_reduced_motion(cx);
    let mut state = with_submodules();
    state.active_repo = Some(RepoId(5));
    publish_tabs(&view, state, cx);
    for (selector, delta, moves) in [
        ("repo_tab_5", 36., false),
        ("repo_tab_6", -36., false),
        ("repo_tab_3", -36., true),
    ] {
        let before = worktree_links(cx);
        let tab = cx.debug_bounds(selector).unwrap();
        let end = tab.center() + gpui::point(px(delta), px(0.));
        hold_tab_at(cx, selector, end);
        test_support::redraw(cx);
        let shift = cx.debug_bounds(selector).unwrap().left() - tab.left();
        assert!(shift.abs() > px(20.));
        let offset = if moves { shift } else { px(0.) };
        let after = worktree_links(cx);
        assert_eq!(after.len(), 2);
        assert_eq!(after[0], before[0]);
        assert_eq!(after[1].0, before[1].0 + offset);
        assert_eq!(after[1].1, before[1].1 + offset);
        cx.simulate_mouse_up(end, gpui::MouseButton::Left, gpui::Modifiers::default());
        test_support::redraw(cx);
    }
}

#[gpui::test]
fn submodule_line_stops_at_the_pinned_header_even_during_a_drag(cx: &mut gpui::TestAppContext) {
    let (store, events) = AppStore::new_test(Arc::new(TestBackend));
    let (view, cx) =
        cx.add_window_view(|window, cx| GitCometView::new(store, events, None, window, cx));
    cx.simulate_resize(gpui::size(px(740.), px(840.)));
    activate_with_reduced_motion(cx);
    let mut state = with_submodules();
    state.active_repo = Some(RepoId(7));
    publish_tabs(&view, state, cx);
    test_support::redraw(cx);
    test_support::redraw(cx);
    let header = cx.debug_bounds("repo_tab_group_1").unwrap();
    let parent = cx.debug_bounds("repo_tab_3").unwrap();
    assert!(parent.left() < header.right(), "{parent:?} {header:?}");
    let lines = worktree_links(cx);
    assert_eq!(lines.len(), 1);
    assert!((lines[0].0 - header.right()).abs() <= px(1.));
    let tab = cx.debug_bounds("repo_tab_6").unwrap();
    let end = tab.center() - gpui::point(px(32.), px(0.));
    hold_tab_at(cx, "repo_tab_6", end);
    test_support::redraw(cx);
    assert!(cx.debug_bounds("repo_tab_6").unwrap().left() < tab.left());
    assert_eq!(worktree_links(cx), lines);
    cx.simulate_mouse_up(end, gpui::MouseButton::Left, gpui::Modifiers::default());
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
        cx.debug_bounds("submodule_badge_WW"),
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
    assert!(cx.debug_bounds("submodule_badge_UK").is_some());
}

fn listed_checkout(path: &str, branch: &str) -> Worktree {
    Worktree {
        path: path.into(),
        branch: Some(branch.into()),
        head: None,
        bare: false,
        detached: false,
        last_activity: None,
        missing: false,
    }
}

#[gpui::test]
fn restored_parent_marks_follow_the_worktree_palette_when_only_a_child_is_active(
    cx: &mut gpui::TestAppContext,
) {
    use crate::view::lane_colors::BranchLaneColors;
    let (store, events) = AppStore::new_test(Arc::new(TestBackend));
    let (view, cx) =
        cx.add_window_view(|window, cx| GitCometView::new(store, events, None, window, cx));
    cx.simulate_resize(gpui::size(px(1780.), px(840.)));
    let mut state = with_submodules();
    state.active_repo = Some(RepoId(5));
    for (index, branch) in [(0, "dev"), (2, "feature")] {
        let repo = &mut state.repos[index];
        repo.open = Loadable::NotLoaded;
        repo.head_branch = Loadable::NotLoaded;
        repo.restored_tab_branch = Some(branch.into());
    }
    let mut check = |state: &AppState, colors: &BranchLaneColors| {
        publish_tabs(&view, state.clone(), cx);
        for id in ["repo_tab_initials_1", "repo_tab_initials_4"] {
            assert_inactive_mark(cx, id, Some(colors.branch("dev")));
        }
        for id in [
            "repo_tab_initials_3",
            "repo_tab_initials_6",
            "repo_tab_initials_7",
        ] {
            assert_inactive_mark(cx, id, Some(colors.branch("feature")));
        }
    };
    let mut trees = vec![
        listed_checkout("/work/project", "dev"),
        listed_checkout("/work/feature", "feature"),
    ];
    let mut expected = state.repos[0].clone();
    expected.worktrees = Loadable::Ready(Arc::new(trees.clone()));
    let colors = BranchLaneColors::for_repo(&expected);
    check(&state, &colors);
    state.repos[2].open = Loadable::Ready(());
    state.repos[2].worktrees = Loadable::Loading;
    state.repos[2].worktrees_rev += 1;
    check(&state, &colors);
    state.repos[2].restored_tab_branch = Some("old".into());
    state.repos[2].incoming = gitcomet_state::model::RepoIncomingState::Current(
        gitcomet_state::model::RepoIncomingSnapshot {
            tracking: gitcomet_core::domain::HeadTracking::Untracked {
                branch: "feature".into(),
            },
            checked_at: std::time::UNIX_EPOCH,
        },
    );
    check(&state, &colors);
    let mut parked = checkout(8, "/work/parked", "another", "/work/project");
    parked.set_backend_parked_for_test(true);
    state.repos.push(parked);
    check(&state, &colors);
    trees.push(listed_checkout("/work/closed", "another"));
    let sibling = &mut state.repos[0];
    sibling.open = Loadable::Ready(());
    sibling.head_branch = Loadable::Ready("dev".to_owned());
    sibling.worktrees = Loadable::Ready(Arc::new(trees));
    sibling.worktrees_rev += 1;
    let colors = BranchLaneColors::for_repo(sibling);
    check(&state, &colors);
}

#[gpui::test]
fn attached_submodule_colors_follow_the_parent_worktree_until_selected(
    cx: &mut gpui::TestAppContext,
) {
    use crate::view::lane_colors::{
        BranchLaneColors, CommitLanes, LaneFocus, LaneSelection, LaneTone, lane_rgba,
    };
    use gitcomet_ui_kit::test_support::{color_close, painted_fills_inside};
    let (store, events) = AppStore::new_test(Arc::new(TestBackend));
    let (view, cx) =
        cx.add_window_view(|window, cx| GitCometView::new(store, events, None, window, cx));
    cx.simulate_resize(gpui::size(px(1780.), px(840.)));
    let mut state = with_submodules();
    state.repos[2].worktrees = Loadable::Ready(Arc::new(vec![
        listed_checkout("/work/project", "dev"),
        listed_checkout("/work/feature", "feat/header"),
    ]));
    state.repos[4].detached_head_commit = Some(CommitId("abcdef1234567890".into()));
    let own_lane = BranchLaneColors::for_repo(&state.repos[4])
        .current_worktree(&state.repos[4])
        .unwrap();
    let tip = state.repos[4].detached_head_commit.clone().unwrap();
    let node = crate::view::history_graph::GraphWalk::new(Some((0, own_lane ^ 4))).step(
        0,
        &[],
        false,
        true,
    );
    let graph_lane = node.node_color_ix;
    assert_ne!(graph_lane, own_lane);
    let graph = Arc::new(CommitLanes::Paged {
        positions: Arc::new([(tip, 0)].into_iter().collect()),
        rows: Arc::from([node]),
    });
    let log_colors = Arc::new(BranchLaneColors::for_repo(&state.repos[4]));
    let colors = BranchLaneColors::for_repo(&state.repos[2]);
    for theme in [AppTheme::gitcomet_dark(), AppTheme::gitcomet_light()] {
        cx.update(|window, app| {
            crate::theme::set_window_theme(app, window.window_handle().window_id(), theme)
        });
        state.active_repo = Some(RepoId(5));
        publish_tabs(&view, state.clone(), cx);
        let links = worktree_links(cx);
        assert_eq!(links.len(), 2);
        for ((_, _, color), branch) in links.into_iter().zip(["dev", "feat/header"]) {
            let expected = lane_rgba(theme, colors.branch(branch), LaneTone::Washed);
            assert!(color_close(color, expected));
        }
        assert_inactive_mark(cx, "repo_tab_initials_1", Some(colors.branch("dev")));
        assert_inactive_mark(cx, "repo_tab_initials_4", Some(colors.branch("dev")));
        for id in [
            "repo_tab_initials_3",
            "repo_tab_initials_6",
            "repo_tab_initials_7",
        ] {
            assert_inactive_mark(cx, id, Some(colors.branch("feat/header")));
        }
        for (focus, commits, lane, tone) in [
            (
                LaneFocus::Unknown,
                Default::default(),
                own_lane,
                LaneTone::Washed,
            ),
            (
                LaneFocus::Lane(own_lane),
                Default::default(),
                own_lane,
                LaneTone::Full,
            ),
            (
                LaneFocus::Lane(graph_lane),
                graph.select(None, &log_colors),
                graph_lane,
                LaneTone::Full,
            ),
        ] {
            cx.update(|_, app| {
                let lanes = view.read(app).ui_model.read(app).selected_lanes.clone();
                lanes.update(app, |lanes, cx| {
                    lanes.set(
                        RepoId(5),
                        LaneSelection {
                            focus,
                            commits,
                            ..Default::default()
                        },
                    );
                    cx.notify();
                });
            });
            test_support::redraw(cx);
            let expected = crate::theme::with_alpha(
                lane_rgba(theme, lane, tone),
                if theme.is_dark { 0.28 } else { 0.18 },
            );
            let fills = painted_fills_inside(cx, "repo_tab_initials_5");
            assert!(
                fills.iter().any(|fill| color_close(*fill, expected)),
                "active badge expected {expected:?}, got {fills:?}"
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
    assert!(cx.debug_bounds("submodule_badge_UK").is_some());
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

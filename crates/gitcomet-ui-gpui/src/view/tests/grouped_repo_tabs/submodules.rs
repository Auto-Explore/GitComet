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

const TAB_SELECTORS: [&str; 7] = [
    "repo_tab_1",
    "repo_tab_2",
    "repo_tab_3",
    "repo_tab_4",
    "repo_tab_5",
    "repo_tab_6",
    "repo_tab_7",
];

fn visible(cx: &mut gpui::VisualTestContext, expected: &[u64]) {
    let mut tabs = TAB_SELECTORS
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

fn first_frame_with_motion(
    view: &Entity<GitCometView>,
    state: AppState,
    cx: &mut gpui::VisualTestContext,
) {
    cx.update(|_, app| {
        app.set_reduce_motion(false);
        view.update(app, |view, cx| {
            test_support::push_test_state(view, Arc::new(state), cx)
        });
    });
    test_support::redraw(cx);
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
        first_frame_with_motion(&view, attached.clone(), cx);
        visible(cx, &[1, 4, 3, 5, 6, 7, 2]);
    }
}

#[track_caller]
fn assert_open_tabs(cx: &mut gpui::VisualTestContext, expected: &[u64]) {
    use gitcomet_ui_kit::test_support::{color_close, painted_fills_inside};
    let chrome = cx.update(|_, app| AppTheme::current(app).colors.surface.chrome);
    let mut selected = Vec::new();
    for (ix, selector) in [
        "repo_tab_hover_box_1",
        "repo_tab_hover_box_2",
        "repo_tab_hover_box_3",
        "repo_tab_hover_box_4",
        "repo_tab_hover_box_5",
        "repo_tab_hover_box_6",
        "repo_tab_hover_box_7",
    ]
    .into_iter()
    .enumerate()
    {
        if cx.debug_bounds(selector).is_some()
            && painted_fills_inside(cx, selector)
                .iter()
                .any(|fill| color_close(*fill, chrome))
        {
            selected.push(ix as u64 + 1);
        }
    }
    assert_eq!(selected, expected);
    let outlines = [
        "joined_tab_selection_0",
        "joined_tab_selection_1",
        "joined_tab_selection_3",
    ]
    .map(|selector| cx.debug_bounds(selector));
    let mut outlines = outlines.into_iter().flatten();
    if expected.len() > 1 {
        let surface = outlines.next().expect("shared tab surface");
        let mut bounds = |id: u64| cx.debug_bounds(TAB_SELECTORS[id as usize - 1]).unwrap();
        let first = bounds(expected[0]);
        let last = bounds(*expected.last().unwrap());
        assert!(
            (first.left() - surface.left()).abs() <= px(1.),
            "{first:?} {surface:?}"
        );
        assert!(
            (last.right() - surface.right()).abs() <= px(1.),
            "{last:?} {surface:?}"
        );
        assert_eq!(surface.bottom(), first.bottom());
    }
    assert!(outlines.next().is_none());
    let bottom = cx
        .debug_bounds(TAB_SELECTORS[expected[0] as usize - 1])
        .unwrap()
        .bottom();
    cx.update(|window, _| {
        let scale = window.scale_factor();
        assert!(
            !window.painted_quads().iter().any(|quad| {
                let rect = quad.bounds.intersect(&quad.content_mask.bounds);
                let top = px(rect.origin.y.0 / scale);
                top >= bottom - px(8.)
                    && top < bottom
                    && rect.size.height.0 == 2. * scale
                    && rect.size.width.0 > 90. * scale
            }),
            "worktree and submodule tabs have a separate underline"
        );
    });
}

#[gpui::test]
fn attached_tabs_fit_their_labels_and_share_edges_even_when_inactive(
    cx: &mut gpui::TestAppContext,
) {
    gitcomet_ui_kit::test_support::use_real_text_backend_with_startup_font(cx);
    let (store, events) = AppStore::new_test(Arc::new(TestBackend));
    let (view, cx) =
        cx.add_window_view(|window, cx| GitCometView::new(store, events, None, window, cx));
    cx.simulate_resize(gpui::size(px(1780.), px(840.)));
    activate_with_reduced_motion(cx);
    let mut state = with_submodules();
    let mut widths = None;
    for active in [1, 7, 2] {
        state.active_repo = Some(RepoId(active));
        publish_tabs(&view, state.clone(), cx);
        let [dev, other, feature, dev_child, first, second, nested] =
            TAB_SELECTORS.map(|selector| cx.debug_bounds(selector).unwrap());
        let sizes = [dev, dev_child, feature, first, second, nested].map(|tab| tab.size.width);
        assert_eq!(*widths.get_or_insert(sizes), sizes);
        assert!(dev.size.width < px(80.), "{dev:?}");
        assert!(second.size.width < px(90.), "{second:?}");
        for (left, right) in [
            (dev, dev_child),
            (feature, first),
            (first, second),
            (second, nested),
        ] {
            assert_eq!(left.right(), right.left(), "{left:?} {right:?}");
        }
        assert_eq!(feature.left() - dev_child.right(), px(6.));
        assert_eq!(other.left() - nested.right(), px(6.));
        assert!(other.size.width >= px(126.));
    }

    state.repos.retain(|repo| matches!(repo.id.0, 1 | 2 | 4));
    publish_tabs(&view, state.clone(), cx);
    let edge = |cx: &mut gpui::VisualTestContext| {
        cx.debug_bounds("repo_tab_4").unwrap().left()
            - cx.debug_bounds("repo_tab_1").unwrap().right()
    };
    assert_eq!(edge(cx), px(0.));
    state.repos.swap(1, 2);
    state.repo_tab_mode = gitcomet_state::model::RepoTabMode::Flat;
    publish_tabs(&view, state, cx);
    assert_eq!(edge(cx), px(6.));
    assert!(cx.debug_bounds("repo_tab_1").unwrap().size.width >= px(126.));
}

#[gpui::test]
fn short_attached_tab_keeps_its_badge_clear_of_the_close_action(cx: &mut gpui::TestAppContext) {
    let (store, events) = AppStore::new_test(Arc::new(TestBackend));
    let (view, cx) =
        cx.add_window_view(|window, cx| GitCometView::new(store, events, None, window, cx));
    cx.simulate_resize(gpui::size(px(1780.), px(840.)));
    let mut state = with_submodules();
    state.repos[0].head_branch = Loadable::Ready("a".into());
    publish_tabs(&view, state, cx);
    let tab = cx.debug_bounds("repo_tab_1").unwrap();
    let badge = cx.debug_bounds("repo_tab_initials_1").unwrap();
    assert!(tab.size.width < px(80.), "{tab:?}");
    cx.simulate_mouse_move(tab.center(), None, gpui::Modifiers::default());
    test_support::redraw(cx);
    let close = cx.debug_bounds("repo_tab_close_1").unwrap();
    let fade = cx.debug_bounds("repo_tab_close_fade_1").unwrap();
    assert_eq!(cx.debug_bounds("repo_tab_1"), Some(tab));
    assert_eq!(cx.debug_bounds("repo_tab_initials_1"), Some(badge));
    assert!(badge.right() <= fade.left(), "{badge:?} {fade:?}");
    assert_eq!(fade.right(), close.left());
    assert_eq!(close.size, gpui::size(px(18.), px(18.)));
    assert!(close.right() <= tab.right());
}

#[gpui::test]
fn submodule_connections_start_and_stop_at_the_owning_worktree(cx: &mut gpui::TestAppContext) {
    let (store, events) = AppStore::new_test(Arc::new(TestBackend));
    let (view, cx) =
        cx.add_window_view(|window, cx| GitCometView::new(store, events, None, window, cx));
    cx.simulate_resize(gpui::size(px(1780.), px(840.)));
    let mut state = with_submodules();
    for (id, selected) in [
        (2, &[2][..]),
        (4, &[1, 4]),
        (3, &[3, 5, 6, 7]),
        (5, &[3, 5, 6, 7]),
        (7, &[3, 5, 6, 7]),
    ] {
        state.active_repo = Some(RepoId(id));
        publish_tabs(&view, state.clone(), cx);
        assert_open_tabs(cx, selected);
        assert!(cx.debug_bounds("repo_tab_separator_after_1").is_none());
        assert_eq!(
            cx.debug_bounds("repo_tab_separator_after_4").is_some(),
            id == 2
        );
        assert!(cx.debug_bounds("repo_tab_separator_after_5").is_none());
    }
    click_debug_selector(cx, "repo_tab_group_1");
    cx.simulate_mouse_move(
        gpui::point(px(600.), px(500.)),
        None,
        gpui::Modifiers::default(),
    );
    test_support::redraw(cx);
    assert_open_tabs(cx, &[3, 6, 7]);
    state.active_repo = Some(RepoId(3));
    publish_tabs(&view, state.clone(), cx);
    assert_open_tabs(cx, &[3]);
    state.repo_tab_mode = gitcomet_state::model::RepoTabMode::Flat;
    state.active_repo = Some(RepoId(4));
    publish_tabs(&view, state.clone(), cx);
    assert_open_tabs(cx, &[4]);

    state.repo_tab_mode = gitcomet_state::model::RepoTabMode::Grouped;
    state.repos.retain(|repo| matches!(repo.id.0, 1 | 2 | 4));
    publish_tabs(&view, state.clone(), cx);
    assert!(cx.debug_bounds("repo_tab_group_1").is_none());
    assert_open_tabs(cx, &[1, 4]);
    state.repos.remove(0);
    publish_tabs(&view, state, cx);
    assert_open_tabs(cx, &[4]);
    assert!(cx.debug_bounds("submodule_badge_ST").is_some());
}

#[gpui::test]
fn hiding_a_sibling_keeps_the_active_submodule_inside_the_outline_on_the_first_frame(
    cx: &mut gpui::TestAppContext,
) {
    let (store, events) = AppStore::new_test(Arc::new(TestBackend));
    let (view, cx) =
        cx.add_window_view(|window, cx| GitCometView::new(store, events, None, window, cx));
    cx.simulate_resize(gpui::size(px(1780.), px(840.)));
    activate_with_reduced_motion(cx);
    let mut state = with_submodules();
    state.active_repo = Some(RepoId(7));
    publish_tabs(&view, state.clone(), cx);
    state.repos.retain(|repo| repo.id != RepoId(5));
    first_frame_with_motion(&view, state, cx);
    assert_open_tabs(cx, &[3, 6, 7]);
}

#[gpui::test]
fn right_clicking_another_submodule_keeps_the_active_worktree_open(cx: &mut gpui::TestAppContext) {
    let (store, events) = AppStore::new_test(Arc::new(TestBackend));
    let (view, cx) =
        cx.add_window_view(|window, cx| GitCometView::new(store.clone(), events, None, window, cx));
    cx.simulate_resize(gpui::size(px(1780.), px(840.)));
    store.replace_snapshot_for_test(Arc::new(with_submodules()));
    sync_view_snapshot(cx, &view);
    let active = cx.debug_bounds("joined_tab_selection_1").unwrap();
    open_repo_tab_context_menu(cx, "repo_tab_7");
    cx.run_until_parked();
    test_support::redraw(cx);
    assert_eq!(cx.debug_bounds("joined_tab_selection_1"), Some(active));
    let preview = cx.debug_bounds("joined_tab_selection_3").unwrap();
    assert!(preview.left() > active.right());
    assert!(preview.contains(&cx.debug_bounds("repo_tab_3").unwrap().center()));
    assert!(preview.contains(&cx.debug_bounds("repo_tab_7").unwrap().center()));
    cx.simulate_keystrokes("escape");
    cx.run_until_parked();
    test_support::redraw(cx);
    assert!(cx.debug_bounds("joined_tab_selection_3").is_none());
    assert_eq!(cx.debug_bounds("joined_tab_selection_1"), Some(active));
    assert_eq!(store.snapshot().active_repo, Some(RepoId(1)));
}

#[gpui::test]
fn shared_tab_fits_the_selected_name_and_resizes_all_members_together(
    cx: &mut gpui::TestAppContext,
) {
    let (store, events) = AppStore::new_test(Arc::new(TestBackend));
    let (view, cx) =
        cx.add_window_view(|window, cx| GitCometView::new(store, events, None, window, cx));
    cx.simulate_resize(gpui::size(px(1980.), px(840.)));
    activate_with_reduced_motion(cx);
    let mut state = with_submodules();
    let branch = "feature/working-with-nested-submodules";
    state.repos[2].head_branch = Loadable::Ready(branch.into());
    let width = cx.update(|window, _| {
        let mut run = window.text_style().to_run(branch.len());
        run.font.weight = gpui::FontWeight::SEMIBOLD;
        window
            .text_system()
            .shape_line(branch.into(), px(13.), &[run])
            .width
    });
    let mut bounds = None;
    for id in [1, 3, 5, 7] {
        state.active_repo = Some(RepoId(id));
        publish_tabs(&view, state.clone(), cx);
        let label = cx.debug_bounds("repo_tab_label_3").unwrap();
        assert!(label.size.width >= width, "{label:?} should fit {width:?}");
        assert_eq!(*bounds.get_or_insert(label), label);
    }
    let wide = cx.debug_bounds("joined_tab_selection_3").unwrap();
    let mut renamed = state.clone();
    renamed.repos[2].head_branch = Loadable::Ready("fix".into());
    renamed.repos[2].head_branch_rev += 1;
    first_frame_with_motion(&view, renamed, cx);
    assert!(
        cx.debug_bounds("joined_tab_selection_3")
            .unwrap()
            .size
            .width
            < wide.size.width
    );
    assert_open_tabs(cx, &[3, 5, 6, 7]);
    first_frame_with_motion(&view, state.clone(), cx);
    visible(cx, &[1, 4, 3, 5, 6, 7, 2]);
    cx.simulate_resize(gpui::size(px(1280.), px(840.)));
    test_support::redraw(cx);
    let narrow = cx.debug_bounds("joined_tab_selection_3").unwrap();
    assert!(narrow.size.width < wide.size.width, "{narrow:?} {wide:?}");
    assert_open_tabs(cx, &[3, 5, 6, 7]);
    visible(cx, &[1, 4, 3, 5, 6, 7, 2]);
    state.repos.retain(|repo| repo.id != RepoId(2));
    first_frame_with_motion(&view, state, cx);
    assert!(
        cx.debug_bounds("joined_tab_selection_3")
            .unwrap()
            .size
            .width
            > narrow.size.width
    );
    assert_open_tabs(cx, &[3, 5, 6, 7]);
    visible(cx, &[1, 4, 3, 5, 6, 7]);
}

#[gpui::test]
fn dragging_a_child_keeps_the_shared_outline_in_place_and_dragging_its_parent_moves_it(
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
        let before = cx.debug_bounds("joined_tab_selection_3").unwrap();
        let tab = cx.debug_bounds(selector).unwrap();
        let end = tab.center() + gpui::point(px(delta), px(0.));
        hold_tab_at(cx, selector, end);
        test_support::redraw(cx);
        let shift = cx.debug_bounds(selector).unwrap().left() - tab.left();
        assert!(shift.abs() > px(20.));
        let offset = if moves { shift } else { px(0.) };
        let after = cx.debug_bounds("joined_tab_selection_3").unwrap();
        assert_eq!(after.left(), before.left() + offset);
        assert_eq!(after.right(), before.right() + offset);
        cx.simulate_mouse_up(end, gpui::MouseButton::Left, gpui::Modifiers::default());
        test_support::redraw(cx);
    }
}

#[gpui::test]
fn submodule_selection_stays_with_its_offscreen_parent_during_a_drag(
    cx: &mut gpui::TestAppContext,
) {
    let (store, events) = AppStore::new_test(Arc::new(TestBackend));
    let (view, cx) =
        cx.add_window_view(|window, cx| GitCometView::new(store, events, None, window, cx));
    cx.simulate_resize(crate::app::main_window_min_size_for_percent(100));
    activate_with_reduced_motion(cx);
    let mut state = with_submodules();
    state.active_repo = Some(RepoId(7));
    publish_tabs(&view, state, cx);
    test_support::redraw(cx);
    test_support::redraw(cx);
    let viewport = cx.update(|_, app| test_support::repo_tab_strip_viewport(view.read(app), app));
    cx.simulate_event(gpui::ScrollWheelEvent {
        position: viewport.center(),
        delta: gpui::ScrollDelta::Pixels(gpui::point(-viewport.size.width, px(0.))),
        ..Default::default()
    });
    test_support::redraw(cx);
    let header = cx.debug_bounds("repo_tab_group_1").unwrap();
    let parent = cx.debug_bounds("repo_tab_3").unwrap();
    assert!(parent.left() < header.right(), "{parent:?} {header:?}");
    let selection = cx.debug_bounds("joined_tab_selection_3").unwrap();
    let last = cx.debug_bounds("repo_tab_7").unwrap();
    assert!((parent.left() - selection.left()).abs() <= px(1.));
    assert!((last.right() - selection.right()).abs() <= px(1.));
    let tab = cx.debug_bounds("repo_tab_6").unwrap();
    let end = tab.center() - gpui::point(px(32.), px(0.));
    hold_tab_at(cx, "repo_tab_6", end);
    test_support::redraw(cx);
    assert!(cx.debug_bounds("repo_tab_6").unwrap().left() < tab.left());
    assert_eq!(
        cx.debug_bounds("joined_tab_selection_3").unwrap(),
        selection
    );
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
        assert_open_tabs(cx, &[3, 5, 6, 7]);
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

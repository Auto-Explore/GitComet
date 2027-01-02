use super::*;
use gitcomet_extension_api::{SidePanelPlacement, ViewTarget};
use gitcomet_extension_example::review;
use gitcomet_ui_kit::test_support::VisualTestContext;

#[gpui::test]
fn an_extension_can_open_history_at_every_side_and_keep_the_last_choice(
    cx: &mut gpui::TestAppContext,
) {
    let (_directory, store, view, cx) = open_repository(cx);
    let primary = test_support::diff_renderer(cx, &view);
    let (host, repository) = cx.update(|_, app| {
        let host = view.read(app).extension_window.as_ref().unwrap().host();
        let repository = host.active_repository(app).unwrap().unwrap();
        (host, repository)
    });
    let other = review::extension_id().contribution("review").unwrap();
    let mut last = SidePanelPlacement::LeftEdge;
    for (index, placement) in SidePanelPlacement::ALL
        .into_iter()
        .map(Some)
        .chain([None])
        .enumerate()
    {
        let file = if index % 2 == 0 { "a.rs" } else { "b.rs" };
        let target = DiffTarget::working_tree(file.into(), DiffArea::Unstaged);
        last = placement.unwrap_or(last);
        cx.update(|_, app| {
            host.navigate(&repository, ViewTarget::Extension(other.clone()), None, app)
                .unwrap();
        });
        publish(cx, &view, store.snapshot());
        assert!(cx.debug_bounds("example_review_view").is_some());
        cx.update(|_, app| {
            host.open_history_diff(&repository, target.clone(), placement, app)
                .unwrap()
        });
        settle(cx, &view, &store, "History side diff", |cx| {
            cx.update(|_, app| primary.read(app).rendered_diff_target() == Some(&target))
        });
        assert!(cx.debug_bounds("side_panel_history_diff").is_some());
        assert!(cx.debug_bounds("history_mode_header").is_some());
        cx.update(|_, app| {
            assert_eq!(
                primary.read(app).effective_placement(),
                DiffPlacement::Side(last)
            );
        });
    }
}

fn open_side_diff(
    cx: &mut VisualTestContext,
    view: &gpui::Entity<GitCometView>,
    store: &AppStore,
) -> DiffPane {
    let (list_id, changes) = open_changes_view(cx, view, store);
    click_debug_selector(
        cx,
        selector(format!("hosted_file_list_{list_id}_file_a.rs")),
    );
    settle(cx, view, store, "the current pane", |cx| {
        cx.debug_bounds("diff_inline").is_some()
    });
    click_debug_selector(cx, "example_changes_diff_position");
    publish(cx, view, store.snapshot());
    click_debug_selector(cx, "context_menu_left_edge");
    publish(cx, view, store.snapshot());
    cx.update(|_, app| changes.read(app).current().unwrap().clone())
}

#[gpui::test]
fn the_side_diff_path_menu_survives_its_file_loading_but_not_a_reload(
    cx: &mut gpui::TestAppContext,
) {
    use gitcomet_state::diff_session::DiffSession;

    let (_directory, store, view, cx) = open_repository(cx);
    let pane = open_side_diff(cx, &view, &store);
    settle(cx, &view, &store, "the comparison", |cx| {
        cx.update(|_, app| !pane.is_loading(app))
    });
    let renderer = hosted_renderer(cx, &pane);
    let id = cx.update(|_, app| renderer.read(app).store.binding.unwrap().view);
    let mut session = store.snapshot().repos[0].diff_sessions[&id].clone();
    let show = |cx: &mut VisualTestContext, session: &mut DiffSession| {
        session.rev += 1;
        session.diff_state_rev = session.rev;
        let mut state = (*store.snapshot()).clone();
        Arc::make_mut(&mut state.repos[0].diff_sessions).insert(id, session.clone());
        let state = Arc::new(state);
        store.replace_snapshot_for_test(state.clone());
        publish(cx, &view, state);
    };
    // Replay the patch and file arrivals separately while the path menu is open.
    let patch = std::mem::replace(&mut session.diff, Loadable::Loading);
    let file = std::mem::replace(&mut session.diff_file, Loadable::Loading);
    session.diff_reload_in_flight = true;
    show(cx, &mut session);
    let mut policy = DiffPanePolicy::default();
    policy.allow_edit = false;
    cx.update(|_, app| pane.set_policy(policy, app));
    click_debug_selector(cx, "diff_title_text");
    let menu =
        |cx: &mut VisualTestContext| cx.debug_bounds("context_menu_copy_absolute_path").is_some();
    publish(cx, &view, store.snapshot());
    assert!(menu(cx), "the file menu opens while loading");

    session.diff = patch;
    session.diff_rev += 1;
    show(cx, &mut session);
    assert!(menu(cx), "the patch belongs to the same file");
    session.diff_file = file;
    session.diff_file_rev += 1;
    session.diff_reload_in_flight = false;
    show(cx, &mut session);
    assert!(menu(cx), "the file text belongs to the same load");

    // Pane policy changes without another store publication.
    assert!(cx.debug_bounds("context_menu_edit_file").is_none());
    policy.allow_edit = true;
    cx.update(|_, app| pane.set_policy(policy, app));
    assert!(test_support::scheduled_frames_show(
        cx,
        "context_menu_edit_file"
    ));

    session.generation += 1;
    session.diff_reload_in_flight = true;
    show(cx, &mut session);
    assert!(!menu(cx), "a new load invalidates the old menu");
}

#[gpui::test]
fn a_side_diff_only_offers_toolbar_actions_its_extension_allows(cx: &mut gpui::TestAppContext) {
    let (_directory, store, view, cx) = open_repository(cx);
    let pane = open_side_diff(cx, &view, &store);
    for (edit, annotate) in [(false, false), (true, false), (false, true), (true, true)] {
        let mut policy = DiffPanePolicy::default();
        policy.allow_edit = edit;
        policy.allow_annotate = annotate;
        cx.update(|_, app| pane.set_policy(policy, app));
        publish(cx, &view, store.snapshot());
        assert!(cx.debug_bounds("diff_edit").is_none());
        click_debug_selector(cx, "diff_title_text");
        publish(cx, &view, store.snapshot());
        assert_eq!(cx.debug_bounds("context_menu_edit_file").is_some(), edit);
        cx.update(|_, app| {
            view.read(app).popover_host.clone().update(app, |host, cx| {
                assert!(
                    !host.menu_edit_enabled(cx),
                    "a comparison has no editable side"
                );
                host.close_popover(cx);
            });
        });
        publish(cx, &view, store.snapshot());
        assert_eq!(cx.debug_bounds("diff_annotate").is_some(), annotate);
        assert!(cx.debug_bounds("diff_inline").is_some());
    }
}

#[gpui::test]
fn cycling_into_a_side_diff_gives_its_renderer_the_keyboard(cx: &mut gpui::TestAppContext) {
    let (_directory, store, view, cx) = open_repository(cx);
    let (list_id, changes) = open_changes_view(cx, &view, &store);
    click_debug_selector(
        cx,
        selector(format!("hosted_file_list_{list_id}_file_a.rs")),
    );
    settle(cx, &view, &store, "the current pane", |_| {
        store.snapshot().repos[0].diff_sessions.len() == 1
    });
    click_debug_selector(cx, "example_changes_diff_position");
    publish(cx, &view, store.snapshot());
    click_debug_selector(cx, "context_menu_split_right");
    publish(cx, &view, store.snapshot());
    let pane = cx.update(|window, app| {
        crate::app::bind_app_keys_for_test(app);
        window.focus(&view.read(app).repository_view_focus.clone(), app);
        changes.read(app).current().unwrap().clone()
    });
    let renderer = hosted_renderer(cx, &pane);
    cx.simulate_keystrokes("f6");
    publish(cx, &view, store.snapshot());
    assert!(cx.update(|window, app| {
        renderer
            .read(app)
            .diff_panel_focus_handle
            .is_focused(window)
    }));
}

#[gpui::test]
fn the_example_moves_one_live_diff_and_a_review_log_without_recreating_the_diff(
    cx: &mut gpui::TestAppContext,
) {
    let (_directory, store, view, cx) = open_repository(cx);
    cx.simulate_resize(gpui::size(px(2280.), px(900.)));
    let (list_id, changes) = open_changes_view(cx, &view, &store);
    let pick = |file| selector(format!("hosted_file_list_{list_id}_file_{file}.rs"));
    click_debug_selector(cx, pick("a"));
    settle(cx, &view, &store, "the current pane", |_| {
        store.snapshot().repos[0].diff_sessions.len() == 1
    });
    let current = cx.update(|_, app| changes.read(app).current().unwrap().view().entity_id());
    let choose = |cx: &mut VisualTestContext, menu, command| {
        click_debug_selector(cx, menu);
        publish(cx, &view, store.snapshot());
        click_debug_selector(cx, command);
        publish(cx, &view, store.snapshot());
    };
    let diff = "side_panel_com.example.review/current-diff";
    let log = "side_panel_com.example.review/review-log";
    choose(
        cx,
        "example_changes_diff_position",
        "context_menu_right_edge",
    );
    assert!(cx.debug_bounds(diff).is_some());
    assert!(cx.debug_bounds("example_changes_pop_out").is_none());
    choose(
        cx,
        "example_changes_log_position",
        "context_menu_right_edge",
    );
    assert!(cx.debug_bounds("example_review_log").is_some());
    assert_eq!(
        cx.debug_bounds(log).unwrap().right(),
        cx.debug_bounds(diff).unwrap().left()
    );
    choose(
        cx,
        "example_changes_diff_position",
        "context_menu_split_left",
    );
    assert!(
        cx.debug_bounds(diff).unwrap().right()
            < cx.debug_bounds("example_changes_view").unwrap().left()
    );
    click_debug_selector(cx, pick("b"));
    settle(cx, &view, &store, "the second file", |cx| {
        cx.update(|_, app| {
            changes
                .read(app)
                .current()
                .unwrap()
                .target(app)
                .is_some_and(|target| target.file_path() == Some(Path::new("b.rs")))
        })
    });
    assert_eq!(
        cx.update(|_, app| changes.read(app).current().unwrap().view().entity_id()),
        current
    );
    choose(
        cx,
        "example_changes_log_position",
        "context_menu_close_review_log",
    );
    assert!(cx.debug_bounds(log).is_none());
    assert!(cx.debug_bounds(diff).is_some());
    choose(
        cx,
        "example_changes_diff_position",
        "context_menu_return_to_canvas",
    );
    assert!(cx.debug_bounds(diff).is_none());
    assert!(cx.debug_bounds("example_changes_pop_out").is_some());
    choose(
        cx,
        "example_changes_diff_position",
        "context_menu_last_position",
    );
    assert!(
        cx.debug_bounds(diff).unwrap().right()
            < cx.debug_bounds("example_changes_view").unwrap().left()
    );
    assert_eq!(
        cx.update(|_, app| changes.read(app).current().unwrap().view().entity_id()),
        current
    );
    choose(
        cx,
        "example_changes_log_position",
        "context_menu_last_position",
    );
    click_debug_selector(cx, "diff_close");
    settle(cx, &view, &store, "the current side diff closes", |cx| {
        cx.debug_bounds(diff).is_none()
    });
    assert!(cx.debug_bounds(log).is_some());
    assert!(cx.debug_bounds("example_changes_diff_position").is_none());
    click_debug_selector(cx, pick("a"));
    settle(cx, &view, &store, "a new diff in the canvas", |cx| {
        cx.debug_bounds("example_changes_pop_out").is_some()
    });
    assert!(cx.debug_bounds(log).is_some());
    assert!(cx.debug_bounds(diff).is_none());
}

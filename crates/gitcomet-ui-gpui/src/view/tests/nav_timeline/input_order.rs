use super::*;
use gitcomet_core::domain::{DiffArea, DiffTarget};
use gitcomet_state::msg::CommitSelectMode;
use gitcomet_ui_kit::test_support::VisualTestContext;

fn press_back(view: &gpui::Entity<GitCometView>, cx: &mut VisualTestContext) {
    cx.update(|window, app| {
        view.update(app, |root, cx| {
            root.step_timeline(ViewNavDir::Back, window, cx)
        });
    });
}

fn click_history_commit(
    view: &gpui::Entity<GitCometView>,
    cx: &mut VisualTestContext,
    repo: RepoId,
    commit: &str,
) {
    cx.update(|_, app| {
        let history = view.read(app).main_pane.read(app).history_view.clone();
        history.update(app, |history, _| {
            history.select_history_commit(
                repo,
                CommitId(commit.into()),
                CommitSelectMode::Single,
                None,
            );
        });
    });
}

#[gpui::test]
fn history_click_queued_before_switching_view_is_the_previous_visit(cx: &mut gpui::TestAppContext) {
    let (view, cx) = open_window(cx, 1);
    let store = ready_store(&view, cx, 1);
    let parked = store.pause_worker_for_test();
    click_history_commit(&view, cx, RepoId(1), "chosen");
    cx.update(|window, app| {
        view.update(app, |root, cx| {
            root.select_routed_view(RoutedArea::Main, Some(0), window, cx);
            assert!(matches!(
                root.main_slot(),
                crate::view::repository_views::MainSlot::View(0)
            ));
        });
    });
    drop(parked);
    settle(&view, cx);
    step(&view, cx, false);
    assert_history(&view, cx, 1, Some("chosen"));
    step(&view, cx, false);
    assert_history(&view, cx, 1, None);
    step(&view, cx, true);
    assert_history(&view, cx, 1, Some("chosen"));
    step(&view, cx, true);
    assert_eq!(shown(&view, cx).1, Some(0));
}

#[gpui::test]
fn history_click_after_the_worker_switches_repo_supersedes_back(cx: &mut gpui::TestAppContext) {
    let (view, cx) = open_window(cx, 2);
    select_commit(&view, cx, 1, "left");
    switch_tab(&view, cx, 2);
    let origin = assert_history(&view, cx, 2, None);
    let store = ready_store(&view, cx, 2);
    press_back(&view, cx);
    reduced(&store);
    assert_eq!(store.snapshot().active_repo, Some(RepoId(1)));
    assert_eq!(shown(&view, cx).0, 2);
    click_history_commit(&view, cx, RepoId(2), "newer");
    settle(&view, cx);
    assert_history(&view, cx, 2, Some("newer"));
    step(&view, cx, false);
    assert_eq!(assert_history(&view, cx, 2, None), origin);
    step(&view, cx, false);
    assert_history(&view, cx, 1, Some("left"));
}

#[gpui::test]
fn back_immediately_after_a_tab_change_waits_for_the_preceding_click(
    cx: &mut gpui::TestAppContext,
) {
    let (view, cx) = open_window(cx, 1);
    let store = ready_store(&view, cx, 1);
    let parked = store.pause_worker_for_test();
    click_history_commit(&view, cx, RepoId(1), "chosen");
    cx.update(|window, app| {
        view.update(app, |root, cx| {
            root.select_routed_view(RoutedArea::Main, Some(0), window, cx);
            root.step_timeline(ViewNavDir::Back, window, cx);
        });
    });
    assert_eq!(shown(&view, cx).1, Some(0));
    drop(parked);
    settle(&view, cx);
    assert_history(&view, cx, 1, Some("chosen"));
    step(&view, cx, true);
    assert_eq!(shown(&view, cx).1, Some(0));
}

#[gpui::test]
fn back_after_only_a_queued_click_uses_the_new_history_position(cx: &mut gpui::TestAppContext) {
    let (view, cx) = open_window(cx, 1);
    select_commit(&view, cx, 1, "first");
    let store = ready_store(&view, cx, 1);
    let parked = store.pause_worker_for_test();
    click_history_commit(&view, cx, RepoId(1), "second");
    press_back(&view, cx);
    drop(parked);
    settle(&view, cx);
    assert_history(&view, cx, 1, Some("first"));
    step(&view, cx, true);
    assert_history(&view, cx, 1, Some("second"));
}

#[gpui::test]
fn a_view_chosen_in_the_visible_repository_follows_a_queued_repo_switch(
    cx: &mut gpui::TestAppContext,
) {
    let (view, cx) = open_window(cx, 2);
    let store = ready_store(&view, cx, 1);
    let parked = store.pause_worker_for_test();
    store.dispatch(activate(2));
    cx.update(|window, app| {
        view.update(app, |root, cx| {
            root.select_routed_view(RoutedArea::Main, Some(0), window, cx)
        });
    });
    assert_eq!(shown(&view, cx), (1, Some(0), None));
    drop(parked);
    settle(&view, cx);
    assert_eq!(shown(&view, cx), (1, Some(0), None));
    cursor(&view, cx);
    step(&view, cx, false);
    assert_history(&view, cx, 2, None);
    step(&view, cx, false);
    assert_history(&view, cx, 1, None);
    step(&view, cx, true);
    assert_history(&view, cx, 2, None);
    step(&view, cx, true);
    assert_eq!(shown(&view, cx), (1, Some(0), None));
}

#[gpui::test]
fn menu_after_an_extension_report_lists_the_interleaved_visits(cx: &mut gpui::TestAppContext) {
    let (views, view, cx) = open_window_with_views(cx, 1);
    views.enter_queue(&view, cx, 1);
    let (host, repository) = host_and_repository(&view, cx, 1);
    let store = ready_store(&view, cx, 1);
    let parked = store.pause_worker_for_test();
    cx.update(|window, app| {
        view.update(app, |root, cx| {
            root.select_routed_view(RoutedArea::Main, None, window, cx)
        });
    });
    click_history_commit(&view, cx, RepoId(1), "chosen");
    cx.update(|window, app| {
        view.update(app, |root, cx| {
            root.select_routed_view(RoutedArea::Main, Some(REVIEWS), window, cx)
        });
        views.show(&repository, FILE, Live, window);
        host.record_place(&repository, &Views::reviews(), FILE.place(), app)
            .unwrap();
    });
    cx.run_until_parked();
    cx.update(|window, app| {
        view.update(app, |root, cx| {
            root.open_navigation_menu(false, Default::default(), window, cx)
        });
    });
    drop(parked);
    settle(&view, cx);
    let rows = cx.update(
        |_, app| match test_support::popover_kind(view.read(app), app) {
            Some(PopoverKind::NavigationMenu { rows, .. }) => rows.to_vec(),
            other => panic!("expected the navigation menu, got {other:?}"),
        },
    );
    assert_eq!(rows[0].label.as_ref(), QUEUE.label);
    choose_row(&view, cx, false, rows[0].clone());
    assert_review(&view, cx, 1, QUEUE, Live);
    step(&view, cx, false);
    assert_history(&view, cx, 1, Some("chosen"));
}

#[gpui::test]
fn a_file_selection_supersedes_a_waiting_back(cx: &mut gpui::TestAppContext) {
    let (view, cx) = open_window(cx, 1);
    select_commit(&view, cx, 1, "first");
    let store = ready_store(&view, cx, 1);
    let parked = store.pause_worker_for_test();
    click_history_commit(&view, cx, RepoId(1), "second");
    press_back(&view, cx);
    let target = DiffTarget::working_tree("chosen.rs".into(), DiffArea::Unstaged);
    store.dispatch(Msg::SelectDiff {
        repo_id: RepoId(1),
        target: target.clone(),
    });
    drop(parked);
    settle(&view, cx);
    assert_eq!(
        store.snapshot().repos[0].diff_state.diff_target.as_ref(),
        Some(&target)
    );
    cursor(&view, cx);
    step(&view, cx, false);
    assert_history(&view, cx, 1, Some("second"));
}

#[gpui::test]
fn a_back_after_the_click_that_interrupted_a_restore_still_runs(cx: &mut gpui::TestAppContext) {
    let (view, cx) = open_window(cx, 2);
    select_commit(&view, cx, 1, "left");
    switch_tab(&view, cx, 2);
    let origin = assert_history(&view, cx, 2, None);
    let store = ready_store(&view, cx, 2);
    let parked = store.pause_worker_for_test();
    press_back(&view, cx);
    click_history_commit(&view, cx, RepoId(2), "newer");
    press_back(&view, cx);
    drop(parked);
    settle(&view, cx);
    assert_eq!(assert_history(&view, cx, 2, None), origin);
    step(&view, cx, true);
    assert_history(&view, cx, 2, Some("newer"));
}

#[gpui::test]
fn file_selection_rolls_back_an_applied_unpublished_repo_switch(cx: &mut gpui::TestAppContext) {
    let (view, cx) = open_window(cx, 2);
    select_commit(&view, cx, 1, "left");
    switch_tab(&view, cx, 2);
    let origin = assert_history(&view, cx, 2, None);
    let store = ready_store(&view, cx, 2);
    press_back(&view, cx);

    reduced(&store);
    assert_eq!(store.snapshot().active_repo, Some(RepoId(1)));
    let target = DiffTarget::working_tree("chosen.rs".into(), DiffArea::Unstaged);
    store.dispatch(Msg::SelectDiff {
        repo_id: RepoId(2),
        target: target.clone(),
    });
    settle(&view, cx);
    let state = store.snapshot();
    assert_eq!(state.active_repo, Some(RepoId(2)));
    assert_eq!(
        state.repos[1].diff_state.diff_target.as_ref(),
        Some(&target)
    );
    cursor(&view, cx);
    step(&view, cx, false);
    assert_eq!(assert_history(&view, cx, 2, None), origin);
}

#[gpui::test]
fn clicking_the_still_visible_repository_tab_interrupts_back(cx: &mut gpui::TestAppContext) {
    let (view, cx) = open_window(cx, 2);
    select_commit(&view, cx, 1, "left");
    switch_tab(&view, cx, 2);
    let origin = assert_history(&view, cx, 2, None);
    let store = ready_store(&view, cx, 2);
    let parked = store.pause_worker_for_test();
    press_back(&view, cx);
    click_debug_selector(cx, "repo_tab_2");
    drop(parked);
    settle(&view, cx);
    assert_eq!(assert_history(&view, cx, 2, None), origin);
    step(&view, cx, false);
    assert_history(&view, cx, 1, Some("left"));
}

#[gpui::test]
fn clearing_the_visible_file_supersedes_an_unpublished_replay(cx: &mut gpui::TestAppContext) {
    let (view, cx) = open_window(cx, 2);
    select_commit(&view, cx, 1, "left");
    let left = assert_history(&view, cx, 1, Some("left"));
    switch_tab(&view, cx, 2);
    let target = DiffTarget::working_tree("chosen.rs".into(), DiffArea::Unstaged);
    dispatch(
        &view,
        cx,
        Msg::SelectDiff {
            repo_id: RepoId(2),
            target,
        },
    );
    let store = ready_store(&view, cx, 2);
    let parked = store.pause_worker_for_test();
    press_back(&view, cx);
    press_back(&view, cx);
    drop(parked);
    reduced(&store);
    assert_eq!(store.snapshot().active_repo, Some(RepoId(1)));
    assert_eq!(shown(&view, cx).0, 2);
    store.dispatch(Msg::ClearDiffSelection { repo_id: RepoId(2) });
    reduced(&store);
    cx.update(|window, app| {
        view.update(app, |root, cx| {
            root.open_navigation_menu(false, Default::default(), window, cx)
        });
    });
    settle(&view, cx);
    let state = store.snapshot();
    assert_eq!(state.active_repo, Some(RepoId(2)));
    assert!(state.repos[1].diff_state.diff_target.is_none());
    assert_history(&view, cx, 2, None);
    let row = cx.update(
        |_, app| match test_support::popover_kind(view.read(app), app) {
            Some(PopoverKind::NavigationMenu { rows, .. }) => rows[0].clone(),
            other => panic!("expected the navigation menu, got {other:?}"),
        },
    );
    assert_eq!(row.entry, left);
    choose_row(&view, cx, false, row);
    assert_history(&view, cx, 1, Some("left"));
}

#[gpui::test]
fn reveal_uses_the_switch_already_reduced_before_its_window_publication(
    cx: &mut gpui::TestAppContext,
) {
    let (view, cx) = open_window(cx, 2);
    let (_, target) = host_and_repository(&view, cx, 1);
    let store = ready_store(&view, cx, 1);
    store.dispatch(activate(2));
    reduced(&store);
    assert_eq!(store.snapshot().active_repo, Some(RepoId(2)));
    cx.update(|window, app| {
        view.update(app, |root, cx| {
            assert_eq!(root.active_repo().unwrap().id, RepoId(1));
            root.reveal_repository_commit(&target, CommitId("abc1234".into()), window, cx);
        });
    });
    settle(&view, cx);
    assert_eq!(shown(&view, cx).0, 1);
    cursor(&view, cx);
    step(&view, cx, false);
    assert_history(&view, cx, 2, None);
}

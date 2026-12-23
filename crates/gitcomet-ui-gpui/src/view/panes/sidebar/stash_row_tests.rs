use super::*;
use crate::view::test_support::{self, TestBackend};
use gitcomet_core::domain::StashEntry;

fn stash_fixture() -> Arc<AppState> {
    let mut state = long_list_tests::branch_fixture(1);
    let repo = &mut Arc::make_mut(&mut state).repos[0];
    repo.stashes = Loadable::Ready(Arc::new(vec![StashEntry {
        index: 0,
        id: CommitId("c0ffee".into()),
        message: "stash message".into(),
        created_at: None,
    }]));
    state
}

/// The sidebar open on the stash fixture. Returns the store, and the centre
/// of its one stash row.
fn open_stash_sidebar(
    cx: &mut gpui::TestAppContext,
) -> (AppStore, gpui::Point<Pixels>, &mut gpui::VisualTestContext) {
    let state = stash_fixture();
    let (store, events) = AppStore::new_test(Arc::new(TestBackend));
    store.replace_snapshot_for_test(state.clone());
    let (view, cx) =
        cx.add_window_view(|window, cx| GitCometView::new(store.clone(), events, None, window, cx));
    cx.update(|_, app| {
        view.update(app, |view, cx| {
            test_support::push_test_state(view, state.clone(), cx);
            view.set_sidebar_collapsed(false, cx);
        })
    });
    cx.simulate_resize(gpui::size(px(1100.0), px(1100.0)));
    test_support::redraw(cx);
    let center = cx
        .debug_bounds("stash_sidebar_row_0")
        .expect("the stash row is painted")
        .center();
    (store, center, cx)
}

/// The repo's `ops_rev` once no action is in flight and it has stopped
/// moving. Every action bumps it, so its growth counts the actions run.
fn settled_ops_rev(store: &AppStore) -> u64 {
    let deadline = std::time::Instant::now() + std::time::Duration::from_secs(30);
    let mut steady = (u64::MAX, 0);
    loop {
        let snapshot = store.snapshot();
        let repo = &snapshot.repos[0];
        steady = match steady {
            (rev, polls) if rev == repo.ops_rev && repo.local_actions_in_flight == 0 => {
                (rev, polls + 1)
            }
            _ => (repo.ops_rev, 0),
        };
        if steady.1 >= 20 {
            return steady.0;
        }
        assert!(
            std::time::Instant::now() < deadline,
            "actions never settled"
        );
        std::thread::sleep(std::time::Duration::from_millis(10));
    }
}

/// A triple click reports a second click and then a third. The second
/// applies the stash; the third must not apply it again.
#[gpui::test]
fn sidebar_stash_row_triple_click_applies_the_stash_once(cx: &mut gpui::TestAppContext) {
    let (store, center, cx) = open_stash_sidebar(cx);
    let click = |cx: &mut gpui::VisualTestContext, click_count| {
        cx.simulate_event(gpui::MouseDownEvent {
            position: center,
            modifiers: gpui::Modifiers::default(),
            button: gpui::MouseButton::Left,
            click_count,
            first_mouse: false,
        });
        cx.simulate_event(gpui::MouseUpEvent {
            position: center,
            modifiers: gpui::Modifiers::default(),
            button: gpui::MouseButton::Left,
            click_count,
        });
        cx.run_until_parked();
    };
    cx.simulate_mouse_move(center, None, gpui::Modifiers::default());

    let idle = settled_ops_rev(&store);
    click(cx, 1);
    click(cx, 2);
    let after_double_click = settled_ops_rev(&store);
    let one_apply = after_double_click - idle;
    assert!(one_apply > 0, "a double click applies the stash");

    click(cx, 1);
    click(cx, 2);
    click(cx, 3);
    assert_eq!(
        settled_ops_rev(&store) - after_double_click,
        one_apply,
        "the third click ran the stash apply again"
    );
}

#[gpui::test]
fn sidebar_stash_row_click_reveals_the_stash_commit(cx: &mut gpui::TestAppContext) {
    let (store, center, cx) = open_stash_sidebar(cx);

    cx.simulate_click(center, gpui::Modifiers::default());
    cx.run_until_parked();
    // The reveal is reduced on the store's worker thread.
    let deadline = std::time::Instant::now() + std::time::Duration::from_secs(30);
    while store.snapshot().repos[0]
        .history_state
        .reveal_target
        .is_none()
    {
        assert!(std::time::Instant::now() < deadline, "no RevealCommit");
        std::thread::sleep(std::time::Duration::from_millis(10));
    }
    assert_eq!(
        store.snapshot().repos[0].history_state.reveal_target,
        Some(CommitId("c0ffee".into()))
    );
}

/// Stash and submodule rows are one line, like worktree rows: the name, then
/// on the same line the branch and age, or folder, SHA and branch.
#[gpui::test]
fn stash_and_submodule_rows_are_one_line(cx: &mut gpui::TestAppContext) {
    let mut state = stash_fixture();
    {
        let repo = &mut Arc::make_mut(&mut state).repos[0];
        repo.stashes = Loadable::Ready(Arc::new(vec![
            StashEntry {
                index: 0,
                id: CommitId("c0ffee".into()),
                message: "On main: newest".into(),
                created_at: Some(std::time::SystemTime::now()),
            },
            StashEntry {
                index: 1,
                id: CommitId("beef".into()),
                message: "WIP on (no branch): 1a2b3c4 Older".into(),
                created_at: None,
            },
        ]));
        repo.submodules = Loadable::Ready(Arc::new(vec![gitcomet_core::domain::Submodule {
            path: "vendor/lib".into(),
            recorded_head: CommitId("1111111111".into()),
            checked_out_head: Some(CommitId("2222222222".into())),
            status: gitcomet_core::domain::SubmoduleStatus::HeadMismatch,
            branch: Some("main".into()),
            url: None,
            nested: false,
            sync: None,
        }]));
    }
    let (store, events) = AppStore::new_test(Arc::new(TestBackend));
    store.replace_snapshot_for_test(state.clone());
    let (view, cx) =
        cx.add_window_view(|window, cx| GitCometView::new(store.clone(), events, None, window, cx));
    cx.update(|_, app| {
        view.update(app, |view, cx| {
            test_support::push_test_state(view, state.clone(), cx);
            view.set_sidebar_collapsed(false, cx);
            // Wide enough for every part: a narrow row leaves its notes out.
            view.set_sidebar_width_from_pixels(px(600.0));
            view.sidebar_pane.update(cx, |pane, cx| {
                pane.toggle_active_repo_collapse_key(
                    crate::view::branch_sidebar::submodules_section_storage_key().into(),
                    cx,
                );
            });
        })
    });
    cx.simulate_resize(gpui::size(px(1100.0), px(1400.0)));
    test_support::redraw(cx);

    let line = cx.update(|_window, app| {
        let percent = crate::ui_scale::current(app).percent;
        crate::view::rows::sidebar::sidebar_list_row_height(AppTheme::current(app), percent)
    });
    let newest = cx.debug_bounds("stash_sidebar_row_0").expect("stash row 0");
    let older = cx.debug_bounds("stash_sidebar_row_1").expect("stash row 1");
    assert_eq!(newest.size.height, line);
    assert_eq!(older.top(), newest.bottom());
    assert!(cx.debug_bounds("stash_branch_0").is_some());
    assert!(cx.debug_bounds("stash_age_0").is_some());

    let (ix, submodule) = (0..64)
        .find_map(|ix| {
            cx.debug_bounds(format!("submodule_row_{ix}").leak())
                .map(|bounds| (ix, bounds))
        })
        .expect("the submodule row is painted");
    assert_eq!(submodule.size.height, line);
    for cell in ["parent", "sha", "branch"] {
        assert!(
            cx.debug_bounds(format!("submodule_{cell}_{ix}").leak())
                .is_some()
        );
    }
    let status: &'static str = format!("submodule_state_note_{ix}").leak();
    let note = cx.debug_bounds(status).unwrap();
    let label = cx
        .debug_bounds(format!("submodule_label_{ix}").leak())
        .unwrap();
    let folder = cx
        .debug_bounds(format!("submodule_parent_{ix}").leak())
        .unwrap();
    assert!(label.right() < note.left() && note.right() < folder.left());
    let row = format!("submodule_row_{ix}").leak();
    let resting = crate::test_support::painted_control_quads(cx, row);
    assert_eq!(
        test_support::right_click_menu(cx, &view, status),
        Some(PopoverKind::submodule(
            state.active_repo.unwrap(),
            SubmodulePopoverKind::Menu {
                path: "vendor/lib".into()
            },
        ))
    );
    assert_ne!(crate::test_support::painted_control_quads(cx, row), resting);
}

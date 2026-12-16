use super::details_tests::{
    bounds, click, details_with_submodule, has_details, open_with_state, revealed, rows, stash_row,
};
use super::*;
use crate::view::test_support;

fn keyboard_fixture() -> Arc<AppState> {
    let mut state = details_with_submodule();
    let repo = &mut Arc::make_mut(&mut state).repos[0];
    repo.worktrees = Loadable::Ready(Arc::new(vec![gitcomet_core::domain::Worktree {
        bare: false,
        path: repo.spec.workdir.clone(),
        head: Some(CommitId("stale".into())),
        branch: Some("main".to_owned()),
        detached: false,
        last_activity: None,
        missing: false,
    }]));
    repo.worktrees_rev += 1;
    state
}

fn press(cx: &mut gpui::VisualTestContext, keys: &str) {
    cx.simulate_keystrokes(keys);
    test_support::redraw(cx);
}

fn focus_sidebar(cx: &mut gpui::VisualTestContext, pane: &Entity<SidebarPaneView>) {
    cx.update(|window, app| window.focus(&pane.read(app).sidebar_focus.clone(), app));
    test_support::redraw(cx);
}

fn focus_rect(cx: &mut gpui::VisualTestContext, ix: usize) -> Bounds<Pixels> {
    bounds(cx, format!("sidebar_keyboard_focus_{ix}"))
        .unwrap_or_else(|| panic!("missing keyboard focus on row {ix}"))
}

#[gpui::test]
fn arrows_reach_the_six_sections_and_space_toggles_each_item_without_revealing_it(
    cx: &mut gpui::TestAppContext,
) {
    let (store, _view, pane, cx) = open_with_state(cx, keyboard_fixture());
    focus_sidebar(cx, &pane);
    let initial = rows(&pane, cx);
    let mut items = 0;
    let mut headers = 0;
    let mut order = Vec::new();
    for (ix, row) in initial.rows.iter().enumerate() {
        let header = crate::view::sidebar_sticky::header_key(row).is_some();
        if !header
            && !matches!(
                row,
                BranchSidebarRow::Branch { .. }
                    | BranchSidebarRow::WorktreeItem { .. }
                    | BranchSidebarRow::SubmoduleItem { .. }
                    | BranchSidebarRow::StashItem { .. }
                    | BranchSidebarRow::TagItem { .. }
            )
        {
            continue;
        }
        press(cx, if order.is_empty() { "home" } else { "down" });
        focus_rect(cx, ix);
        order.push(ix);
        if header {
            headers += 1;
            continue;
        }
        items += 1;
        press(cx, "space");
        assert!(has_details(&pane, cx, ix), "{row:?} did not open");
        focus_rect(cx, ix);
        press(cx, "space");
        assert!(!has_details(&pane, cx, ix), "{row:?} stayed open");
    }
    assert_eq!(items, 10);
    assert!(headers >= 6);
    for ix in order.into_iter().rev().skip(1) {
        press(cx, "up");
        focus_rect(cx, ix);
    }
    store
        .barrier_for_test()
        .recv_timeout(std::time::Duration::from_secs(2))
        .unwrap();
    let snapshot = store.snapshot();
    let history = &snapshot.repos[0].history_state;
    assert!(history.selected_commit.is_none());
    assert!(history.reveal_target.is_none());
    assert!(history.worktree_selection.is_none());
}

#[gpui::test]
fn space_toggles_sections_and_folders_and_arrows_skip_details_and_closed_children(
    cx: &mut gpui::TestAppContext,
) {
    let (_store, _view, pane, cx) = open_with_state(cx, keyboard_fixture());
    focus_sidebar(cx, &pane);
    press(cx, "home space");
    assert!(
        !rows(&pane, cx)
            .rows
            .iter()
            .any(|r| matches!(r, BranchSidebarRow::WorktreeItem { .. }))
    );
    press(cx, "down");
    let list = rows(&pane, cx);
    let local = list.structure.headers[branch_sidebar::local_section_storage_key()];
    focus_rect(cx, local);
    press(cx, "down space");
    let list = rows(&pane, cx);
    assert!(matches!(
        list.rows[local + 1],
        BranchSidebarRow::GroupHeader {
            collapsed: true,
            ..
        }
    ));
    press(cx, "right down space");
    assert!(has_details(&pane, cx, local + 2));
    press(cx, "down");
    focus_rect(cx, local + 4);
    press(cx, "up left");
    focus_rect(cx, local + 2);
    assert!(!has_details(&pane, cx, local + 2));
    press(cx, "up left");
    assert!(matches!(
        rows(&pane, cx).rows[local + 1],
        BranchSidebarRow::GroupHeader {
            collapsed: true,
            ..
        }
    ));
    press(cx, "home space");
    assert!(
        rows(&pane, cx)
            .rows
            .iter()
            .any(|r| matches!(r, BranchSidebarRow::WorktreeItem { .. }))
    );
}

#[gpui::test]
fn navigation_continues_from_the_clicked_stash_and_enter_focuses_its_commit(
    cx: &mut gpui::TestAppContext,
) {
    let (store, view, pane, cx) = open_with_state(cx, keyboard_fixture());
    let first = stash_row(cx, 0);
    click(cx, first.center(), 1);
    let second_ix = rows(&pane, cx)
        .rows
        .iter()
        .position(|r| matches!(r, BranchSidebarRow::StashItem { index: 1, .. }))
        .unwrap();
    press(cx, "down");
    focus_rect(cx, second_ix);
    press(cx, "enter");
    assert!(revealed(&store, &CommitId("c0ffee1".into())));
    assert!(!has_details(&pane, cx, second_ix));
    cx.update(|window, app| {
        assert!(
            view.read(app)
                .main_pane
                .read(app)
                .history_view
                .read(app)
                .history_panel_focus_handle
                .is_focused(window)
        );
    });
}

#[gpui::test]
fn arrow_navigation_scrolls_items_into_view_around_sticky_headers(cx: &mut gpui::TestAppContext) {
    let (_store, _view, pane, cx) = open_with_state(cx, long_list_tests::branch_fixture(400));
    cx.simulate_resize(gpui::size(px(1150.0), px(600.0)));
    focus_sidebar(cx, &pane);
    let list = rows(&pane, cx);
    let last = list
        .rows
        .iter()
        .rposition(|r| matches!(r, BranchSidebarRow::Branch { .. }))
        .unwrap();
    let bottom = list.structure.headers[branch_sidebar::submodules_section_storage_key()];
    press(cx, "end");
    focus_rect(
        cx,
        list.structure.headers[branch_sidebar::tags_section_storage_key()],
    );
    press(cx, "up up up");
    let bounds = focus_rect(cx, last);
    let next = cx
        .debug_bounds(format!("sidebar_sticky_header_{bottom}").leak())
        .unwrap();
    assert!(bounds.bottom() <= next.top() + px(1.0));
    for _ in 0..28 {
        press(cx, "up")
    }
    let current = focus_rect(cx, last - 28);
    let panel = cx.debug_bounds("branch_sidebar_scroll_container").unwrap();
    assert!(current.top() >= panel.top() && current.bottom() <= panel.bottom());
}

#[gpui::test]
fn enter_reveals_worktrees_both_branch_kinds_and_tags_without_opening_details(
    cx: &mut gpui::TestAppContext,
) {
    use gitcomet_core::domain::{Commit, LogPage};
    let mut state = keyboard_fixture();
    let repo = &mut Arc::make_mut(&mut state).repos[0];
    repo.head_branch = Loadable::Ready("shared/topic-000000".into());
    let remote = repo.remote_branches.ready().unwrap();
    let mut changed = (**remote).clone();
    changed[0].target = CommitId("b".into());
    repo.remote_branches = Loadable::Ready(Arc::new(changed));
    repo.remote_branches_rev += 1;
    repo.history_state.log = Loadable::Ready(Arc::new(LogPage {
        commits: ["b", "7a9", "a"]
            .map(|id| Commit {
                id: CommitId(id.into()),
                parent_ids: Default::default(),
                summary: id.into(),
                author: "Test".into(),
                time: std::time::SystemTime::UNIX_EPOCH,
            })
            .into(),
        next_cursor: None,
    }));
    let (store, view, pane, cx) = open_with_state(cx, state);
    let list = rows(&pane, cx);
    let mut targets = 0;
    for (ix, row) in list.rows.iter().enumerate() {
        let id = match row {
            BranchSidebarRow::WorktreeItem { .. } => "a",
            BranchSidebarRow::Branch {
                section: BranchSection::Local,
                name,
                ..
            } if name.ends_with("000000") => "a",
            BranchSidebarRow::Branch {
                section: BranchSection::Remote,
                name,
                ..
            } if name.ends_with("000000") => "b",
            BranchSidebarRow::TagItem { .. } => "7a9",
            _ => continue,
        };
        focus_sidebar(cx, &pane);
        press(cx, "home");
        for _ in list.rows[1..=ix]
            .iter()
            .filter(|row| !matches!(row, BranchSidebarRow::SectionSpacer))
        {
            press(cx, "down");
        }
        focus_rect(cx, ix);
        press(cx, "enter");
        store
            .barrier_for_test()
            .recv_timeout(std::time::Duration::from_secs(3))
            .unwrap();
        let state = store.snapshot();
        let history = &state.repos[0].history_state;
        let expected = CommitId(id.into());
        assert!(
            history.selected_commit.as_ref() == Some(&expected)
                || history.reveal_target.as_ref() == Some(&expected),
            "{row:?}, got {:?} / {:?}",
            history.selected_commit,
            history.reveal_target
        );
        assert!(!has_details(&pane, cx, ix));
        cx.update(|window, app| {
            assert!(
                view.read(app)
                    .main_pane
                    .read(app)
                    .history_view
                    .read(app)
                    .history_panel_focus_handle
                    .is_focused(window)
            );
        });
        targets += 1;
    }
    assert_eq!(targets, 4);
}

#[gpui::test]
fn the_search_field_keeps_its_arrow_and_space_keys(cx: &mut gpui::TestAppContext) {
    let (_store, _view, pane, cx) = open_with_state(cx, keyboard_fixture());
    focus_sidebar(cx, &pane);
    cx.update(|window, app| {
        window.activate();
        app.clear_key_bindings();
        crate::app::bind_app_keys_for_test(app);
        crate::app::bind_text_input_keys_for_test(app);
    });
    press(cx, "home down");
    focus_rect(cx, 1);
    let toggle = cx.debug_bounds("sidebar_search_toggle").unwrap();
    click(cx, toggle.center(), 1);
    press(cx, "m a i n left space");
    cx.update(|window, app| {
        let pane = pane.read(app);
        let input = pane.branch_filter_input.read(app);
        assert!(input.focus_handle().is_focused(window));
        assert_eq!(input.text(), "mai n");
        assert!(
            pane.open_details
                .open_keys(&pane.active_repo().unwrap().spec.workdir)
                .is_empty()
        );
    });
}

#[gpui::test]
fn the_first_arrow_moves_from_the_initial_outline_and_left_respects_a_search(
    cx: &mut gpui::TestAppContext,
) {
    let (_store, _view, pane, cx) = open_with_state(cx, keyboard_fixture());
    focus_sidebar(cx, &pane);
    press(cx, "down");
    focus_rect(cx, 1);
    press(cx, "up up");
    focus_rect(cx, 0);
    press(cx, "down down down left");
    let list = rows(&pane, cx);
    let local = list.structure.headers[branch_sidebar::local_section_storage_key()];
    let BranchSidebarRow::GroupHeader {
        collapsed: true,
        collapse_key,
        ..
    } = &list.rows[local + 1]
    else {
        panic!("expected closed folder")
    };
    cx.update(|_, app| {
        pane.update(app, |pane, cx| {
            pane.branch_filter_query = "topic".into();
            cx.notify();
        })
    });
    test_support::redraw(cx);
    let list = rows(&pane, cx);
    let folder = list.structure.headers[collapse_key];
    assert!(matches!(
        list.rows[folder],
        BranchSidebarRow::GroupHeader {
            collapsed: false,
            ..
        }
    ));
    press(cx, "left");
    focus_rect(cx, folder);
    cx.update(|_, app| {
        pane.update(app, |pane, cx| {
            pane.branch_filter_query.clear();
            cx.notify();
        })
    });
    test_support::redraw(cx);
    assert!(matches!(
        rows(&pane, cx).rows[local + 1],
        BranchSidebarRow::GroupHeader {
            collapsed: true,
            ..
        }
    ));
}

#[gpui::test]
fn enter_brings_the_log_back_from_a_contributed_main_view(cx: &mut gpui::TestAppContext) {
    use crate::view::repository_views::{MainSlot, RoutedArea};
    let registry = gitcomet_extension_api::Registry::build(vec![Box::new(
        gitcomet_extension_example::review::ReviewExtension,
    )])
    .unwrap();
    cx.update(|app| crate::view::extension_host::install(registry, app));
    let (_store, view, _pane, cx) = open_with_state(cx, keyboard_fixture());
    cx.update(|window, app| {
        view.update(app, |view, cx| {
            view.select_routed_view(RoutedArea::Main, Some(0), window, cx)
        })
    });
    test_support::redraw(cx);
    cx.update(|_, app| assert_eq!(view.read(app).main_slot(), MainSlot::View(0)));
    let first = stash_row(cx, 0);
    click(cx, first.center(), 1);
    press(cx, "enter");
    cx.update(|window, app| {
        assert_eq!(view.read(app).main_slot(), MainSlot::History);
        let main = view.read(app).main_pane.read(app);
        assert!(main.history_is_active_surface(app));
        assert!(
            main.history_view
                .read(app)
                .history_panel_focus_handle
                .is_focused(window)
        );
    });
}

#[gpui::test]
fn enter_on_a_clean_worktree_closes_a_file_preview(cx: &mut gpui::TestAppContext) {
    let mut state = keyboard_fixture();
    let repo = &mut Arc::make_mut(&mut state).repos[0];
    repo.diff_state.diff_target = Some(gitcomet_core::domain::DiffTarget::working_tree(
        "file.txt".into(),
        gitcomet_core::domain::DiffArea::Unstaged,
    ));
    repo.diff_state.content_preview = true;
    let (store, view, pane, cx) = open_with_state(cx, state);
    cx.update(|_, app| {
        assert!(
            !view
                .read(app)
                .main_pane
                .read(app)
                .history_is_active_surface(app)
        )
    });
    focus_sidebar(cx, &pane);
    press(cx, "home down enter");
    store
        .barrier_for_test()
        .recv_timeout(std::time::Duration::from_secs(3))
        .unwrap();
    cx.update(|_, app| view.update(app, |view, cx| test_support::sync_store_snapshot(view, cx)));
    test_support::redraw(cx);
    cx.update(|window, app| {
        let main = view.read(app).main_pane.read(app);
        assert!(main.history_is_active_surface(app));
        assert!(
            main.history_view
                .read(app)
                .history_panel_focus_handle
                .is_focused(window)
        );
    });
}

#[gpui::test]
fn the_selected_worktree_follows_the_open_tabs_branch_and_tip_while_the_listing_is_stale(
    cx: &mut gpui::TestAppContext,
) {
    let path = PathBuf::from("/tmp/gitcomet-long-sidebar-sibling");
    let mut state = (*keyboard_fixture()).clone();
    let mut sibling = state.repos[0].clone();
    sibling.id = RepoId(82);
    sibling.spec.workdir = path.clone();
    sibling.head_branch = Loadable::Ready("shared/topic-000000".into());
    let owner = &mut state.repos[0];
    let mut rows_list = (**owner.worktrees.ready().unwrap()).clone();
    rows_list[0].path = path.clone();
    owner.worktrees = Loadable::Ready(Arc::new(rows_list));
    owner.worktree_dirty = Loadable::Ready(Arc::new(vec![]));
    owner.history_state.selected_commit = Some(CommitId("a".into()));
    state.repos.push(sibling);
    let (_store, view, pane, cx) = open_with_state(cx, Arc::new(state.clone()));
    let list = rows(&pane, cx);
    let branch=list.rows.iter().position(|row|matches!(row,BranchSidebarRow::Branch{section:BranchSection::Local,name,..} if name.ends_with("000000"))).unwrap();
    let selector: &'static str = format!("branch_row_81_{branch}").leak();
    let theme = cx.update(|_, app| AppTheme::current(app));
    let highlighted = |cx: &mut gpui::VisualTestContext| {
        crate::test_support::painted_control_quads(cx, selector)
            .iter()
            .any(|(fill, _)| *fill == selected_branch_row_bg(theme).into())
    };
    let selected = |cx: &mut gpui::VisualTestContext| {
        cx.update(|_, app| pane.read(app).selected_worktree_path() == Some(path.as_path()))
    };
    let push = |cx: &mut gpui::VisualTestContext, state: &AppState| {
        cx.update(|_, app| {
            view.update(app, |view, cx| {
                test_support::push_test_state(view, Arc::new(state.clone()), cx)
            })
        });
        test_support::redraw(cx);
    };
    focus_sidebar(cx, &pane);
    press(cx, "home down enter");
    assert!(selected(cx));
    assert!(
        highlighted(cx),
        "Enter should highlight the live branch, even when the listing names main"
    );
    let mut branches = (**state.repos[1].branches.ready().unwrap()).clone();
    branches[0].target = CommitId("b".into());
    state.repos[1].branches = Loadable::Ready(Arc::new(branches));
    state.repos[1].branches_rev += 1;
    push(cx, &state);
    assert!(!selected(cx));
    state.repos[1].head_branch = Loadable::Ready("HEAD".into());
    state.repos[1].head_branch_rev += 1;
    state.repos[1].detached_head_commit = Some(CommitId("a".into()));
    push(cx, &state);
    assert!(selected(cx));
    assert!(!highlighted(cx));
    state.repos.pop();
    push(cx, &state);
    assert!(!selected(cx));
    let mut entries = (**state.repos[0].worktrees.ready().unwrap()).clone();
    entries[0].head = Some(CommitId("a".into()));
    state.repos[0].worktrees = Loadable::Ready(Arc::new(entries));
    state.repos[0].worktrees_rev += 1;
    push(cx, &state);
    assert!(selected(cx));
}

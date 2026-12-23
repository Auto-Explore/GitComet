use super::details_tests::{
    bounds, click, details_with_submodule, has_details, open_with_state, revealed, rows, stash_row,
};
use super::*;
use crate::view::panes::main::MainPaneContent;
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
fn a_hidden_or_replaced_worktree_has_no_locator_and_preserves_search(
    cx: &mut gpui::TestAppContext,
) {
    use gitcomet_extension_api::{Extension, ExtensionId, Registrar, Registry, SlotSignal};
    struct Overrides(SlotSignal);
    impl Extension for Overrides {
        fn id(&self) -> ExtensionId {
            ExtensionId::new("com.example.locator").unwrap()
        }
        fn register(&self, registrar: &mut Registrar) {
            use gitcomet_extension_api::{
                BuiltinRowKey, BuiltinSection, HostedAction, SectionOverride, SidebarDecorator,
                SidebarOverrides, SidebarRow, SidebarRowOverride, SidebarSectionRows,
            };
            let signal = self.0.clone();
            registrar.sidebar_decorator(
                "locators",
                SidebarDecorator::new(signal.clone(), move |context, _| {
                    let key = BuiltinRowKey::Worktree(context.repository.workdir().to_owned());
                    let row = || {
                        SidebarRow::new(
                            "replacement",
                            "Replacement",
                            HostedAction::new("Open", |_| {}),
                        )
                    };
                    let changes = SidebarOverrides::new();
                    match signal.revision() {
                        1 => changes.with_row(key, SidebarRowOverride::Hide),
                        2 => changes.with_row(key, SidebarRowOverride::Replace(Box::new(row()))),
                        3 => changes.with_section(BuiltinSection::Worktrees, SectionOverride::Hide),
                        4 => changes.with_section(
                            BuiltinSection::Worktrees,
                            SectionOverride::Replace(Box::new(SidebarSectionRows::new(
                                "other",
                                "Other",
                                vec![row()],
                            ))),
                        ),
                        _ => changes,
                    }
                }),
            );
        }
    }

    let signal = SlotSignal::default();
    cx.update(|app| {
        crate::view::extension_host::install(
            Registry::build(vec![Box::new(Overrides(signal.clone()))]).unwrap(),
            app,
        )
    });
    let (_, view, pane, cx) = open_with_state(cx, keyboard_fixture());
    cx.update(|_, app| crate::view::extension_host::window_opened(&view, app));
    cx.update(|window, app| {
        pane.update(app, |pane, cx| {
            let enabled = |pane: &SidebarPaneView| {
                pane.section_locator_target(CollapsedSidebarSection::Builtin(
                    SidebarSection::Worktrees,
                ))
                .is_some()
            };
            assert!(enabled(pane));
            for rev in 1..=4 {
                pane.set_branch_filter_query_for_test("topic");
                signal.bump();
                assert!(pane.sync_contributed_rows(cx));
                pane.locate_active_worktree(window, cx);
                assert_eq!(pane.branch_filter_query, "topic", "revision {rev}");
                assert!(pane.clicked_worktree.is_none());
                assert!(!enabled(pane));
                pane.set_branch_filter_query_for_test("");
                pane.locate_active_worktree(window, cx);
                assert!(pane.clicked_worktree.is_none(), "revision {rev}");
            }
            signal.bump();
            assert!(pane.sync_contributed_rows(cx));
            assert!(enabled(pane));
        });
    });
}

#[gpui::test]
fn an_extension_replacing_an_annex_row_is_keyboard_accessible(cx: &mut gpui::TestAppContext) {
    use gitcomet_core::large_files::{AnnexRepository, AnnexTrust, LargeFileSupport};
    use gitcomet_extension_api::*;
    struct Replacement(Rc<Cell<usize>>);
    impl Extension for Replacement {
        fn id(&self) -> ExtensionId {
            ExtensionId::new("com.example.annex").unwrap()
        }
        fn register(&self, registrar: &mut Registrar) {
            let count = self.0.clone();
            registrar.sidebar_decorator(
                "replacement",
                SidebarDecorator::new(SlotSignal::default(), move |_, _| {
                    let count = count.clone();
                    let action = HostedAction::new("Inspect", move |_| count.set(count.get() + 1));
                    let row = SidebarRow::new("here", "Here", action);
                    SidebarOverrides::new().with_row(
                        BuiltinRowKey::Annex("here".into()),
                        SidebarRowOverride::Replace(Box::new(row)),
                    )
                }),
            );
        }
    }

    let count = Rc::new(Cell::new(0));
    cx.update(|app| {
        crate::view::extension_host::install(
            Registry::build(vec![Box::new(Replacement(count.clone()))]).unwrap(),
            app,
        )
    });
    let mut state = keyboard_fixture();
    let mut support = LargeFileSupport::default();
    support.annex.has_annex_dir = true;
    support.annex.uuid = Some("here".into());
    support.annex.repositories = vec![AnnexRepository {
        uuid: "here".into(),
        description: "Laptop".into(),
        remote_name: None,
        special_type: None,
        special_name: None,
        trust: AnnexTrust::Semitrusted,
        here: true,
    }];
    Arc::make_mut(&mut state).repos[0].large_file_support = Loadable::Ready(Arc::new(support));
    let (_, view, pane, cx) = open_with_state(cx, state);
    cx.update(|_, app| crate::view::extension_host::window_opened(&view, app));
    focus_sidebar(cx, &pane);
    let list = rows(&pane, cx);
    let ix = list
        .rows
        .iter()
        .position(|row| matches!(row, BranchSidebarRow::AnnexRepositoryItem { .. }))
        .unwrap();
    assert!(bounds(cx, format!("sidebar_replaced_{ix}")).is_some());
    cx.update(|window, app| {
        pane.update(app, |pane, cx| {
            pane.focus_sidebar_row(ix - 1, list.row_keys[ix - 1].clone(), window, cx)
        })
    });
    press(cx, "down enter");
    assert_eq!(count.get(), 1);
    focus_rect(cx, ix);
}

#[gpui::test]
fn locate_active_worktree_reveals_a_filtered_detached_checkout_and_moves_keyboard_focus(
    cx: &mut gpui::TestAppContext,
) {
    let mut state = long_list_tests::fixture(
        80,
        CollapsedSidebarSection::Builtin(SidebarSection::Worktrees),
    );
    let repo = &mut Arc::make_mut(&mut state).repos[0];
    let mut trees = repo.worktrees.ready().unwrap().as_ref().clone();
    let path = trees[74].path.clone();
    let tip = CommitId("detached-tip".into());
    trees[74].head = Some(tip.clone());
    repo.spec.workdir = path.clone();
    repo.head_branch = Loadable::Ready("HEAD".into());
    repo.detached_head_commit = Some(tip.clone());
    repo.history_state.log = Loadable::Ready(Arc::new(gitcomet_core::domain::LogPage {
        commits: vec![gitcomet_core::domain::Commit {
            id: tip.clone(),
            parent_ids: Default::default(),
            summary: "Detached checkout".into(),
            author: "Test".into(),
            time: std::time::SystemTime::UNIX_EPOCH,
        }],
        next_cursor: None,
    }));
    repo.worktrees = Loadable::Ready(Arc::new(trees));
    let (store, view, pane, cx) = open_with_state(cx, state);
    let worktrees = branch_sidebar::SidebarSection::Worktrees.storage_key();
    let local = branch_sidebar::local_section_storage_key();
    cx.update(|_, app| {
        pane.update(app, |pane, _| {
            pane.set_collapsed_keys_for_test(&[worktrees, local]);
            pane.set_branch_filter_query_for_test("does-not-match");
        });
    });
    test_support::redraw(cx);
    let button = cx
        .debug_bounds("sidebar_locate_active_worktree")
        .unwrap()
        .center();
    cx.simulate_mouse_move(button, None, gpui::Modifiers::default());
    test_support::wait_for_native_tooltip(cx);
    assert_eq!(
        test_support::tooltip_text(cx, &view).unwrap().as_ref(),
        format!("Show and select the active worktree: {}", path.display())
    );
    click(cx, button, 1);
    cx.update(|window, app| {
        let pane = pane.read(app);
        assert!(pane.sidebar_focus.is_focused(window));
        assert!(pane.branch_filter_query.is_empty());
        assert!(pane.selected_branch().is_none());
        assert_eq!(pane.clicked_worktree.as_ref().unwrap().path, path);
        let folded = pane.collapsed_items_for_test();
        assert!(!folded.contains(worktrees));
        assert!(folded.contains(local));
    });
    let list = rows(&pane, cx);
    let ix = list
        .rows
        .iter()
        .position(|row| {
            matches!(
                row,
                BranchSidebarRow::WorktreeItem {
                    is_active: true,
                    ..
                }
            )
        })
        .unwrap();
    assert!(bounds(cx, format!("worktree_row_81_{ix}")).is_some());
    assert!(!has_details(&pane, cx, ix));
    store
        .barrier_for_test()
        .recv_timeout(std::time::Duration::from_secs(3))
        .unwrap();
    let snapshot = store.snapshot();
    let log = &snapshot.repos[0].history_state;
    assert_eq!(
        log.selected_commit.as_ref().or(log.reveal_target.as_ref()),
        Some(&tip)
    );
    press(cx, "down");
    focus_rect(cx, ix + 1);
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
        let closed = bounds(cx, format!("sidebar_fold_closed_{ix}"))
            .expect("focused item shows its chevron");
        assert!(bounds(cx, format!("sidebar_item_glyph_{ix}")).is_none());
        press(cx, "space");
        assert!(has_details(&pane, cx, ix), "{row:?} did not open");
        let open = bounds(cx, format!("sidebar_fold_open_{ix}"))
            .expect("expanded item shows a down chevron");
        assert_eq!(open.center().x, closed.center().x);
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
fn space_and_focus_stay_on_one_stash_when_two_reference_the_same_commit(
    cx: &mut gpui::TestAppContext,
) {
    let mut state = keyboard_fixture();
    let repo = &mut Arc::make_mut(&mut state).repos[0];
    let entries = |labels: &[&str]| {
        Loadable::Ready(Arc::new(
            labels
                .iter()
                .enumerate()
                .map(|(index, label)| gitcomet_core::domain::StashEntry {
                    index,
                    id: CommitId("abc123".into()),
                    message: (*label).into(),
                    created_at: None,
                })
                .collect::<Vec<_>>(),
        ))
    };
    repo.stashes = entries(&["first", "second", "second"]);
    let (store, view, pane, cx) = open_with_state(cx, state.clone());
    let first = stash_row(cx, 0);
    click(cx, first.center(), 1);
    press(cx, "space down");
    let list = rows(&pane, cx);
    let second_ix = list
        .rows
        .iter()
        .position(
            |row| matches!(row, BranchSidebarRow::StashItem { stash, .. } if stash.index == 1),
        )
        .unwrap();
    focus_rect(cx, second_ix);
    press(cx, "space");
    assert!(!has_details(&pane, cx, second_ix - 1));
    assert!(has_details(&pane, cx, second_ix));
    assert!(!has_details(&pane, cx, second_ix + 2));
    focus_rect(cx, second_ix);
    let key = &list.row_keys[second_ix];
    for query in ["first", "second", ""] {
        cx.update(|_, app| {
            pane.update(app, |pane, _| pane.set_branch_filter_query_for_test(query))
        });
        let filtered = rows(&pane, cx);
        assert_eq!(
            filtered
                .rows
                .iter()
                .filter(|row| matches!(row, BranchSidebarRow::ItemDetails { .. }))
                .count(),
            usize::from(query != "first")
        );
        if query != "first" {
            let at = filtered
                .row_keys
                .iter()
                .position(|item| item == key)
                .unwrap();
            assert!(has_details(&pane, cx, at));
        }
    }
    for (labels, at) in [
        (&["second", "second"][..], Some(second_ix - 1)),
        (&["second", "second", "second"][..], Some(second_ix)),
        (&["first"][..], None),
    ] {
        let repo = &mut Arc::make_mut(&mut state).repos[0];
        repo.stashes = entries(labels);
        repo.stashes_rev += 1;
        repo.branch_sidebar_rev += 1;
        store.replace_snapshot_for_test(state.clone());
        cx.update(|_, app| {
            view.update(app, |view, cx| {
                test_support::push_test_state(view, state.clone(), cx)
            })
        });
        test_support::redraw(cx);
        cx.update(|_, app| {
            assert_eq!(
                pane.read(app).open_details.is_open(&state.repos[0], key),
                at.is_some()
            )
        });
        let current = rows(&pane, cx);
        assert_eq!(current.row_keys.iter().position(|row| row == key), at);
    }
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
        .position(|r| matches!(r, BranchSidebarRow::StashItem { stash, .. } if stash.index == 1))
        .unwrap();
    press(cx, "down");
    focus_rect(cx, second_ix);
    store
        .barrier_for_test()
        .recv_timeout(std::time::Duration::from_secs(3))
        .unwrap();
    let revision = store.snapshot().repos[0].diff_state.diff_state_rev;
    press(cx, "enter");
    assert!(revealed(&store, &CommitId("c0ffee1".into())));
    store
        .barrier_for_test()
        .recv_timeout(std::time::Duration::from_secs(3))
        .unwrap();
    assert_eq!(
        store.snapshot().repos[0].diff_state.diff_state_rev,
        revision + 1
    );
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
fn opening_a_group_that_also_has_a_pin_keeps_focus_on_its_tree_copy(cx: &mut gpui::TestAppContext) {
    let (_store, _view, pane, cx) = open_with_state(cx, long_list_tests::branch_fixture(400));
    let key = branch_sidebar::local_group_storage_key("shared");
    cx.update(|_, app| {
        pane.update(app, |pane, cx| {
            pane.toggle_sidebar_pin(RepoId(81), "group:local:shared".into(), cx);
            pane.set_collapsed_keys_for_test(&[key.as_str()]);
        })
    });
    cx.simulate_resize(gpui::size(px(1150.0), px(600.0)));
    focus_sidebar(cx, &pane);
    let list = rows(&pane, cx);
    let tree = list.structure.headers[key.as_str()];
    assert_eq!(list.pins.len(), 1);
    cx.update(|window, app| {
        pane.update(app, |pane, cx| {
            pane.focus_sidebar_row(tree, list.row_keys[tree].clone(), window, cx)
        })
    });
    press(cx, "right");
    let list = rows(&pane, cx);
    let expanded = list.structure.headers[key.as_str()];
    assert!(expanded > tree + 300);
    let marker = focus_rect(cx, expanded);
    assert!(marker.top() > px(0.) && marker.bottom() <= px(600.));
    press(cx, "left");
    assert_eq!(rows(&pane, cx).structure.headers[key.as_str()], tree);
    let marker = focus_rect(cx, tree);
    assert!(marker.top() > px(0.) && marker.bottom() <= px(600.));
}

#[gpui::test]
fn sidebar_arrows_reveal_neighboring_rows_between_sticky_headers(cx: &mut gpui::TestAppContext) {
    let (_store, _view, pane, cx) = open_with_state(cx, long_list_tests::branch_fixture(400));
    cx.simulate_resize(gpui::size(px(1150.0), px(600.0)));
    focus_sidebar(cx, &pane);
    let list = rows(&pane, cx);
    let last = list
        .rows
        .iter()
        .rposition(|r| matches!(r, BranchSidebarRow::Branch { .. }))
        .unwrap();
    // Leave room to scroll in both directions before the end of the list.
    press(cx, "end up up up");
    press(cx, "up ".repeat(30).trim_end());
    let mut ix = last - 30;
    let mut rect = focus_rect(cx, ix);
    for (key, step) in [("up", -1), ("down", 1)] {
        let start = ix;
        loop {
            press(cx, key);
            ix = ix.checked_add_signed(step).unwrap();
            let next = focus_rect(cx, ix);
            let travel = (next.top() - rect.top()) * step as f32;
            rect = next;
            if travel < rect.size.height * 0.5 {
                assert!(travel <= -rect.size.height, "{key} scrolled only one row");
                break;
            }
            assert!(ix.abs_diff(start) < 30, "expected to cross a sticky edge");
        }
        press(cx, key);
        ix = ix.checked_add_signed(step).unwrap();
        let next = focus_rect(cx, ix);
        assert_eq!((next.top() - rect.top()) * step as f32, rect.size.height);
        rect = next;
    }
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
        let revision = store.snapshot().repos[0].diff_state.diff_state_rev;
        press(cx, "enter");
        store
            .barrier_for_test()
            .recv_timeout(std::time::Duration::from_secs(3))
            .unwrap();
        let state = store.snapshot();
        assert_eq!(
            state.repos[0].diff_state.diff_state_rev,
            revision + 1,
            "{row:?} should close the diff once"
        );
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
                .open_keys(pane.active_repo().unwrap())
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
    let open_rows = list.rows.len();
    let matches = list.match_count;
    let is_folded = |cx: &mut gpui::VisualTestContext, ix: usize| {
        let list = rows(&pane, cx);
        crate::view::sidebar_sticky::header_fold(&list.rows[ix])
            .unwrap()
            .1
    };
    press(cx, "space");
    focus_rect(cx, folder);
    assert!(is_folded(cx, folder));
    assert!(rows(&pane, cx).rows.len() < open_rows);
    press(cx, "right");
    assert!(!is_folded(cx, folder));
    assert_eq!(rows(&pane, cx).rows.len(), open_rows);
    press(cx, "left");
    focus_rect(cx, folder);
    assert!(is_folded(cx, folder));
    press(cx, "up space");
    focus_rect(cx, folder - 1);
    assert!(is_folded(cx, folder - 1));
    assert_eq!(rows(&pane, cx).match_count, matches);
    let header = focus_rect(cx, folder - 1);
    click(cx, header.center(), 1);
    assert!(!is_folded(cx, folder - 1));
    assert!(is_folded(cx, folder));
    cx.update(|_, app| {
        pane.update(app, |pane, cx| {
            pane.branch_filter_query = "topic-".into();
            cx.notify();
        })
    });
    test_support::redraw(cx);
    assert!(!is_folded(cx, folder));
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

fn install_review(cx: &mut gpui::TestAppContext) {
    let registry = gitcomet_extension_api::Registry::build(vec![Box::new(
        gitcomet_extension_example::review::ReviewExtension,
    )])
    .unwrap();
    cx.update(|app| crate::view::extension_host::install(registry, app));
}

#[gpui::test]
fn enter_brings_the_log_back_from_a_contributed_main_view(cx: &mut gpui::TestAppContext) {
    use crate::view::repository_views::{MainSlot, RoutedArea};
    install_review(cx);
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
        assert_eq!(main.active_content(app), MainPaneContent::History);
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
    enter_worktree_with_preview(cx, false, false);
}

#[gpui::test]
fn enter_on_the_current_worktrees_changes_closes_the_file_preview_once(
    cx: &mut gpui::TestAppContext,
) {
    enter_worktree_with_preview(cx, true, false);
}

#[gpui::test]
fn locating_an_already_selected_worktree_closes_a_file_preview_and_keeps_sidebar_focus(
    cx: &mut gpui::TestAppContext,
) {
    enter_worktree_with_preview(cx, false, true);
}

#[gpui::test]
fn locating_a_dirty_worktree_closes_a_file_preview_once(cx: &mut gpui::TestAppContext) {
    enter_worktree_with_preview(cx, true, true);
}

fn enter_worktree_with_preview(cx: &mut gpui::TestAppContext, dirty: bool, locate: bool) {
    use gitcomet_core::domain::{FileStatus, FileStatusKind};
    let mut state = keyboard_fixture();
    let repo = &mut Arc::make_mut(&mut state).repos[0];
    if dirty {
        repo.worktree_status = Loadable::Ready(Arc::new(vec![FileStatus {
            path: "file.txt".into(),
            kind: FileStatusKind::Modified,
            conflict: None,
            submodule: None,
        }]));
        repo.worktree_status_rev += 1;
    }
    if locate {
        repo.head_branch = Loadable::Ready("shared/topic-000000".into());
        repo.history_state.selected_commit = Some(CommitId("a".into()));
    }
    assert_eq!(repo.shows_uncommitted_changes_row(), dirty);
    let revision = repo.diff_state.diff_state_rev;
    repo.diff_state.diff_target = Some(gitcomet_core::domain::DiffTarget::working_tree(
        "file.txt".into(),
        gitcomet_core::domain::DiffArea::Unstaged,
    ));
    repo.diff_state.content_preview = true;
    let (store, view, pane, cx) = open_with_state(cx, state);
    let renderer = test_support::diff_renderer(cx, &view);
    cx.update(|_, app| {
        renderer.update(app, |pane, cx| {
            pane.show_line_changes(cx);
            assert!(pane.diff_engine_override().is_some());
        });
        assert_eq!(
            view.read(app).main_pane.read(app).active_content(app),
            MainPaneContent::Diff
        );
    });
    focus_sidebar(cx, &pane);
    if locate {
        let button = cx
            .debug_bounds("sidebar_locate_active_worktree")
            .unwrap()
            .center();
        click(cx, button, 1);
    } else {
        press(cx, "home down enter");
    }
    store
        .barrier_for_test()
        .recv_timeout(std::time::Duration::from_secs(3))
        .unwrap();
    assert_eq!(
        store.snapshot().repos[0].diff_state.diff_state_rev,
        revision + 1
    );
    test_support::redraw_from_store(&view, cx);
    cx.update(|window, app| {
        let main = view.read(app).main_pane.read(app);
        assert_eq!(main.active_content(app), MainPaneContent::History);
        assert_eq!(renderer.read(app).diff_engine_override(), None);
        if locate {
            assert!(pane.read(app).sidebar_focus.is_focused(window));
            return;
        }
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
            .any(|(fill, _)| *fill == selected_row_bg(theme).into())
    };
    let selected = |cx: &mut gpui::VisualTestContext| {
        cx.update(|_, app| {
            pane.read(app).selected_worktree_and_tip().0.as_deref() == Some(path.as_path())
        })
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

fn sync_submodule_open(
    store: &AppStore,
    view: &Entity<GitCometView>,
    cx: &mut gpui::VisualTestContext,
) {
    store
        .barrier_for_test()
        .recv_timeout(std::time::Duration::from_secs(3))
        .unwrap();
    test_support::redraw_from_store(view, cx);
}

fn focus_submodule(cx: &mut gpui::VisualTestContext, pane: &Entity<SidebarPaneView>) {
    let list = rows(pane, cx);
    let ix = list
        .rows
        .iter()
        .position(|row| matches!(row, BranchSidebarRow::SubmoduleItem { .. }))
        .unwrap();
    let label = bounds(cx, format!("submodule_label_{ix}")).unwrap();
    click(cx, label.center(), 1);
    assert!(has_details(pane, cx, ix));
}

fn with_submodule_tab(open: Loadable<()>) -> AppState {
    let mut state = (*keyboard_fixture()).clone();
    let mut child = state.repos[0].clone();
    child.id = RepoId(82);
    child.spec.workdir = child.spec.workdir.join("vendor/lib");
    child.open = open;
    state.repos.push(child);
    state
}

#[gpui::test]
fn a_pending_submodule_diff_cannot_switch_back_after_the_user_leaves(
    cx: &mut gpui::TestAppContext,
) {
    use gitcomet_core::domain::{DiffArea, DiffTarget};
    let state = with_submodule_tab(Loadable::Loading);
    let path = state.repos[1].spec.workdir.clone();
    let (store, view, _, cx) = open_with_state(cx, Arc::new(state));
    let renderer = test_support::diff_renderer(cx, &view);
    cx.update(|_, app| {
        renderer.update(app, |pane, cx| {
            pane.open_submodule_inner_diff(
                path,
                DiffTarget::working_tree("a.rs".into(), DiffArea::Unstaged),
                cx,
            );
        });
    });
    cx.run_until_parked();
    sync_submodule_open(&store, &view, cx);
    assert_eq!(store.snapshot().active_repo, Some(RepoId(82)));
    store.dispatch(Msg::SetActiveRepo {
        repo_id: RepoId(81),
    });
    sync_submodule_open(&store, &view, cx);
    sync_submodule_open(&store, &view, cx);
    assert_eq!(store.snapshot().active_repo, Some(RepoId(81)));
    cx.update(|_, app| assert!(view.read(app).after_opening.submodule.is_none()));
}

#[gpui::test]
fn a_submodule_diff_opens_once_in_the_child_and_keeps_its_relative_path(
    cx: &mut gpui::TestAppContext,
) {
    use gitcomet_core::domain::{DiffArea, DiffTarget};
    let state = with_submodule_tab(Loadable::Ready(()));
    let path = state.repos[1].spec.workdir.clone();
    let (store, view, _, cx) = open_with_state(cx, Arc::new(state));
    let target = DiffTarget::working_tree(path.join("src/a.rs"), DiffArea::Unstaged);
    let renderer = test_support::diff_renderer(cx, &view);
    cx.update(|_, app| {
        renderer.update(app, |pane, cx| {
            pane.open_submodule_inner_diff(path, target, cx)
        });
    });
    cx.run_until_parked();
    sync_submodule_open(&store, &view, cx);
    sync_submodule_open(&store, &view, cx);
    let after = store.snapshot();
    assert_eq!(after.active_repo, Some(RepoId(82)));
    assert!(after.repos[0].diff_state.diff_target.is_none());
    assert_eq!(
        after.repos[1].diff_state.diff_target,
        Some(DiffTarget::working_tree(
            "src/a.rs".into(),
            DiffArea::Unstaged
        ))
    );
    cx.update(|_, app| assert!(view.read(app).after_opening.submodule.is_none()));
}

#[gpui::test]
fn enter_on_a_loaded_submodule_selects_its_own_checked_out_commit(cx: &mut gpui::TestAppContext) {
    use gitcomet_core::domain::{Commit, LogPage};
    let mut state = with_submodule_tab(Loadable::Ready(()));
    let child = &mut state.repos[1];
    child.history_state.log = Loadable::Ready(Arc::new(LogPage {
        commits: ["1111111aaaa", "2222222bbbb"]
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
    child.history_state.selected_commit = Some(CommitId("1111111aaaa".into()));
    let revision = child.diff_state.diff_state_rev;
    let (store, view, pane, cx) = open_with_state(cx, Arc::new(state));
    focus_submodule(cx, &pane);
    press(cx, "enter");
    sync_submodule_open(&store, &view, cx);
    sync_submodule_open(&store, &view, cx);
    let snapshot = store.snapshot();
    assert_eq!(snapshot.active_repo, Some(RepoId(82)));
    assert!(snapshot.repos[0].history_state.selected_commit.is_none());
    assert_eq!(snapshot.repos[1].diff_state.diff_state_rev, revision + 1);
    let history = &snapshot.repos[1].history_state;
    assert_eq!(
        history.selected_commit,
        Some(CommitId("2222222bbbb".into()))
    );
    cx.update(|window, app| {
        let main = view.read(app).main_pane.read(app);
        assert_eq!(main.active_content(app), MainPaneContent::History);
        assert!(
            main.history_view
                .read(app)
                .history_panel_focus_handle
                .is_focused(window)
        );
    });
}

#[gpui::test]
fn enter_leaves_an_unloaded_submodule_and_the_sidebar_focus_alone(cx: &mut gpui::TestAppContext) {
    let mut state = keyboard_fixture();
    let repo = &mut Arc::make_mut(&mut state).repos[0];
    let mut entries = (**repo.submodules.ready().unwrap()).clone();
    entries[0].status = gitcomet_core::domain::SubmoduleStatus::NotInitialized;
    entries[0].checked_out_head = None;
    repo.submodules = Loadable::Ready(Arc::new(entries));
    let (store, view, pane, cx) = open_with_state(cx, state);
    focus_submodule(cx, &pane);
    let before = store.snapshot();
    press(cx, "enter");
    store
        .barrier_for_test()
        .recv_timeout(std::time::Duration::from_secs(3))
        .unwrap();
    let after = store.snapshot();
    assert_eq!(before.active_repo, after.active_repo);
    assert_eq!(after.repos.len(), 1);
    assert_eq!(before.repos[0].ops_rev, after.repos[0].ops_rev);
    assert!(after.repos[0].history_state.reveal_target.is_none());
    cx.update(|window, app| {
        assert!(pane.read(app).sidebar_focus.is_focused(window));
        assert!(view.read(app).pending_repo_open_reservations.is_empty());
    });
}

#[gpui::test]
fn a_delayed_submodule_open_respects_new_focus_and_a_change_of_tab(cx: &mut gpui::TestAppContext) {
    use crate::view::repository_views::{MainSlot, RoutedArea};
    install_review(cx);
    enum WhileLoading {
        SwitchTab,
        Search,
        ContributedView,
    }
    use WhileLoading::*;
    for action in [SwitchTab, Search, ContributedView] {
        let cancel = matches!(action, SwitchTab);
        let state = with_submodule_tab(Loadable::Loading);
        let (store, view, pane, cx) = open_with_state(cx, Arc::new(state));
        let barrier = |cx: &mut gpui::VisualTestContext| sync_submodule_open(&store, &view, cx);
        focus_submodule(cx, &pane);
        press(cx, "enter");
        barrier(cx);
        assert_eq!(store.snapshot().active_repo, Some(RepoId(82)));
        cx.update(|_, app| assert!(view.read(app).after_opening.submodule.is_some()));
        let mut next = (*store.snapshot()).clone();
        if cancel {
            next.active_repo = Some(RepoId(81));
            store.replace_snapshot_for_test(Arc::new(next.clone()));
            barrier(cx);
        }
        let other_focus = cx.update(|window, app| {
            if !cancel {
                view.update(app, |view, cx| {
                    view.select_routed_view(RoutedArea::Main, Some(0), window, cx)
                });
                assert_eq!(view.read(app).main_slot(), MainSlot::View(0));
            }
            if matches!(action, Search) {
                pane.update(app, |pane, cx| assert!(pane.open_search(window, cx)));
            }
            window.focused(app).unwrap()
        });
        test_support::redraw(cx);
        next.repos[1].open = Loadable::Ready(());
        next.active_repo = Some(RepoId(82));
        store.replace_snapshot_for_test(Arc::new(next));
        barrier(cx);
        barrier(cx);
        cx.update(|window, app| {
            assert!(view.read(app).after_opening.submodule.is_none());
            assert_eq!(view.read(app).main_slot(), MainSlot::History);
            match action {
                Search => assert!(other_focus.is_focused(window)),
                ContributedView => {
                    let main = view.read(app).main_pane.read(app);
                    assert!(
                        main.history_view
                            .read(app)
                            .history_panel_focus_handle
                            .is_focused(window)
                    );
                }
                SwitchTab => {}
            }
        });
        assert_eq!(
            store.snapshot().repos[1].history_state.reveal_target,
            (!cancel).then(|| CommitId("2222222bbbb".into()))
        );
    }
}

#[gpui::test]
fn a_selection_after_submodule_enter_wins_while_the_tab_is_loading(cx: &mut gpui::TestAppContext) {
    let state = with_submodule_tab(Loadable::Loading);
    let (store, view, pane, cx) = open_with_state(cx, Arc::new(state));
    focus_submodule(cx, &pane);
    press(cx, "enter");
    sync_submodule_open(&store, &view, cx);
    let chosen = CommitId("user-choice".into());
    store.dispatch(Msg::SelectCommit {
        request_id: None,
        repo_id: RepoId(82),
        commit_id: chosen.clone(),
    });
    store
        .barrier_for_test()
        .recv_timeout(std::time::Duration::from_secs(3))
        .unwrap();
    let mut next = (*store.snapshot()).clone();
    next.repos[1].open = Loadable::Ready(());
    store.replace_snapshot_for_test(Arc::new(next));
    sync_submodule_open(&store, &view, cx);
    sync_submodule_open(&store, &view, cx);
    let snapshot = store.snapshot();
    let child = &snapshot.repos[1].history_state;
    assert!(child.reveal_target.is_none());
    assert_eq!(child.selected_commit.as_ref(), Some(&chosen));
}

#[gpui::test]
fn a_submodule_without_commits_opens_its_log_without_revealing_the_null_id(
    cx: &mut gpui::TestAppContext,
) {
    let mut state = with_submodule_tab(Loadable::Ready(()));
    let mut entries = (**state.repos[0].submodules.ready().unwrap()).clone();
    entries[0].checked_out_head = Some(CommitId("0".repeat(40).into()));
    state.repos[0].submodules = Loadable::Ready(Arc::new(entries));
    let (store, view, pane, cx) = open_with_state(cx, Arc::new(state));
    focus_submodule(cx, &pane);
    press(cx, "enter");
    sync_submodule_open(&store, &view, cx);
    sync_submodule_open(&store, &view, cx);
    let snapshot = store.snapshot();
    assert_eq!(snapshot.active_repo, Some(RepoId(82)));
    assert!(snapshot.repos[1].history_state.reveal_target.is_none());
    cx.update(|window, app| {
        let main = view.read(app).main_pane.read(app);
        assert!(
            main.history_view
                .read(app)
                .history_panel_focus_handle
                .is_focused(window)
        );
    });
}

#[gpui::test]
fn a_new_submodule_tab_reserves_the_child_and_drops_the_jump_if_open_fails(
    cx: &mut gpui::TestAppContext,
) {
    let state = keyboard_fixture();
    let path = state.repos[0].spec.workdir.join("vendor/lib");
    let (store, view, pane, cx) = open_with_state(cx, state);
    focus_submodule(cx, &pane);
    press(cx, "enter");
    cx.update(|_, app| {
        assert!(
            view.read(app)
                .pending_repo_open_reservations
                .contains_key(&path)
        );
        assert!(view.read(app).after_opening.submodule.is_some());
    });
    store
        .barrier_for_test()
        .recv_timeout(std::time::Duration::from_secs(3))
        .unwrap();
    let mut state = (*store.snapshot()).clone();
    state.repos.truncate(1);
    state.active_repo = Some(RepoId(81));
    state.repo_open_failure_revision += 1;
    Arc::make_mut(&mut state.repo_open_failures)
        .insert(path.clone(), state.repo_open_failure_revision);
    store.replace_snapshot_for_test(Arc::new(state));
    sync_submodule_open(&store, &view, cx);
    cx.update(|_, app| {
        assert!(view.read(app).after_opening.submodule.is_none());
        assert!(
            !view
                .read(app)
                .pending_repo_open_reservations
                .contains_key(&path)
        );
    });
}

#[gpui::test]
fn submodule_enter_observes_the_repository_entry_gate(cx: &mut gpui::TestAppContext) {
    use gitcomet_extension_example::review;
    install_review(cx);
    let parent = tempfile::tempdir().unwrap();
    let child = parent.path().join("vendor/lib");
    std::fs::create_dir_all(&child).unwrap();
    std::fs::write(child.join(review::DENY_MARKER), "").unwrap();
    let mut state = keyboard_fixture();
    Arc::make_mut(&mut state).repos[0].spec.workdir = parent.path().to_owned();
    let (_store, view, pane, cx) = open_with_state(cx, state);
    focus_submodule(cx, &pane);
    press(cx, "enter");
    cx.update(|_, app| {
        let view = view.read(app);
        assert!(view.after_opening.submodule.is_none());
        assert!(view.pending_repo_open_reservations.is_empty());
        assert!(
            view.toast_host
                .read(app)
                .toasts_for_tests(app)
                .iter()
                .any(|(_, text)| text.contains(review::DENY_MARKER))
        );
    });
}

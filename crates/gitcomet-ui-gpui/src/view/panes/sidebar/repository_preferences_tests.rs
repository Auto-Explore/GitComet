use super::*;
use crate::view::rows::{CommitFileSort, FileListId};
use crate::view::test_support::{self, TestBackend};
use gitcomet_state::model::{
    RepositoryFileSort, RepositoryKey, RepositoryListKind, RepositoryPreferencesSnapshot,
    SharedRepositoryPreferences,
};

fn wait_for_preferences(store: &AppStore, ready: impl Fn(&SharedRepositoryPreferences) -> bool) {
    let deadline = std::time::Instant::now() + std::time::Duration::from_secs(10);
    loop {
        let state = store.snapshot();
        if state.repos[0]
            .shared_preferences
            .as_ref()
            .is_some_and(|snapshot| ready(&snapshot.preferences))
        {
            return;
        }
        assert!(
            std::time::Instant::now() < deadline,
            "preferences did not update"
        );
        std::thread::sleep(std::time::Duration::from_millis(10));
    }
}

/// Waits for the data request the sidebar last sent the store to satisfy `ready`.
pub(super) fn wait_for_sidebar_request(
    store: &AppStore,
    ready: &dyn Fn(SidebarDataRequest) -> bool,
) -> SidebarDataRequest {
    let deadline = std::time::Instant::now() + std::time::Duration::from_secs(10);
    loop {
        let request = store.snapshot().repos[0].sidebar_data_request;
        if ready(request) {
            return request;
        }
        assert!(
            std::time::Instant::now() < deadline,
            "the sidebar's data request did not arrive: {request:?}"
        );
        std::thread::sleep(std::time::Duration::from_millis(10));
    }
}

#[gpui::test]
fn repository_lists_use_configured_defaults_until_an_explicit_sort_is_saved(
    cx: &mut gpui::TestAppContext,
) {
    use gitcomet_state::model::RepositoryPreferenceUpdate;

    let (store, events) = AppStore::new_test(Arc::new(TestBackend));
    let state = long_list_tests::branch_fixture(1);
    let repo_id = state.repos[0].id;
    store.replace_snapshot_for_test(state);
    store.dispatch(Msg::UpdateRepositoryPreference {
        repo_id,
        update: RepositoryPreferenceUpdate::Pin {
            key: "local:initialized".into(),
            pinned: true,
        },
    });
    wait_for_preferences(&store, |prefs| {
        prefs.pinned_items.contains("local:initialized")
    });
    let (view, cx) =
        cx.add_window_view(|window, cx| GitCometView::new(store.clone(), events, None, window, cx));
    let lists = [
        FileListId::CommitFiles,
        FileListId::RangeFiles,
        FileListId::WorktreeFiles,
        FileListId::Status(StatusSection::CombinedUnstaged),
        FileListId::Status(StatusSection::Untracked),
        FileListId::Status(StatusSection::Unstaged),
        FileListId::Status(StatusSection::Staged),
    ];
    cx.update(|_, app| {
        view.update(app, |view, cx| {
            test_support::sync_store_snapshot(view, cx);
            view.set_file_list_sort(CommitFileSort::FileTypeDescending, cx);
        });
    });
    test_support::redraw(cx);
    cx.update(|_, app| {
        let pane = view.read(app).details_pane.read(app);
        for list in lists {
            assert_eq!(
                pane.file_list_sort_for(list),
                CommitFileSort::FileTypeDescending,
                "{list:?}"
            );
        }
    });
    assert!(
        store.snapshot().repos[0]
            .shared_preferences
            .as_ref()
            .unwrap()
            .preferences
            .file_sorts
            .is_empty()
    );

    // Saving the first override must use the shared writer even though this
    // repository had no sort entry before the choice.
    cx.update(|_, app| {
        let pane = view.read(app).details_pane.clone();
        pane.update(app, |pane, cx| {
            pane.set_commit_file_sort(CommitFileSort::PathAscending, cx)
        });
    });
    wait_for_preferences(&store, |prefs| {
        prefs.file_sorts.get(&RepositoryListKind::CommitFiles)
            == Some(&RepositoryFileSort::PathAscending)
    });
    for default in [CommitFileSort::PathDescending, CommitFileSort::Edits] {
        cx.update(|_, app| {
            view.update(app, |view, cx| {
                test_support::sync_store_snapshot(view, cx);
                view.set_file_list_sort(default, cx);
            });
        });
        test_support::redraw(cx);
        cx.update(|_, app| {
            let pane = view.read(app).details_pane.read(app);
            for list in lists {
                let expected = if list == FileListId::CommitFiles {
                    CommitFileSort::PathAscending
                } else {
                    default
                };
                assert_eq!(
                    pane.file_list_sort_for(list),
                    expected,
                    "{list:?} with {default:?}"
                );
            }
        });
    }
}

#[gpui::test]
fn remote_locator_broadcasts_expansions_and_keeps_them_after_later_updates(
    cx: &mut gpui::TestAppContext,
) {
    use gitcomet_state::model::RepositoryPreferenceUpdate;

    let (store, events) = AppStore::new_test(Arc::new(TestBackend));
    let mut state = long_list_tests::branch_fixture(2);
    let repo = &mut Arc::make_mut(&mut state).repos[0];
    let repo_id = repo.id;
    let second_id = RepoId(repo_id.0 + 1);
    repo.common_dir = Some(PathBuf::from("/tmp/shared-repo/.git").into());
    repo.head_branch = Loadable::Ready("shared/topic-000001".into());
    if let Loadable::Ready(branches) = &mut repo.branches {
        Arc::make_mut(branches)[1].upstream = Some(gitcomet_core::domain::Upstream {
            remote: "origin".into(),
            branch: "shared/topic-000001".into(),
        });
    }
    let mut second = repo.clone();
    second.id = second_id;
    second.spec.workdir = "/tmp/shared-repo-linked".into();
    Arc::make_mut(&mut state).repos.push(second);
    store.replace_snapshot_for_test(state);
    let header = branch_sidebar::remote_header_storage_key("origin");
    let group = branch_sidebar::remote_group_storage_key("origin", "shared");
    let nested = branch_sidebar::remote_group_storage_key("origin", "shared/topic-000001");
    let unrelated = branch_sidebar::remote_group_storage_key("origin", "other");
    store.dispatch(Msg::UpdateRepositoryPreference {
        repo_id,
        update: RepositoryPreferenceUpdate::CollapseItems {
            added: BTreeSet::from([
                header.clone(),
                group.clone(),
                nested.clone(),
                unrelated.clone(),
            ]),
            removed: BTreeSet::new(),
        },
    });
    wait_for_preferences(&store, |prefs| prefs.collapsed_items.len() == 4);
    let (view, cx) =
        cx.add_window_view(|window, cx| GitCometView::new(store.clone(), events, None, window, cx));
    cx.update(|_, app| {
        view.update(app, |view, cx| {
            test_support::sync_store_snapshot(view, cx);
            view.set_sidebar_collapsed(true, cx);
            view.open_sidebar_collapsed_popover(
                CollapsedSidebarSection::Builtin(SidebarSection::Remote),
                cx,
            );
        });
    });
    test_support::redraw(cx);
    let locator = cx.debug_bounds("collapsed_popover_locator").unwrap();
    cx.simulate_click(locator.center(), gpui::Modifiers::default());
    let expected = BTreeSet::from([unrelated.clone()]);
    wait_for_preferences(&store, |prefs| prefs.collapsed_items == expected);
    let snapshot = store.snapshot();
    for repo in &snapshot.repos {
        assert_eq!(
            repo.shared_preferences
                .as_ref()
                .unwrap()
                .preferences
                .collapsed_items,
            expected
        );
    }

    store.dispatch(Msg::UpdateRepositoryPreference {
        repo_id: second_id,
        update: RepositoryPreferenceUpdate::Pin {
            key: "local:after-locate".into(),
            pinned: true,
        },
    });
    wait_for_preferences(&store, |prefs| {
        prefs.pinned_items.contains("local:after-locate")
    });
    test_support::redraw_from_store(&view, cx);
    cx.update(|_, app| {
        let root = view.read(app);
        let pane = root.sidebar_pane.read(app);
        assert_eq!(
            pane.collapsed_popover_section,
            Some(CollapsedSidebarSection::Builtin(SidebarSection::Remote))
        );
        for repo in &pane.state.repos {
            let collapsed =
                &pane.sidebar_collapsed_items_by_repo[branch_sidebar::layout_path(repo)];
            assert!(collapsed.contains(&unrelated));
            for key in [&header, &group, &nested] {
                assert!(!collapsed.contains(key));
            }
        }
    });
    let group_ix = cx.update(|_, app| {
        let sidebar = view.read(app).sidebar_pane.clone();
        sidebar.update(app, |pane, _| {
            pane.branch_sidebar_presentation_cached()
                .unwrap()
                .structure
                .headers[group.as_str()]
        })
    });
    let selector = format!("branch_group_{group_ix}").leak();
    assert!(test_support::right_click_menu(cx, &view, selector).is_some());
    assert!(cx.debug_bounds("context_menu_collapse").is_some());
}

#[gpui::test]
fn final_sort_selection_survives_an_unchanged_pane_snapshot(cx: &mut gpui::TestAppContext) {
    use gitcomet_state::model::RepositoryPreferenceUpdate;

    let (store, events) = AppStore::new_test(Arc::new(TestBackend));
    let state = long_list_tests::branch_fixture(1);
    let repo_id = state.repos[0].id;
    store.replace_snapshot_for_test(state);
    store.dispatch(Msg::UpdateRepositoryPreference {
        repo_id,
        update: RepositoryPreferenceUpdate::FileSort {
            list: RepositoryListKind::CommitFiles,
            sort: RepositoryFileSort::PathAscending,
        },
    });
    wait_for_preferences(&store, |prefs| {
        prefs.file_sorts.get(&RepositoryListKind::CommitFiles)
            == Some(&RepositoryFileSort::PathAscending)
    });
    let (view, cx) =
        cx.add_window_view(|window, cx| GitCometView::new(store.clone(), events, None, window, cx));
    test_support::redraw_from_store(&view, cx);

    let lists = [
        FileListId::CommitFiles,
        FileListId::RangeFiles,
        FileListId::WorktreeFiles,
        FileListId::Status(StatusSection::CombinedUnstaged),
        FileListId::Status(StatusSection::Untracked),
        FileListId::Status(StatusSection::Unstaged),
        FileListId::Status(StatusSection::Staged),
    ];
    cx.update(|_, app| {
        let details = view.read(app).details_pane.clone();
        details.update(app, |pane, cx| {
            for list in lists {
                assert_eq!(pane.file_list_sort_for(list), CommitFileSort::PathAscending);
                // Both choices happen in one UI update, before a preference
                // broadcast can replace this pane's ascending snapshot.
                for sort in [
                    CommitFileSort::PathDescending,
                    CommitFileSort::PathAscending,
                ] {
                    match list {
                        FileListId::CommitFiles => pane.set_commit_file_sort(sort, cx),
                        FileListId::Status(section) => pane.set_status_file_sort(section, sort, cx),
                        _ => pane.set_file_list_sort(list, sort, cx),
                    }
                }
                assert_eq!(pane.file_list_sort_for(list), CommitFileSort::PathAscending);
            }
        });
    });
    // This marker follows all sort effects on the shared persistence queue.
    // Wait for it so an already-ascending snapshot cannot pass the assertion.
    store.dispatch(Msg::UpdateRepositoryPreference {
        repo_id,
        update: RepositoryPreferenceUpdate::Pin {
            key: "local:sorts-complete".into(),
            pinned: true,
        },
    });
    wait_for_preferences(&store, |prefs| {
        prefs.pinned_items.contains("local:sorts-complete")
    });
    let snapshot = store.snapshot();
    let preferences = &snapshot.repos[0]
        .shared_preferences
        .as_ref()
        .unwrap()
        .preferences;
    for list in lists {
        assert_eq!(
            preferences.file_sorts.get(&list.preference_key()),
            Some(&RepositoryFileSort::PathAscending),
            "the final choice for {list:?} was discarded"
        );
    }
}

#[gpui::test]
fn opening_waits_for_shared_folds_before_requesting_lazy_sidebar_sections(
    cx: &mut gpui::TestAppContext,
) {
    let (store, events) = AppStore::new_test(Arc::new(TestBackend));
    let mut state = long_list_tests::branch_fixture(1);
    let repo = &mut Arc::make_mut(&mut state).repos[0];
    repo.open = Loadable::Loading;
    repo.shared_preferences = None;
    repo.sidebar_data_request = Default::default();
    store.replace_snapshot_for_test(state.clone());
    let (view, cx) =
        cx.add_window_view(|window, cx| GitCometView::new(store.clone(), events, None, window, cx));
    cx.update(|_, app| view.update(app, |view, cx| view.set_sidebar_collapsed(false, cx)));
    test_support::drain_store_worker(&view, cx);
    let initial = store.snapshot().repos[0].sidebar_data_request;
    assert!(
        !initial.stashes && !initial.tags && !initial.submodules,
        "{initial:?}"
    );

    let repo = &mut Arc::make_mut(&mut state).repos[0];
    repo.open = Loadable::Ready(());
    let mut prefs = SharedRepositoryPreferences::default();
    prefs
        .collapsed_items
        .insert(branch_sidebar::section_fold_storage_key(
            branch_sidebar::stash_section_storage_key(),
        ));
    repo.shared_preferences = Some(RepositoryPreferencesSnapshot {
        key: RepositoryKey::CommonDir(repo.spec.workdir.join(".git")),
        revision: 1,
        preferences: Arc::new(prefs),
    });
    store.replace_snapshot_for_test(state);
    test_support::redraw_from_store(&view, cx);
    test_support::drain_store_worker(&view, cx);
    let ready = store.snapshot().repos[0].sidebar_data_request;
    assert!(
        !ready.stashes && ready.tags && ready.submodules,
        "{ready:?}"
    );
}

#[gpui::test]
fn shared_snapshots_update_sidebar_menus_and_every_file_list(cx: &mut gpui::TestAppContext) {
    let (store, events) = AppStore::new_test(Arc::new(TestBackend));
    let (view, cx) = GitCometView::open_test_window(cx, store, events);
    let mut state = long_list_tests::branch_fixture(10);
    let first_id = state.repos[0].id;
    let second_id = RepoId(first_id.0 + 1);
    let key = RepositoryKey::CommonDir(PathBuf::from("/tmp/shared-repo/.git"));
    let mut second = state.repos[0].clone();
    second.id = second_id;
    second.spec.workdir = PathBuf::from("/tmp/shared-repo-linked");
    Arc::make_mut(&mut state).repos.push(second);
    for repo in &mut Arc::make_mut(&mut state).repos {
        repo.shared_preferences = Some(RepositoryPreferencesSnapshot {
            key: key.clone(),
            revision: 1,
            preferences: Arc::new(SharedRepositoryPreferences::default()),
        });
    }
    cx.update(|_, app| {
        view.update(app, |view, cx| {
            view.store.replace_snapshot_for_test(state.clone());
            test_support::push_test_state(view, state.clone(), cx);
            view.set_sidebar_collapsed(false, cx);
        })
    });
    test_support::redraw(cx);
    let default_layout = cx.update(|_, app| {
        let details = view.read(app).details_pane.clone();
        details.update(app, |pane, cx| {
            let layout = pane.file_list_layout_for(first_id, FileListId::CommitFiles);
            pane.toggle_file_list_layout(first_id, FileListId::CommitFiles, cx);
            layout
        })
    });
    let pin = branch_sidebar::branch_pin_storage_key(BranchSection::Local, "shared/topic-000001");
    let collapsed = branch_sidebar::remote_header_storage_key("origin");
    let lists = [
        FileListId::CommitFiles,
        FileListId::RangeFiles,
        FileListId::WorktreeFiles,
        FileListId::Status(StatusSection::CombinedUnstaged),
        FileListId::Status(StatusSection::Untracked),
        FileListId::Status(StatusSection::Unstaged),
        FileListId::Status(StatusSection::Staged),
    ];
    let prefs = Arc::new(SharedRepositoryPreferences {
        pinned_items: BTreeSet::from([pin.clone()]),
        collapsed_items: BTreeSet::from([collapsed.clone()]),
        file_sorts: lists
            .iter()
            .map(|list| (list.preference_key(), RepositoryFileSort::PathDescending))
            .collect(),
        ..Default::default()
    });
    for repo in &mut Arc::make_mut(&mut state).repos {
        repo.shared_preferences = Some(RepositoryPreferencesSnapshot {
            key: key.clone(),
            revision: 2,
            preferences: prefs.clone(),
        });
        repo.branch_sidebar_rev += 1;
    }
    for active in [first_id, second_id] {
        Arc::make_mut(&mut state).active_repo = Some(active);
        cx.update(|_, app| {
            view.update(app, |view, cx| {
                view.store.replace_snapshot_for_test(state.clone());
                test_support::push_test_state(view, state.clone(), cx);
            })
        });
        test_support::redraw(cx);
        cx.update(|_, app| {
            let sidebar = view.read(app).sidebar_pane.clone();
            sidebar.update(app, |pane, _| {
                let repo = pane.active_repo().unwrap();
                assert!(pane.sidebar_pinned_branches_by_repo[&repo.spec.workdir].contains(&pin));
                assert!(
                    pane.sidebar_collapsed_items_by_repo[branch_sidebar::layout_path(repo)]
                        .contains(&collapsed)
                );
                let list = pane.branch_sidebar_presentation_cached().unwrap();
                assert!(!list.pins.is_empty());
                let index = list.structure.headers[collapsed.as_str()];
                assert!(matches!(
                    &list.rows[index],
                    BranchSidebarRow::RemoteHeader {
                        collapsed: true,
                        ..
                    }
                ));
            });
            let root = view.read(app);
            assert!(
                root.popover_host
                    .read(app)
                    .is_sidebar_item_pinned(active, &pin)
            );
            for list in lists {
                assert_eq!(
                    root.details_pane.read(app).file_list_sort_for(list),
                    CommitFileSort::PathDescending
                );
            }
            assert_eq!(
                root.details_pane
                    .read(app)
                    .file_list_layout_for(active, FileListId::CommitFiles),
                if active == first_id {
                    default_layout.next()
                } else {
                    default_layout
                }
            );
        });
    }

    // A later shared update must also remove pins from mirrored maps, and a
    // sort for one list must leave all other list choices intact.
    let mut next = (*prefs).clone();
    next.pinned_items.clear();
    next.file_sorts
        .insert(RepositoryListKind::CommitFiles, RepositoryFileSort::Edits);
    for repo in &mut Arc::make_mut(&mut state).repos {
        repo.shared_preferences = Some(RepositoryPreferencesSnapshot {
            key: key.clone(),
            revision: 3,
            preferences: Arc::new(next.clone()),
        });
        repo.branch_sidebar_rev += 1;
    }
    cx.update(|_, app| {
        view.update(app, |view, cx| {
            view.store.replace_snapshot_for_test(state.clone());
            test_support::push_test_state(view, state, cx);
        })
    });
    test_support::redraw(cx);
    cx.update(|_, app| {
        let root = view.read(app);
        assert!(
            !root
                .popover_host
                .read(app)
                .is_sidebar_item_pinned(second_id, &pin)
        );
        assert_eq!(
            root.details_pane
                .read(app)
                .file_list_sort_for(FileListId::CommitFiles),
            CommitFileSort::Edits
        );
        assert_eq!(
            root.details_pane
                .read(app)
                .file_list_sort_for(FileListId::RangeFiles),
            CommitFileSort::PathDescending
        );
        let sidebar = root.sidebar_pane.clone();
        sidebar.update(app, |pane, _| {
            assert!(
                pane.branch_sidebar_presentation_cached()
                    .unwrap()
                    .pins
                    .is_empty()
            )
        });
    });
}

#[gpui::test]
fn what_is_hidden_from_history_is_marked_in_the_sidebar(cx: &mut gpui::TestAppContext) {
    use gitcomet_core::hidden_branches::HiddenBranch;
    use gitcomet_state::model::{HiddenFromHistory, RepositoryPreferenceUpdate};

    let (store, events) = AppStore::new_test(Arc::new(TestBackend));
    let state = long_list_tests::branch_fixture(1);
    let repo_id = state.repos[0].id;
    store.replace_snapshot_for_test(state);
    let (view, cx) =
        cx.add_window_view(|window, cx| GitCometView::new(store.clone(), events, None, window, cx));
    cx.simulate_resize(gpui::size(px(1400.0), px(900.0)));
    let marked = |cx: &mut gpui::VisualTestContext| {
        test_support::redraw_from_store(&view, cx);
        let rows = cx.update(|_, app| {
            view.read(app)
                .sidebar_pane
                .clone()
                .update(app, |pane, _| pane.branch_sidebar_presentation_cached())
                .expect("sidebar rows")
                .rows
        });
        let mut marked = Vec::new();
        for (ix, row) in rows.iter().enumerate() {
            let Some(mark) = cx.debug_bounds(format!("sidebar_hidden_in_history_{ix}").leak())
            else {
                continue;
            };
            let name = match row {
                BranchSidebarRow::RemoteHeader { name, .. }
                | BranchSidebarRow::Branch { name, .. } => name.to_string(),
                BranchSidebarRow::GroupHeader { path, remote, .. } => remote
                    .iter()
                    .map(|remote| format!("{remote}/"))
                    .chain([format!("{path}/")])
                    .collect(),
                row => panic!("no other row can be hidden: {row:?}"),
            };
            marked.push((name, mark.center()));
        }
        marked
    };
    assert!(marked(cx).is_empty());

    let topic = "shared/topic-000000";
    let remote = HiddenFromHistory {
        remotes: ["origin".to_string()].into(),
        ..Default::default()
    };
    for (entries, name) in [
        (remote, "origin".to_string()),
        (
            HiddenBranch::folder(None, "shared").into(),
            "shared/".into(),
        ),
        (
            HiddenBranch::folder(Some("origin"), "shared").into(),
            "origin/shared/".into(),
        ),
        (HiddenBranch::branch(None, topic).into(), topic.into()),
        (
            HiddenBranch::branch(Some("origin"), topic).into(),
            format!("origin/{topic}"),
        ),
    ] {
        let set = |hidden| {
            store.dispatch(Msg::UpdateRepositoryPreference {
                repo_id,
                update: RepositoryPreferenceUpdate::HistoryVisibility {
                    entries: entries.clone(),
                    hidden,
                },
            });
            wait_for_preferences(&store, |prefs| {
                prefs.hidden_from_history.is_empty() != hidden
            });
        };
        set(true);
        let rows = marked(cx);
        assert_eq!(rows.len(), 1, "only the hidden row is marked: {rows:?}");
        assert_eq!(rows[0].0, name);
        cx.simulate_mouse_move(rows[0].1, None, gpui::Modifiers::default());
        test_support::wait_for_native_tooltip(cx);
        let tooltip = test_support::tooltip_text(cx, &view).expect("a tooltip");
        assert!(
            tooltip.contains("Hidden from the history graph (right-click to show it again)"),
            "{name}: {tooltip}"
        );
        cx.simulate_mouse_move(
            gpui::point(px(900.0), px(500.0)),
            None,
            gpui::Modifiers::default(),
        );
        set(false);
        assert!(marked(cx).is_empty());
    }

    // Inside a hidden folder its own menu cannot show it again.
    let set = |entry: HiddenBranch, hidden: bool, count: usize| {
        store.dispatch(Msg::UpdateRepositoryPreference {
            repo_id,
            update: RepositoryPreferenceUpdate::HistoryVisibility {
                entries: entry.into(),
                hidden,
            },
        });
        wait_for_preferences(&store, |prefs| prefs.hidden_from_history.len() == count);
    };
    set(HiddenBranch::branch(None, topic), true, 1);
    set(HiddenBranch::folder(None, "shared"), true, 2);
    let rows = marked(cx);
    let row = rows.iter().find(|(name, _)| name == topic).expect("a mark");
    cx.simulate_mouse_move(row.1, None, gpui::Modifiers::default());
    test_support::wait_for_native_tooltip(cx);
    let tooltip = test_support::tooltip_text(cx, &view).expect("a tooltip");
    assert!(
        tooltip.contains("shared/ is hidden from the history graph."),
        "{tooltip}"
    );
    set(HiddenBranch::folder(None, "shared"), false, 1);
    for (checked_out, marks) in [(topic, 0), ("main", 1)] {
        let mut state = (*store.snapshot()).clone();
        state.repos[0].head_branch = Loadable::Ready(checked_out.into());
        state.repos[0].head_branch_rev += 1;
        state.repos[0].branch_sidebar_rev += 1;
        store.replace_snapshot_for_test(Arc::new(state));
        let rows = marked(cx);
        assert_eq!(rows.len(), marks, "{checked_out} is checked out");
    }
}

#[gpui::test]
fn linked_tabs_share_section_folds_before_the_store_echoes_the_change(
    cx: &mut gpui::TestAppContext,
) {
    let mut state = long_list_tests::branch_fixture(2);
    let first = &mut Arc::make_mut(&mut state).repos[0];
    first.shared_preferences = Some(RepositoryPreferencesSnapshot {
        key: RepositoryKey::CommonDir(first.spec.workdir.join(".git")),
        revision: 1,
        preferences: Arc::default(),
    });
    let first_id = first.id;
    let mut linked = first.clone();
    linked.id = RepoId(first_id.0 + 1);
    linked.spec.workdir = "/tmp/sidebar-linked".into();
    let linked_id = linked.id;
    let (_store, view, pane, cx) = details_tests::open_with_state(cx, state.clone());
    // The linked tab opens with the previous saved layout. Switching back
    // also exercises an already open tab with that same revision.
    Arc::make_mut(&mut state).repos.push(linked);
    let key = branch_sidebar::tags_section_storage_key();
    let fold = branch_sidebar::section_fold_storage_key(key);
    // Simulate tab changes arriving before the preference worker's reply.
    for (next, folded) in [(linked_id, true), (first_id, false)] {
        cx.update(|_, app| {
            pane.update(app, |pane, cx| {
                pane.toggle_active_repo_collapse_key(fold.clone().into(), cx);
            });
            Arc::make_mut(&mut state).active_repo = Some(next);
            view.update(app, |view, cx| {
                test_support::push_test_state(view, state.clone(), cx)
            });
        });
        let list = details_tests::rows(&pane, cx);
        let BranchSidebarRow::TagsHeader { collapsed, .. } = list.rows[list.structure.headers[key]]
        else {
            panic!("expected the Tags header");
        };
        assert_eq!(collapsed, folded);
        cx.update(|_, app| {
            let (id, _, request) = pane.read(app).last_sidebar_request.unwrap();
            assert_eq!(id, next);
            assert_eq!(request.tags, !folded);
        });
    }
}

#[gpui::test]
fn section_folds_are_restored_saved_and_gate_lazy_loads(cx: &mut gpui::TestAppContext) {
    use gitcomet_state::model::RepositoryPreferenceUpdate;

    let (store, events) = AppStore::new_test(Arc::new(TestBackend));
    let mut state = long_list_tests::branch_fixture(3);
    {
        let repo = &mut Arc::make_mut(&mut state).repos[0];
        repo.stashes =
            long_list_tests::fixture(4, CollapsedSidebarSection::Builtin(SidebarSection::Stashes))
                .repos[0]
                .stashes
                .clone();
        repo.tags = Loadable::NotLoaded;
    }
    let repo_id = state.repos[0].id;
    store.replace_snapshot_for_test(state);
    let stash_key = branch_sidebar::stash_section_storage_key();
    let tags_key = branch_sidebar::tags_section_storage_key();
    let stash_fold = branch_sidebar::section_fold_storage_key(stash_key);
    let tags_fold = branch_sidebar::section_fold_storage_key(tags_key);
    // Both sections were folded in an earlier session.
    store.dispatch(Msg::UpdateRepositoryPreference {
        repo_id,
        update: RepositoryPreferenceUpdate::CollapseItems {
            added: BTreeSet::from([stash_fold.clone(), tags_fold.clone()]),
            removed: BTreeSet::new(),
        },
    });
    wait_for_preferences(&store, |prefs| prefs.collapsed_items.len() == 2);
    let (view, cx) =
        cx.add_window_view(|window, cx| GitCometView::new(store.clone(), events, None, window, cx));
    let pane = cx.update(|_, app| view.read(app).sidebar_pane.clone());
    cx.update(|_, app| {
        view.update(app, |view, cx| {
            test_support::sync_store_snapshot(view, cx);
            view.set_sidebar_collapsed(false, cx);
        });
    });
    cx.run_until_parked();
    test_support::redraw(cx);

    // A section's header row, whether it is folded, and the stash rows shown.
    let section = |cx: &mut gpui::VisualTestContext, key: &str| {
        cx.update(|_, app| {
            pane.update(app, |pane, _| {
                let presentation = pane.branch_sidebar_presentation_cached().unwrap();
                let ix = presentation.structure.headers[key];
                let folded = matches!(
                    presentation.rows[ix],
                    BranchSidebarRow::StashHeader {
                        collapsed: true,
                        ..
                    } | BranchSidebarRow::TagsHeader {
                        collapsed: true,
                        ..
                    }
                );
                let stashes = presentation
                    .rows
                    .iter()
                    .filter(|row| matches!(row, BranchSidebarRow::StashItem { .. }))
                    .count();
                (ix, folded, stashes)
            })
        })
    };
    let click = |cx: &mut gpui::VisualTestContext, key: &str| {
        let (ix, ..) = section(cx, key);
        let bounds = cx
            .debug_bounds(format!("sidebar_sticky_header_{ix}").leak())
            .unwrap_or_else(|| panic!("header {key} is painted"));
        cx.simulate_click(bounds.center(), gpui::Modifiers::default());
        cx.run_until_parked();
        test_support::redraw(cx);
    };
    let wait_for_request =
        |ready: &dyn Fn(SidebarDataRequest) -> bool| wait_for_sidebar_request(&store, ready);

    let (stash_ix, folded, stashes) = section(cx, stash_key);
    assert!(folded, "the saved fold is restored");
    assert_eq!(stashes, 0, "a folded section shows no rows");
    let (tags_ix, folded, _) = section(cx, tags_key);
    assert!(folded);
    assert!(
        cx.debug_bounds(format!("sidebar_section_count_{stash_ix}").leak())
            .is_some(),
        "a loaded section shows its count, folded or not"
    );
    assert!(
        cx.debug_bounds(format!("sidebar_section_count_{tags_ix}").leak())
            .is_none(),
        "an unloaded one has none to show"
    );
    // The open sections are asked for; the folded ones are not.
    let request = wait_for_request(&|request| request.submodules);
    assert!(!request.tags && !request.stashes, "{request:?}");

    // Unfolding asks for the section's data and saves the change.
    click(cx, tags_key);
    assert!(!section(cx, tags_key).1, "a click unfolds the section");
    wait_for_request(&|request| request.tags);
    let expected = BTreeSet::from([stash_fold.clone()]);
    wait_for_preferences(&store, |prefs| prefs.collapsed_items == expected);

    click(cx, stash_key);
    let (_, folded, stashes) = section(cx, stash_key);
    assert!(!folded);
    assert_eq!(stashes, 4);
    wait_for_preferences(&store, |prefs| prefs.collapsed_items.is_empty());
    wait_for_request(&|request| request.stashes);

    // The rail's own key is never saved; the next fold is, alone.
    cx.update(|_, app| {
        pane.update(app, |pane, cx| {
            pane.toggle_active_repo_collapse_key(stash_key.into(), cx)
        })
    });
    cx.run_until_parked();
    test_support::redraw(cx);
    assert_eq!(section(cx, stash_key).2, 4, "and it folds nothing here");
    click(cx, stash_key);
    assert_eq!(section(cx, stash_key).2, 0, "a second click folds it again");
    wait_for_preferences(&store, |prefs| prefs.collapsed_items == expected);

    // The saved state coming back keeps the fold.
    test_support::redraw_from_store(&view, cx);
    let (_, folded, stashes) = section(cx, stash_key);
    assert!(folded);
    assert_eq!(stashes, 0);
}

#[gpui::test]
fn locating_an_item_unfolds_the_section_that_hides_it(cx: &mut gpui::TestAppContext) {
    use gitcomet_state::model::RepositoryPreferenceUpdate;

    let (store, events) = AppStore::new_test(Arc::new(TestBackend));
    let mut state = long_list_tests::branch_fixture(2);
    let repo = &mut Arc::make_mut(&mut state).repos[0];
    let repo_id = repo.id;
    repo.head_branch = Loadable::Ready("shared/topic-000001".into());
    if let Loadable::Ready(branches) = &mut repo.branches {
        Arc::make_mut(branches)[1].upstream = Some(gitcomet_core::domain::Upstream {
            remote: "origin".into(),
            branch: "shared/topic-000001".into(),
        });
    }
    store.replace_snapshot_for_test(state);
    let local_fold =
        branch_sidebar::section_fold_storage_key(branch_sidebar::local_section_storage_key());
    let remote_fold =
        branch_sidebar::section_fold_storage_key(branch_sidebar::remote_section_storage_key());
    store.dispatch(Msg::UpdateRepositoryPreference {
        repo_id,
        update: RepositoryPreferenceUpdate::CollapseItems {
            added: BTreeSet::from([local_fold.clone(), remote_fold]),
            removed: BTreeSet::new(),
        },
    });
    wait_for_preferences(&store, |prefs| prefs.collapsed_items.len() == 2);
    let (view, cx) =
        cx.add_window_view(|window, cx| GitCometView::new(store.clone(), events, None, window, cx));
    let pane = cx.update(|_, app| view.read(app).sidebar_pane.clone());
    // The rail's Remote flyout shows the folded section; its locator is the
    // "Show current item" button.
    cx.update(|_, app| {
        view.update(app, |view, cx| {
            test_support::sync_store_snapshot(view, cx);
            view.set_sidebar_collapsed(true, cx);
            view.open_sidebar_collapsed_popover(
                CollapsedSidebarSection::Builtin(SidebarSection::Remote),
                cx,
            );
        });
    });
    test_support::redraw(cx);
    let locator = cx.debug_bounds("collapsed_popover_locator").unwrap();
    cx.simulate_click(locator.center(), gpui::Modifiers::default());
    let expected = BTreeSet::from([local_fold]);
    wait_for_preferences(&store, |prefs| prefs.collapsed_items == expected);

    // Which head-branch rows the expanded sidebar shows, local and remote.
    let shown = |cx: &mut gpui::VisualTestContext| {
        cx.update(|_, app| {
            pane.update(app, |pane, _| {
                let rows = pane.branch_sidebar_presentation_cached().unwrap().rows;
                let has = |wanted: BranchMenuTarget| {
                    rows.iter().any(|row| {
                        matches!(row, BranchSidebarRow::Branch { target, .. } if *target == wanted)
                    })
                };
                (
                    has(BranchMenuTarget::local("shared/topic-000001")),
                    has(BranchMenuTarget::remote("origin", "shared/topic-000001")),
                )
            })
        })
    };
    cx.update(|_, app| {
        view.update(app, |view, cx| {
            view.close_sidebar_collapsed_popover(cx);
            view.set_sidebar_collapsed(false, cx);
        });
    });
    cx.run_until_parked();
    test_support::redraw(cx);
    assert_eq!(
        shown(cx),
        (false, true),
        "the located remote branch is in view; Local Branches is still folded"
    );

    // The Local Branches locator does the same for the checked-out branch.
    cx.update(|_, app| pane.update(app, |pane, cx| pane.locate_active_local_branch(cx)));
    cx.run_until_parked();
    test_support::redraw(cx);
    assert_eq!(shown(cx), (true, true));
    wait_for_preferences(&store, |prefs| prefs.collapsed_items.is_empty());
}

#[gpui::test]
fn a_live_search_asks_for_a_folded_sections_data(cx: &mut gpui::TestAppContext) {
    use gitcomet_state::model::RepositoryPreferenceUpdate;

    let (store, events) = AppStore::new_test(Arc::new(TestBackend));
    let mut state = long_list_tests::branch_fixture(2);
    Arc::make_mut(&mut state).repos[0].tags = Loadable::NotLoaded;
    let repo_id = state.repos[0].id;
    store.replace_snapshot_for_test(state);
    store.dispatch(Msg::UpdateRepositoryPreference {
        repo_id,
        update: RepositoryPreferenceUpdate::CollapseItems {
            added: BTreeSet::from([branch_sidebar::section_fold_storage_key(
                branch_sidebar::tags_section_storage_key(),
            )]),
            removed: BTreeSet::new(),
        },
    });
    wait_for_preferences(&store, |prefs| prefs.collapsed_items.len() == 1);
    let (view, cx) =
        cx.add_window_view(|window, cx| GitCometView::new(store.clone(), events, None, window, cx));
    let pane = cx.update(|_, app| view.read(app).sidebar_pane.clone());
    cx.update(|_, app| {
        view.update(app, |view, cx| {
            test_support::sync_store_snapshot(view, cx);
            view.set_sidebar_collapsed(false, cx);
        });
    });
    cx.run_until_parked();
    test_support::redraw(cx);
    let request = wait_for_sidebar_request(&store, &|request| request.submodules);
    assert!(!request.tags, "folded, the Tags section asks for nothing");

    let search = |cx: &mut gpui::VisualTestContext, query: &str| {
        cx.update(|_, app| {
            pane.update(app, |pane, cx| {
                pane.set_extension_branch_search(query.into(), Default::default(), cx)
            })
        });
        cx.run_until_parked();
        test_support::redraw(cx);
    };
    search(cx, "v1");
    wait_for_sidebar_request(&store, &|request| request.tags);
    search(cx, "");
    wait_for_sidebar_request(&store, &|request| !request.tags);
}

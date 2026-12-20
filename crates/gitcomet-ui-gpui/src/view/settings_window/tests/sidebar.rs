use super::*;
use crate::view::branch_sidebar::section_order::{SectionMove, SectionOrder};
use crate::view::branch_sidebar::worktree_sort::WorktreeSort;
use crate::view::branch_sidebar::{self, BranchSidebarRow, SidebarSection};
use crate::view::panes::{hidden_sections::move_section, section_preferences};
use crate::view::preferences::SidebarPreferences;
use gitcomet_state::model::{Loadable, RepoId, RepoState};
use std::collections::BTreeSet;

fn repo_state() -> Arc<AppState> {
    let mut repo = RepoState::new_opening(
        RepoId(1),
        gitcomet_core::domain::RepoSpec {
            workdir: "/tmp/settings-sidebar-sections".into(),
        },
    );
    repo.open = Loadable::Ready(());
    repo.stashes = Loadable::Ready(Arc::new(vec![gitcomet_core::domain::StashEntry {
        index: 0,
        id: gitcomet_core::domain::CommitId("a".into()),
        message: "On main: wip".into(),
        created_at: None,
    }]));
    Arc::new(AppState {
        active_repo: Some(RepoId(1)),
        repos: vec![repo],
        ..AppState::test_default()
    })
}

/// A main window showing [`repo_state`] in an expanded sidebar.
fn main_window(
    cx: &mut gpui::TestAppContext,
) -> (Entity<GitCometView>, &mut gpui::VisualTestContext) {
    let (store, events) = AppStore::new_test(Arc::new(TestBackend));
    let (main_view, cx) = GitCometView::open_test_window(cx, store, events);
    cx.update(|_window, app| {
        main_view.update(app, |view, cx| {
            crate::view::test_support::push_test_state(view, repo_state(), cx);
            view.set_sidebar_collapsed(false, cx);
        });
    });
    cx.run_until_parked();
    crate::view::test_support::redraw(cx);
    (main_view, cx)
}

fn settings_window(cx: &mut gpui::VisualTestContext) -> gpui::WindowHandle<SettingsWindowView> {
    cx.update(|_window, app| {
        app.windows()
            .into_iter()
            .find_map(|window| window.downcast::<SettingsWindowView>())
            .expect("settings window should be open")
    })
}

/// Whether the window's branch list has a Stashes section, and its rows.
fn sidebar_rows(
    cx: &mut gpui::VisualTestContext,
    main_view: &Entity<GitCometView>,
) -> (bool, Vec<BranchSidebarRow>) {
    cx.update(|_window, app| {
        let pane = main_view.read(app).sidebar_pane.clone();
        pane.update(app, |pane, _| {
            let presentation = pane.branch_sidebar_presentation_cached().unwrap();
            (
                presentation
                    .structure
                    .headers
                    .contains_key(branch_sidebar::stash_section_storage_key()),
                presentation.rows.to_vec(),
            )
        })
    })
}

#[gpui::test]
fn the_sidebar_page_hides_and_restores_a_section_in_every_window(cx: &mut gpui::TestAppContext) {
    let (other_store, other_events) = AppStore::new_test(Arc::new(TestBackend));
    let other =
        cx.add_window(|window, cx| GitCometView::new(other_store, other_events, None, window, cx));
    let (main_view, cx) = main_window(cx);
    cx.update(|window, app| {
        let _ = window.draw(app);
        open_settings_window(app);
    });
    cx.run_until_parked();
    let settings = settings_window(cx);
    let stash_key = branch_sidebar::stash_section_storage_key();
    let hidden_everywhere = |cx: &mut gpui::VisualTestContext| {
        cx.update(|_window, app| {
            let main = (**main_view.read(app).sidebar_pane.read(app).hidden_sections()).clone();
            let other = other
                .read_with(app, |view, app| {
                    (**view.sidebar_pane.read(app).hidden_sections()).clone()
                })
                .unwrap();
            let settings = settings
                .read_with(app, |view, _| {
                    (*view.sidebar_sections.hidden_sections).clone()
                })
                .unwrap();
            assert_eq!(main, other, "both main windows agree");
            assert_eq!(main, settings, "and Settings shows what they have");
            main
        })
    };
    assert_eq!(hidden_everywhere(cx), BTreeSet::new());
    assert!(sidebar_rows(cx, &main_view).0);

    let mut settings_cx = gpui::VisualTestContext::from_window(*settings.deref(), cx);
    settings_cx.simulate_resize(size(px(SETTINGS_WINDOW_DEFAULT_WIDTH_PX), px(900.0)));
    settings
        .update(&mut settings_cx, |view, _, cx| {
            view.select_category(SettingsCategory::Sidebar, cx)
        })
        .unwrap();
    crate::view::test_support::redraw(&mut settings_cx);
    // The page lists every built-in section, each with its own switch.
    let sections: Vec<_> = SidebarSection::DEFAULT_ORDER
        .into_iter()
        .map(SidebarSection::hideable)
        .collect();
    assert_eq!(
        sections
            .iter()
            .map(|section| section.title.to_string())
            .collect::<Vec<_>>(),
        [
            "Worktrees",
            "Local Branches",
            "Remote Branches",
            "Submodules",
            "git-annex",
            "Stashes",
            "Shelf",
            "Tags"
        ]
    );
    for section in &sections {
        let selector: &'static str =
            format!("settings_window_sidebar_section_{}", section.key).leak();
        assert!(settings_cx.debug_bounds(selector).is_some(), "{selector}");
    }
    let toggle = |settings_cx: &mut gpui::VisualTestContext| {
        crate::view::test_support::redraw(settings_cx);
        let row = settings_cx
            .debug_bounds(format!("settings_window_sidebar_section_{stash_key}").leak())
            .expect("the Stashes switch");
        settings_cx.simulate_click(row.center(), Modifiers::default());
        settings_cx.run_until_parked();
    };

    toggle(&mut settings_cx);
    assert_eq!(
        hidden_everywhere(cx),
        BTreeSet::from([stash_key.to_string()])
    );
    let (has_stashes, rows) = sidebar_rows(cx, &main_view);
    assert!(!has_stashes);
    assert!(
        !rows
            .iter()
            .any(|row| matches!(row, BranchSidebarRow::StashItem { .. }))
    );
    cx.update(|_window, app| {
        assert_eq!(
            *main_view
                .read(app)
                .ui_model
                .read(app)
                .preferences
                .sidebar
                .hidden_sections,
            BTreeSet::from([stash_key.to_string()])
        );
        // Another preference's save does not write a stale hidden set.
        settings
            .update(app, |view, _, cx| {
                view.set_diff_word_wrap(!view.diff_word_wrap, cx);
            })
            .unwrap();
        let saved = last_queued(app);
        assert_eq!(saved.sidebar_hidden_sections, None);
    });

    // The same switch brings the section back.
    toggle(&mut settings_cx);
    assert_eq!(hidden_everywhere(cx), BTreeSet::new());
    let (has_stashes, rows) = sidebar_rows(cx, &main_view);
    assert!(has_stashes);
    assert!(
        rows.iter()
            .any(|row| matches!(row, BranchSidebarRow::StashItem { .. }))
    );
}

/// The top-level sections of the window's branch list, top to bottom.
fn listed_sections(
    cx: &mut gpui::VisualTestContext,
    main_view: &Entity<GitCometView>,
) -> Vec<String> {
    sidebar_rows(cx, main_view)
        .1
        .iter()
        .filter_map(|row| crate::view::sidebar_sticky::header_key(row))
        .filter(|key| branch_sidebar::is_top_level_collapse_key(key))
        .map(|key| key.to_string())
        .collect()
}

#[gpui::test]
fn the_sidebar_page_moves_sections_and_resets_their_order_in_every_window(
    cx: &mut gpui::TestAppContext,
) {
    let (other_store, other_events) = AppStore::new_test(Arc::new(TestBackend));
    let other =
        cx.add_window(|window, cx| GitCometView::new(other_store, other_events, None, window, cx));
    let (main_view, cx) = main_window(cx);
    cx.update(|window, app| {
        let _ = window.draw(app);
        open_settings_window(app);
    });
    cx.run_until_parked();
    let settings = settings_window(cx);
    let order_everywhere = |cx: &mut gpui::VisualTestContext| {
        cx.update(|_window, app| {
            let main = main_view
                .read(app)
                .sidebar_pane
                .read(app)
                .sidebar_preferences()
                .section_order
                .clone();
            let other = other
                .read_with(app, |view, app| {
                    view.sidebar_pane
                        .read(app)
                        .sidebar_preferences()
                        .section_order
                        .clone()
                })
                .unwrap();
            let settings = settings
                .read_with(app, |view, _| view.sidebar_sections.section_order.clone())
                .unwrap();
            assert_eq!(main, other, "both main windows agree");
            assert_eq!(main, settings, "and Settings shows what they have");
            assert_eq!(
                main_view
                    .read(app)
                    .ui_model
                    .read(app)
                    .preferences
                    .sidebar
                    .section_order,
                main,
                "the window's preferences hold it too"
            );
            main
        })
    };
    let worktrees = SidebarSection::Worktrees;
    let worktrees_key = worktrees.storage_key();

    let mut settings_cx = gpui::VisualTestContext::from_window(*settings.deref(), cx);
    settings_cx.simulate_resize(size(px(SETTINGS_WINDOW_DEFAULT_WIDTH_PX), px(900.0)));
    settings
        .update(&mut settings_cx, |view, _, cx| {
            view.select_category(SettingsCategory::Sidebar, cx)
        })
        .unwrap();
    let click = |settings_cx: &mut gpui::VisualTestContext, selector: String| {
        crate::view::test_support::redraw(settings_cx);
        let bounds = settings_cx
            .debug_bounds(selector.clone().leak())
            .unwrap_or_else(|| panic!("{selector}"));
        settings_cx.simulate_click(bounds.center(), Modifiers::default());
        settings_cx.run_until_parked();
    };
    // Every built-in section has move buttons. Worktrees is already first.
    crate::view::test_support::redraw(&mut settings_cx);
    for section in SidebarSection::DEFAULT_ORDER {
        for way in ["up", "down"] {
            let selector = format!(
                "settings_window_sidebar_move_{way}_{}",
                section.storage_key()
            );
            assert!(
                settings_cx.debug_bounds(selector.clone().leak()).is_some(),
                "{selector}"
            );
        }
    }
    click(
        &mut settings_cx,
        format!("settings_window_sidebar_move_up_{worktrees_key}"),
    );
    assert_eq!(order_everywhere(cx), SectionOrder::default());

    click(
        &mut settings_cx,
        format!("settings_window_sidebar_move_down_{worktrees_key}"),
    );
    let moved = move_section(
        &SectionOrder::default(),
        worktrees.storage_key(),
        SectionMove::Down,
        &[],
        &BTreeSet::new(),
    );
    assert_eq!(order_everywhere(cx), moved);
    assert_eq!(
        listed_sections(cx, &main_view)[..2],
        [
            branch_sidebar::local_section_storage_key().to_owned(),
            worktrees_key.to_owned()
        ],
        "the branch list follows"
    );
    cx.update(|_window, app| {
        let rail: Vec<String> = main_view
            .read(app)
            .sidebar_pane
            .read(app)
            .collapsed_sidebar_items()
            .into_iter()
            .map(|item| item.title.to_string())
            .collect();
        assert_eq!(
            rail[..2],
            ["Local Branches", "Worktrees"],
            "and so does the rail"
        );
        // Another preference's save does not write a stale order.
        settings
            .update(app, |view, _, cx| {
                view.set_diff_word_wrap(!view.diff_word_wrap, cx);
            })
            .unwrap();
        assert_eq!(last_queued(app).sidebar_section_order, None);
    });

    click(
        &mut settings_cx,
        "settings_window_sidebar_reset_order".to_owned(),
    );
    assert_eq!(order_everywhere(cx), SectionOrder::default());
    assert_eq!(
        listed_sections(cx, &main_view)[..2],
        [
            worktrees_key.to_owned(),
            branch_sidebar::local_section_storage_key().to_owned()
        ]
    );
}

/// The sidebar preferences of `main_view` and of the open settings window,
/// which must agree.
fn sidebar_everywhere(
    cx: &mut gpui::VisualTestContext,
    main_view: &Entity<GitCometView>,
    settings: gpui::WindowHandle<SettingsWindowView>,
) -> SidebarPreferences {
    cx.update(|_window, app| {
        let main = main_view
            .read(app)
            .sidebar_pane
            .read(app)
            .sidebar_preferences()
            .clone();
        let shown = settings
            .read_with(app, |view, _| view.sidebar_sections.clone())
            .unwrap();
        assert_eq!(main, shown, "Settings shows what the window has");
        main
    })
}

/// Settings opened on its Sidebar page, at a height that shows every row.
fn sidebar_page(
    cx: &mut gpui::VisualTestContext,
) -> (
    gpui::WindowHandle<SettingsWindowView>,
    gpui::VisualTestContext,
) {
    cx.update(|window, app| {
        let _ = window.draw(app);
        open_settings_window(app);
    });
    cx.run_until_parked();
    let settings = settings_window(cx);
    let mut settings_cx = gpui::VisualTestContext::from_window(*settings.deref(), cx);
    settings_cx.simulate_resize(size(px(SETTINGS_WINDOW_DEFAULT_WIDTH_PX), px(900.0)));
    settings
        .update(&mut settings_cx, |view, _, cx| {
            view.select_category(SettingsCategory::Sidebar, cx)
        })
        .unwrap();
    (settings, settings_cx)
}

fn click_selector(settings_cx: &mut gpui::VisualTestContext, selector: String) {
    crate::view::test_support::redraw(settings_cx);
    let bounds = settings_cx
        .debug_bounds(selector.clone().leak())
        .unwrap_or_else(|| panic!("{selector}"));
    settings_cx.simulate_click(bounds.center(), Modifiers::default());
    settings_cx.run_until_parked();
}

#[gpui::test]
fn the_sidebar_page_moves_an_empty_extension_section_and_resets_it(cx: &mut gpui::TestAppContext) {
    use gitcomet_extension_api::{
        BuiltinSection, Extension, ExtensionId, Registrar, Registry, SidebarPlacement,
        SidebarProvider, SidebarSectionRows, SlotSignal,
    };
    struct Agents;
    impl Extension for Agents {
        fn id(&self) -> ExtensionId {
            ExtensionId::new("com.example.agents").unwrap()
        }

        fn register(&self, registrar: &mut Registrar) {
            registrar.sidebar_provider(
                "agents",
                SidebarProvider::new(SlotSignal::default(), |_, _| {
                    vec![
                        SidebarSectionRows::new("agents", "Coding agents", Vec::new())
                            .with_placement(SidebarPlacement::After(BuiltinSection::Worktrees))
                            .with_empty_caption(""),
                    ]
                }),
            );
        }
    }

    cx.update(|app| {
        crate::view::extension_host::install(Registry::build(vec![Box::new(Agents)]).unwrap(), app)
    });
    let (main, cx) = main_window(cx);
    cx.update(|_, app| crate::view::extension_host::window_opened(&main, app));
    let (settings, mut page) = sidebar_page(cx);
    let initial = listed_sections(cx, &main);
    let key = &initial[1];
    assert!(key.starts_with("section:extension:com.example.agents"));
    let up = format!("settings_window_sidebar_move_up_{key}");
    let down = format!("settings_window_sidebar_move_down_{key}");
    click_selector(&mut page, up.clone());
    assert_eq!(listed_sections(cx, &main)[0], *key);
    let saved = sidebar_everywhere(cx, &main, settings).section_order;
    assert_eq!(saved.keys()[0], *key);
    assert_eq!(SectionOrder::from_keys(&saved.keys()), saved);
    cx.update(|_, app| {
        let items = main
            .read(app)
            .sidebar_pane
            .read(app)
            .collapsed_sidebar_items();
        assert_eq!(items[0].title.as_ref(), "Coding agents");
    });
    click_selector(&mut page, up);
    assert_eq!(listed_sections(cx, &main)[0], *key);
    click_selector(&mut page, down.clone());
    assert_eq!(listed_sections(cx, &main), initial);
    assert!(
        sidebar_everywhere(cx, &main, settings)
            .section_order
            .is_default()
    );
    click_selector(&mut page, down);
    assert_eq!(listed_sections(cx, &main)[2], *key);
    click_selector(&mut page, "settings_window_sidebar_reset_order".into());
    assert_eq!(listed_sections(cx, &main), initial);
    // One of the two steps passes the Shelf, which this repository, with
    // nothing on it, does not list.
    let tags = SidebarSection::Tags.storage_key();
    for _ in 0..2 {
        click_selector(&mut page, format!("settings_window_sidebar_move_up_{tags}"));
    }
    assert_eq!(listed_sections(cx, &main)[initial.len() - 2], tags);
    for _ in 0..2 {
        click_selector(
            &mut page,
            format!("settings_window_sidebar_move_down_{tags}"),
        );
    }
    assert_eq!(listed_sections(cx, &main), initial);
}

#[gpui::test]
fn hiding_a_section_from_its_menu_keeps_a_custom_order(cx: &mut gpui::TestAppContext) {
    let (main_view, cx) = main_window(cx);
    let (settings, mut settings_cx) = sidebar_page(cx);
    click_selector(
        &mut settings_cx,
        format!(
            "settings_window_sidebar_move_down_{}",
            SidebarSection::Worktrees.storage_key()
        ),
    );
    let custom = move_section(
        &SectionOrder::default(),
        SidebarSection::Worktrees.storage_key(),
        SectionMove::Down,
        &[],
        &BTreeSet::new(),
    );
    assert_eq!(
        sidebar_everywhere(cx, &main_view, settings).section_order,
        custom
    );

    let stashes = branch_sidebar::stash_section_storage_key();
    cx.update(|_window, app| {
        let pane = main_view.read(app).sidebar_pane.clone();
        pane.update(app, |pane, cx| pane.hide_section(stashes, cx));
    });
    cx.run_until_parked();
    let sidebar = sidebar_everywhere(cx, &main_view, settings);
    assert_eq!(
        *sidebar.hidden_sections,
        BTreeSet::from([stashes.to_owned()])
    );
    assert_eq!(sidebar.section_order, custom, "hiding keeps the order");
}

#[gpui::test]
fn moving_and_resetting_sections_keep_hidden_ones_hidden(cx: &mut gpui::TestAppContext) {
    let (main_view, cx) = main_window(cx);
    let (settings, mut settings_cx) = sidebar_page(cx);
    let hidden = BTreeSet::from([branch_sidebar::stash_section_storage_key().to_owned()]);
    cx.update(|_window, app| {
        section_preferences::publish_sidebar_preferences(
            SidebarPreferences::hiding(hidden.clone()),
            app,
        )
    });
    cx.run_until_parked();

    click_selector(
        &mut settings_cx,
        format!(
            "settings_window_sidebar_move_down_{}",
            SidebarSection::Worktrees.storage_key()
        ),
    );
    let sidebar = sidebar_everywhere(cx, &main_view, settings);
    assert!(!sidebar.section_order.is_default(), "the section moved");
    assert_eq!(*sidebar.hidden_sections, hidden, "moving keeps it hidden");

    click_selector(
        &mut settings_cx,
        "settings_window_sidebar_reset_order".to_owned(),
    );
    let sidebar = sidebar_everywhere(cx, &main_view, settings);
    assert!(sidebar.section_order.is_default(), "the order is reset");
    assert_eq!(
        *sidebar.hidden_sections, hidden,
        "resetting keeps it hidden"
    );
}

#[gpui::test]
fn a_section_hidden_from_its_menu_is_off_in_the_open_settings_window(
    cx: &mut gpui::TestAppContext,
) {
    let (main_view, cx) = main_window(cx);
    cx.update(|window, app| {
        let _ = window.draw(app);
        open_settings_window(app);
    });
    cx.run_until_parked();
    let settings = settings_window(cx);
    let tags_key = branch_sidebar::tags_section_storage_key();
    cx.update(|_window, app| {
        let pane = main_view.read(app).sidebar_pane.clone();
        pane.update(app, |pane, cx| pane.hide_section(tags_key, cx));
    });
    cx.run_until_parked();
    cx.update(|_window, app| {
        assert_eq!(
            settings
                .read_with(app, |view, _| (*view.sidebar_sections.hidden_sections)
                    .clone())
                .unwrap(),
            BTreeSet::from([tags_key.to_string()])
        );
    });
}

#[gpui::test]
fn the_all_hidden_card_opens_settings_on_the_sidebar_page(cx: &mut gpui::TestAppContext) {
    let (main_view, cx) = main_window(cx);
    let every: BTreeSet<String> = SidebarSection::DEFAULT_ORDER
        .into_iter()
        .map(SidebarSection::hideable)
        .map(|section| section.key.to_string())
        .collect();
    cx.update(|_window, app| {
        section_preferences::publish_sidebar_preferences(
            SidebarPreferences::hiding(every.clone()),
            app,
        )
    });
    cx.run_until_parked();
    crate::view::test_support::redraw(cx);
    assert_eq!(
        sidebar_rows(cx, &main_view).1,
        [BranchSidebarRow::AllSectionsHidden]
    );
    cx.update(|_window, app| {
        assert!(
            !app.windows()
                .into_iter()
                .any(|window| window.downcast::<SettingsWindowView>().is_some())
        );
    });

    let button = cx
        .debug_bounds("all_sections_hidden_settings_0")
        .expect("the card's Settings button");
    cx.simulate_click(button.center(), Modifiers::default());
    cx.run_until_parked();
    let settings = settings_window(cx);
    cx.update(|_window, app| {
        assert_eq!(
            settings
                .read_with(app, |view, _| view.selected_category)
                .unwrap(),
            SettingsCategory::Sidebar
        );
        assert_eq!(
            settings
                .read_with(app, |view, _| (*view.sidebar_sections.hidden_sections)
                    .clone())
                .unwrap(),
            every,
            "a newly opened settings window can restore the sections"
        );
    });
}

#[gpui::test]
fn sidebar_changes_are_cumulative_before_the_window_broadcast(cx: &mut gpui::TestAppContext) {
    let (other, _) = main_window(cx);
    let (main, cx) = main_window(cx);
    let stashes = branch_sidebar::stash_section_storage_key();
    let tags = branch_sidebar::tags_section_storage_key();
    cx.update(|_, app| {
        main.read(app).sidebar_pane.clone().update(app, |pane, cx| {
            pane.hide_section(stashes, cx);
            pane.set_worktree_sort(WorktreeSort::ActivityOldest, cx);
            pane.hide_section(tags, cx);
        });
    });
    cx.run_until_parked();
    cx.update(|_, app| {
        for window in [main, other] {
            let pane = window.read(app).sidebar_pane.read(app);
            assert_eq!(
                pane.sidebar_preferences().worktree_sort,
                WorktreeSort::ActivityOldest
            );
            assert_eq!(
                **pane.hidden_sections(),
                BTreeSet::from([tags.to_owned(), stashes.to_owned()])
            );
        }
    });
}

#[gpui::test]
fn newly_opened_windows_use_unpersisted_sidebar_changes(cx: &mut gpui::TestAppContext) {
    let key = branch_sidebar::stash_section_storage_key();
    cx.update(|app| {
        let mut preferences = SidebarPreferences::hiding(BTreeSet::from([key.to_owned()]));
        preferences.worktree_sort = WorktreeSort::FolderDescending;
        section_preferences::publish_sidebar_preferences(preferences, app)
    });
    let (main, cx) = main_window(cx);
    assert!(!sidebar_rows(cx, &main).0);
    cx.update(|_, app| {
        assert_eq!(
            main.read(app)
                .sidebar_pane
                .read(app)
                .sidebar_preferences()
                .worktree_sort,
            WorktreeSort::FolderDescending
        );
    });
}

#[test]
fn the_sidebar_page_is_found_by_searching_for_a_section() {
    assert!(SettingsCategory::ALL.contains(&SettingsCategory::Sidebar));
    for word in ["sidebar", "stashes", "hide", "order"] {
        assert!(
            SettingsCategory::Sidebar.search_haystack().contains(word),
            "{word}"
        );
    }
}

#[gpui::test]
fn a_hidden_section_of_an_unloaded_extension_is_listed_by_its_key(cx: &mut gpui::TestAppContext) {
    let (main_view, cx) = main_window(cx);
    cx.update(|window, app| {
        let _ = window.draw(app);
        open_settings_window(app);
    });
    cx.run_until_parked();
    let settings = settings_window(cx);
    let key = "section:extension:com.example.gone/agents";
    cx.update(|_window, app| {
        section_preferences::publish_sidebar_preferences(
            SidebarPreferences::hiding(BTreeSet::from([key.to_string()])),
            app,
        )
    });
    cx.run_until_parked();

    let mut settings_cx = gpui::VisualTestContext::from_window(*settings.deref(), cx);
    settings_cx.simulate_resize(size(px(SETTINGS_WINDOW_DEFAULT_WIDTH_PX), px(900.0)));
    settings
        .update(&mut settings_cx, |view, _, cx| {
            view.select_category(SettingsCategory::Sidebar, cx)
        })
        .unwrap();
    crate::view::test_support::redraw(&mut settings_cx);
    let row = settings_cx
        .debug_bounds(format!("settings_window_sidebar_section_{key}").leak())
        .expect("a switch for the section no open window can name");
    // Its switch shows it again, like any other.
    settings_cx.simulate_click(row.center(), Modifiers::default());
    settings_cx.run_until_parked();
    cx.update(|_window, app| {
        assert!(
            main_view
                .read(app)
                .sidebar_pane
                .read(app)
                .hidden_sections()
                .is_empty()
        );
    });
}

use super::*;

#[test]
fn workspaces_category_is_listed_after_appearance_and_matches_its_search_terms() {
    assert_eq!(SettingsCategory::ALL[1], SettingsCategory::Appearance);
    assert_eq!(SettingsCategory::ALL[2], SettingsCategory::Workspaces);
    for query in [
        "workspace",
        "title bar color",
        "rename",
        "tab groups",
        "rename tab group",
        "worktree tab groups",
        "repository settings",
        "custom name",
        "display name",
    ] {
        assert!(
            SettingsCategory::Workspaces.matches_query(query),
            "{query} should find the Workspaces page"
        );
    }
    assert_eq!(
        SettingsSection::WorkspaceTheme.category(),
        SettingsCategory::Workspaces
    );
}

#[gpui::test]
fn workspace_tab_group_counts_wait_for_all_checkouts_to_resolve(cx: &mut gpui::TestAppContext) {
    use crate::view::test_support::redraw;
    use gitcomet_state::model::RepositoryKey;
    use gitcomet_state::store::repository_settings::RepositorySettingsTarget;

    let paths = ["/work/app", "/work/topic", "/work/feature", "/work/missing"].map(PathBuf::from);
    let workspace = session::Workspace::new(paths.to_vec());
    let resolve = |index: usize, app: &mut gpui::App| {
        repository_names::saved(
            &RepositorySettingsTarget {
                key: RepositoryKey::CommonDir(paths[0].join(".git")),
                workdir: paths[index].clone(),
                linked: index != 0,
                custom_name: None,
            },
            app,
        );
    };
    cx.update(|app| {
        crate::workspaces::initialize_for_test(app, vec![workspace]);
        resolve(0, app);
        resolve(1, app);
    });
    let (view, cx) = cx.add_window_view(SettingsWindowView::new);
    cx.simulate_resize(size(px(SETTINGS_WINDOW_DEFAULT_WIDTH_PX), px(1200.)));
    view.update(cx, |view, cx| {
        view.select_category(SettingsCategory::Workspaces, cx)
    });
    redraw(cx);
    assert!(cx.debug_bounds("workspace_tab_group_0_path").is_some());
    assert!(cx.debug_bounds("workspace_tab_group_rename_0").is_some());
    assert!(cx.debug_bounds("workspace_tab_group_0_count_2").is_none());
    cx.update(|_, app| {
        resolve(2, app);
        crate::app::install_app_shortcuts_for_test(app, std::sync::Arc::new(TestBackend));
        repository_names::request(std::iter::once(&paths[3]), app);
    });
    cx.run_until_parked();
    redraw(cx);
    cx.update(|_, app| {
        assert!(repository_names::RepositoryNames::snapshot(app).unavailable(&paths[3]))
    });
    assert!(cx.debug_bounds("workspace_tab_group_0_count_3").is_some());
}

#[gpui::test]
fn workspace_tab_groups_can_be_renamed_and_reset_without_changing_shared_names(
    cx: &mut gpui::TestAppContext,
) {
    use crate::view::test_support::{click_with, redraw};
    use gitcomet_state::model::RepositoryKey;
    use gitcomet_state::store::repository_settings::RepositorySettingsTarget;

    let paths = ["/one/app", "/two/app", "/one/topic"].map(PathBuf::from);
    let key = PathBuf::from("/one/app/.git");
    let workspace = session::Workspace::new(paths.to_vec());
    let id = workspace.id;
    let other = session::Workspace::new(paths.to_vec());
    let other_id = other.id;
    cx.update(|app| {
        crate::app::bind_text_input_keys_for_test(app);
        for (index, workdir) in paths.iter().enumerate() {
            repository_names::saved(
                &RepositorySettingsTarget {
                    key: RepositoryKey::CommonDir(if index == 1 {
                        workdir.join(".git")
                    } else {
                        key.clone()
                    }),
                    workdir: workdir.clone(),
                    linked: index == 2,
                    custom_name: Some("Application".into()),
                },
                app,
            );
        }
        crate::workspaces::initialize_for_test(app, vec![workspace, other]);
        open_settings_window_to_workspace(app, id);
    });
    cx.run_until_parked();
    let handle = cx.update(|app| {
        app.windows()
            .into_iter()
            .find_map(|window| window.downcast::<SettingsWindowView>())
            .unwrap()
    });
    let mut settings = gpui::VisualTestContext::from_window(*handle.deref(), cx);
    settings.simulate_resize(size(px(SETTINGS_WINDOW_MIN_WIDTH_PX), px(1400.)));
    settings.update(|window, app| {
        window.activate();
        let _ = window.draw(app);
    });
    let click = |settings: &mut gpui::VisualTestContext, selector| {
        click_with(settings, selector, Modifiers::default());
        settings.run_until_parked();
        redraw(settings);
    };
    assert!(
        settings
            .debug_bounds("workspace_tab_group_rename_1")
            .is_none()
    );
    click(&mut settings, "workspace_tab_group_rename_0");
    assert_eq!(
        crate::kit::test_support::hover_tooltip(&mut settings, "workspace_tab_group_save")
            .as_deref(),
        Some("The group name has not changed.")
    );
    settings.simulate_keystrokes("d e m o enter");
    settings.run_until_parked();
    redraw(&mut settings);
    cx.update(|app| {
        let saved = crate::workspaces::workspace(app, id).unwrap();
        assert_eq!(saved.tab_group_names[&key], "demo");
        assert!(saved.custom_name.is_none());
        assert_eq!(saved.repositories, paths);
        assert!(
            crate::workspaces::workspace(app, other_id)
                .unwrap()
                .tab_group_names
                .is_empty()
        );
        assert_eq!(
            repository_names::RepositoryNames::snapshot(app).custom_name(&paths[2]),
            Some("Application")
        );
    });
    click(&mut settings, "workspace_tab_group_rename_0");
    settings.simulate_keystrokes("b a d escape");
    settings.run_until_parked();
    redraw(&mut settings);
    cx.update(|app| {
        assert_eq!(
            crate::workspaces::workspace(app, id)
                .unwrap()
                .tab_group_names[&key],
            "demo"
        )
    });
    click(&mut settings, "workspace_tab_group_reset_0");
    cx.update(|app| {
        assert!(
            crate::workspaces::workspace(app, id)
                .unwrap()
                .tab_group_names
                .is_empty()
        )
    });
    assert!(
        settings
            .debug_bounds("workspace_tab_group_reset_0")
            .is_none()
    );
}

#[gpui::test]
fn saved_tab_group_names_remain_editable_after_the_last_checkout_closes(
    cx: &mut gpui::TestAppContext,
) {
    use crate::view::test_support::{click_with, redraw};
    let key = PathBuf::from("/work/app/.git");
    let mut empty = session::Workspace::new(Vec::new());
    empty.tab_group_names.insert(key.clone(), "Client".into());
    let mut other = session::Workspace::new(Vec::new());
    other.tab_group_names.insert(key.clone(), "Other".into());
    let (id, other_id) = (empty.id, other.id);
    cx.update(|app| {
        crate::app::bind_text_input_keys_for_test(app);
        crate::workspaces::initialize_for_test(app, vec![empty, other]);
    });
    let (view, cx) = cx.add_window_view(SettingsWindowView::new);
    cx.simulate_resize(size(px(SETTINGS_WINDOW_DEFAULT_WIDTH_PX), px(1200.)));
    view.update_in(cx, |view, window, cx| {
        window.activate();
        view.select_category(SettingsCategory::Workspaces, cx);
        view.select_workspace(id, cx);
    });
    redraw(cx);
    click_with(cx, "workspace_tab_group_rename_0", Modifiers::default());
    cx.simulate_keystrokes("n e w");
    view.update(cx, |view, cx| view.select_workspace(other_id, cx));
    redraw(cx);
    assert!(cx.debug_bounds("workspace_tab_group_save").is_none());
    view.update(cx, |view, cx| view.select_workspace(id, cx));
    redraw(cx);
    cx.update(|_, app| {
        assert_eq!(
            crate::workspaces::workspace(app, id)
                .unwrap()
                .tab_group_names[&key],
            "Client"
        )
    });
    click_with(cx, "workspace_tab_group_rename_0", Modifiers::default());
    cx.simulate_keystrokes("n e w");
    click_with(cx, "workspace_tab_group_save", Modifiers::default());
    cx.update(|_, app| {
        assert_eq!(
            crate::workspaces::workspace(app, id)
                .unwrap()
                .tab_group_names[&key],
            "new"
        )
    });
    click_with(cx, "workspace_tab_group_reset_0", Modifiers::default());
    cx.run_until_parked();
    cx.update(|_, app| {
        assert!(crate::workspaces::workspace(app, id).is_none());
        assert_eq!(view.read(app).selected_workspace, Some(other_id));
        assert_eq!(
            crate::workspaces::workspace(app, other_id)
                .unwrap()
                .tab_group_names[&key],
            "Other"
        );
    });
}

#[gpui::test]
fn appearance_theme_tiles_switch_main_windows_and_explain_workspace_overrides(
    cx: &mut gpui::TestAppContext,
) {
    let mut workspace =
        gitcomet_state::session::Workspace::new(vec![PathBuf::from("/tmp/appearance-tiles-a")]);
    workspace.theme_mode = Some("tokyo_night".to_string());
    let (store, events) = AppStore::new_test(std::sync::Arc::new(TestBackend));
    let (main_view, cx) =
        cx.add_window_view(|window, cx| GitCometView::new(store, events, None, window, cx));
    cx.update(|window, app| {
        crate::workspaces::initialize_for_test(app, vec![workspace]);
        let _ = window.draw(app);
        open_settings_window(app);
    });
    cx.run_until_parked();
    let settings_window = cx.update(|_window, app| {
        app.windows()
            .into_iter()
            .find_map(|window| window.downcast::<SettingsWindowView>())
            .expect("settings window should be open")
    });
    let mut settings_cx = gpui::VisualTestContext::from_window(*settings_window.deref(), cx);
    settings_cx.simulate_resize(size(px(SETTINGS_WINDOW_DEFAULT_WIDTH_PX), px(2400.0)));
    let _ = settings_window.update(&mut settings_cx, |settings, _window, cx| {
        settings.select_category(SettingsCategory::Appearance, cx);
    });
    settings_cx.run_until_parked();
    settings_cx.update(|window, app| {
        let _ = window.draw(app);
    });

    for group in ["automatic", "dark", "light"] {
        let selector: &'static str = format!("settings_window_theme_group_{group}").leak();
        assert!(settings_cx.debug_bounds(selector).is_some(), "{selector}");
    }
    for option in crate::theme::available_themes() {
        let selector: &'static str = format!("settings_window_theme_{}", option.key).leak();
        assert!(
            settings_cx.debug_bounds(selector).is_some(),
            "expected a tile for {}",
            option.key
        );
    }

    assert!(
        settings_cx
            .debug_bounds("settings_window_theme_tokyo_night_orb")
            .is_some(),
        "each tile carries its orb"
    );

    let click = |settings_cx: &mut gpui::VisualTestContext, selector: &'static str| {
        let bounds = settings_cx
            .debug_bounds(selector)
            .unwrap_or_else(|| panic!("expected {selector} to be rendered"));
        settings_cx.simulate_click(bounds.center(), Modifiers::default());
        settings_cx.run_until_parked();
        settings_cx.update(|window, app| {
            let _ = window.draw(app);
        });
    };
    click(&mut settings_cx, "settings_window_theme_gitcomet_light");
    let light = AppTheme::gitcomet_light();
    main_view.update(&mut settings_cx, |view, _cx| {
        assert_eq!(
            view.theme_mode,
            ThemeMode::Named(crate::theme::DEFAULT_LIGHT_THEME_KEY.to_string())
        );
        assert_eq!(
            view.theme.colors.surface.canvas,
            light.colors.surface.canvas
        );
    });
    let _ = settings_window.update(&mut settings_cx, |settings, _window, _cx| {
        assert_eq!(
            settings.theme_mode,
            ThemeMode::Named(crate::theme::DEFAULT_LIGHT_THEME_KEY.to_string())
        );
    });

    click(
        &mut settings_cx,
        "settings_window_theme_workspace_overrides",
    );
    let _ = settings_window.update(&mut settings_cx, |settings, _window, _cx| {
        assert_eq!(settings.selected_category, SettingsCategory::Workspaces);
    });
}

#[gpui::test]
fn appearance_page_hides_the_workspace_override_note_without_overrides(
    cx: &mut gpui::TestAppContext,
) {
    let workspace =
        gitcomet_state::session::Workspace::new(vec![PathBuf::from("/tmp/appearance-tiles-b")]);
    let (store, events) = AppStore::new_test(std::sync::Arc::new(TestBackend));
    let (_main_view, cx) =
        cx.add_window_view(|window, cx| GitCometView::new(store, events, None, window, cx));
    cx.update(|window, app| {
        crate::workspaces::initialize_for_test(app, vec![workspace]);
        let _ = window.draw(app);
        open_settings_window(app);
    });
    cx.run_until_parked();
    let settings_window = cx.update(|_window, app| {
        app.windows()
            .into_iter()
            .find_map(|window| window.downcast::<SettingsWindowView>())
            .expect("settings window should be open")
    });
    let mut settings_cx = gpui::VisualTestContext::from_window(*settings_window.deref(), cx);
    let _ = settings_window.update(&mut settings_cx, |settings, _window, cx| {
        settings.select_category(SettingsCategory::Appearance, cx);
    });
    settings_cx.run_until_parked();
    settings_cx.update(|window, app| {
        let _ = window.draw(app);
    });
    assert!(
        settings_cx
            .debug_bounds("settings_window_theme_grid")
            .is_some()
    );
    assert!(
        settings_cx
            .debug_bounds("settings_window_theme_workspace_overrides")
            .is_none()
    );
}

/// The app theme can name a user theme deleted since it was picked; a
/// workspace must still be able to go back to following it.
#[gpui::test]
fn workspace_theme_picker_offers_follow_app_when_the_app_theme_is_gone(
    cx: &mut gpui::TestAppContext,
) {
    let mut workspace =
        gitcomet_state::session::Workspace::new(vec![PathBuf::from("/tmp/workspaces-page-c")]);
    workspace.theme_mode = Some("tokyo_night".to_string());
    let id = workspace.id;
    let (store, events) = AppStore::new_test(std::sync::Arc::new(TestBackend));
    let (_main_view, cx) =
        cx.add_window_view(|window, cx| GitCometView::new(store, events, None, window, cx));
    cx.update(|window, app| {
        crate::workspaces::initialize_for_test(app, vec![workspace]);
        let _ = window.draw(app);
        open_settings_window(app);
    });
    cx.run_until_parked();
    let settings_window = cx.update(|_window, app| {
        app.windows()
            .into_iter()
            .find_map(|window| window.downcast::<SettingsWindowView>())
            .expect("settings window should be open")
    });
    let mut settings_cx = gpui::VisualTestContext::from_window(*settings_window.deref(), cx);
    settings_cx.simulate_resize(size(px(SETTINGS_WINDOW_DEFAULT_WIDTH_PX), px(1400.0)));
    let _ = settings_window.update(&mut settings_cx, |settings, _window, cx| {
        settings.theme_mode = ThemeMode::Named("deleted_custom_theme".to_string());
        settings.select_category(SettingsCategory::Workspaces, cx);
        settings.select_workspace(id, cx);
        settings.toggle_section(SettingsSection::WorkspaceTheme, cx);
    });
    settings_cx.run_until_parked();
    settings_cx.update(|window, app| {
        let _ = window.draw(app);
    });

    let follow = settings_cx
        .debug_bounds("settings_window_workspace_theme_follow_app")
        .expect("Follow app theme stays offered");
    settings_cx.simulate_click(follow.center(), Modifiers::default());
    settings_cx.run_until_parked();
    assert_eq!(
        settings_cx.update(|_window, app| {
            crate::workspaces::workspace(app, id).and_then(|workspace| workspace.theme_mode)
        }),
        None
    );
}

#[gpui::test]
fn workspaces_page_edits_colour_theme_name_and_deletes(cx: &mut gpui::TestAppContext) {
    let mut workspace =
        gitcomet_state::session::Workspace::new(vec![PathBuf::from("/tmp/workspaces-page-a")]);
    workspace.last_activation_order = 5;
    let id = workspace.id;
    let other =
        gitcomet_state::session::Workspace::new(vec![PathBuf::from("/tmp/workspaces-page-b")]);
    let (store, events) = AppStore::new_test(std::sync::Arc::new(TestBackend));
    let (_main_view, cx) =
        cx.add_window_view(|window, cx| GitCometView::new(store, events, None, window, cx));
    cx.update(|window, app| {
        crate::workspaces::initialize_for_test(app, vec![workspace, other]);
        let _ = window.draw(app);
        open_settings_window(app);
    });
    cx.run_until_parked();
    let settings_window = cx.update(|_window, app| {
        app.windows()
            .into_iter()
            .find_map(|window| window.downcast::<SettingsWindowView>())
            .expect("settings window should be open")
    });
    let mut settings_cx = gpui::VisualTestContext::from_window(*settings_window.deref(), cx);
    settings_cx.simulate_resize(size(px(SETTINGS_WINDOW_DEFAULT_WIDTH_PX), px(1400.0)));
    let _ = settings_window.update(&mut settings_cx, |settings, _window, cx| {
        settings.select_category(SettingsCategory::Workspaces, cx);
    });
    let redraw = |settings_cx: &mut gpui::VisualTestContext| {
        settings_cx.run_until_parked();
        settings_cx.update(|window, app| {
            let _ = window.draw(app);
        });
    };
    let click = |settings_cx: &mut gpui::VisualTestContext, selector: &'static str| {
        let bounds = settings_cx
            .debug_bounds(selector)
            .unwrap_or_else(|| panic!("expected {selector} to be rendered"));
        settings_cx.simulate_click(bounds.center(), Modifiers::default());
        settings_cx.run_until_parked();
        settings_cx.update(|window, app| {
            let _ = window.draw(app);
        });
    };
    redraw(&mut settings_cx);

    let selected = settings_window
        .read_with(&settings_cx, |settings, _| settings.selected_workspace)
        .expect("settings window");
    assert_eq!(
        selected,
        Some(id),
        "the most recently used workspace is preselected"
    );
    assert!(
        settings_cx
            .debug_bounds("settings_window_workspaces_intro")
            .is_some(),
        "the page explains how to start a new workspace"
    );
    let row: &'static str = format!("settings_window_workspace_{id}").leak();
    let bounds = settings_cx.debug_bounds(row).expect("workspace row");
    let list = settings_cx
        .debug_bounds("settings_window_workspaces_list")
        .unwrap();
    assert_eq!(bounds.left(), list.left() + px(1.));
    assert_eq!(bounds.right(), list.right() - px(1.));
    let mark = format!("settings_window_item_trailing_check_{id}").leak();
    assert!(
        settings_cx.debug_bounds(mark).is_some(),
        "selection is visible independently of the workspace colour"
    );
    let dot: &'static str = format!("settings_window_swatch_{id}").leak();
    assert!(
        settings_cx.debug_bounds(dot).is_some(),
        "rows are the picker's workspace rows, colour dot included"
    );
    let open = settings_cx
        .debug_bounds("settings_window_workspace_open")
        .expect("open action");
    let delete = settings_cx
        .debug_bounds("settings_window_workspace_delete")
        .expect("delete button");
    assert!(
        delete.top() > open.bottom(),
        "delete sits apart, below open"
    );

    click(&mut settings_cx, "settings_window_workspace_color_blue");
    let read = |settings_cx: &mut gpui::VisualTestContext| {
        settings_cx.update(|_window, app| crate::workspaces::workspace(app, id))
    };
    assert_eq!(
        read(&mut settings_cx).and_then(|workspace| workspace.color),
        Some(gitcomet_state::session::WorkspaceColor::Blue)
    );

    click(&mut settings_cx, "settings_window_workspace_theme");
    click(
        &mut settings_cx,
        "settings_window_workspace_theme_tokyo_night",
    );
    assert_eq!(
        read(&mut settings_cx).and_then(|workspace| workspace.theme_mode),
        Some("tokyo_night".to_string())
    );
    // The grid stays open after a pick so themes can be compared in turn.
    click(&mut settings_cx, "settings_window_workspace_theme_nord");
    assert_eq!(
        read(&mut settings_cx).and_then(|workspace| workspace.theme_mode),
        Some("nord".to_string())
    );
    click(
        &mut settings_cx,
        "settings_window_workspace_theme_follow_app",
    );
    assert_eq!(
        read(&mut settings_cx).and_then(|workspace| workspace.theme_mode),
        None
    );
    // Only the header collapses it.
    click(&mut settings_cx, "settings_window_workspace_theme");
    assert!(
        settings_cx
            .debug_bounds("settings_window_workspace_theme_grid")
            .is_none()
    );

    // Typing alone does not save; the Save button beside the field does.
    assert_eq!(
        crate::kit::test_support::hover_tooltip(
            &mut settings_cx,
            "settings_window_workspace_name_save"
        )
        .as_deref(),
        Some("The workspace name has not changed.")
    );
    let _ = settings_window.update(&mut settings_cx, |settings, _window, cx| {
        settings
            .workspace_name_input
            .update(cx, |input, cx| input.set_text("  Client work ", cx));
    });
    redraw(&mut settings_cx);
    assert_eq!(read(&mut settings_cx).and_then(|w| w.custom_name), None);
    click(&mut settings_cx, "settings_window_workspace_name_save");
    assert_eq!(
        read(&mut settings_cx).and_then(|workspace| workspace.custom_name),
        Some("Client work".to_string())
    );

    click(&mut settings_cx, "settings_window_workspace_delete");
    assert!(
        read(&mut settings_cx).is_some(),
        "delete asks for confirmation first"
    );
    click(&mut settings_cx, "settings_window_workspace_delete_cancel");
    assert!(read(&mut settings_cx).is_some());
    assert!(
        settings_cx
            .debug_bounds("settings_window_workspace_delete")
            .is_some(),
        "cancel brings the delete button back"
    );
    click(&mut settings_cx, "settings_window_workspace_delete");
    click(&mut settings_cx, "settings_window_workspace_delete_confirm");
    assert!(read(&mut settings_cx).is_none());
    let selected = settings_window
        .read_with(&settings_cx, |settings, _| settings.selected_workspace)
        .expect("settings window");
    assert!(
        selected.is_some_and(|selected| selected != id),
        "the selection moves to a remaining workspace"
    );
}

/// Deleting the workspace of an open window closes that window rather than
/// leaving it to re-create the workspace on its next sync.
#[gpui::test]
fn deleting_an_open_workspace_from_settings_closes_its_window(cx: &mut gpui::TestAppContext) {
    let mut workspace = gitcomet_state::session::Workspace::new(Vec::new());
    workspace.custom_name = Some("Doomed".into());
    let id = workspace.id;
    let backend: std::sync::Arc<dyn gitcomet_core::services::GitBackend> =
        std::sync::Arc::new(TestBackend);
    let (store, events) = AppStore::new_test(std::sync::Arc::clone(&backend));
    let (main_view, cx) =
        cx.add_window_view(|window, cx| GitCometView::new(store, events, None, window, cx));
    let main_window = cx.update(|window, app| {
        crate::workspaces::initialize_for_test(app, vec![workspace.clone()]);
        crate::app::install_app_shortcuts_for_test(app, backend);
        let _ = window.draw(app);
        window.window_handle().window_id()
    });
    cx.update(|_window, app| {
        main_view.update(app, |view, cx| view.adopt_workspace(workspace, cx));
    });
    cx.run_until_parked();
    // A second main window, so the deleted one closes instead of going Home.
    cx.update(|_window, app| crate::app::open_new_empty_window(app));
    cx.update(|_window, app| open_settings_window(app));
    cx.run_until_parked();
    let settings_window = cx.update(|_window, app| {
        app.windows()
            .into_iter()
            .find_map(|window| window.downcast::<SettingsWindowView>())
            .expect("settings window should be open")
    });
    let mut settings_cx = gpui::VisualTestContext::from_window(*settings_window.deref(), cx);
    settings_cx.simulate_resize(size(px(SETTINGS_WINDOW_DEFAULT_WIDTH_PX), px(1400.0)));
    let _ = settings_window.update(&mut settings_cx, |settings, _window, cx| {
        settings.select_category(SettingsCategory::Workspaces, cx);
        settings.select_workspace(id, cx);
    });
    let click = |settings_cx: &mut gpui::VisualTestContext, selector: &'static str| {
        settings_cx.run_until_parked();
        settings_cx.update(|window, app| {
            let _ = window.draw(app);
        });
        let bounds = settings_cx
            .debug_bounds(selector)
            .unwrap_or_else(|| panic!("expected {selector} to be rendered"));
        settings_cx.simulate_click(bounds.center(), Modifiers::default());
        settings_cx.run_until_parked();
    };
    click(&mut settings_cx, "settings_window_workspace_delete");
    click(&mut settings_cx, "settings_window_workspace_delete_confirm");

    settings_cx.update(|_window, app| {
        assert!(crate::workspaces::workspace(app, id).is_none());
        assert!(
            app.windows()
                .iter()
                .all(|window| window.window_id() != main_window),
            "the workspace's window closes"
        );
        assert_eq!(
            app.windows()
                .iter()
                .filter(|window| window.downcast::<GitCometView>().is_some())
                .count(),
            1,
            "the other main window stays"
        );
    });
}

#[gpui::test]
fn opening_settings_to_a_workspace_selects_its_page_and_row(cx: &mut gpui::TestAppContext) {
    let first = gitcomet_state::session::Workspace::new(vec![PathBuf::from("/tmp/ws-link-a")]);
    let second = gitcomet_state::session::Workspace::new(vec![PathBuf::from("/tmp/ws-link-b")]);
    let (first_id, second_id) = (first.id, second.id);
    let (store, events) = AppStore::new_test(std::sync::Arc::new(TestBackend));
    let (_main_view, cx) =
        cx.add_window_view(|window, cx| GitCometView::new(store, events, None, window, cx));
    cx.update(|window, app| {
        crate::workspaces::initialize_for_test(app, vec![first, second]);
        let _ = window.draw(app);
    });

    let selection = |cx: &mut gpui::VisualTestContext| {
        cx.update(|_window, app| {
            let window = app
                .windows()
                .into_iter()
                .find_map(|window| window.downcast::<SettingsWindowView>())
                .expect("settings window");
            window
                .read_with(app, |view, _| {
                    (view.selected_category, view.selected_workspace)
                })
                .expect("readable settings window")
        })
    };

    cx.update(|_window, app| open_settings_window_to_workspace(app, second_id));
    cx.run_until_parked();
    assert_eq!(
        selection(cx),
        (SettingsCategory::Workspaces, Some(second_id))
    );

    // Already open on another page: the link still lands on the workspace.
    cx.update(|_window, app| {
        let window = app
            .windows()
            .into_iter()
            .find_map(|window| window.downcast::<SettingsWindowView>())
            .expect("settings window");
        let _ = window.update(app, |view, _window, cx| {
            view.select_category(SettingsCategory::Diff, cx);
        });
        open_settings_window_to_workspace(app, first_id);
    });
    cx.run_until_parked();
    assert_eq!(
        selection(cx),
        (SettingsCategory::Workspaces, Some(first_id))
    );
}

#[gpui::test]
fn new_workspace_button_opens_an_empty_window(cx: &mut gpui::TestAppContext) {
    let (store, events) = AppStore::new_test(std::sync::Arc::new(TestBackend));
    let (_main_view, cx) =
        cx.add_window_view(|window, cx| GitCometView::new(store, events, None, window, cx));
    cx.update(|window, app| {
        crate::app::install_app_shortcuts_for_test(app, std::sync::Arc::new(TestBackend));
        let _ = window.draw(app);
        open_settings_window(app);
    });
    cx.run_until_parked();
    let settings_window = cx.update(|_window, app| {
        app.windows()
            .into_iter()
            .find_map(|window| window.downcast::<SettingsWindowView>())
            .expect("settings window should be open")
    });
    let mut settings_cx = gpui::VisualTestContext::from_window(*settings_window.deref(), cx);
    let _ = settings_window.update(&mut settings_cx, |settings, _window, cx| {
        settings.select_category(SettingsCategory::Workspaces, cx);
    });
    settings_cx.run_until_parked();
    settings_cx.update(|window, app| {
        let _ = window.draw(app);
    });
    let count_views = |cx: &mut gpui::VisualTestContext| {
        cx.update(|_window, app| {
            app.windows()
                .into_iter()
                .filter(|window| window.downcast::<GitCometView>().is_some())
                .count()
        })
    };
    let before = count_views(&mut settings_cx);

    let button = settings_cx
        .debug_bounds("settings_window_workspace_new")
        .expect("New Workspace button");
    settings_cx.simulate_click(button.center(), Modifiers::default());
    settings_cx.run_until_parked();

    assert_eq!(count_views(&mut settings_cx), before + 1);
}

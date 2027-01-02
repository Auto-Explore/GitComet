use super::*;

fn open_app_menu(
    cx: &mut gpui::TestAppContext,
) -> (Entity<GitCometView>, &mut gpui::VisualTestContext) {
    let (store, events) = AppStore::new_test(Arc::new(TestBackend));
    let (view, cx) = GitCometView::open_test_window(cx, store, events);

    cx.update(|window, app| {
        view.update(app, |this, cx| {
            this.popover_host.update(cx, |host, cx| {
                host.open_popover_at(
                    PopoverKind::AppMenu,
                    gpui::point(gpui::px(120.0), gpui::px(72.0)),
                    window,
                    cx,
                );
            });
        });
    });
    cx.update(|window, app| {
        let _ = window.draw(app);
    });
    (view, cx)
}

#[gpui::test]
fn app_menu_lists_repository_settings_directly_after_global_settings(
    cx: &mut gpui::TestAppContext,
) {
    let (view, cx) = open_app_menu(cx);
    let global = cx.debug_bounds("app_menu_settings").unwrap();
    let repository = cx.debug_bounds("app_menu_repository_settings").unwrap();
    let workspace = cx.debug_bounds("app_menu_open_workspace").unwrap();
    assert!(global.bottom() <= repository.top() && repository.bottom() <= workspace.top());
    assert_settings_entries(cx, &view, true);
}

#[gpui::test]
fn app_menu_enables_repository_settings_for_the_active_checkout(cx: &mut gpui::TestAppContext) {
    let (view, cx) = app_menu_view_with_remotes(cx, Vec::new());
    assert_settings_entries(cx, &view, false);
}

fn assert_settings_entries(
    cx: &mut gpui::VisualTestContext,
    view: &Entity<GitCometView>,
    repository_disabled: bool,
) {
    cx.update(|_, app| {
        let host = view.read(app).popover_host.read(app);
        let model = super::super::app_menu::model(host);
        let pair = model.items.windows(2).find(|pair| {
            matches!(&pair[0], ContextMenuItem::Entry { label, disabled_reason: None, .. } if label.as_ref() == "Global Settings")
        }).unwrap();
        let ContextMenuItem::Entry { label, disabled_reason, action, .. } = &pair[1] else {
            panic!("expected Repository Settings after Global Settings");
        };
        assert_eq!(label.as_ref(), "Repository Settings");
        assert_eq!(disabled_reason.is_some(), repository_disabled);
        let ContextMenuAction::AppMenu(AppMenuAction::RepositorySettings { path }) = action.as_ref() else {
            panic!("expected the repository settings action");
        };
        assert_eq!(path.as_ref(), host.active_repo().map(|repo| &repo.spec.workdir));
    });
}

#[gpui::test]
fn app_menu_offers_close_window_rather_than_a_dismiss_entry(cx: &mut gpui::TestAppContext) {
    let (_view, cx) = open_app_menu(cx);

    assert!(
        cx.debug_bounds("app_menu_close_window").is_some(),
        "app menu should offer Close Window"
    );
    assert!(
        cx.debug_bounds("app_menu_quit").is_some(),
        "app menu should offer Quit"
    );
    assert!(
        cx.debug_bounds("app_menu_close").is_none(),
        "the old popover-dismiss entry should be gone"
    );
}

#[gpui::test]
fn app_menu_places_quit_after_close_window(cx: &mut gpui::TestAppContext) {
    let (_view, cx) = open_app_menu(cx);
    let close_window = cx
        .debug_bounds("app_menu_close_window")
        .expect("app menu should offer Close Window");
    let quit = cx
        .debug_bounds("app_menu_quit")
        .expect("app menu should offer Quit");

    assert!(
        quit.top() >= close_window.bottom(),
        "Quit should be the final row after Close Window"
    );
}

#[gpui::test]
fn app_menu_quit_waits_until_the_popover_update_finishes(cx: &mut gpui::TestAppContext) {
    let (view, cx) = open_app_menu(cx);
    let quit = cx
        .debug_bounds("app_menu_quit")
        .expect("app menu should offer Quit");

    cx.simulate_mouse_move(quit.center(), None, gpui::Modifiers::default());
    cx.simulate_mouse_down(
        quit.center(),
        gpui::MouseButton::Left,
        gpui::Modifiers::default(),
    );
    cx.simulate_mouse_up(
        quit.center(),
        gpui::MouseButton::Left,
        gpui::Modifiers::default(),
    );
    cx.run_until_parked();

    cx.update(|_window, app| {
        assert!(
            !view.read(app).popover_host.read(app).is_open(),
            "Quit should close the app menu without re-entering its PopoverHost update"
        );
    });
}

#[gpui::test]
fn app_menu_close_window_waits_until_the_popover_update_finishes(cx: &mut gpui::TestAppContext) {
    let (_view, cx) = open_app_menu(cx);
    let close_window = cx
        .debug_bounds("app_menu_close_window")
        .expect("app menu should offer Close Window");

    cx.simulate_mouse_move(close_window.center(), None, gpui::Modifiers::default());
    cx.simulate_mouse_down(
        close_window.center(),
        gpui::MouseButton::Left,
        gpui::Modifiers::default(),
    );
    cx.simulate_mouse_up(
        close_window.center(),
        gpui::MouseButton::Left,
        gpui::Modifiers::default(),
    );
    cx.run_until_parked();

    assert_eq!(
        cx.cx.update(|app| app.windows().len()),
        0,
        "Close Window should remove the window after releasing the PopoverHost update"
    );
}

#[gpui::test]
fn app_menu_hides_desktop_integration_on_unsupported_platforms(cx: &mut gpui::TestAppContext) {
    let (_view, cx) = open_app_menu(cx);

    let entry = cx.debug_bounds("app_menu_install_desktop");
    if cfg!(any(target_os = "linux", target_os = "freebsd")) {
        assert!(
            entry.is_some(),
            "desktop integration should be offered where it is implemented"
        );
    } else {
        assert!(
            entry.is_none(),
            "desktop integration should not render where it cannot run"
        );
    }
}

#[gpui::test]
fn app_menu_shortcuts_use_command_palette_keycaps(cx: &mut gpui::TestAppContext) {
    let (_view, cx) = open_app_menu(cx);

    let keys = cx
        .debug_bounds("shortcut_keycaps")
        .expect("app menu shortcut");
    assert_eq!(keys.size.height, gpui::px(16.));
}

#[gpui::test]
fn app_menu_owns_keyboard_focus_and_escape_dismisses_it(cx: &mut gpui::TestAppContext) {
    let (view, cx) = open_app_menu(cx);

    cx.update(|window, app| {
        let host = view.read(app).popover_host.read(app);
        assert!(
            host.context_menu_focus_handle.is_focused(window),
            "opening the app menu should move keyboard focus into the menu"
        );
        assert_eq!(
            host.context_menu_selected_ix,
            Some(0),
            "the first application action should be selected"
        );
    });

    simulate_key_press(cx, "tab");
    cx.update(|_window, app| {
        assert_eq!(
            view.read(app)
                .popover_host
                .read(app)
                .context_menu_selected_ix,
            Some(1),
            "Tab should select Clone repository"
        );
    });

    simulate_key_press(cx, "shift-tab");
    cx.update(|_window, app| {
        assert_eq!(
            view.read(app)
                .popover_host
                .read(app)
                .context_menu_selected_ix,
            Some(0),
            "Shift+Tab should select Open repository"
        );
    });

    simulate_key_press(cx, "escape");
    cx.update(|_window, app| {
        assert!(
            !view.read(app).popover_host.read(app).is_open(),
            "Escape should dismiss the app menu"
        );
    });
}

#[gpui::test]
fn app_menu_offers_the_reflog_panel(cx: &mut gpui::TestAppContext) {
    let (_view, cx) = open_app_menu(cx);

    let reflog = cx
        .debug_bounds("app_menu_show_reflog")
        .expect("app menu should offer Reflog");
    let locate = cx
        .debug_bounds("app_menu_locate_file")
        .expect("app menu should offer Show file in explorer");
    let apply_patch = cx
        .debug_bounds("app_menu_apply_patch")
        .expect("app menu should offer Apply patch");

    // Grouped with the other repository-scoped views, above the separator that
    // starts the file-operation block.
    assert!(
        reflog.top() >= locate.bottom(),
        "Reflog should follow the file-explorer entry"
    );
    assert!(
        reflog.bottom() <= apply_patch.top(),
        "Reflog should sit above Apply patch"
    );
}

#[gpui::test]
fn app_menu_offers_open_remote_beside_the_file_explorer(cx: &mut gpui::TestAppContext) {
    let (_view, cx) = open_app_menu(cx);
    let locate = cx
        .debug_bounds("app_menu_locate_file")
        .expect("app menu should offer Open in file explorer");
    let open_remote = cx
        .debug_bounds("app_menu_open_remote_in_browser")
        .expect("app menu should offer Open remote in web browser");
    let reflog = cx
        .debug_bounds("app_menu_show_reflog")
        .expect("app menu should offer Reflog");

    assert!(open_remote.top() >= locate.bottom());
    assert!(open_remote.bottom() <= reflog.top());
}

/// A view whose active repository has these remotes, with the app shortcuts
/// installed so a dispatched `OpenRemoteInBrowser` has somewhere to land.
fn app_menu_view_with_remotes(
    cx: &mut gpui::TestAppContext,
    remotes: Vec<gitcomet_core::domain::Remote>,
) -> (Entity<GitCometView>, &mut gpui::VisualTestContext) {
    app_menu_view_with(cx, Loadable::Ready(Arc::new(remotes)))
}

fn app_menu_view_with(
    cx: &mut gpui::TestAppContext,
    remotes: Loadable<Arc<Vec<gitcomet_core::domain::Remote>>>,
) -> (Entity<GitCometView>, &mut gpui::VisualTestContext) {
    let backend: Arc<dyn GitBackend> = Arc::new(TestBackend);
    let (store, events) = AppStore::new_test(Arc::clone(&backend));
    let (view, cx) = GitCometView::open_test_window(cx, store, events);
    let repo_id = RepoId(23);
    cx.update(|window, app| {
        crate::app::install_app_shortcuts_for_test(app, backend);
        view.update(app, |this, cx| {
            let mut repo = RepoState::new_opening(
                repo_id,
                gitcomet_core::domain::RepoSpec {
                    workdir: std::env::temp_dir().join("gitcomet_ui_test_app_menu_remote"),
                },
            );
            repo.open = Loadable::Ready(());
            repo.repository_mode = Some(gitcomet_core::domain::RepositoryMode::WorkingTree);
            repo.remotes = remotes;
            let state = Arc::new(AppState {
                repos: vec![repo],
                active_repo: Some(repo_id),
                ..AppState::test_default()
            });
            this.state = Arc::clone(&state);
            this.ui_model
                .update(cx, |model, cx| model.set_state(state, cx));
        });
        let _ = window.draw(app);
    });
    (view, cx)
}

fn open_remote_entry_disabled(
    cx: &mut gpui::VisualTestContext,
    view: &Entity<GitCometView>,
) -> Option<bool> {
    cx.update(|_window, app| {
        let host = view.read(app).popover_host.read(app);
        super::super::app_menu::model(host)
            .items
            .iter()
            .find_map(|item| match item {
                ContextMenuItem::Entry {
                    label,
                    disabled_reason,
                    ..
                } if label.as_ref() == crate::menu_labels::OPEN_REMOTE_IN_BROWSER => {
                    Some(disabled_reason.is_some())
                }
                _ => None,
            })
    })
}

fn web_remote(name: &str, url: &str) -> gitcomet_core::domain::Remote {
    gitcomet_core::domain::Remote {
        name: name.to_string(),
        url: Some(url.to_string()),
        default_branch: None,
    }
}

#[gpui::test]
fn app_menu_disables_open_remote_without_a_repository(cx: &mut gpui::TestAppContext) {
    let (view, cx) = open_app_menu(cx);
    assert_eq!(open_remote_entry_disabled(cx, &view), Some(true));
}

#[gpui::test]
fn app_menu_disables_open_remote_while_remotes_load(cx: &mut gpui::TestAppContext) {
    let (view, cx) = app_menu_view_with(cx, Loadable::Loading);
    assert_eq!(open_remote_entry_disabled(cx, &view), Some(true));
}

#[gpui::test]
fn app_menu_disables_open_remote_without_remotes(cx: &mut gpui::TestAppContext) {
    let (view, cx) = app_menu_view_with_remotes(cx, Vec::new());
    assert_eq!(open_remote_entry_disabled(cx, &view), Some(true));
}

#[gpui::test]
fn app_menu_open_remote_shows_the_chord(cx: &mut gpui::TestAppContext) {
    let (view, cx) = open_app_menu(cx);
    let shortcut = cx.update(|_window, app| {
        let host = view.read(app).popover_host.read(app);
        super::super::app_menu::model(host)
            .items
            .iter()
            .find_map(|item| match item {
                ContextMenuItem::Entry {
                    label, shortcut, ..
                } if label.as_ref() == crate::menu_labels::OPEN_REMOTE_IN_BROWSER => {
                    shortcut.clone()
                }
                _ => None,
            })
    });
    let expected = if cfg!(target_os = "macos") {
        "Cmd+K"
    } else {
        "Ctrl+K"
    };
    assert_eq!(shortcut.as_deref(), Some(expected));
}

#[gpui::test]
fn app_menu_disables_open_remote_without_a_web_page(cx: &mut gpui::TestAppContext) {
    let (view, cx) =
        app_menu_view_with_remotes(cx, vec![web_remote("origin", "/srv/git/repo.git")]);
    assert_eq!(open_remote_entry_disabled(cx, &view), Some(true));
}

#[gpui::test]
fn app_menu_enables_open_remote_with_a_web_page(cx: &mut gpui::TestAppContext) {
    let (view, cx) = app_menu_view_with_remotes(
        cx,
        vec![web_remote("origin", "git@github.com:org/repo.git")],
    );
    assert_eq!(open_remote_entry_disabled(cx, &view), Some(false));
}

#[gpui::test]
fn app_menu_open_remote_hands_off_to_the_remote_picker(cx: &mut gpui::TestAppContext) {
    // Two web remotes, so the click can only open the picker, never a browser.
    let (view, cx) = app_menu_view_with_remotes(
        cx,
        vec![
            web_remote("origin", "git@github.com:org/repo.git"),
            web_remote("upstream", "https://gitlab.com/upstream/repo.git"),
        ],
    );
    cx.update(|window, app| {
        view.update(app, |this, cx| {
            this.popover_host.update(cx, |host, cx| {
                host.open_popover_at(
                    PopoverKind::AppMenu,
                    gpui::point(gpui::px(120.0), gpui::px(72.0)),
                    window,
                    cx,
                );
            });
        });
        let _ = window.draw(app);
    });

    let center = cx
        .debug_bounds("app_menu_open_remote_in_browser")
        .expect("expected the Open remote row")
        .center();
    cx.simulate_mouse_move(center, None, gpui::Modifiers::default());
    cx.simulate_mouse_down(center, gpui::MouseButton::Left, gpui::Modifiers::default());
    cx.simulate_mouse_up(center, gpui::MouseButton::Left, gpui::Modifiers::default());
    cx.run_until_parked();

    let picker = PopoverKind::remote(RepoId(23), RemotePopoverKind::OpenInBrowserMenu);
    cx.update(|_window, app| {
        assert!(
            view.read(app).popover_host.read(app).is_kind_open(&picker),
            "the app menu row should open the remote picker in its place"
        );
    });
}

#[gpui::test]
fn app_menu_update_check_runs_an_extensions_own_check(cx: &mut gpui::TestAppContext) {
    use gitcomet_extension_api::{Extension, ExtensionId, Registrar, Registry};
    use std::cell::Cell;
    use std::rc::Rc;

    struct Updating(Rc<Cell<usize>>);
    impl Extension for Updating {
        fn id(&self) -> ExtensionId {
            ExtensionId::new("com.example.updating").unwrap()
        }
        fn register(&self, registrar: &mut Registrar) {
            let checked = self.0.clone();
            registrar.update_check(
                "updates",
                Rc::new(move |_, _, _| checked.set(checked.get() + 1)),
            );
        }
    }
    let checked = Rc::new(Cell::new(0));
    cx.update(|app| {
        let registry = Registry::build(vec![Box::new(Updating(checked.clone()))]).unwrap();
        crate::view::extension_host::install(registry, app);
    });
    let (_view, cx) = open_app_menu(cx);
    let row = cx
        .debug_bounds("app_menu_check_for_updates")
        .expect("app menu should offer Check for updates")
        .center();
    assert_eq!(checked.get(), 0, "opening the menu checks nothing");
    cx.simulate_mouse_move(row, None, gpui::Modifiers::default());
    cx.simulate_mouse_down(row, gpui::MouseButton::Left, gpui::Modifiers::default());
    cx.simulate_mouse_up(row, gpui::MouseButton::Left, gpui::Modifiers::default());
    cx.run_until_parked();

    assert_eq!(checked.get(), 1);
}

#[gpui::test]
fn app_menu_places_update_check_immediately_after_apply_patch(cx: &mut gpui::TestAppContext) {
    let (_view, cx) = open_app_menu(cx);
    let apply_patch = cx
        .debug_bounds("app_menu_apply_patch")
        .expect("app menu should offer Apply patch");
    let update_check = cx
        .debug_bounds("app_menu_check_for_updates")
        .expect("app menu should offer Check for updates");

    assert!(
        update_check.top() >= apply_patch.bottom(),
        "Check for updates should immediately follow Apply patch"
    );
}

#[gpui::test]
fn app_menu_disables_update_check_when_environment_override_is_present(
    cx: &mut gpui::TestAppContext,
) {
    let (view, cx) = open_app_menu(cx);
    cx.update(|_window, app| {
        let host = view.read(app).popover_host.read(app);
        let reason = Some("GITCOMET_NO_UPDATE_CHECK disables update checks.");
        let model = super::super::app_menu::model_with_update_checks_disabled(host, reason);
        let ix = model
            .items
            .iter()
            .position(|item| match item {
                ContextMenuItem::Entry { label, .. } => {
                    label.as_ref() == crate::menu_labels::CHECK_FOR_UPDATES
                }
                _ => false,
            })
            .unwrap();
        assert!(!model.is_selectable(ix));
        assert_eq!(model.tooltip(ix).map(AsRef::as_ref), reason);
    });
}

#[gpui::test]
fn app_menu_zoom_in_zooms_only_this_window(cx: &mut gpui::TestAppContext) {
    let (_view, cx) = open_app_menu(cx);
    cx.update(|window, app| {
        crate::app::install_app_shortcuts_for_test(app, Arc::new(TestBackend));
        let _ = window.draw(app);
    });
    for selector in [
        "app_menu_zoom_in",
        "app_menu_zoom_out",
        "app_menu_reset_zoom",
    ] {
        assert!(cx.debug_bounds(selector).is_some(), "expected {selector}");
    }
    let before = cx.update(|_window, app| crate::ui_scale::current(app).percent);

    let center = cx
        .debug_bounds("app_menu_zoom_in")
        .expect("zoom in")
        .center();
    cx.simulate_click(center, gpui::Modifiers::default());
    cx.run_until_parked();

    let (after, own_zoom, default) = cx.update(|window, app| {
        (
            crate::ui_scale::current(app).percent,
            crate::ui_scale::window_override(app, window.window_handle().window_id()),
            crate::ui_scale::default_percent(app),
        )
    });
    assert!(
        after > before,
        "Zoom In should raise the scale ({before}% -> {after}%)"
    );
    assert_eq!(own_zoom, Some(after), "the zoom belongs to this window");
    assert_eq!(default, before, "the default UI scale is untouched");
    cx.update(|window, app| {
        crate::ui_scale::set_window_percent(app, window.window_handle().window_id(), None);
    });
}

/// Switching away from the window clears focus and leaves the menu open. Tab
/// then gives the keyboard back to the menu, not to a control it covers.
#[gpui::test]
fn app_menu_takes_the_keyboard_back_on_tab(cx: &mut gpui::TestAppContext) {
    let (view, cx) = open_app_menu(cx);
    cx.update(|window, app| {
        crate::app::bind_text_input_keys_for_test(app);
        window.activate();
    });
    cx.run_until_parked();
    cx.update(|window, app| {
        assert!(window.is_window_active());
        window.blur(app);
        let _ = window.draw(app);
    });
    let selected = |cx: &mut gpui::VisualTestContext| {
        cx.update(|_window, app| {
            view.read(app)
                .popover_host
                .read(app)
                .context_menu_selected_ix
        })
    };
    let before = selected(cx);

    cx.simulate_keystrokes("tab");
    cx.run_until_parked();
    cx.update(|window, app| {
        let _ = window.draw(app);
    });
    cx.update(|window, app| {
        let host = view.read(app).popover_host.read(app);
        assert!(
            host.tab_scope.contains_focused(window, app),
            "Tab moves focus into the menu's popover, got {:?}",
            window.focused(app)
        );
        assert!(host.is_open());
    });

    simulate_key_press(cx, "down");
    assert_ne!(selected(cx), before, "the arrows walk the menu again");
    // A menu keeps Tab: it walks the selection rather than moving focus.
    let walked = selected(cx);
    simulate_key_press(cx, "tab");
    assert_ne!(selected(cx), walked, "Tab walks the menu");
    simulate_key_press(cx, "shift-tab");
    assert_eq!(selected(cx), walked, "Shift-Tab walks back");
    simulate_key_press(cx, "escape");
    cx.update(|_window, app| {
        assert!(!view.read(app).popover_host.read(app).is_open());
    });
}

#[gpui::test]
fn app_menu_starts_with_the_rows_of_the_add_repository_menu(cx: &mut gpui::TestAppContext) {
    fn rows(model: &ContextMenuModel) -> Vec<(SharedString, Option<SharedString>)> {
        model
            .items
            .iter()
            .map_while(|item| match item {
                ContextMenuItem::Entry {
                    label, shortcut, ..
                } => Some((label.clone(), shortcut.clone())),
                _ => None,
            })
            .collect()
    }
    let (view, cx) = open_app_menu(cx);
    let app_menu =
        cx.update(|_, app| super::super::app_menu::model(view.read(app).popover_host.read(app)));
    let expected = rows(&super::super::add_repo_menu::model());
    assert_eq!(expected.len(), 3);
    assert_eq!(rows(&app_menu), expected);
}

/// Opens the clone prompt from the title bar's app menu, as a user does.
/// macOS has these rows in its menu bar, and no app menu button.
#[cfg(not(target_os = "macos"))]
fn click_clone_in_app_menu(cx: &mut gpui::VisualTestContext, view: &Entity<GitCometView>) {
    for control in ["app_menu", "app_menu_clone"] {
        let bounds = cx.debug_bounds(control).expect(control);
        cx.simulate_click(bounds.center(), gpui::Modifiers::default());
        crate::view::test_support::redraw(cx);
    }
    cx.update(|_, app| {
        let host = view.read(app).popover_host.read(app);
        assert_eq!(host.popover_kind_for_tests(), Some(PopoverKind::CloneRepo));
    });
}

#[cfg(not(target_os = "macos"))]
#[gpui::test]
fn app_menu_clone_row_opens_the_clone_prompt_clear_of_the_title_bar(cx: &mut gpui::TestAppContext) {
    let (store, events) = AppStore::new_test(Arc::new(TestBackend));
    let (view, cx) = GitCometView::open_test_window(cx, store, events);
    crate::view::test_support::redraw(cx);
    click_clone_in_app_menu(cx, &view);
    let prompt = cx.debug_bounds("app_popover").expect("the prompt is open");
    cx.update(|window, _| {
        assert!(prompt.top() >= crate::kit::window_chrome::TITLE_BAR_HEIGHT);
        let off_center = prompt.center().x - window.viewport_size().width / 2.0;
        assert!(off_center.abs() <= gpui::px(1.0), "{prompt:?}");
    });
}

/// A keyboard shortcut does nothing in either state, but a click must.
#[cfg(not(target_os = "macos"))]
#[gpui::test]
fn app_menu_clone_row_works_where_a_shortcut_would_not(cx: &mut gpui::TestAppContext) {
    let (store, events) = AppStore::new_test(Arc::new(TestBackend));
    let (view, cx) = GitCometView::open_test_window(cx, store, events);
    crate::view::test_support::redraw(cx);

    // AltGr+Q is "@" on a German layout, which Windows reports as Ctrl+Alt+Q.
    cx.update(|window, app| {
        window.dispatch_keystroke(
            gpui::Keystroke {
                modifiers: gpui::Modifiers {
                    control: true,
                    alt: true,
                    ..Default::default()
                },
                key: "q".into(),
                key_char: Some("@".into()),
            },
            app,
        );
        assert!(view.read(app).keystroke_types_character);
    });
    click_clone_in_app_menu(cx, &view);
    cx.simulate_keystrokes("escape");
    cx.update(|_, app| assert!(!view.read(app).keystroke_types_character));

    cx.update(|_, app| {
        view.update(app, |this, cx| {
            this.popover_host
                .update(cx, |host, cx| host.close_popover(cx));
            this.set_sidebar_collapsed(true, cx);
            this.open_sidebar_collapsed_popover(CollapsedSidebarSection::Files, cx);
        });
    });
    crate::view::tests::finish_pane_transitions(cx, &view);
    cx.update(|_, app| assert!(view.read(app).background_hovers_blocked(app)));
    click_clone_in_app_menu(cx, &view);
}

#[gpui::test]
fn app_menu_cannot_add_a_repository_without_git(cx: &mut gpui::TestAppContext) {
    use gitcomet_core::process::{GitExecutableAvailability, GitRuntimeState};

    let (view, cx) = open_app_menu(cx);
    let mut reasons = Vec::new();
    for availability in [
        GitExecutableAvailability::Checking,
        GitExecutableAvailability::Unavailable {
            detail: "missing".into(),
        },
    ] {
        let mut state = AppState::test_default();
        state.git_runtime = GitRuntimeState {
            availability,
            ..GitRuntimeState::default()
        };
        cx.update(|_, app| {
            view.update(app, |this, cx| {
                crate::view::panels::tests::push_test_state(this, Arc::new(state), cx);
            });
        });
        crate::view::test_support::redraw(cx);
        for row in ["app_menu_open", "app_menu_clone", "app_menu_init"] {
            let bounds = cx.debug_bounds(row).expect(row);
            cx.simulate_click(bounds.center(), gpui::Modifiers::default());
            crate::view::test_support::redraw(cx);
            cx.update(|_, app| {
                let host = view.read(app).popover_host.read(app);
                assert_eq!(host.popover_kind_for_tests(), Some(PopoverKind::AppMenu));
            });
        }
        reasons.push(cx.update(|_, app| {
            let host = view.read(app).popover_host.read(app);
            host.repository_entry_blocked_reason()
        }));
    }
    assert_eq!(
        reasons,
        [
            Some("Checking Git. Try again in a moment."),
            Some("Choose a Git executable in Global Settings first."),
        ]
    );
}

#[gpui::test]
fn app_menu_search_repositories_opens_the_search_panel(cx: &mut gpui::TestAppContext) {
    let (view, cx) = app_menu_view_with_remotes(cx, Vec::new());
    cx.update(|window, app| {
        view.update(app, |this, cx| {
            this.popover_host.update(cx, |host, cx| {
                host.open_popover_at(
                    PopoverKind::AppMenu,
                    gpui::point(gpui::px(120.0), gpui::px(72.0)),
                    window,
                    cx,
                );
            });
        });
        let _ = window.draw(app);
    });

    let center = cx
        .debug_bounds("app_menu_search_repositories")
        .expect("app menu should offer Search repositories")
        .center();
    cx.simulate_mouse_move(center, None, gpui::Modifiers::default());
    cx.simulate_mouse_down(center, gpui::MouseButton::Left, gpui::Modifiers::default());
    cx.simulate_mouse_up(center, gpui::MouseButton::Left, gpui::Modifiers::default());
    cx.run_until_parked();

    cx.update(|_window, app| {
        assert!(
            view.read(app)
                .popover_host
                .read(app)
                .is_kind_open(&PopoverKind::RepoSearch),
            "the app menu row should open Search repositories"
        );
    });
}

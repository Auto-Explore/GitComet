use super::*;

use crate::kit::components::Shortcut;

fn push_entry(
    items: &mut Vec<ContextMenuItem>,
    debug_selectors: &mut FxHashMap<usize, SharedString>,
    debug_selector: &'static str,
    label: &'static str,
    shortcut: Shortcut,
    disabled_reason: Option<&'static str>,
    action: AppMenuAction,
) {
    let ix = items.len();
    items.push(ContextMenuItem::Entry {
        label: label.into(),
        icon: None,
        shortcut: shortcut.label().map(SharedString::from),
        disabled_reason: disabled_reason.map(Into::into),
        action: Box::new(ContextMenuAction::AppMenu(action)),
    });
    debug_selectors.insert(ix, debug_selector.into());
}

fn push_workspace_overview_entry(
    this: &PopoverHost,
    items: &mut Vec<ContextMenuItem>,
    debug_selectors: &mut FxHashMap<usize, SharedString>,
) {
    let reason = this.state.repos.is_empty();
    push_entry(
        items,
        debug_selectors,
        "app_menu_workspace_overview",
        crate::menu_labels::WORKSPACE_OVERVIEW,
        Shortcut::None,
        reason.then_some(workspace_overview::NO_REPOSITORIES),
        AppMenuAction::WorkspaceOverview,
    );
}

fn push_settings_entries(
    items: &mut Vec<ContextMenuItem>,
    debug_selectors: &mut FxHashMap<usize, SharedString>,
    active_repo: Option<&RepoState>,
) {
    let settings_path = active_repo
        .and_then(crate::view::settings_window::repository::menu_path)
        .map(std::path::Path::to_owned);
    push_entry(
        items,
        debug_selectors,
        "app_menu_settings",
        crate::menu_labels::GLOBAL_SETTINGS,
        Shortcut::Secondary(","),
        None,
        AppMenuAction::Settings,
    );
    push_entry(
        items,
        debug_selectors,
        "app_menu_repository_settings",
        crate::menu_labels::REPOSITORY_SETTINGS,
        Shortcut::None,
        settings_path
            .is_none()
            .then_some("Open a repository and wait for it to finish loading."),
        AppMenuAction::RepositorySettings {
            path: settings_path,
        },
    );
}

/// The "+" menu's rows, for people who look for them behind the logo. Without
/// icons, like the rest of this menu, which starts with them. A gated window
/// hides the "+" button but keeps this menu, so here they can be disabled.
fn add_repository_entries(
    blocked_reason: Option<&'static str>,
) -> (Vec<ContextMenuItem>, FxHashMap<usize, SharedString>) {
    let mut items = Vec::new();
    let mut debug_selectors = FxHashMap::default();
    for entry in add_repo_menu::ENTRIES {
        debug_selectors.insert(items.len(), format!("app_menu_{}", entry.id).into());
        items.push(ContextMenuItem::Entry {
            label: entry.label.into(),
            icon: None,
            shortcut: entry.shortcut.label().map(SharedString::from),
            disabled_reason: blocked_reason.map(Into::into),
            action: Box::new(ContextMenuAction::AppMenu(AppMenuAction::Command(
                entry.command,
            ))),
        });
    }
    items.push(ContextMenuItem::Separator);
    (items, debug_selectors)
}

fn push_zoom_entries(
    items: &mut Vec<ContextMenuItem>,
    debug_selectors: &mut FxHashMap<usize, SharedString>,
) {
    for (debug_selector, label, shortcut, action) in [
        ("app_menu_zoom_in", "Zoom In", "=", AppMenuAction::ZoomIn),
        ("app_menu_zoom_out", "Zoom Out", "-", AppMenuAction::ZoomOut),
        (
            "app_menu_reset_zoom",
            "Reset Zoom",
            "0",
            AppMenuAction::ResetZoom,
        ),
    ] {
        push_entry(
            items,
            debug_selectors,
            debug_selector,
            label,
            Shortcut::Secondary(shortcut),
            None,
            action,
        );
    }
}

pub(super) fn model(this: &PopoverHost) -> ContextMenuModel {
    model_with_update_checks_disabled(
        this,
        crate::view::manual_update_check_disabled_reason(this.extension_update_check),
    )
}

pub(super) fn model_with_update_checks_disabled(
    this: &PopoverHost,
    update_check_reason: Option<&'static str>,
) -> ContextMenuModel {
    let active_repo = this.active_repo();
    let active_repo_id = active_repo.map(|repo| repo.id);
    let external_editor_configured = this.external_editor_available();
    let show_command_palette = command_palette_available(this.root_view_mode);

    let (mut items, mut debug_selectors) =
        add_repository_entries(this.repository_entry_blocked_reason());

    if show_command_palette {
        push_entry(
            &mut items,
            &mut debug_selectors,
            "app_menu_command_palette",
            crate::menu_labels::COMMAND_PALETTE,
            Shortcut::Secondary("P"),
            None,
            AppMenuAction::CommandPalette,
        );
    }
    push_settings_entries(&mut items, &mut debug_selectors, active_repo);
    push_entry(
        &mut items,
        &mut debug_selectors,
        "app_menu_open_workspace",
        crate::menu_labels::OPEN_WORKSPACE,
        Shortcut::Secondary("Shift+R"),
        None,
        AppMenuAction::OpenWorkspace,
    );
    push_workspace_overview_entry(this, &mut items, &mut debug_selectors);
    if external_editor_configured {
        push_entry(
            &mut items,
            &mut debug_selectors,
            "app_menu_open_in_code_editor",
            crate::menu_labels::OPEN_IN_CODE_EDITOR,
            Shortcut::Secondary("Shift+E"),
            active_repo.is_none().then_some(OPEN_REPO_REASON),
            AppMenuAction::OpenInCodeEditor {
                path: active_repo.map(|repo| repo.spec.workdir.clone()),
            },
        );
    }

    // Placed with the other file actions rather than up by the palette: the two
    // are about the file on screen, and the entries above are app-wide.
    let can_locate = active_repo.and_then(RepoState::open_file_path).is_some();
    push_entry(
        &mut items,
        &mut debug_selectors,
        "app_menu_locate_file",
        crate::menu_labels::OPEN_IN_FILE_EXPLORER,
        Shortcut::Secondary("Shift+L"),
        (!can_locate).then_some("Open a file in this repository first."),
        AppMenuAction::LocateFileInExplorer,
    );
    let remote_blocker = active_repo.map_or(Some(OPEN_REPO_REASON), |repo| {
        remote_web_request(repo).unavailable_reason()
    });
    push_entry(
        &mut items,
        &mut debug_selectors,
        "app_menu_open_remote_in_browser",
        crate::menu_labels::OPEN_REMOTE_IN_BROWSER,
        Shortcut::Secondary("K"),
        remote_blocker,
        AppMenuAction::OpenRemoteInBrowser,
    );

    // Sits with the other repository-scoped views rather than the app-wide rows
    // above: it opens a panel about *this* repo's history.
    push_entry(
        &mut items,
        &mut debug_selectors,
        "app_menu_show_reflog",
        "Reflog",
        Shortcut::None,
        active_repo_id.is_none().then_some(OPEN_REPO_REASON),
        AppMenuAction::ShowReflog {
            repo_id: active_repo_id,
        },
    );

    items.push(ContextMenuItem::Separator);
    push_entry(
        &mut items,
        &mut debug_selectors,
        "app_menu_apply_patch",
        crate::menu_labels::APPLY_PATCH,
        Shortcut::None,
        active_repo_id.is_none().then_some(OPEN_REPO_REASON),
        AppMenuAction::ApplyPatch {
            repo_id: active_repo_id,
        },
    );
    push_entry(
        &mut items,
        &mut debug_selectors,
        "app_menu_check_for_updates",
        crate::menu_labels::CHECK_FOR_UPDATES,
        Shortcut::None,
        update_check_reason,
        AppMenuAction::CheckForUpdates,
    );
    items.push(ContextMenuItem::Separator);

    if !this.extension_app_menu.is_empty() {
        for entry in this.extension_app_menu.iter() {
            debug_selectors.insert(
                items.len(),
                format!("app_menu_extension_{}", entry.id).into(),
            );
            items.push(ContextMenuItem::Entry {
                label: entry.label.clone(),
                icon: None,
                shortcut: None,
                disabled_reason: (entry.requires_repository && active_repo_id.is_none())
                    .then_some(OPEN_REPO_REASON.into()),
                action: Box::new(ContextMenuAction::AppMenu(
                    AppMenuAction::ExtensionCommand {
                        id: entry.id.clone(),
                    },
                )),
            });
        }
        items.push(ContextMenuItem::Separator);
    }

    push_zoom_entries(&mut items, &mut debug_selectors);
    items.push(ContextMenuItem::Separator);

    // Only platforms with a real desktop-entry story get the row at all; a
    // permanently inert entry is noise everywhere else.
    #[cfg(any(target_os = "linux", target_os = "freebsd"))]
    push_entry(
        &mut items,
        &mut debug_selectors,
        "app_menu_install_desktop",
        "Install desktop integration",
        Shortcut::None,
        None,
        AppMenuAction::InstallDesktopIntegration,
    );

    push_entry(
        &mut items,
        &mut debug_selectors,
        "app_menu_close_window",
        "Close Window",
        Shortcut::Secondary("Shift+W"),
        None,
        AppMenuAction::CloseWindow,
    );
    push_entry(
        &mut items,
        &mut debug_selectors,
        "app_menu_quit",
        "Quit",
        Shortcut::Secondary("Q"),
        None,
        AppMenuAction::Quit,
    );

    ContextMenuModel::new(items).with_entry_debug_selectors(debug_selectors)
}

pub(super) fn activate(
    this: &mut PopoverHost,
    action: AppMenuAction,
    window: &mut Window,
    cx: &mut gpui::Context<PopoverHost>,
) {
    match action {
        AppMenuAction::Command(command) => {
            this.close_popover_and_restore_focus(window, cx);
            // Deferred: a command can open a popover, which updates this host
            // again.
            this.root_view
                .defer_window_request(RootRequest::RunCommand(command), window, cx);
        }
        AppMenuAction::CommandPalette => {
            this.close_popover_and_restore_focus(window, cx);
            window.dispatch_action(Box::new(ToggleCommandPalette), cx);
        }
        AppMenuAction::LocateFileInExplorer => {
            this.close_popover_and_restore_focus(window, cx);
            let _ = this
                .root_view
                .request(RootRequest::LocateOpenFileInExplorer, None, cx);
        }
        AppMenuAction::OpenRemoteInBrowser => {
            this.close_popover_and_restore_focus(window, cx);
            // Dispatched, not called: this runs inside the host's update, and
            // opening the picker would update the host again.
            window.dispatch_action(Box::new(crate::view::OpenRemoteInBrowser), cx);
        }
        AppMenuAction::Settings => {
            this.close_popover_and_restore_focus(window, cx);
            cx.defer(crate::view::open_settings_window);
        }
        AppMenuAction::RepositorySettings { path } => {
            this.close_popover_and_restore_focus(window, cx);
            if let Some(path) = path {
                let origin = window.window_handle();
                cx.defer(move |cx| SettingsDestination::Repository(path).open(origin, cx));
            }
        }
        AppMenuAction::ZoomIn | AppMenuAction::ZoomOut | AppMenuAction::ResetZoom => {
            this.close_popover_and_restore_focus(window, cx);
            let action: Box<dyn gpui::Action> = match action {
                AppMenuAction::ZoomIn => Box::new(crate::app::IncreaseUiScale),
                AppMenuAction::ZoomOut => Box::new(crate::app::DecreaseUiScale),
                _ => Box::new(crate::app::ResetUiScale),
            };
            window.dispatch_action(action, cx);
        }
        AppMenuAction::WorkspaceOverview => {
            this.open_popover_centered(PopoverKind::WorkspaceOverview, window, cx);
        }
        AppMenuAction::OpenWorkspace => {
            this.close_popover_and_restore_focus(window, cx);
            // Dispatched: opening the chooser updates this host again.
            window.dispatch_action(Box::new(crate::app::OpenWorkspace), cx);
        }
        AppMenuAction::OpenInCodeEditor { path } => {
            if let Some(path) = path {
                let _ = this
                    .root_view
                    .request(RootRequest::OpenInExternalEditor(path), None, cx);
            }
            this.close_popover_and_restore_focus(window, cx);
        }
        AppMenuAction::ShowReflog { repo_id } => {
            this.close_popover_and_restore_focus(window, cx);
            let Some(repo_id) = repo_id else {
                return;
            };
            let _ = this
                .root_view
                .request(RootRequest::OpenReflogPanel(repo_id), None, cx);
        }
        AppMenuAction::ApplyPatch { repo_id } => {
            let Some(repo_id) = repo_id else {
                return;
            };
            cx.stop_propagation();
            this.close_popover_and_restore_focus(window, cx);
            let view = cx.weak_entity();
            let rx = cx.prompt_for_paths(gpui::PathPromptOptions {
                files: true,
                directories: false,
                multiple: false,
                prompt: Some("Select patch file".into()),
                directory: None,
            });
            window
                .spawn(cx, async move |cx| {
                    let paths = match rx.await {
                        Ok(Ok(Some(paths))) => paths,
                        Ok(Ok(None)) | Ok(Err(_)) | Err(_) => return,
                    };
                    let Some(patch) = paths.into_iter().next() else {
                        return;
                    };
                    let _ = view.update(cx, |this, cx| {
                        this.store.dispatch(Msg::ApplyPatch { repo_id, patch });
                        cx.notify();
                    });
                })
                .detach();
        }
        AppMenuAction::CheckForUpdates => {
            this.close_popover_and_restore_focus(window, cx);
            let _ = this
                .root_view
                .request(RootRequest::CheckForUpdates, None, cx);
        }
        #[cfg(any(target_os = "linux", target_os = "freebsd"))]
        AppMenuAction::InstallDesktopIntegration => {
            this.install_linux_desktop_integration(cx);
            this.close_popover_and_restore_focus(window, cx);
        }
        AppMenuAction::Quit => {
            this.close_popover_and_restore_focus(window, cx);
            // The quit scan asks every root view whether its unsaved-edits
            // dialog is open. This callback still owns PopoverHost's update
            // lease, so let it unwind before the scan can read this host.
            cx.defer(crate::app::quit_app_or_warn);
        }
        AppMenuAction::ExtensionCommand { id } => {
            this.close_popover_and_restore_focus(window, cx);
            let _ = this.root_view.request(
                RootRequest::RunExtensionCommand {
                    id: id.to_string(),
                    repo: None,
                },
                None,
                cx,
            );
        }
        AppMenuAction::CloseWindow => {
            this.close_popover_and_restore_focus(window, cx);
            // Closing performs the same unsaved-edits query as quitting and
            // therefore must also run after this PopoverHost update finishes.
            let window_id = window.window_handle().window_id();
            cx.defer(move |cx| crate::app::close_window_by_id_or_warn(cx, window_id));
        }
    }
}

//! Application menus: the macOS menu bar and recent repositories.

use super::*;
#[cfg(any(test, target_os = "macos"))]
use gitcomet_state::model::RepoState;

#[cfg(any(test, target_os = "macos"))]
#[derive(Clone, Copy, Default, PartialEq, Eq)]
pub(crate) struct RepositoryMenuState {
    bare: bool,
    can_open_settings: bool,
}

#[cfg(any(test, target_os = "macos"))]
impl RepositoryMenuState {
    pub(crate) fn new(repo: Option<&RepoState>) -> Self {
        Self {
            bare: repo.is_some_and(RepoState::is_bare),
            can_open_settings: repo
                .and_then(crate::view::settings_window::repository::menu_path)
                .is_some(),
        }
    }
}

#[cfg(target_os = "macos")]
#[derive(Clone, Debug, PartialEq, Eq, Deserialize, JsonSchema, Action)]
#[action(namespace = app_menu)]
#[serde(deny_unknown_fields)]
pub(super) struct OpenRecentRepository {
    pub(super) storage_key: String,
}

#[cfg(target_os = "macos")]
pub(super) fn install_macos_app_menu(cx: &mut App, backend: Arc<dyn GitBackend>) {
    let recent_repo_backend = Arc::clone(&backend);
    cx.on_action(move |recent: &OpenRecentRepository, cx| {
        let path = session::path_from_storage_key(&recent.storage_key);
        let backend = Arc::clone(&recent_repo_backend);
        cx.defer(move |cx| {
            open_repository_in_existing_or_new_window(cx, backend, path);
        });
    });

    cx.on_action(|_: &OpenRepositorySettings, cx| {
        let Some(window) = find_normal_gitcomet_window(cx) else {
            return;
        };
        let path = window.view.read_with(cx, |view, _| {
            view.active_repo()
                .and_then(crate::view::settings_window::repository::menu_path)
                .map(Path::to_owned)
        });
        if let Ok(Some(path)) = path {
            cx.defer(move |cx| {
                crate::view::settings_window::repository::open(path, window.handle, cx)
            });
        }
    });

    cx.on_action(|_: &ApplyPatch, cx| {
        cx.defer(prompt_apply_patch);
    });

    cx.on_action(|_: &CheckForUpdates, cx| {
        let _ = check_for_updates_in_active_or_existing_normal_window(cx);
    });

    let clone_backend = Arc::clone(&backend);
    cx.on_action(move |_: &CloneRepository, cx| {
        let backend = Arc::clone(&clone_backend);
        cx.defer(move |cx| open_clone_repository_in_existing_or_new_window(cx, backend));
    });

    let initialize_backend = Arc::clone(&backend);
    cx.on_action(move |_: &InitializeRepository, cx| {
        let backend = Arc::clone(&initialize_backend);
        cx.defer(move |cx| prompt_initialize_repository_in_existing_or_new_window(cx, backend));
    });

    refresh_macos_app_menus(cx);
}

#[cfg(target_os = "macos")]
fn normal_window_repository(cx: &mut App) -> RepositoryMenuState {
    find_normal_gitcomet_window(cx)
        .and_then(|window| {
            window
                .view
                .read_with(cx, |view, _| RepositoryMenuState::new(view.active_repo()))
                .ok()
        })
        .unwrap_or_default()
}

#[cfg(target_os = "macos")]
pub(super) fn normal_window_repository_is_bare(cx: &mut App) -> bool {
    normal_window_repository(cx).bare
}

#[cfg(target_os = "macos")]
pub(super) fn macos_app_menus(cx: &mut App) -> Vec<Menu> {
    let repository = normal_window_repository(cx);
    let mut menus = macos_app_menus_with_options(
        crate::external_editor::configured_setting().is_some(),
        find_normal_gitcomet_window(cx).is_some(),
        repository,
        crate::view::extension_host::provides_update_check(cx),
        recent_repo_menu_items(cx),
    );
    let extension_items = crate::view::extension_host::macos_menu_items(repository.bare, cx);
    if !extension_items.is_empty()
        && let Some(file) = menus.get_mut(1)
    {
        // Above the Close group (separator, Close, Close Window), which stays last.
        let at = file.items.len().saturating_sub(3);
        file.items.splice(
            at..at,
            std::iter::once(MenuItem::separator()).chain(extension_items),
        );
    }
    menus
}

/// The menus as they look with a normal window open, so the tests that care
/// about the external-editor item do not have to restate that half.
#[cfg(test)]
pub(super) fn macos_app_menus_with_external_editor(external_editor_configured: bool) -> Vec<Menu> {
    macos_app_menus_with_options(
        external_editor_configured,
        true,
        RepositoryMenuState {
            bare: false,
            can_open_settings: true,
        },
        false,
        Vec::new(),
    )
}

#[cfg(any(test, target_os = "macos"))]
pub(super) fn macos_app_menus_with_options(
    external_editor_configured: bool,
    normal_window_available: bool,
    repository: RepositoryMenuState,
    extension_update_check: bool,
    recent_repo_items: Vec<MenuItem>,
) -> Vec<Menu> {
    let mut file_items = vec![
        MenuItem::action("New Window", NewWindow),
        MenuItem::separator(),
        MenuItem::action(crate::menu_labels::OPEN_REPOSITORY, OpenRepository),
        MenuItem::action(crate::menu_labels::CLONE_REPOSITORY, CloneRepository),
        MenuItem::action(
            crate::menu_labels::INITIALIZE_REPOSITORY,
            InitializeRepository,
        ),
        MenuItem::action(crate::menu_labels::SWITCH_REPOSITORY, SwitchRepository),
        MenuItem::action(crate::menu_labels::OPEN_WORKSPACE, OpenWorkspace),
    ];

    if !recent_repo_items.is_empty() {
        file_items.push(MenuItem::submenu(Menu {
            name: "Recent Repositories".into(),
            items: recent_repo_items,
            disabled: false,
            role: None,
        }));
    }
    file_items.push(MenuItem::separator());
    if external_editor_configured {
        file_items.push(MenuItem::action(
            crate::menu_labels::OPEN_IN_CODE_EDITOR,
            OpenInCodeEditor,
        ));
    }

    file_items.extend([
        MenuItem::action(
            crate::menu_labels::OPEN_IN_FILE_EXPLORER,
            LocateFileInExplorer,
        ),
        MenuItem::action(
            crate::menu_labels::OPEN_REMOTE_IN_BROWSER,
            OpenRemoteInBrowser,
        ),
        MenuItem::action(crate::menu_labels::APPLY_PATCH, ApplyPatch).disabled(repository.bare),
        MenuItem::action(crate::menu_labels::CHECK_FOR_UPDATES, CheckForUpdates).disabled(
            manual_update_check_menu_disabled(
                crate::view::manual_update_check_disabled_reason(extension_update_check).is_some(),
                normal_window_available,
            ),
        ),
        MenuItem::separator(),
        MenuItem::action("Close", Close),
        MenuItem::action("Close Window", CloseWindow),
    ]);

    let name = identity::current().display_name();
    vec![
        Menu {
            name: name.to_string().into(),
            items: vec![
                MenuItem::action(crate::menu_labels::COMMAND_PALETTE, ToggleCommandPalette),
                MenuItem::action(crate::menu_labels::GLOBAL_SETTINGS, OpenSettings),
                MenuItem::action(
                    crate::menu_labels::REPOSITORY_SETTINGS,
                    OpenRepositorySettings,
                )
                .disabled(!repository.can_open_settings),
                MenuItem::separator(),
                #[cfg(target_os = "macos")]
                MenuItem::submenu(Menu::new("Services").role(MenuRole::Services)),
                #[cfg(target_os = "macos")]
                MenuItem::separator(),
                MenuItem::action(format!("Hide {name}"), Hide),
                MenuItem::action("Hide Others", HideOthers),
                MenuItem::action("Show All", ShowAll),
                MenuItem::separator(),
                MenuItem::action(format!("Quit {name}"), Quit),
            ],
            disabled: false,
            role: None,
        },
        Menu {
            name: "File".into(),
            items: file_items,
            disabled: false,
            role: None,
        },
        Menu {
            name: "Edit".into(),
            items: vec![
                MenuItem::os_action("Undo", crate::kit::Undo, OsAction::Undo),
                MenuItem::os_action("Redo", crate::kit::Redo, OsAction::Redo),
                MenuItem::separator(),
                MenuItem::os_action("Cut", crate::kit::Cut, OsAction::Cut),
                MenuItem::os_action("Copy", crate::kit::Copy, OsAction::Copy),
                MenuItem::os_action("Paste", crate::kit::Paste, OsAction::Paste),
                MenuItem::separator(),
                MenuItem::os_action("Select All", crate::kit::SelectAll, OsAction::SelectAll),
            ],
            disabled: false,
            role: None,
        },
        Menu {
            name: "View".into(),
            items: vec![MenuItem::action("Reflog", ShowReflog)],
            disabled: false,
            role: None,
        },
        Menu {
            name: "Window".into(),
            items: vec![
                MenuItem::action("Minimize", MinimizeWindow),
                MenuItem::action("Zoom", ZoomWindow),
                MenuItem::separator(),
                MenuItem::action("Zoom In", IncreaseUiScale),
                MenuItem::action("Zoom Out", DecreaseUiScale),
                MenuItem::action("Reset Zoom", ResetUiScale),
                MenuItem::separator(),
                MenuItem::action("Previous Repository", PreviousRepository),
                MenuItem::action("Next Repository", NextRepository),
                MenuItem::separator(),
                MenuItem::action("Toggle Full Screen", ToggleFullScreen),
            ],
            disabled: false,
            role: Some(MenuRole::Window),
        },
    ]
}

#[cfg(target_os = "macos")]
pub(crate) fn refresh_macos_app_menus(cx: &mut App) {
    let menus = macos_app_menus(cx);
    cx.set_menus(menus);
}

#[cfg(target_os = "macos")]
pub(super) fn refresh_macos_app_menus_for_external_editor(cx: &mut App, configured: bool) {
    let normal_window_available = find_normal_gitcomet_window(cx).is_some();
    let repository = normal_window_repository(cx);
    let recent_repo_items = recent_repo_menu_items(cx);
    cx.set_menus(macos_app_menus_with_options(
        configured,
        normal_window_available,
        repository,
        crate::view::extension_host::provides_update_check(cx),
        recent_repo_items,
    ));
}

/// How many recent repositories the macOS "Recent Repositories" submenu lists.
///
/// The recents list itself holds many more, and the repository switcher lists
/// and searches every one of them. A native submenu has no search and is rebuilt
/// whenever the active repository changes, so it keeps to the newest few.
#[cfg_attr(not(target_os = "macos"), allow(dead_code))]
pub(crate) const RECENT_REPOSITORIES_MENU_LIMIT: usize = 15;

/// The recent repositories the macOS "Recent Repositories" submenu lists:
/// the newest [`RECENT_REPOSITORIES_MENU_LIMIT`], most recent first.
#[cfg_attr(not(target_os = "macos"), allow(dead_code))]
pub(crate) fn recent_repository_menu_paths(
    recent_repos: Vec<PathBuf>,
) -> impl Iterator<Item = PathBuf> {
    recent_repos
        .into_iter()
        .take(RECENT_REPOSITORIES_MENU_LIMIT)
}

#[cfg(target_os = "macos")]
fn recent_repo_menu_items(cx: &mut App) -> Vec<MenuItem> {
    let session = session::load();
    let paths = recent_repository_menu_paths(session.recent_repos).collect::<Vec<_>>();
    if session.has_custom_repository_names {
        crate::view::repository_names::refresh_names(paths.iter(), cx);
    }
    let names = crate::view::repository_names::RepositoryNames::snapshot(cx);
    paths
        .into_iter()
        .map(|path| {
            MenuItem::action(
                recent_repository_label(&path, names.alias(&path).as_deref()),
                OpenRecentRepository {
                    storage_key: session::path_storage_key(&path),
                },
            )
        })
        .collect()
}

/// Labels the macOS "Recent Repositories" menu items. Other platforms only
/// reach the recents through the repository switcher, which builds its own rows.
#[cfg_attr(not(target_os = "macos"), allow(dead_code))]
pub(crate) fn recent_repository_label(path: &Path, alias: Option<&str>) -> String {
    if let Some(alias) = alias {
        return format!("{alias} - {}", path.display());
    }
    let Some(name) = path.file_name().and_then(|name| name.to_str()) else {
        return path.display().to_string();
    };
    let Some(parent) = path.parent() else {
        return name.to_string();
    };
    format!("{name} - {}", parent.display())
}

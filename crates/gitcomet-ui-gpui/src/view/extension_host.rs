//! The host side of the extension API: the frozen registry as a global, the
//! weak `WindowHost` behind every window, and command dispatch.
//!
//! With no extension registered nothing here allocates or runs: the registry
//! global is absent, windows skip every lookup, and no task is spawned.

use super::canvas_overlays::{announce, leave_later};
use super::command_palette::{CommandEntry, Needs};
use super::extension_panels::{RepoKey, handle_key, repo_key};
use super::nav_timeline_host::history_visit_data::SharedHistoryVisits;
use super::*;
use crate::kit::components::Shortcut;
use gitcomet_extension_api::{
    CanvasOverlayVisibility, HostNotifier, ShellEvent, Slot, WindowExtension,
};
use gitcomet_extension_api::{
    CommandContext, DialogContent, DialogHandle, EntryOrigin, ExtensionId, GateDecision, HostError,
    MenuLocation, RefMenuContext, RefMenuTarget, Registry, RepositoryEntryRequest,
    RepositoryHandle, StateObserver, WindowHost, host::WindowHostImpl, storage::StorageError,
};
use gitcomet_state::msg::Msg;
use gitcomet_state::session::WorkspaceId;
use gpui::{Action, WindowId};
use schemars::JsonSchema;
use serde::Deserialize;
use std::rc::Rc;

mod side_panel_host;

type WindowExtensions = Rc<std::cell::RefCell<Vec<Box<dyn WindowExtension>>>>;

/// Runs extension command `id` (a `<extension>/<local>` contribution id) in
/// the focused window. Extension key bindings dispatch it.
#[derive(Clone, Debug, PartialEq, Eq, Deserialize, JsonSchema, Action)]
#[action(namespace = extension)]
#[serde(deny_unknown_fields)]
pub(crate) struct RunExtensionCommand {
    pub(crate) id: String,
}

/// The registry, installed once before the first window opens.
pub(crate) struct ExtensionHost {
    registry: Rc<Registry>,
    /// Palette rows for every command, leaked once by [`install_bindings`];
    /// empty while commands are not offered (focused tool windows).
    palette: &'static [CommandEntry],
    /// Whether commands reach palettes, menus, and key bindings.
    commands: bool,
}
gitcomet_ui_kit::global_state!(ExtensionHost);

/// Each open window's host by its window, so a window that is not a main one
/// hands out a main window's host without reading that window's view.
#[derive(Default)]
struct OpenHosts(rustc_hash::FxHashMap<gpui::WindowId, std::rc::Weak<HostWindow>>);
gitcomet_ui_kit::global_state!(OpenHosts);

/// The host of the main window the app routes its own commands to.
pub(in crate::view) fn main_window_host(cx: &mut App) -> Result<WindowHost, HostError> {
    let window = crate::app::normal_gitcomet_window_id(cx).ok_or(HostError::WindowClosed)?;
    gitcomet_ui_kit::globals::read_default::<OpenHosts, _>(cx, |hosts| {
        hosts.0.get(&window).and_then(std::rc::Weak::upgrade)
    })
    .map(|host| WindowHost::new(host))
    .ok_or(HostError::WindowClosed)
}

#[cfg(test)]
pub(in crate::view) fn open_host_count(cx: &mut App) -> usize {
    gitcomet_ui_kit::globals::read_default::<OpenHosts, _>(cx, |hosts| hosts.0.len())
}

/// Brings `window` to the front once the current update ends, since a window
/// cannot be reached from inside its own update.
pub(in crate::view) fn activate_later(window: gpui::AnyWindowHandle, cx: &mut App) {
    cx.defer(move |cx| {
        if window
            .update(cx, |_, window, _| window.activate_window())
            .is_ok()
        {
            cx.activate(true);
        }
    });
}

/// Installs a non-empty registry for every window kind: gates, close guards,
/// and window hooks read it. An empty registry installs nothing, so every
/// lookup below short-circuits on a missing global.
pub(crate) fn install_registry(registry: Registry, cx: &mut App) {
    if registry.is_empty() {
        return;
    }
    if let Some(provider) = registry.git_credential_provider() {
        gitcomet_core::auth::provided::install_git_credential_provider(Some(provider.clone()));
    }
    gitcomet_ui_kit::globals::set(
        cx,
        ExtensionHost {
            registry: Rc::new(registry),
            palette: &[],
            commands: false,
        },
    );
}

/// Offers the installed extensions' commands: key bindings, the app-level
/// command action, palette rows, and menu entries. Main windows only, like
/// the palette.
///
/// Call before the host binds its own keys: later bindings win, so a host
/// chord an extension also claims stays the host's.
pub(crate) fn install_bindings(cx: &mut App) {
    let Some(registry) = registry(cx) else {
        return;
    };
    let palette = palette_rows(&registry);
    let bindings: Vec<_> = registry
        .key_bindings()
        .iter()
        .map(|binding| {
            gitcomet_ui_kit::modifiers::key_binding(
                &binding.keystrokes,
                RunExtensionCommand {
                    id: binding.command.to_string(),
                },
                binding.context.as_deref(),
                cx,
            )
        })
        .collect();
    cx.bind_keys(bindings);
    // Reaches a window with nothing focused in it; a focused window's own
    // handler claims the action first.
    cx.on_action(|action: &RunExtensionCommand, cx| {
        let id = action.id.clone();
        cx.defer(move |cx| {
            let _ = crate::app::update_active_or_existing_normal_gitcomet_window(cx, |view, cx| {
                view.run_extension_command(&id, cx)
            });
        });
    });
    gitcomet_ui_kit::globals::update::<ExtensionHost, _>(cx, |host| {
        host.palette = palette;
        host.commands = true;
    })
    .expect("ExtensionHost global");
}

/// A main-window launch: the registry and its commands (tests and benches).
#[cfg(any(test, feature = "benchmarks"))]
pub(crate) fn install(registry: Registry, cx: &mut App) {
    install_registry(registry, cx);
    install_bindings(cx);
}

/// One palette row per command, grouped by category in first-seen order so
/// each category gets one header.
fn palette_rows(registry: &Registry) -> &'static [CommandEntry] {
    fn leak(text: impl Into<String>) -> &'static str {
        Box::leak(text.into().into_boxed_str())
    }
    let mut categories: Vec<&str> = Vec::new();
    for (_, command) in registry.commands() {
        if !categories.contains(&command.category.as_ref()) {
            categories.push(&command.category);
        }
    }
    let mut rows: Vec<CommandEntry> = registry
        .commands()
        .iter()
        .map(|(id, command)| {
            let shortcut = registry
                .key_bindings()
                .iter()
                .find(|binding| &binding.command == id && binding.context.is_none())
                .map_or(Shortcut::None, |binding| {
                    Shortcut::Keystrokes(leak(binding.keystrokes.as_ref()))
                });
            CommandEntry {
                id: leak(format!("{EXTENSION_COMMAND_PREFIX}{id}")),
                label: leak(command.label.as_ref()),
                shortcut,
                category: leak(command.category.as_ref()),
                requires_repo: command.requires_repository,
                keywords: leak(command.keywords.as_ref()),
                needs: match command.repository_requirement {
                    gitcomet_core::domain::RepositoryRequirement::Repository => Needs::Nothing,
                    gitcomet_core::domain::RepositoryRequirement::WorkingTree => Needs::WorkingTree,
                },
            }
        })
        .collect();
    rows.sort_by_key(|row| {
        categories
            .iter()
            .position(|category| *category == row.category)
    });
    Box::leak(rows.into_boxed_slice())
}

/// The one decision every repository entry passes before a window opens
/// it: extension gates in registration order, first denial wins. Without
/// gates this is `Allow` and allocates nothing.
pub(crate) fn entry_decision(
    path: &std::path::Path,
    origin: EntryOrigin,
    cx: &App,
) -> GateDecision {
    let Some(host) = cx.try_global::<ExtensionHost>() else {
        return GateDecision::Allow;
    };
    let gates = host.registry.entry_gates();
    if gates.is_empty() {
        return GateDecision::Allow;
    }
    let request = RepositoryEntryRequest {
        path: path.to_path_buf(),
        origin,
    };
    gates
        .iter()
        .map(|(_, gate)| {
            super::perf::extension_dispatch();
            gate(&request, cx)
        })
        .find(|decision| matches!(decision, GateDecision::Deny { .. }))
        .unwrap_or(GateDecision::Allow)
}

/// `paths` without the denied ones, and the denial reasons.
pub(crate) fn filter_entries(
    paths: Vec<std::path::PathBuf>,
    origin: EntryOrigin,
    cx: &App,
) -> (Vec<std::path::PathBuf>, Vec<SharedString>) {
    let mut denials = Vec::new();
    let allowed = paths
        .into_iter()
        .filter(|path| match entry_decision(path, origin, cx) {
            GateDecision::Allow => true,
            GateDecision::Deny { reason } => {
                denials.push(reason);
                false
            }
        })
        .collect();
    (allowed, denials)
}

/// An extension command offered in a menu.
#[derive(Clone, Debug)]
pub(in crate::view) struct ExtensionMenuEntry {
    /// The command's contribution id.
    pub(in crate::view) id: SharedString,
    pub(in crate::view) label: SharedString,
    pub(in crate::view) requires_repository: bool,
    pub(in crate::view) repository_requirement: gitcomet_core::domain::RepositoryRequirement,
}

pub(in crate::view) fn menu_action_tooltip(
    disabled: bool,
    tooltip: Option<&SharedString>,
) -> Option<SharedString> {
    tooltip
        .filter(|text| !text.trim().is_empty())
        .cloned()
        .or_else(|| disabled.then_some("The extension disabled this action.".into()))
}

/// The extension entries of `location`, in registration order; none while
/// commands are not offered.
pub(in crate::view) fn menu_entries(location: MenuLocation, cx: &App) -> Rc<[ExtensionMenuEntry]> {
    let Some(registry) = cx
        .try_global::<ExtensionHost>()
        .filter(|host| host.commands)
        .map(|host| Rc::clone(&host.registry))
    else {
        return Rc::from([]);
    };
    registry
        .menu_items(location)
        .filter_map(|item| {
            let command = registry.command(&item.command)?;
            Some(ExtensionMenuEntry {
                id: item.command.to_string().into(),
                label: command.label.clone(),
                requires_repository: command.requires_repository,
                repository_requirement: command.repository_requirement,
            })
        })
        .collect()
}

/// An extension entry in branch and commit menus.
#[derive(Clone, Debug)]
pub(in crate::view) struct ExtensionRefMenuEntry {
    /// The entry's contribution id.
    pub(in crate::view) id: SharedString,
    pub(in crate::view) label: SharedString,
    pub(in crate::view) icon: Option<SharedString>,
    /// Offered in branch menus only.
    pub(in crate::view) branches_only: bool,
}

/// The extension entries of branch and commit menus, in registration order,
/// the branches-only ones among them; none while commands are not offered.
pub(in crate::view) fn ref_menu_entries(cx: &App) -> Rc<[ExtensionRefMenuEntry]> {
    let Some(registry) = cx
        .try_global::<ExtensionHost>()
        .filter(|host| host.commands)
        .map(|host| Rc::clone(&host.registry))
    else {
        return Rc::from([]);
    };
    registry
        .ref_menu_items()
        .iter()
        .map(|(id, item)| ExtensionRefMenuEntry {
            id: id.to_string().into(),
            label: item.label.clone(),
            icon: item.icon.clone(),
            branches_only: item.branches_only,
        })
        .collect()
}

/// The macOS menu-bar items for [`MenuLocation::Application`].
#[cfg(target_os = "macos")]
pub(crate) fn macos_menu_items(bare: bool, cx: &App) -> Vec<gpui::MenuItem> {
    menu_entries(MenuLocation::Application, cx)
        .iter()
        .map(|entry| {
            gpui::MenuItem::action(
                entry.label.clone(),
                RunExtensionCommand {
                    id: entry.id.to_string(),
                },
            )
            .disabled(bare && entry.repository_requirement.needs_working_tree())
        })
        .collect()
}

/// The extension rows the command palette lists after the built-in ones.
pub(in crate::view) fn palette_entries(cx: &App) -> &'static [CommandEntry] {
    cx.try_global::<ExtensionHost>()
        .map_or(&[], |host| host.palette)
}

/// Whether an extension runs "Check for updates" with its own check.
pub(crate) fn provides_update_check(cx: &App) -> bool {
    registry(cx).is_some_and(|registry| registry.update_check_action().is_some())
}

/// The registry, or `None` when no extension is registered.
pub(crate) fn registry(cx: &App) -> Option<Rc<Registry>> {
    cx.try_global::<ExtensionHost>()
        .map(|host| Rc::clone(&host.registry))
}

/// A `RepositoryHandle` for `repo` in `window`.
pub(in crate::view) fn repository_handle(window: WindowId, repo: &RepoState) -> RepositoryHandle {
    RepositoryHandle::new(window, repo.id, repo.lifetime(), repo.spec.workdir.clone())
}

/// The repository `repository` names in `state`, while it is still the one it named.
pub(in crate::view) fn repo_for<'a>(
    state: &'a AppState,
    repository: &RepositoryHandle,
) -> Option<&'a RepoState> {
    state
        .repos
        .iter()
        .find(|repo| repo.id == repository.repo_id() && repo.lifetime() == repository.lifetime())
}

/// The weak host behind one main window. It never reads the view entity:
/// state comes from a snapshot the view publishes, so extension code may use
/// its handles from inside the host's own updates (close guards, gates).
struct HostWindow {
    open: Rc<std::cell::Cell<bool>>,
    kind: gitcomet_core::identity::WindowKind,
    notifier: HostNotifier,
    window_id: WindowId,
    window_handle: gpui::AnyWindowHandle,
    view: WeakEntity<GitCometView>,
    /// Weak: an extension holding this handle must not keep a closed
    /// window's store alive.
    store: std::sync::Weak<AppStore>,
    state: Rc<std::cell::RefCell<Arc<AppState>>>,
    theme: Rc<std::cell::Cell<AppTheme>>,
    observers: Rc<StateObservers>,
    side_panels: WeakEntity<super::side_panels::SidePanels>,
    bottom_panels: super::extension_panels::SharedBottomPanels,
    canvas_overlays: super::canvas_overlays::SharedCanvasOverlays,
    /// What extensions keep with History visits, shared with the window's navigation.
    history_visits: SharedHistoryVisits,
    diff_panes: SharedDiffPanes,
    diff_environment: super::hosted::environment::DiffPaneEnvironment,
    external_editor:
        Rc<std::cell::RefCell<Option<gitcomet_state::session::ExternalCodeEditorSetting>>>,
    terminals: SharedTerminals,
    terminal_target: Rc<std::cell::Cell<super::TerminalButtonTarget>>,
}

/// One open terminal tab, as only the view knows it; the host adds its
/// repository from its own state snapshot.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(in crate::view) struct OpenTerminal {
    pub(in crate::view) id: gitcomet_extension_api::TerminalId,
    pub(in crate::view) shell_pid: Option<u32>,
}

/// Each repository's open terminal tabs, as the view last published them.
type SharedTerminals = Rc<std::cell::RefCell<FxHashMap<RepoId, Vec<OpenTerminal>>>>;

/// The hosted diff panes extensions made in one window, so the diff keys
/// can find the one in front of the user.
type SharedDiffPanes =
    Rc<std::cell::RefCell<Vec<WeakEntity<super::hosted::diff_pane::DiffPaneView>>>>;

/// State observers of one window, notified at most once per update cycle.
#[derive(Default)]
struct StateObservers {
    next_id: std::cell::Cell<u64>,
    observers: std::cell::RefCell<Vec<(u64, StateObserver)>>,
    pending: std::cell::Cell<bool>,
    /// The window's host, weak so observers never keep it alive.
    host: std::cell::RefCell<Option<std::rc::Weak<HostWindow>>>,
}

impl StateObservers {
    /// Schedules one notification for however many changes land before it.
    fn changed(self: &Rc<Self>, cx: &mut App) {
        if self.observers.borrow().is_empty() || self.pending.replace(true) {
            return;
        }
        let this = Rc::clone(self);
        cx.defer(move |cx| {
            this.pending.set(false);
            let Some(host) = this.host.borrow().as_ref().and_then(std::rc::Weak::upgrade) else {
                return;
            };
            let host = WindowHost::new(host);
            // A snapshot of the list: callbacks may subscribe or unsubscribe.
            let observers: Vec<StateObserver> = this
                .observers
                .borrow()
                .iter()
                .map(|(_, observer)| Rc::clone(observer))
                .collect();
            for observer in observers {
                if !host.is_open(cx) {
                    return;
                }
                observer(&host, cx);
            }
        });
    }
}

impl HostWindow {
    fn report_places(
        &self,
        repository: &RepositoryHandle,
        view: &gitcomet_extension_api::ContributionId,
        change: super::nav_timeline_host::PlaceChange,
        cx: &mut App,
    ) -> Result<(), HostError> {
        self.live()?;
        if !registry(cx).is_some_and(|registry| {
            registry
                .repository_views()
                .iter()
                .any(|(id, descriptor)| id == view && descriptor.places.is_some())
        }) {
            return Err(HostError::Unsupported);
        }
        let root = self.view.clone();
        let repository = repository.clone();
        let view = view.clone();
        cx.defer(move |cx| {
            let _ = root.update(cx, |root, cx| {
                root.apply_place_change(&repository, view, change, cx);
            });
        });
        Ok(())
    }

    /// Opens a hosted menu once this update ends; `on_closed`, if any, goes
    /// with it and runs once it is gone.
    fn open_menu_watched(
        &self,
        anchor: Point<Pixels>,
        items: Vec<gitcomet_extension_api::HostedMenuItem>,
        on_closed: Option<crate::view::panels::popover::OnClosed>,
        cx: &mut App,
    ) -> Result<DialogHandle, HostError> {
        self.live()?;
        let weak = self.view.clone();
        let window = self.window_handle;
        let id = next_dialog_id();
        cx.defer(move |cx| {
            let _ = window.update(cx, |_, window, cx| {
                let _ = weak.update(cx, |root, cx| {
                    root.popover_host.update(cx, |host, cx| {
                        host.open_hosted_menu(id, items, anchor, on_closed, window, cx)
                    });
                });
            });
        });
        let weak = self.view.clone();
        Ok(DialogHandle::new(move |cx| {
            cx.defer(move |cx| {
                let _ = window.update(cx, |_, window, cx| {
                    let _ = weak.update(cx, |root, cx| root.close_extension_dialog(id, window, cx));
                });
            })
        }))
    }

    /// Selects a registered panel tab once the current
    /// update ends; `Unsupported` when no such tab is registered.
    fn show_tab(
        &self,
        repository: &RepositoryHandle,
        tab: &gitcomet_extension_api::ContributionId,
        area: gitcomet_extension_api::PanelArea,
        cx: &mut App,
    ) -> Result<(), HostError> {
        self.live()?;
        let registered = registry(cx).is_some_and(|registry| {
            let tabs = match area {
                gitcomet_extension_api::PanelArea::Details => registry.details_tabs(),
                gitcomet_extension_api::PanelArea::Sidebar => registry.sidebar_tabs(),
                _ => return false,
            };
            tabs.iter().any(|(id, _)| id == tab)
        });
        if !registered {
            return Err(HostError::Unsupported);
        }
        let view = self.view.clone();
        let handle = self.window_handle;
        let repository = repository.clone();
        let tab = tab.clone();
        cx.defer(move |cx| {
            let _ = handle.update(cx, |_, window, cx| {
                let _ = view.update(cx, |root, cx| {
                    root.show_panel_tab(&repository, area, &tab, window, cx);
                });
            });
        });
        Ok(())
    }

    fn present_dialog(
        &self,
        title: SharedString,
        content: DialogContent,
        anchor: Option<Point<Pixels>>,
        cx: &mut App,
    ) -> Result<DialogHandle, HostError> {
        let view = self.view.upgrade().ok_or(HostError::WindowClosed)?;
        let window = self.window_handle;
        let dialog_id = next_dialog_id();
        // Deferred: an extension may call this from inside the host's own
        // update, and the popover host is updated through the root view.
        cx.defer(move |cx| {
            let _ = window.update(cx, |_, window, cx| {
                view.update(cx, |root, cx| {
                    root.open_extension_dialog(dialog_id, title, content, window, cx);
                    if let Some(anchor) = anchor {
                        root.popover_host.update(cx, |host, cx| {
                            host.reanchor_hosted(dialog_id, anchor, window, cx)
                        });
                    }
                });
            });
        });
        let weak = self.view.clone();
        Ok(DialogHandle::new(move |cx| {
            let Some(view) = weak.upgrade() else {
                return;
            };
            cx.defer(move |cx| {
                let _ = window.update(cx, |_, window, cx| {
                    view.update(cx, |root, cx| {
                        root.close_extension_dialog(dialog_id, window, cx);
                    });
                });
            });
        }))
    }

    /// This window's `WindowHost`, for panes that observe it.
    /// Keeps a weak handle to a pane made here, dropping dead ones.
    fn remember_diff_pane(&self, pane: &Entity<super::hosted::diff_pane::DiffPaneView>) {
        let mut panes = self.diff_panes.borrow_mut();
        panes.retain(|pane| pane.upgrade().is_some());
        panes.push(pane.downgrade());
    }

    fn host(&self) -> Result<WindowHost, HostError> {
        self.observers
            .host
            .borrow()
            .as_ref()
            .and_then(std::rc::Weak::upgrade)
            .map(|host| WindowHost::new(host))
            .ok_or(HostError::WindowClosed)
    }

    /// Only a main window has a repository canvas to cover.
    fn canvas_overlay_index(
        &self,
        overlay: &gitcomet_extension_api::ContributionId,
    ) -> Result<usize, HostError> {
        if self.kind != gitcomet_core::identity::WindowKind::Main {
            return Err(HostError::Unsupported);
        }
        self.canvas_overlays
            .borrow()
            .index_of(overlay)
            .ok_or(HostError::Unsupported)
    }

    fn live(&self) -> Result<(), HostError> {
        if self.open.get() && self.view.upgrade().is_some() {
            Ok(())
        } else {
            Err(HostError::WindowClosed)
        }
    }

    /// Opens `launch` after this update; a failure is reported in the window.
    fn launch(&self, launch: super::platform_open::Launch, cx: &mut App) -> Result<(), HostError> {
        self.live()?;
        let view = self.view.clone();
        super::platform_open::launch_later(
            launch,
            move |err, cx| {
                let _ = view.update(cx, |root, cx| {
                    let report = ErrorReport::message(
                        root.active_repo_id(),
                        format!("Could not open: {err}"),
                    );
                    root.report_error(report, cx);
                });
            },
            cx,
        )
        .map_err(|err| HostError::InvalidRequest(err.to_string().into()))
    }

    fn workspace_id(&self, cx: &App) -> Result<WorkspaceId, HostError> {
        self.live()?;
        crate::workspaces::with_workspace_for_window(cx, self.window_id, |workspace| workspace.id)
            .ok_or(HostError::Unsupported)
    }
}

/// The host's end of an extension's progress card. Every change is deferred,
/// as a toast is, so an extension may make it from inside a window update.
struct HostedProgressCard {
    id: u64,
    view: WeakEntity<GitCometView>,
    released: Rc<std::cell::Cell<bool>>,
}

impl HostedProgressCard {
    fn new(view: WeakEntity<GitCometView>) -> Self {
        static NEXT: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(1);
        Self {
            id: NEXT.fetch_add(1, std::sync::atomic::Ordering::Relaxed),
            view,
            released: Rc::default(),
        }
    }

    fn to_toast_host(
        &self,
        cx: &mut App,
        change: impl FnOnce(
            &mut super::toast_host::ToastHost,
            &mut gpui::Context<super::toast_host::ToastHost>,
        ) + 'static,
    ) {
        let view = self.view.clone();
        cx.defer(move |cx| {
            let _ = view.update(cx, |root, cx| root.toast_host.update(cx, change));
        });
    }
}

impl gitcomet_extension_api::progress::ProgressCardImpl for HostedProgressCard {
    fn set(&self, update: gitcomet_extension_api::ProgressUpdate, cx: &mut App) {
        let id = self.id;
        self.to_toast_host(cx, move |host, cx| host.set_hosted_progress(id, update, cx));
    }

    fn close(&self, cx: &mut App) {
        let id = self.id;
        self.to_toast_host(cx, move |host, cx| host.close_hosted_progress(id, cx));
    }

    fn release(&self) {
        self.released.set(true);
    }
}

/// An extension's restart, for either kind of window: refused unless
/// `executable` is absolute, and deferred so the caller's update ends before
/// any window closes.
pub(in crate::view) fn request_restart(
    executable: std::path::PathBuf,
    cx: &mut App,
) -> Result<(), HostError> {
    if !executable.is_absolute() {
        return Err(HostError::InvalidRequest(
            "Restart needs the absolute path of an executable".into(),
        ));
    }
    cx.defer(move |cx| crate::app::request_restart_into(executable, cx));
    Ok(())
}

impl WindowHostImpl for HostWindow {
    fn repository_reader(&self) -> gitcomet_extension_api::RepositoryReader {
        let store = self.store.clone();
        gitcomet_extension_api::RepositoryReader::new(self.window_id, move |repo_id, lifetime| {
            store.upgrade()?.repository(repo_id, lifetime)
        })
    }

    fn navigate(
        &self,
        repository: &RepositoryHandle,
        target: gitcomet_extension_api::ViewTarget,
        place: Option<gitcomet_extension_api::Place>,
        cx: &mut App,
    ) -> Result<(), HostError> {
        self.live()?;
        match &target {
            gitcomet_extension_api::ViewTarget::History if place.is_none() => {}
            gitcomet_extension_api::ViewTarget::Extension(id)
                if registry(cx).is_some_and(|registry| {
                    registry.repository_views().iter().any(|(candidate, view)| {
                        candidate == id && (place.is_none() || view.places.is_some())
                    })
                }) => {}
            _ => return Err(HostError::Unsupported),
        }
        let view = self.view.clone();
        let handle = self.window_handle;
        let repository = repository.clone();
        cx.defer(move |cx| {
            let _ = handle.update(cx, |_, window, cx| {
                let _ = view.update(cx, |root, cx| {
                    if root.repository_state(&repository).is_none() {
                        return;
                    }
                    let index = match target {
                        gitcomet_extension_api::ViewTarget::History => None,
                        gitcomet_extension_api::ViewTarget::Extension(ref id) => {
                            let Some(index) = root.repository_view_index(id) else {
                                return;
                            };
                            Some(index)
                        }
                        _ => return,
                    };
                    root.navigate_to_view(&repository, index, place, window, cx);
                });
            });
        });
        Ok(())
    }

    fn side_panel_layout(
        &self,
        feature: &gitcomet_extension_api::ContributionId,
        cx: &App,
    ) -> Result<gitcomet_extension_api::SidePanelLayout, HostError> {
        Ok(self
            .panels()?
            .read(cx)
            .layouts
            .get(&feature.to_string())
            .copied()
            .unwrap_or_default())
    }

    fn open_side_panel(
        &self,
        repository: &RepositoryHandle,
        request: gitcomet_extension_api::SidePanelRequest,
        cx: &mut App,
    ) -> Result<gitcomet_extension_api::SidePanelHandle, HostError> {
        self.mount_side_panel(repository, request, cx)
    }

    fn open_history_diff(
        &self,
        repository: &RepositoryHandle,
        target: gitcomet_core::domain::DiffTarget,
        placement: Option<gitcomet_extension_api::SidePanelPlacement>,
        cx: &mut App,
    ) -> Result<(), HostError> {
        self.live()?;
        if self.kind != gitcomet_core::identity::WindowKind::Main {
            return Err(HostError::Unsupported);
        }
        let view = self.view.clone();
        let handle = self.window_handle;
        let repository = repository.clone();
        cx.defer(move |cx| {
            let _ = handle.update(cx, |_, window, cx| {
                let _ = view.update(cx, |root, cx| {
                    let action =
                        super::nav_timeline_host::HistoryAction::OpenDiff { target, placement };
                    root.navigate_to_history(&repository, action, window, cx);
                });
            });
        });
        Ok(())
    }

    fn record_place(
        &self,
        repository: &RepositoryHandle,
        view: &gitcomet_extension_api::ContributionId,
        place: gitcomet_extension_api::Place,
        cx: &mut App,
    ) -> Result<(), HostError> {
        self.report_places(
            repository,
            view,
            super::nav_timeline_host::PlaceChange::Visit(place),
            cx,
        )
    }

    fn update_place(
        &self,
        repository: &RepositoryHandle,
        view: &gitcomet_extension_api::ContributionId,
        place: gitcomet_extension_api::Place,
        cx: &mut App,
    ) -> Result<(), HostError> {
        self.report_places(
            repository,
            view,
            super::nav_timeline_host::PlaceChange::Update(place),
            cx,
        )
    }

    fn places_changed(
        &self,
        repository: &RepositoryHandle,
        view: &gitcomet_extension_api::ContributionId,
        cx: &mut App,
    ) -> Result<(), HostError> {
        self.report_places(
            repository,
            view,
            super::nav_timeline_host::PlaceChange::Availability,
            cx,
        )
    }

    /// Recorded at once, against the History entry the store is on now, so a
    /// click the window has not drawn yet still counts.
    fn update_history_visit(
        &self,
        repository: &RepositoryHandle,
        contribution: &gitcomet_extension_api::ContributionId,
        data: Rc<dyn std::any::Any>,
        cx: &mut App,
    ) -> Result<(), HostError> {
        self.live()?;
        if !registry(cx).is_some_and(|registry| {
            registry
                .history_visit_handlers()
                .iter()
                .any(|(id, _)| id == contribution)
        }) {
            return Err(HostError::Unsupported);
        }
        let shown = Arc::clone(&self.state.borrow());
        let state = match self.store.upgrade() {
            Some(store) => super::nav_timeline_host::newest_navigation_snapshot(&store, &shown),
            None => shown,
        };
        let repo = repo_for(&state, repository).ok_or(HostError::RepositoryClosed)?;
        self.history_visits.borrow_mut().keep(
            super::extension_panels::repo_key(repo),
            repo.navigation.history_entry(),
            contribution.clone(),
            data,
        );
        Ok(())
    }

    fn show_panel_tab(
        &self,
        repository: &RepositoryHandle,
        area: gitcomet_extension_api::PanelArea,
        tab: &gitcomet_extension_api::ContributionId,
        cx: &mut App,
    ) -> Result<(), HostError> {
        self.show_tab(repository, tab, area, cx)
    }

    fn create_markdown_view(
        &self,
        cx: &mut App,
    ) -> Result<gitcomet_extension_api::MarkdownView, HostError> {
        self.live()?;
        let theme = Rc::clone(&self.theme);
        let commands = self.diff_environment.services.commands.clone();
        let preferences = self.diff_environment.preferences.clone();
        let view = cx
            .new(|cx| super::hosted::markdown::MarkdownView::new(theme, commands, preferences, cx));
        Ok(gitcomet_extension_api::MarkdownView::new(Rc::new(
            super::hosted::markdown::HostedMarkdownView { entity: view },
        )))
    }

    fn open_settings_at(
        &self,
        target: gitcomet_extension_api::SettingsTarget,
        cx: &mut App,
    ) -> Result<(), HostError> {
        self.live()?;
        cx.defer(move |cx| super::settings_window::open_settings_at(target, cx));
        Ok(())
    }
    fn kind(&self) -> gitcomet_core::identity::WindowKind {
        self.kind
    }
    fn notifier(&self) -> HostNotifier {
        self.notifier.clone()
    }
    fn window_id(&self) -> WindowId {
        self.window_id
    }

    fn is_open(&self, _cx: &App) -> bool {
        self.live().is_ok()
    }

    fn active_repository(&self, _cx: &App) -> Result<Option<RepositoryHandle>, HostError> {
        self.live()?;
        let state = self.state.borrow();
        Ok(state.active_repo.and_then(|active| {
            state
                .repos
                .iter()
                .find(|repo| repo.id == active)
                .map(|repo| repository_handle(self.window_id, repo))
        }))
    }

    fn state(&self, _cx: &App) -> Result<Arc<AppState>, HostError> {
        self.live()?;
        Ok(Arc::clone(&self.state.borrow()))
    }

    fn theme(&self, _cx: &App) -> AppTheme {
        self.theme.get()
    }

    fn observe_state(&self, observer: StateObserver) -> Result<u64, HostError> {
        self.live()?;
        let id = self.observers.next_id.get() + 1;
        self.observers.next_id.set(id);
        self.observers.observers.borrow_mut().push((id, observer));
        Ok(id)
    }

    fn create_diff_pane(
        &self,
        repository: &RepositoryHandle,
        target: gitcomet_core::domain::DiffTarget,
        options: gitcomet_extension_api::DiffPaneOptions,
        cx: &mut App,
    ) -> Result<gitcomet_extension_api::DiffPane, HostError> {
        let host = self.host()?;
        let store = self.store.clone();
        let repository = repository.clone();
        let entity = cx.new(|cx| {
            super::hosted::diff_pane::DiffPaneView::new(
                host,
                self.diff_environment.clone(),
                store,
                repository,
                target,
                options,
                cx,
            )
        });
        self.remember_diff_pane(&entity);
        Ok(gitcomet_extension_api::DiffPane::new(Rc::new(
            super::hosted::diff_pane::HostedDiffPane { entity },
        )))
    }

    fn create_snapshot_pane(
        &self,
        snapshot: gitcomet_extension_api::DiffSnapshot,
        options: gitcomet_extension_api::DiffPaneOptions,
        cx: &mut App,
    ) -> Result<gitcomet_extension_api::DiffPane, HostError> {
        let host = self.host()?;
        let entity = cx.new(|cx| {
            super::hosted::diff_pane::DiffPaneView::snapshot(
                host,
                self.diff_environment.clone(),
                snapshot,
                options,
                cx,
            )
        });
        self.remember_diff_pane(&entity);
        Ok(gitcomet_extension_api::DiffPane::new(Rc::new(
            super::hosted::diff_pane::HostedDiffPane { entity },
        )))
    }

    fn create_file_list(
        &self,
        repository: &RepositoryHandle,
        source: gitcomet_extension_api::ChangeSource,
        on_select: gitcomet_extension_api::FileSelected,
        cx: &mut App,
    ) -> Result<gitcomet_extension_api::FileList, HostError> {
        let host = self.host()?;
        let store = self.store.clone();
        let repository = repository.clone();
        let entity = cx.new(|cx| {
            super::hosted::file_list::FileListView::new(
                host, store, repository, source, on_select, cx,
            )
        });
        Ok(gitcomet_extension_api::FileList::new(Rc::new(
            super::hosted::file_list::HostedFileList { entity },
        )))
    }

    fn open_bottom_panel(
        &self,
        repository: &RepositoryHandle,
        panel: &gitcomet_extension_api::ContributionId,
        cx: &mut App,
    ) -> Result<(), HostError> {
        let view = self.view.upgrade().ok_or(HostError::WindowClosed)?;
        let index = self
            .bottom_panels
            .borrow()
            .index_of(panel)
            .ok_or(HostError::Unsupported)?;
        let key = handle_key(repository);
        self.bottom_panels.borrow_mut().open(key, index);
        let window = self.window_handle;
        // Deferred like dialogs: the root builds the view in its own update.
        cx.defer(move |cx| {
            let _ = window.update(cx, |_, window, cx| {
                view.update(cx, |root, cx| {
                    root.show_extension_bottom_panel(key, index, window, cx);
                });
            });
        });
        Ok(())
    }

    fn close_bottom_panel(
        &self,
        repository: &RepositoryHandle,
        panel: &gitcomet_extension_api::ContributionId,
        cx: &mut App,
    ) -> Result<(), HostError> {
        let view = self.view.upgrade().ok_or(HostError::WindowClosed)?;
        let index = self
            .bottom_panels
            .borrow()
            .index_of(panel)
            .ok_or(HostError::Unsupported)?;
        let key = handle_key(repository);
        if self.bottom_panels.borrow_mut().close(key, index) {
            cx.defer(move |cx| {
                view.update(cx, |root, cx| {
                    root.extension_bottom_panel_closed(key, index, cx);
                });
            });
        }
        Ok(())
    }

    fn is_bottom_panel_open(
        &self,
        repository: &RepositoryHandle,
        panel: &gitcomet_extension_api::ContributionId,
        _cx: &App,
    ) -> bool {
        let panels = self.bottom_panels.borrow();
        panels
            .index_of(panel)
            .is_some_and(|index| panels.is_open(handle_key(repository), index))
    }

    fn show_canvas_overlay(
        &self,
        repository: &RepositoryHandle,
        overlay: &gitcomet_extension_api::ContributionId,
        cx: &mut App,
    ) -> Result<(), HostError> {
        let view = self.view.upgrade().ok_or(HostError::WindowClosed)?;
        let index = self.canvas_overlay_index(overlay)?;
        let host = self.host()?;
        let key = handle_key(repository);
        let previous = self
            .canvas_overlays
            .borrow_mut()
            .show(key, index, repository.clone());
        if previous != Some(index) {
            if let Some(replaced) = previous {
                announce(
                    &self.canvas_overlays,
                    &host,
                    replaced,
                    repository,
                    CanvasOverlayVisibility::Hidden,
                    cx,
                );
            }
            announce(
                &self.canvas_overlays,
                &host,
                index,
                repository,
                CanvasOverlayVisibility::Shown,
                cx,
            );
        }
        let window = self.window_handle;
        // Deferred like dialogs: the root builds the view in its own update.
        cx.defer(move |cx| {
            let _ = window.update(cx, |_, window, cx| {
                view.update(cx, |root, cx| {
                    root.present_canvas_overlay(key, index, window, cx);
                });
            });
        });
        Ok(())
    }

    fn hide_canvas_overlay(
        &self,
        repository: &RepositoryHandle,
        overlay: &gitcomet_extension_api::ContributionId,
        cx: &mut App,
    ) -> Result<(), HostError> {
        self.live()?;
        let index = self.canvas_overlay_index(overlay)?;
        let host = self.host()?;
        let key = handle_key(repository);
        if self.canvas_overlays.borrow_mut().hide(key, index) {
            announce(
                &self.canvas_overlays,
                &host,
                index,
                repository,
                CanvasOverlayVisibility::Hidden,
                cx,
            );
            leave_later(self.window_handle, self.view.clone(), key, cx);
        }
        Ok(())
    }

    fn drop_canvas_overlay(
        &self,
        repository: &RepositoryHandle,
        overlay: &gitcomet_extension_api::ContributionId,
        cx: &mut App,
    ) -> Result<(), HostError> {
        self.live()?;
        let index = self.canvas_overlay_index(overlay)?;
        let host = self.host()?;
        let key = handle_key(repository);
        self.remove_panels(
            |_, owner| {
                owner.repo == key && owner.slot == super::repository_views::MainSlot::Overlay(index)
            },
            cx,
        );
        let taken = self.canvas_overlays.borrow_mut().take(key, index);
        let Some((shown, repository)) = taken else {
            return Ok(());
        };
        if shown {
            leave_later(self.window_handle, self.view.clone(), key, cx);
        }
        announce(
            &self.canvas_overlays,
            &host,
            index,
            &repository,
            CanvasOverlayVisibility::Dropped,
            cx,
        );
        Ok(())
    }

    fn is_canvas_overlay_shown(
        &self,
        repository: &RepositoryHandle,
        overlay: &gitcomet_extension_api::ContributionId,
        cx: &App,
    ) -> bool {
        let overlays = self.canvas_overlays.borrow();
        self.is_current(repository, cx)
            && overlays
                .index_of(overlay)
                .is_some_and(|index| overlays.is_shown(handle_key(repository), index))
    }

    fn watch_repository(
        &self,
        repository: &RepositoryHandle,
        _cx: &App,
    ) -> Result<gitcomet_extension_api::RepositoryWatch, HostError> {
        let store = self.store.upgrade().ok_or(HostError::WindowClosed)?;
        Ok(gitcomet_extension_api::RepositoryWatch::new(Box::new(
            store.watch_repository(repository.repo_id(), repository.lifetime()),
        )))
    }

    fn watch_worktree(
        &self,
        repository: &RepositoryHandle,
        path: &std::path::Path,
        _cx: &App,
    ) -> Result<gitcomet_extension_api::RepositoryWatch, HostError> {
        let store = self.store.upgrade().ok_or(HostError::WindowClosed)?;
        let path = if path.is_absolute() {
            path.to_owned()
        } else {
            repository.workdir().join(path)
        };
        Ok(gitcomet_extension_api::RepositoryWatch::new(Box::new(
            store.watch_worktree(repository.repo_id(), repository.lifetime(), path),
        )))
    }

    fn highlight_line(
        &self,
        path: &std::path::Path,
        text: &str,
        _cx: &App,
    ) -> Vec<(std::ops::Range<usize>, gpui::HighlightStyle)> {
        let Some(language) = crate::view::rows::diff_syntax_language_for_path(path) else {
            return Vec::new();
        };
        crate::view::rows::syntax_highlights_for_line(
            self.theme.get(),
            text,
            language,
            crate::view::rows::DiffSyntaxMode::HeuristicOnly,
        )
    }

    fn unobserve_state(&self, id: u64) {
        self.observers
            .observers
            .borrow_mut()
            .retain(|(observer_id, _)| *observer_id != id);
    }

    fn is_current(&self, repository: &RepositoryHandle, _cx: &App) -> bool {
        self.live().is_ok() && repo_for(&self.state.borrow(), repository).is_some()
    }

    fn open_workspace(
        &self,
        paths: Vec<std::path::PathBuf>,
        opened: gitcomet_extension_api::OnWorkspaceOpened,
        cx: &mut App,
    ) -> Result<(), HostError> {
        self.live()?;
        crate::app::open_extension_workspace(paths, opened, cx)
    }
    fn main_window(&self, cx: &mut App) -> Result<WindowHost, HostError> {
        self.live()?;
        if self.kind == gitcomet_core::identity::WindowKind::Main {
            self.host()
        } else {
            main_window_host(cx)
        }
    }
    fn activate(&self, cx: &mut App) -> Result<(), HostError> {
        self.live()?;
        activate_later(self.window_handle, cx);
        Ok(())
    }
    fn open_clone_dialog(&self, address: &str, cx: &mut App) -> Result<(), HostError> {
        self.live()?;
        if self.kind != gitcomet_core::identity::WindowKind::Main {
            return Err(HostError::Unsupported);
        }
        let weak = self.view.clone();
        let window = self.window_handle;
        let address = address.to_owned();
        cx.defer(move |cx| {
            let _ = window.update(cx, |_, window, cx| {
                let _ = weak.update(cx, |root, cx| root.open_clone_dialog(address, window, cx));
            });
        });
        Ok(())
    }
    fn set_branch_search(
        &self,
        query: String,
        options: gitcomet_core::text_search::TextSearchOptions,
        cx: &mut App,
    ) -> Result<(), HostError> {
        self.live()?;
        let view = self.view.clone();
        cx.defer(move |cx| {
            let _ = view.update(cx, |root, cx| {
                root.sidebar_pane.update(cx, |pane, cx| {
                    pane.set_extension_branch_search(query, options, cx)
                });
            });
        });
        Ok(())
    }
    fn set_commit_message(
        &self,
        repository: &RepositoryHandle,
        message: String,
        cx: &mut App,
    ) -> Result<(), HostError> {
        self.live()?;
        if self.kind != gitcomet_core::identity::WindowKind::Main {
            return Err(HostError::Unsupported);
        }
        let view = self.view.clone();
        let repository = repository.clone();
        cx.defer(move |cx| {
            let _ = view.update(cx, |root, cx| {
                root.details_pane.update(cx, |pane, cx| {
                    pane.set_extension_commit_message(
                        repository.repo_id(),
                        repository.lifetime(),
                        message,
                        cx,
                    )
                });
            });
        });
        Ok(())
    }
    fn external_editors(&self, _cx: &App) -> Vec<gitcomet_extension_api::host::ExternalEditor> {
        crate::external_editor::detect_external_editors()
            .into_iter()
            .map(|editor| gitcomet_extension_api::host::ExternalEditor {
                id: editor.id,
                label: editor.label,
            })
            .collect()
    }
    fn set_external_editor(&self, id: Option<String>, cx: &mut App) -> Result<(), HostError> {
        self.live()?;
        let editor = id
            .map(|id| {
                crate::external_editor::detect_external_editors()
                    .into_iter()
                    .find(|editor| editor.id == id)
                    .map(
                        |editor| gitcomet_state::session::ExternalCodeEditorSetting::Detected {
                            id: editor.id,
                            path: editor.path,
                        },
                    )
                    .ok_or_else(|| HostError::InvalidRequest("This editor is not installed".into()))
            })
            .transpose()?;
        let available = editor.is_some();
        *self.external_editor.borrow_mut() = editor;
        let view = self.view.clone();
        cx.defer(move |cx| {
            let _ = view.update(cx, |root, cx| {
                root.diff_renderer.update(cx, |pane, cx| {
                    pane.extension_editor_available = available;
                    cx.notify();
                });
                root.popover_host.update(cx, |popover, cx| {
                    popover.extension_editor_available = available;
                    cx.notify();
                });
            });
        });
        self.notifier
            .notify(gitcomet_extension_api::Slot::ActionBar);
        Ok(())
    }
    fn terminals(&self, _cx: &App) -> Vec<gitcomet_extension_api::TerminalTab> {
        if self.live().is_err() {
            return Vec::new();
        }
        let terminals = self.terminals.borrow();
        self.state
            .borrow()
            .repos
            .iter()
            .flat_map(|repo| {
                terminals.get(&repo.id).into_iter().flatten().map(|open| {
                    gitcomet_extension_api::TerminalTab {
                        repository: repository_handle(self.window_id, repo),
                        id: open.id,
                        shell_pid: open.shell_pid,
                    }
                })
            })
            .collect()
    }
    fn focus_terminal(
        &self,
        terminal: &gitcomet_extension_api::TerminalTab,
        cx: &mut App,
    ) -> Result<(), HostError> {
        self.live()?;
        let open = self
            .terminals
            .borrow()
            .get(&terminal.repository.repo_id())
            .is_some_and(|tabs| tabs.iter().any(|open| open.id == terminal.id));
        if !open {
            return Err(HostError::TerminalClosed);
        }
        let view = self.view.clone();
        let handle = self.window_handle;
        let terminal = terminal.clone();
        cx.defer(move |cx| {
            let _ = handle.update(cx, |_, window, cx| {
                let _ = view.update(cx, |root, cx| root.show_terminal_tab(&terminal, window, cx));
            });
        });
        Ok(())
    }
    fn open_terminal(
        &self,
        repository: &RepositoryHandle,
        cwd: &std::path::Path,
        command: Option<&str>,
        cx: &mut App,
    ) -> Result<(), HostError> {
        self.live()?;
        if let Some(command) = command {
            if self.terminal_target.get() == super::TerminalButtonTarget::External {
                return Err(HostError::Unsupported);
            }
            // One line, and nothing a terminal would read as a key of its own.
            if command.chars().any(char::is_control) {
                return Err(HostError::InvalidRequest(
                    "A terminal command is one line without control characters".into(),
                ));
            }
        }
        let cwd = if cwd.is_absolute() {
            cwd.to_owned()
        } else {
            repository.workdir().join(cwd)
        };
        let view = self.view.clone();
        let repository = repository.clone();
        let command = command.map(str::to_owned);
        cx.defer(move |cx| {
            let _ = view.update(cx, |root, cx| {
                root.open_terminal_at(&repository, cwd, command, cx)
            });
        });
        Ok(())
    }
    fn reveal_commit(
        &self,
        repository: &RepositoryHandle,
        commit: &gitcomet_core::domain::CommitId,
        cx: &mut App,
    ) -> Result<(), HostError> {
        self.live()?;
        let view = self.view.clone();
        let handle = self.window_handle;
        let repository = repository.clone();
        let commit = commit.clone();
        cx.defer(move |cx| {
            let _ = handle.update(cx, |_, window, cx| {
                let _ = view.update(cx, |root, cx| {
                    root.reveal_repository_commit(&repository, commit, window, cx);
                });
            });
        });
        Ok(())
    }
    fn set_commit_identity_resolver(
        &self,
        resolver: Option<gitcomet_extension_api::CommitIdentityResolver>,
        _cx: &mut App,
    ) -> Result<(), HostError> {
        self.live()?;
        self.store
            .upgrade()
            .ok_or(HostError::WindowClosed)?
            .set_commit_identity_resolver(resolver);
        Ok(())
    }
    fn dispatch(&self, msg: Msg, _cx: &mut App) -> Result<(), HostError> {
        self.live()?;
        let store = self.store.upgrade().ok_or(HostError::WindowClosed)?;
        store.dispatch(msg);
        Ok(())
    }

    fn open_dialog(
        &self,
        title: SharedString,
        content: DialogContent,
        cx: &mut App,
    ) -> Result<DialogHandle, HostError> {
        self.present_dialog(title, content, None, cx)
    }

    fn open_popover(
        &self,
        title: SharedString,
        anchor: Point<Pixels>,
        content: DialogContent,
        cx: &mut App,
    ) -> Result<DialogHandle, HostError> {
        self.present_dialog(title, content, Some(anchor), cx)
    }

    fn open_file_context_menu(
        &self,
        repository: &RepositoryHandle,
        source: gitcomet_extension_api::ChangeSource,
        file: gitcomet_core::domain::CommitFileChange,
        anchor: Point<Pixels>,
        cx: &mut App,
    ) -> Result<(), HostError> {
        self.live()?;
        if repository.window() != self.window_id {
            return Err(HostError::Unsupported);
        }
        let repo_id = repository.repo_id();
        let kind = match &source {
            gitcomet_extension_api::ChangeSource::LinkedWorktree { path: workdir, .. }
                if workdir != repository.workdir() =>
            {
                let path = file.path;
                use gitcomet_extension_api::{HostedAction, HostedMenuItem};
                let absolute = workdir.join(&path).to_string_lossy().into_owned();
                let relative = path.to_string_lossy().into_owned();
                let window = self.window_id;
                // Linked-worktree files are read-only. Never offer main-checkout
                // staging or editing actions against a different worktree.
                self.open_menu(
                    anchor,
                    vec![
                        HostedMenuItem::action(HostedAction::new(
                            "Copy relative path",
                            move |cx| {
                                crate::clipboard::copy_text(
                                    window,
                                    relative.clone(),
                                    crate::clipboard::CopySource::ContextMenu,
                                    "Relative path",
                                    cx,
                                )
                            },
                        )),
                        HostedMenuItem::action(HostedAction::new(
                            "Copy absolute path",
                            move |cx| {
                                crate::clipboard::copy_text(
                                    window,
                                    absolute.clone(),
                                    crate::clipboard::CopySource::ContextMenu,
                                    "Absolute path",
                                    cx,
                                )
                            },
                        )),
                    ],
                    cx,
                )?;
                return Ok(());
            }
            _ => PopoverKind::ChangeFileMenu {
                repo_id,
                target: source.target_for(&file, None),
                kind: file.kind,
                is_submodule: file.is_submodule,
            },
        };
        let weak = self.view.clone();
        let window_handle = self.window_handle;
        cx.defer(move |cx| {
            let _ = window_handle.update(cx, |_, window, cx| {
                let _ = weak.update(cx, |root, cx| {
                    root.open_popover_at(kind, anchor, window, cx)
                });
            });
        });
        Ok(())
    }

    fn open_menu(
        &self,
        anchor: Point<Pixels>,
        items: Vec<gitcomet_extension_api::HostedMenuItem>,
        cx: &mut App,
    ) -> Result<DialogHandle, HostError> {
        self.open_menu_watched(anchor, items, None, cx)
    }

    fn open_menu_with_on_closed(
        &self,
        anchor: Point<Pixels>,
        items: Vec<gitcomet_extension_api::HostedMenuItem>,
        on_closed: gitcomet_extension_api::OnMenuClosed,
        cx: &mut App,
    ) -> Result<DialogHandle, HostError> {
        let on_closed = crate::view::panels::popover::OnClosed::new(on_closed, cx);
        self.open_menu_watched(anchor, items, Some(on_closed), cx)
    }

    fn toast(
        &self,
        kind: gitcomet_extension_api::NotificationKind,
        message: SharedString,
        actions: Vec<gitcomet_extension_api::HostedAction>,
        cx: &mut App,
    ) -> Result<(), HostError> {
        self.live()?;
        let weak = self.view.clone();
        cx.defer(move |cx| {
            let _ = weak.update(cx, |root, cx| {
                use gitcomet_extension_api::NotificationKind;
                if kind == NotificationKind::Error {
                    root.report_error(
                        ErrorReport {
                            repo_id: root.active_repo_id(),
                            message: message.to_string(),
                            actions: actions.into_iter().map(ErrorAction::Hosted).collect(),
                            ..ErrorReport::default()
                        },
                        cx,
                    );
                } else {
                    let kind = match kind {
                        NotificationKind::Success => components::ToastKind::Success,
                        _ => components::ToastKind::Warning,
                    };
                    root.toast_host.update(cx, |host, cx| {
                        host.push_hosted_toast(kind, message.to_string(), actions, cx)
                    });
                }
            });
        });
        Ok(())
    }

    fn progress(
        &self,
        spec: gitcomet_extension_api::ProgressCardSpec,
        cx: &mut App,
    ) -> Result<gitcomet_extension_api::ProgressCard, HostError> {
        self.live()?;
        let card = Rc::new(HostedProgressCard::new(self.view.clone()));
        card.to_toast_host(cx, {
            let (id, released) = (card.id, card.released.clone());
            move |host, cx| host.open_hosted_progress(id, spec, released, cx)
        });
        Ok(gitcomet_extension_api::ProgressCard::new(card))
    }

    fn open_window(
        &self,
        title: SharedString,
        content: gitcomet_extension_api::WindowContent,
        on_closed: gitcomet_extension_api::OnWindowClosed,
        cx: &mut App,
    ) -> Result<gitcomet_extension_api::PopOutWindow, HostError> {
        self.live()?;
        super::pop_out::open(self.window_id, title, content, on_closed, cx)
    }

    fn open_url(&self, url: &str, cx: &mut App) -> Result<(), HostError> {
        self.launch(super::platform_open::Launch::Url(url.to_string()), cx)
    }

    fn open_path(&self, path: &std::path::Path, cx: &mut App) -> Result<(), HostError> {
        self.launch(super::platform_open::Launch::Path(path.to_path_buf()), cx)
    }

    fn request_restart(
        &self,
        executable: std::path::PathBuf,
        cx: &mut App,
    ) -> Result<(), HostError> {
        self.live()?;
        request_restart(executable, cx)
    }

    fn notify(&self, message: SharedString, cx: &mut App) -> Result<(), HostError> {
        let view = self.view.upgrade().ok_or(HostError::WindowClosed)?;
        cx.defer(move |cx| {
            view.update(cx, |root, cx| {
                root.push_toast(components::ToastKind::Success, message.to_string(), cx);
            });
        });
        Ok(())
    }

    fn workspace_state(
        &self,
        extension: &ExtensionId,
        cx: &App,
    ) -> Result<Option<serde_json::Value>, HostError> {
        let workspace_id = self.workspace_id(cx)?;
        Ok(crate::workspaces::workspace(cx, workspace_id)
            .and_then(|workspace| workspace.extensions.get(extension.as_str()).cloned()))
    }

    fn set_workspace_state(
        &self,
        extension: &ExtensionId,
        value: serde_json::Value,
        cx: &mut App,
    ) -> Result<Result<(), StorageError>, HostError> {
        let workspace_id = self.workspace_id(cx)?;
        Ok(crate::workspaces::set_workspace_extension_state(
            cx,
            workspace_id,
            extension.as_str(),
            Some(value),
        )
        .map(|_| ())
        .map_err(StorageError::from))
    }
}

/// A main window's side of the extension host: its [`WindowHost`] and the
/// state snapshot behind it. Only exists when an extension is registered.
pub(in crate::view) struct ExtensionWindow {
    instances: WindowExtensions,
    notifier: HostNotifier,
    _notifications: gpui::Task<()>,
    _closed: gpui::Subscription,
    host: WindowHost,
    state: Rc<std::cell::RefCell<Arc<AppState>>>,
    theme: Rc<std::cell::Cell<AppTheme>>,
    observers: Rc<StateObservers>,
    bottom_panels: super::extension_panels::SharedBottomPanels,
    canvas_overlays: super::canvas_overlays::SharedCanvasOverlays,
    diff_panes: SharedDiffPanes,
    /// Scopes diff shortcuts to the displayed extension tab in Details.
    pub(in crate::view) details_tab_focus: gpui::FocusHandle,
    external_editor:
        Rc<std::cell::RefCell<Option<gitcomet_state::session::ExternalCodeEditorSetting>>>,
    terminals: SharedTerminals,
    terminal_target: Rc<std::cell::Cell<super::TerminalButtonTarget>>,
}

impl ExtensionWindow {
    pub(in crate::view) fn new(
        window: &Window,
        store: &Arc<AppStore>,
        state: Arc<AppState>,
        theme: AppTheme,
        diff_environment: super::hosted::environment::DiffPaneEnvironment,
        view_mode: GitCometViewMode,
        history_visits: SharedHistoryVisits,
        side_panels: WeakEntity<super::side_panels::SidePanels>,
        cx: &mut gpui::Context<GitCometView>,
    ) -> Option<Self> {
        use gitcomet_core::identity::WindowKind;
        let kind = match view_mode {
            GitCometViewMode::Normal => WindowKind::Main,
            GitCometViewMode::FocusedMergetool => WindowKind::FocusedMergetool,
            GitCometViewMode::FocusedDiff => WindowKind::FocusedDiff,
        };
        // The focused difftool hosts its own pane, so it has a host even
        // without extensions.
        let registry = registry(cx)
            .or_else(|| (kind == WindowKind::FocusedDiff).then(|| Rc::new(Registry::default())))?;
        let external_editor = Rc::default();
        let terminals: SharedTerminals = Rc::default();
        let terminal_target = Rc::new(std::cell::Cell::new(super::TerminalButtonTarget::default()));
        let diff_panes: SharedDiffPanes = Rc::default();
        let bottom_panels = Rc::new(std::cell::RefCell::new(
            super::extension_panels::BottomPanels::new(registry.bottom_panels()),
        ));
        let canvas_overlays = Rc::new(std::cell::RefCell::new(
            super::canvas_overlays::CanvasOverlays::new(registry.canvas_overlays()),
        ));
        let state = Rc::new(std::cell::RefCell::new(state));
        let theme = Rc::new(std::cell::Cell::new(theme));
        let observers = Rc::new(StateObservers::default());
        let open = Rc::new(std::cell::Cell::new(true));
        let instances: WindowExtensions = Rc::default();
        let (wake, notifications) = smol::channel::bounded(1);
        let sender = wake.clone();
        let notifier = HostNotifier::new(move || {
            let _ = sender.try_send(());
        });
        let pending = notifier.clone();
        let notification_task = cx.spawn(async move |view, cx| {
            while notifications.recv().await.is_ok() {
                let slots = pending.take_pending();
                if view
                    .update(cx, |view, cx| {
                        for slot in Slot::ALL.iter().copied() {
                            if slots & slot.mask() != 0 {
                                view.invalidate_extension_slot(slot, cx);
                            }
                        }
                    })
                    .is_err()
                {
                    break;
                }
            }
        });
        let window_handle = window.window_handle();
        let host_window = Rc::new(HostWindow {
            open: open.clone(),
            kind,
            notifier: notifier.clone(),
            window_id: window_handle.window_id(),
            window_handle,
            view: cx.weak_entity(),
            store: Arc::downgrade(store),
            state: Rc::clone(&state),
            theme: Rc::clone(&theme),
            observers: Rc::clone(&observers),
            side_panels,
            bottom_panels: Rc::clone(&bottom_panels),
            canvas_overlays: Rc::clone(&canvas_overlays),
            history_visits,
            diff_panes: Rc::clone(&diff_panes),
            diff_environment,
            external_editor: Rc::clone(&external_editor),
            terminals: Rc::clone(&terminals),
            terminal_target: Rc::clone(&terminal_target),
        });
        *observers.host.borrow_mut() = Some(Rc::downgrade(&host_window));
        gitcomet_ui_kit::globals::update_default::<OpenHosts, _>(cx, |hosts| {
            hosts
                .0
                .insert(window_handle.window_id(), Rc::downgrade(&host_window))
        });
        let closing_host = Rc::downgrade(&host_window);
        let closing_instances = instances.clone();
        let closing_notifier = notifier.clone();
        let closed = cx.on_window_closed(move |cx, closed| {
            if closed != window_handle.window_id() {
                return;
            }
            open.set(false);
            closing_notifier.close();
            wake.close();
            gitcomet_ui_kit::globals::update_default::<OpenHosts, _>(cx, |hosts| {
                hosts.0.remove(&closed)
            });
            if let Some(host) = closing_host.upgrade() {
                let handle = WindowHost::new(host.clone());
                for instance in closing_instances.borrow_mut().iter_mut() {
                    crate::view::perf::extension_dispatch();
                    instance.on_event(&ShellEvent::WindowClosed, &handle, cx);
                }
                closing_instances.borrow_mut().clear();
                *host.state.borrow_mut() = Arc::default();
                host.observers.observers.borrow_mut().clear();
                *host.bottom_panels.borrow_mut() = Default::default();
                *host.canvas_overlays.borrow_mut() = Default::default();
                *host.history_visits.borrow_mut() = Default::default();
                host.diff_panes.borrow_mut().clear();
                host.terminals.borrow_mut().clear();
            }
        });
        Some(Self {
            instances,
            notifier,
            _notifications: notification_task,
            _closed: closed,
            host: WindowHost::new(host_window),
            state,
            theme,
            observers,
            bottom_panels,
            canvas_overlays,
            diff_panes,
            details_tab_focus: cx.focus_handle(),
            external_editor,
            terminals,
            terminal_target,
        })
    }

    /// The renderer of the hosted diff pane the diff keys should act on:
    /// among the panes drawn inside `scope` in the last frame, the one
    /// holding focus, else the one engaged with most recently.
    pub(in crate::view) fn diff_pane_for_keys(
        &self,
        in_scope: impl Fn(&gpui::FocusHandle) -> bool,
        window: &Window,
        cx: &App,
    ) -> Option<Entity<DiffRenderer>> {
        let mut panes = self.diff_panes.borrow_mut();
        panes.retain(|pane| pane.upgrade().is_some());
        panes
            .iter()
            .filter_map(|pane| {
                let pane = pane.upgrade()?;
                let pane = pane.read(cx);
                let renderer = pane.renderer()?.clone();
                let focus = renderer.read(cx).diff_panel_focus_handle.clone();
                in_scope(&focus)
                    .then(|| (focus.contains_focused(window, cx), pane.engaged(), renderer))
            })
            .max_by_key(|(focused, engaged, _)| (*focused, *engaged))
            .map(|(_, _, renderer)| renderer)
    }

    pub(in crate::view) fn external_editor(
        &self,
    ) -> Option<gitcomet_state::session::ExternalCodeEditorSetting> {
        self.external_editor.borrow().clone()
    }

    pub(in crate::view) fn host(&self) -> WindowHost {
        self.host.clone()
    }

    pub(in crate::view) fn bottom_panels(&self) -> super::extension_panels::SharedBottomPanels {
        Rc::clone(&self.bottom_panels)
    }

    pub(in crate::view) fn canvas_overlays(&self) -> super::canvas_overlays::SharedCanvasOverlays {
        Rc::clone(&self.canvas_overlays)
    }

    /// Publishes the view's latest state to extension handles and schedules
    /// one notification for its observers, if any.
    pub(in crate::view) fn set_state(
        &self,
        state: &Arc<AppState>,
        changed_repositories: Option<&FxHashSet<RepoKey>>,
        cx: &mut App,
    ) {
        if Arc::ptr_eq(&self.state.borrow(), state) {
            return;
        }
        let previous = self.state.replace(Arc::clone(state));
        self.observers.changed(cx);
        if !self.instances.borrow().is_empty() {
            let handle = |repo: &RepoState| repository_handle(self.host.id(), repo);
            let mut events = Vec::new();
            if let Some(open) = changed_repositories {
                for old in &previous.repos {
                    if !open.contains(&repo_key(old)) {
                        events.push(ShellEvent::RepositoryClosed(handle(old)));
                    }
                }
                let previous_keys: FxHashSet<_> = previous.repos.iter().map(repo_key).collect();
                for repo in &state.repos {
                    if !previous_keys.contains(&repo_key(repo)) {
                        events.push(ShellEvent::RepositoryOpened(handle(repo)));
                    }
                }
            }
            if previous.active_repo != state.active_repo {
                events.push(ShellEvent::ActiveRepositoryChanged(
                    state
                        .active_repo
                        .and_then(|id| state.repos.iter().find(|repo| repo.id == id))
                        .map(handle),
                ));
            }
            events.push(ShellEvent::StateChanged);
            for event in events {
                self.emit(event, cx);
            }
        }
    }

    /// Publishes each repository's open terminal tabs to extension handles.
    pub(in crate::view) fn set_terminals(&self, tabs: FxHashMap<RepoId, Vec<OpenTerminal>>) {
        *self.terminals.borrow_mut() = tabs;
    }

    /// Publishes where the user's terminal button opens a terminal.
    pub(in crate::view) fn set_terminal_target(&self, target: super::TerminalButtonTarget) {
        self.terminal_target.set(target);
    }

    pub(in crate::view) fn set_theme(&self, theme: AppTheme, cx: &mut App) {
        self.theme.set(theme);
        self.emit(ShellEvent::ThemeChanged, cx);
    }

    pub(in crate::view) fn emit(&self, event: ShellEvent, cx: &mut App) {
        if self.instances.borrow().is_empty() {
            return;
        }
        let instances = Rc::downgrade(&self.instances);
        let host = self.host.clone();
        cx.defer(move |cx| {
            if !host.is_open(cx) {
                return;
            }
            if let Some(instances) = instances.upgrade() {
                for instance in instances.borrow_mut().iter_mut() {
                    crate::view::perf::extension_dispatch();
                    instance.on_event(&event, &host, cx);
                }
            }
        });
    }
}

impl Drop for ExtensionWindow {
    /// The window is gone: handles extensions still hold keep neither its
    /// last snapshot nor their observers.
    fn drop(&mut self) {
        self.notifier.close();
        self.instances.borrow_mut().clear();
        *self.state.borrow_mut() = Arc::default();
        self.terminals.borrow_mut().clear();
        self.observers.observers.borrow_mut().clear();
        // Built panels can hold host handles, which share this same panel map.
        // Break that ownership cycle when the window goes away.
        *self.bottom_panels.borrow_mut() = Default::default();
        *self.canvas_overlays.borrow_mut() = Default::default();
    }
}

pub(in crate::view) fn next_dialog_id() -> u64 {
    use std::sync::atomic::{AtomicU64, Ordering};
    static NEXT: AtomicU64 = AtomicU64::new(1);
    NEXT.fetch_add(1, Ordering::Relaxed)
}

/// Builds the window's status items, commit box items and chrome and tells
/// every extension the window opened. Deferred so both run after the window's
/// own construction. Only main windows have the bars and commit box to fill.
pub(crate) fn window_opened(view: &Entity<GitCometView>, cx: &mut App) {
    let Some(registry) = registry(cx) else {
        return;
    };
    let Some(host) = view.read(cx).extension_window.as_ref().map(|w| w.host()) else {
        return;
    };
    let full_chrome = renders_full_chrome(view.read(cx).view_mode);
    let window_handle = view.read(cx).window_handle;
    let view = view.downgrade();
    cx.defer(move |cx| {
        let _ = window_handle.update(cx, |_, window, cx| {
            let instances: Vec<_> = registry
                .instances()
                .iter()
                .filter_map(|extension| {
                    crate::view::perf::extension_dispatch();
                    extension.window_opened(host.clone(), window, cx)
                })
                .collect();
            if let Some(view) = view.upgrade() {
                view.update(cx, |root, _| {
                    if let Some(extension) = &root.extension_window {
                        *extension.instances.borrow_mut() = instances;
                    }
                });
            }
        });
        if full_chrome && !registry.status_items().is_empty() {
            let _ = window_handle.update(cx, |_, window, cx| {
                let (action_items, status_items): (Vec<_>, Vec<_>) = registry
                    .status_items()
                    .iter()
                    .map(|(_, item)| {
                        super::perf::extension_dispatch();
                        (
                            item.location,
                            item.view.clone(),
                            (item.build)(host.clone(), window, cx),
                        )
                    })
                    .partition(|(location, _, _)| location.is_action_bar());
                if let Some(view) = view.upgrade() {
                    view.update(cx, |root, cx| {
                        root.bottom_status_bar
                            .update(cx, |bar, cx| bar.set_extension_items(status_items, cx));
                        root.action_bar
                            .update(cx, |bar, cx| bar.set_extension_items(action_items, cx));
                    });
                }
            });
        }
        if full_chrome && !registry.commit_box_items().is_empty() {
            let _ = window_handle.update(cx, |_, window, cx| {
                let items: Vec<_> = registry
                    .commit_box_items()
                    .iter()
                    .map(|(_, item)| {
                        super::perf::extension_dispatch();
                        (item.build)(host.clone(), window, cx)
                    })
                    .collect();
                if let Some(view) = view.upgrade() {
                    view.update(cx, |root, cx| {
                        root.details_pane
                            .update(cx, |pane, cx| pane.set_extension_commit_items(items, cx));
                    });
                }
            });
        }
        if registry.edition_strip().is_some() || registry.title_bar_brand().is_some() {
            let _ = window_handle.update(cx, |_, window, cx| {
                let edition = registry
                    .edition_strip()
                    .filter(|_| full_chrome)
                    .map(|item| {
                        super::perf::extension_dispatch();
                        (item.build)(host.clone(), window, cx)
                    });
                let brand = registry.title_bar_brand().map(|item| {
                    super::perf::extension_dispatch();
                    (item.build)(host.clone(), window, cx)
                });
                let _ = view.update(cx, |root, cx| {
                    root.bottom_status_bar
                        .update(cx, |bar, cx| bar.set_edition_strip(edition, cx));
                    root.title_bar
                        .update(cx, |bar, cx| bar.set_brand(brand, cx));
                });
            });
        }
    });
}

/// Palette ids of extension commands: this prefix, then the contribution id.
const EXTENSION_COMMAND_PREFIX: &str = "extension:";

/// The contribution id inside an extension command's palette id.
pub(in crate::view) fn command_id_from_palette(palette_id: &str) -> Option<&str> {
    palette_id.strip_prefix(EXTENSION_COMMAND_PREFIX)
}

impl GitCometView {
    pub(crate) fn extension_open_repositories(
        &mut self,
        paths: Vec<std::path::PathBuf>,
    ) -> Result<WindowHost, HostError> {
        for path in paths {
            self.store.dispatch(Msg::OpenRepo(path));
        }
        self.extension_window
            .as_ref()
            .map(ExtensionWindow::host)
            .ok_or(HostError::Unsupported)
    }
    pub(in crate::view) fn invalidate_extension_slot(
        &mut self,
        slot: Slot,
        cx: &mut gpui::Context<Self>,
    ) {
        match slot {
            Slot::Gate => {
                if let Some(gates) = &mut self.window_gates {
                    gates.invalidate();
                }
                cx.notify();
            }
            Slot::ActionBar | Slot::Navigation => self.action_bar.update(cx, |_, cx| cx.notify()),
            Slot::TitleBar => self.title_bar.update(cx, |_, cx| cx.notify()),
            Slot::RepositoryTabs => self.repo_tabs_bar.update(cx, |_, cx| cx.notify()),
            Slot::Status => {
                self.bottom_status_bar.update(cx, |_, cx| cx.notify());
                if registry(cx).is_some_and(|registry| {
                    registry
                        .status_items()
                        .iter()
                        .any(|(_, item)| item.location.is_action_bar())
                }) {
                    self.action_bar.update(cx, |_, cx| cx.notify());
                }
            }
            Slot::Details => self.details_pane.update(cx, |_, cx| cx.notify()),
            Slot::Sidebar => {
                self.sidebar_pane.update(cx, |_, cx| cx.notify());
                self.refresh_collapsed_rail(cx);
            }
            Slot::History => self.main_pane.update(cx, |pane, cx| {
                pane.history_view.update(cx, |_, cx| cx.notify());
            }),
            _ => cx.notify(),
        }
    }
    /// Runs extension command `id` (`<extension>/<local>`) in this window,
    /// for the active repository. Returns whether `id` named a command.
    pub(in crate::view) fn run_extension_command(
        &mut self,
        id: &str,
        cx: &mut gpui::Context<Self>,
    ) -> bool {
        self.run_extension_command_for(id, None, cx)
    }

    /// Like [`Self::run_extension_command`], for repository `target` (a
    /// repository tab's menu) instead of the active one.
    pub(in crate::view) fn run_extension_command_for(
        &mut self,
        id: &str,
        target: Option<RepoId>,
        cx: &mut gpui::Context<Self>,
    ) -> bool {
        let Some(registry) = registry(cx) else {
            return false;
        };
        let Some((_, command)) = registry
            .commands()
            .iter()
            .find(|(command_id, _)| command_id.to_string() == id)
        else {
            return false;
        };
        let Some(host) = self.extension_window.as_ref().map(ExtensionWindow::host) else {
            return false;
        };
        let run = Rc::clone(&command.run);
        let requires_repository = command.requires_repository;
        let requirement = command.repository_requirement;
        let store = Arc::clone(&self.store);
        let window_handle = self.window_handle;
        let window_id = window_handle.window_id();
        let target = match target {
            Some(repo_id) => {
                let Some(repo) = self.state.repos.iter().find(|repo| repo.id == repo_id) else {
                    return true;
                };
                Some(repository_handle(window_id, repo))
            }
            None => None,
        };
        // Deferred: the command reads this window through its host, and the
        // view is borrowed while it updates.
        cx.defer(move |cx| {
            let _ = window_handle.update(cx, |_, window, cx| {
                let repository = match target {
                    Some(target) => {
                        if host.check(&target, cx).is_err() {
                            return;
                        }
                        Some(target)
                    }
                    None => host.active_repository(cx).ok().flatten(),
                };
                if requires_repository && repository.is_none() {
                    return;
                }
                if requirement.needs_working_tree() {
                    let has_working_tree = repository.as_ref().is_some_and(|repository| {
                        store
                            .snapshot()
                            .repos
                            .iter()
                            .find(|repo| repo.id == repository.repo_id())
                            .is_some_and(RepoState::has_working_tree)
                    });
                    if !has_working_tree {
                        let _ = host.toast(
                            gitcomet_extension_api::NotificationKind::Warning,
                            gitcomet_core::domain::WORKING_TREE_REQUIRED_MESSAGE,
                            Vec::new(),
                            cx,
                        );
                        return;
                    }
                }
                crate::view::perf::extension_dispatch();
                run(
                    CommandContext {
                        window: host,
                        repository,
                    },
                    window,
                    cx,
                );
            });
        });
        true
    }

    /// Runs branch or commit menu entry `id` for `target` in repository
    /// `repo_id`. False when no such entry is registered.
    pub(in crate::view) fn run_ref_menu_item(
        &mut self,
        id: &str,
        repo_id: RepoId,
        target: RefMenuTarget,
        cx: &mut gpui::Context<Self>,
    ) -> bool {
        let Some(registry) = registry(cx) else {
            return false;
        };
        let Some((_, item)) = registry
            .ref_menu_items()
            .iter()
            .find(|(item_id, _)| item_id.to_string() == id)
        else {
            return false;
        };
        let Some(host) = self.extension_window.as_ref().map(ExtensionWindow::host) else {
            return false;
        };
        let Some(repo) = self.state.repos.iter().find(|repo| repo.id == repo_id) else {
            return true;
        };
        let window_handle = self.window_handle;
        let repository = repository_handle(window_handle.window_id(), repo);
        let run = Rc::clone(&item.run);
        // Deferred like commands: the entry reads this window through its
        // host, and the view is borrowed while it updates.
        cx.defer(move |cx| {
            let _ = window_handle.update(cx, |_, window, cx| {
                if host.check(&repository, cx).is_err() {
                    return;
                }
                crate::view::perf::extension_dispatch();
                run(
                    RefMenuContext {
                        window: host,
                        repository,
                        target,
                    },
                    window,
                    cx,
                );
            });
        });
        true
    }
}

impl GitCometView {
    /// Says why an extension refused to open a repository.
    pub(crate) fn show_repository_entry_denial(
        &mut self,
        reason: SharedString,
        cx: &mut gpui::Context<Self>,
    ) {
        self.push_toast(components::ToastKind::Warning, reason.to_string(), cx);
    }

    /// Shows an extension's dialog.
    pub(in crate::view) fn open_extension_dialog(
        &mut self,
        dialog_id: u64,
        title: SharedString,
        content: DialogContent,
        window: &mut Window,
        cx: &mut gpui::Context<Self>,
    ) {
        let content = content(window, cx);
        self.popover_host.update(cx, |host, cx| {
            host.open_extension_dialog(dialog_id, title, content, window, cx);
        });
    }

    pub(in crate::view) fn close_extension_dialog(
        &mut self,
        dialog_id: u64,
        window: &mut Window,
        cx: &mut gpui::Context<Self>,
    ) {
        self.popover_host.update(cx, |host, cx| {
            host.close_extension_dialog(dialog_id, window, cx);
        });
    }
}

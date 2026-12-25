//! The window registry: finding, focusing, closing, and quitting main windows.

use super::*;

#[derive(Clone, PartialEq)]
pub(super) struct GitCometWindowEntry {
    pub(super) handle: gpui::AnyWindowHandle,
    pub(super) view: gpui::WeakEntity<GitCometView>,
    pub(super) diff_renderer: gpui::WeakEntity<DiffRenderer>,
    pub(super) documents: gpui::WeakEntity<crate::view::documents::DocumentsView>,
    pub(super) view_mode: GitCometViewMode,
    pub(super) diff_fallback_enabled: bool,
    pub(super) workspace_id: Option<session::WorkspaceId>,
    pub(super) repo_paths: std::sync::Arc<[PathBuf]>,
}

#[derive(Default)]
pub(super) struct GitCometWindowRegistry {
    pub(super) windows: FxHashMap<gpui::WindowId, GitCometWindowEntry>,
    pub(super) last_focused_normal_window: Option<gpui::WindowId>,
    external_diff_windows: FxHashMap<gpui::WindowId, gpui::WindowId>,
}
gitcomet_ui_kit::global_state!(GitCometWindowRegistry);

impl GitCometWindowRegistry {
    pub(super) fn normal_window_owner(&self, id: gpui::WindowId) -> Option<&GitCometWindowEntry> {
        let owner = self.external_diff_windows.get(&id).unwrap_or(&id);
        self.windows
            .get(owner)
            .filter(|entry| entry.view_mode == GitCometViewMode::Normal)
    }
}

pub(crate) fn route_document_to_existing_window(
    repository: &Path,
    path: &Path,
    display: bool,
    cx: &mut App,
) -> bool {
    let window = cx
        .try_global::<GitCometWindowRegistry>()
        .and_then(|r| {
            r.windows
                .values()
                .find(|w| w.repo_paths.iter().any(|p| p == repository))
        })
        .cloned();
    let Some(window) = window else {
        return false;
    };
    let root = repository.to_path_buf();
    let path = path.to_path_buf();
    cx.defer(move |cx| {
        let _ = window.view.update(cx, |view, cx| {
            view.queue_repository_document(root, path, display, cx)
        });
        if display {
            activate_gitcomet_window(cx, window.handle);
        }
    });
    true
}

fn filesystem_document_windows(
    cx: &App,
) -> Vec<gpui::WeakEntity<crate::view::documents::DocumentsView>> {
    cx.try_global::<GitCometWindowRegistry>()
        .map(|r| r.windows.values().map(|w| w.documents.clone()).collect())
        .unwrap_or_default()
}

fn filesystem_document_owners(cx: &App) -> Vec<crate::view::documents::buffers::DocumentOwner> {
    filesystem_document_windows(cx)
        .into_iter()
        .filter_map(|documents| Some(documents.upgrade()?.read(cx).document_owner()))
        .collect()
}

pub(crate) fn filesystem_has_unsaved_buffers(paths: &[PathBuf], cx: &App) -> bool {
    filesystem_document_windows(cx).iter().any(|docs| {
        docs.upgrade()
            .is_some_and(|docs| docs.read(cx).filesystem_has_unsaved(paths, cx))
    })
}

/// The given paths that are, or contain, a buffer with unsaved edits.
pub(crate) fn filesystem_unsaved_buffer_paths(paths: &[PathBuf], cx: &App) -> Vec<PathBuf> {
    paths
        .iter()
        .filter(|path| filesystem_has_unsaved_buffers(std::slice::from_ref(*path), cx))
        .cloned()
        .collect()
}

pub(crate) fn resolve_filesystem_buffers(paths: &[PathBuf], save: bool, cx: &mut App) {
    for owner in filesystem_document_owners(cx) {
        owner.resolve(None, Some(paths), save, cx);
    }
}

pub(crate) fn filesystem_saves_drained(cx: &App) -> bool {
    filesystem_document_owners(cx)
        .iter()
        .all(|owner| owner.saves_drained(None) && owner.operations_drained(cx))
}

pub(crate) fn pause_filesystem_editors(id: gitcomet_core::filesystem::OperationId, cx: &mut App) {
    for owner in filesystem_document_owners(cx) {
        owner.pause_presenters(id, cx);
    }
}

pub(crate) fn finish_filesystem_editors(
    id: gitcomet_core::filesystem::OperationId,
    changes: &[gitcomet_core::filesystem::PathChange],
    journal: Option<gitcomet_core::filesystem::JournalMove>,
    versions: &std::collections::BTreeMap<PathBuf, gitcomet_core::filesystem::DiskVersion>,
    undo: bool,
    redo: bool,
    cx: &mut App,
) {
    for owner in filesystem_document_owners(cx) {
        owner.finish_presenters(id, changes, versions, cx);
    }
    let views: Vec<_> = cx
        .try_global::<GitCometWindowRegistry>()
        .map(|r| r.windows.values().map(|w| w.view.clone()).collect())
        .unwrap_or_default();
    for view in views {
        let changes = changes.to_vec();
        // The originating view is already being updated; defer to avoid updating it
        // re-entrantly while broadcasting a cross-window path change.
        cx.defer(move |cx| {
            let _ = view.update(cx, |view, cx| {
                view.notify_filesystem_paths_changed(id, changes, journal, undo, redo, cx)
            });
        });
    }
}

#[derive(Default)]
pub(super) struct ProcessStartupHooksState {
    pub(super) ran: bool,
}
gitcomet_ui_kit::global_state!(ProcessStartupHooksState);

#[cfg(test)]
#[derive(Default)]
pub(super) struct StartupHookInvocationCount(pub(super) usize, pub(super) Option<gpui::WindowId>);
#[cfg(test)]
gitcomet_ui_kit::global_state!(StartupHookInvocationCount);

#[cfg(test)]
pub(crate) fn record_startup_hook_invocation_for_test(cx: &mut App, window_id: gpui::WindowId) {
    gitcomet_ui_kit::globals::update_default::<StartupHookInvocationCount, _>(cx, |count| {
        count.0 += 1;
        count.1 = Some(window_id);
    });
}

#[cfg(test)]
pub(super) fn startup_hook_invocation_count_for_test(cx: &mut App) -> usize {
    gitcomet_ui_kit::globals::update_default::<StartupHookInvocationCount, _>(cx, |count| count.0)
}

pub(super) fn run_process_startup_hooks_once(cx: &mut App, startup_window: Option<gpui::WindowId>) {
    // Native activation can still be queued; route hooks to the chosen startup
    // window directly instead of depending on whichever window has focus now.
    let Some(window) = startup_window.and_then(|id| normal_gitcomet_window_by_id(cx, id)) else {
        return;
    };
    let should_run =
        gitcomet_ui_kit::globals::update_default::<ProcessStartupHooksState, _>(cx, |state| {
            if state.ran {
                false
            } else {
                state.ran = true;
                true
            }
        });
    if !should_run {
        return;
    }
    let _ = window.view.update(cx, |view, cx| {
        view.run_process_startup_hooks(cx);
    });
}

pub(crate) fn sync_gitcomet_window_registry(
    cx: &mut App,
    handle: gpui::AnyWindowHandle,
    view: gpui::WeakEntity<GitCometView>,
    diff_renderer: gpui::WeakEntity<DiffRenderer>,
    documents: gpui::WeakEntity<crate::view::documents::DocumentsView>,
    view_mode: GitCometViewMode,
    workspace_id: Option<session::WorkspaceId>,
    repo_paths: Arc<[PathBuf]>,
) {
    let entry = GitCometWindowEntry {
        diff_fallback_enabled: cx
            .try_global::<GitCometWindowRegistry>()
            .and_then(|registry| registry.windows.get(&handle.window_id()))
            .map_or(view_mode == GitCometViewMode::Normal, |entry| {
                entry.diff_fallback_enabled
            }),
        handle,
        view,
        diff_renderer,
        documents,
        view_mode,
        workspace_id,
        repo_paths,
    };
    // Every store tick lands here; skip the lease when nothing moved.
    let unchanged = cx
        .try_global::<GitCometWindowRegistry>()
        .and_then(|registry| registry.windows.get(&handle.window_id()))
        .is_some_and(|current| *current == entry);
    if !unchanged {
        gitcomet_ui_kit::globals::update_default::<GitCometWindowRegistry, _>(cx, |registry| {
            registry.windows.insert(handle.window_id(), entry);
        });
    }
}

/// Names `external` as the window drawing `main`'s diff, or forgets it.
pub(crate) fn set_external_diff_window(
    external: gpui::WindowId,
    main: Option<gpui::WindowId>,
    cx: &mut App,
) {
    gitcomet_ui_kit::globals::update_default::<GitCometWindowRegistry, _>(
        cx,
        |registry| match main {
            Some(main) => {
                registry.external_diff_windows.insert(external, main);
            }
            None => {
                registry.external_diff_windows.remove(&external);
            }
        },
    );
}

pub(crate) fn set_diff_fallback_enabled(window: gpui::WindowId, enabled: bool, cx: &mut App) {
    gitcomet_ui_kit::globals::update::<GitCometWindowRegistry, _>(cx, |registry| {
        if let Some(entry) = registry.windows.get_mut(&window) {
            entry.diff_fallback_enabled = enabled && entry.view_mode == GitCometViewMode::Normal;
        }
    });
}

pub(crate) fn mark_gitcomet_window_focused(cx: &mut App, window_id: gpui::WindowId) {
    gitcomet_ui_kit::globals::update_default::<GitCometWindowRegistry, _>(cx, |registry| {
        if registry
            .windows
            .get(&window_id)
            .is_some_and(|entry| entry.view_mode == GitCometViewMode::Normal)
        {
            registry.last_focused_normal_window = Some(window_id);
        }
    });
}

pub(super) fn gitcomet_window_entries(cx: &mut App) -> Vec<GitCometWindowEntry> {
    let live_window_ids: FxHashSet<_> = cx
        .windows()
        .into_iter()
        .map(|window| window.window_id())
        .collect();
    gitcomet_ui_kit::globals::update_default::<GitCometWindowRegistry, _>(cx, |registry| {
        registry
            .windows
            .retain(|window_id, _| live_window_ids.contains(window_id));
        if registry
            .last_focused_normal_window
            .is_some_and(|window_id| !live_window_ids.contains(&window_id))
        {
            registry.last_focused_normal_window = None;
        }
        registry.windows.values().cloned().collect()
    })
}

pub(super) fn flush_open_workspace_environments(cx: &mut App) {
    for entry in gitcomet_window_entries(cx) {
        if entry.view_mode != GitCometViewMode::Normal {
            continue;
        }
        let _ = entry.view.update(cx, |view, cx| {
            view.flush_workspace_environment(cx);
        });
    }
}

pub(super) fn last_focused_normal_window_id(cx: &mut App) -> Option<gpui::WindowId> {
    gitcomet_ui_kit::globals::read_default::<GitCometWindowRegistry, _>(cx, |registry| {
        registry.last_focused_normal_window
    })
}

pub(super) fn active_gitcomet_window_entry(cx: &mut App) -> Option<GitCometWindowEntry> {
    let active_window_id = cx.active_window()?.window_id();
    gitcomet_window_entries(cx)
        .into_iter()
        .find(|entry| entry.handle.window_id() == active_window_id)
}

pub(super) fn entry_contains_repo_path(entry: &GitCometWindowEntry, path: &Path) -> bool {
    entry.repo_paths.iter().any(|repo_path| repo_path == path)
}

/// Reject a missing destination or a move within the same workspace before
/// save/discard and terminal-shutdown guards can change editor or terminal state.
pub(crate) fn repository_move_target_is_noop<C>(
    cx: &mut C,
    source_window_id: gpui::WindowId,
    target_workspace: Option<session::WorkspaceId>,
) -> bool
where
    C: std::borrow::BorrowMut<App>,
{
    let Some(target_workspace) = target_workspace else {
        return false;
    };
    let live_windows = live_normal_windows(cx.borrow_mut());
    let Some(source) = live_windows
        .iter()
        .find(|entry| entry.handle.window_id() == source_window_id)
    else {
        return true;
    };
    if source.workspace_id == Some(target_workspace) {
        return true;
    }
    if let Some(target) = live_windows
        .iter()
        .find(|entry| entry.workspace_id == Some(target_workspace))
    {
        return target.handle.window_id() == source_window_id;
    }

    crate::workspaces::workspace(cx.borrow(), target_workspace).is_none()
}

pub(super) fn active_normal_gitcomet_window(cx: &mut App) -> Option<GitCometWindowEntry> {
    let entry = active_gitcomet_window_entry(cx)?;
    (entry.view_mode == GitCometViewMode::Normal).then_some(entry)
}

pub(super) fn normal_gitcomet_window_by_id(
    cx: &mut App,
    window_id: gpui::WindowId,
) -> Option<GitCometWindowEntry> {
    gitcomet_window_entries(cx).into_iter().find(|entry| {
        entry.handle.window_id() == window_id && entry.view_mode == GitCometViewMode::Normal
    })
}

fn gitcomet_window_by_id(cx: &mut App, window_id: gpui::WindowId) -> Option<GitCometWindowEntry> {
    gitcomet_window_entries(cx)
        .into_iter()
        .find(|entry| entry.handle.window_id() == window_id)
}

pub(super) fn update_active_normal_gitcomet_window<R>(
    cx: &mut App,
    f: impl FnOnce(&mut GitCometView, &mut gpui::Context<GitCometView>) -> R,
) -> Option<R> {
    let window = active_normal_gitcomet_window(cx)?;
    window.view.update(cx, f).ok()
}

pub(crate) fn update_active_or_existing_normal_gitcomet_window<R>(
    cx: &mut App,
    f: impl FnOnce(&mut GitCometView, &mut gpui::Context<GitCometView>) -> R,
) -> Option<R> {
    let window = find_normal_gitcomet_window(cx)?;
    window.view.update(cx, f).ok()
}

#[cfg(any(test, target_os = "macos"))]
pub(super) fn check_for_updates_in_active_or_existing_normal_window(cx: &mut App) -> bool {
    let Some(window) = find_normal_gitcomet_window(cx) else {
        return false;
    };
    if cx.active_window().map(|active| active.window_id()) != Some(window.handle.window_id()) {
        activate_gitcomet_window(cx, window.handle);
    }
    window
        .view
        .update(cx, |view, cx| view.check_for_updates_manually(cx))
        .is_ok()
}

#[cfg(any(test, target_os = "macos"))]
pub(super) fn manual_update_check_menu_disabled(
    unavailable: bool,
    normal_window_available: bool,
) -> bool {
    unavailable || !normal_window_available
}

pub(super) fn normal_gitcomet_window_blocks_repository_management_actions(
    cx: &mut App,
    window: &GitCometWindowEntry,
) -> bool {
    window
        .view
        .update(cx, |view, _cx| view.blocks_repository_management_actions())
        .unwrap_or(false)
}

pub(super) fn existing_normal_gitcomet_window_blocks_repository_management_actions(
    cx: &mut App,
) -> bool {
    let Some(window) = find_normal_gitcomet_window(cx) else {
        return false;
    };
    normal_gitcomet_window_blocks_repository_management_actions(cx, &window)
}

pub(super) fn locate_file_in_active_or_existing_normal_window(cx: &mut App) {
    let Some(window) = find_normal_gitcomet_window(cx) else {
        return;
    };
    if window
        .view
        .update(cx, |view, cx| view.locate_open_file_in_explorer(cx))
        .is_err()
    {
        return;
    }
    if cx.active_window().map(|active| active.window_id()) != Some(window.handle.window_id()) {
        activate_gitcomet_window(cx, window.handle);
    }
}

#[derive(Clone, Copy)]
pub(crate) enum AppVisibility {
    Hide,
    HideOthers,
    ShowAll,
}

/// The macOS commands that hide and show whole apps. No other platform has
/// them.
pub(crate) fn set_app_visibility(change: AppVisibility, cx: &mut App) {
    #[cfg(target_os = "macos")]
    match change {
        AppVisibility::Hide => cx.hide(),
        AppVisibility::HideOthers => cx.hide_other_apps(),
        AppVisibility::ShowAll => cx.unhide_other_apps(),
    }
    #[cfg(not(target_os = "macos"))]
    let _ = (change, cx);
}

/// Quits the app. Every quit goes through here: an event loop that ends
/// without one has failed.
pub(crate) fn quit(cx: &mut App) {
    mark_clean_shutdown(cx);
    cx.quit();
}

pub(super) fn mark_clean_shutdown(cx: &mut App) {
    gitcomet_ui_kit::globals::update_default::<CleanShutdownTracker, _>(cx, |tracker| {
        tracker.requested.store(true, Ordering::SeqCst);
    });
}

pub(super) fn clear_clean_shutdown_request(cx: &mut App) {
    if let Some(tracker) = cx.try_global::<CleanShutdownTracker>() {
        tracker.requested.store(false, Ordering::SeqCst);
    }
}

pub(crate) fn mark_clean_shutdown_if_last_window(cx: &mut App) {
    if cx.windows().len() == 1 {
        mark_clean_shutdown(cx);
    }
}

pub(crate) fn mark_clean_shutdown_if_last_window_from_view<T>(cx: &mut gpui::Context<T>)
where
    T: 'static,
{
    if cx.windows().len() == 1 {
        mark_clean_shutdown(cx);
    }
}

/// Whether the app ends when `window_id` closes: a focused tool quits with its
/// window, and elsewhere closing the last window quits, except on macOS (see
/// `should_quit_when_all_windows_closed`).
pub(crate) fn closing_window_ends_app(cx: &App, window_id: gpui::WindowId) -> bool {
    let registry = cx.try_global::<GitCometWindowRegistry>();
    let focused_tool = registry
        .and_then(|registry| registry.windows.get(&window_id))
        .is_some_and(|entry| entry.view_mode != GitCometViewMode::Normal);
    // A detached diff closes with its owner and cannot keep the app alive.
    focused_tool
        || (!cfg!(target_os = "macos")
            && cx.windows().iter().all(|other| {
                other.window_id() == window_id
                    || registry.and_then(|r| r.external_diff_windows.get(&other.window_id()))
                        == Some(&window_id)
            }))
}

/// Closing the last main window keeps its workspace for the next launch, as
/// quitting does, including when an auxiliary Settings window stays open.
/// The window is unmapped (parked) because macOS keeps the app running and a
/// Dock click reopens the workspace from there.
pub(crate) fn mark_window_closing(cx: &mut App, window_id: gpui::WindowId) {
    crate::view::close_deletes::window_closed(window_id, cx);
    let last_window = cx.windows().len() == 1;
    let normal_windows = live_normal_windows(cx);
    let last_main_window =
        normal_windows.len() == 1 && normal_windows[0].handle.window_id() == window_id;
    if last_window || last_main_window {
        crate::workspaces::park_window_workspace(cx, window_id);
        mark_clean_shutdown(cx);
    } else {
        crate::workspaces::mark_window_closed(cx, window_id);
    }
}

/// Record the window's latest pane layout before it closes; the debounced
/// write may still be pending.
pub(super) fn flush_workspace_environment_for(cx: &mut App, window_id: gpui::WindowId) {
    if let Some(entry) = normal_gitcomet_window_by_id(cx, window_id) {
        let _ = entry
            .view
            .update(cx, |view, cx| view.flush_workspace_environment(cx));
    }
}

pub(super) fn close_active_window(cx: &mut App) {
    if let Some(window) = cx.active_window() {
        flush_workspace_environment_for(cx, window.window_id());
        mark_window_closing(cx, window.window_id());
        let _ = window.update(cx, |_root, window, _cx| {
            window.remove_window();
        });
    }
}

pub(crate) fn close_window_or_warn(window: &mut Window, cx: &mut App) {
    let window_id = window.window_handle().window_id();
    let entry = gitcomet_window_by_id(cx, window_id);
    let focused_tool = entry
        .as_ref()
        .is_some_and(|entry| entry.view_mode != GitCometViewMode::Normal);
    let handled = entry
        .and_then(|entry| {
            entry
                .view
                .update(cx, |view, cx| {
                    view.request_close_window_or_warn(window_id, cx)
                })
                .ok()
        })
        .unwrap_or(false);
    if !handled {
        flush_workspace_environment_for(cx, window_id);
        mark_window_closing(cx, window_id);
        window.remove_window();
        if focused_tool {
            // The window is the tool: a Settings window left open must not
            // keep `git difftool`/`mergetool` waiting.
            quit(cx);
        }
    }
}

/// Close a specific window, honouring its own warnings.
///
/// The unsaved-edits retry needs this rather than "the active window": it can
/// run seconds after the prompt (a slow write drains first), by which time the
/// user may have clicked into another window — and closing that one instead is
/// not what they asked for.
pub(crate) fn close_window_by_id_or_warn(cx: &mut App, window_id: gpui::WindowId) {
    let handled = gitcomet_window_by_id(cx, window_id)
        .and_then(|entry| {
            entry
                .view
                .update(cx, |view, cx| {
                    view.request_close_window_or_warn(window_id, cx)
                })
                .ok()
        })
        .unwrap_or(false);
    if handled {
        return;
    }
    mark_window_closing(cx, window_id);
    if let Some(entry) = gitcomet_window_by_id(cx, window_id) {
        let _ = entry
            .handle
            .update(cx, |_, window, _| window.remove_window());
    }
}

pub(crate) fn close_active_window_or_warn(cx: &mut App) {
    if let Some(handle) = cx.active_window().and_then(|window| {
        window.downcast::<crate::view::settings_window::repository::RepositoryWindow>()
    }) {
        let _ = handle.update(cx, |view, window, cx| view.request_close(false, window, cx));
        return;
    }
    if let Some(window) = cx.active_window()
        && window
            .downcast::<crate::view::settings_window::SettingsWindowView>()
            .is_some()
    {
        let _ = window.update(cx, |_, window, cx| {
            crate::view::settings_window::close_guards::request_native_close(window, cx)
        });
        return;
    }
    let active_window_id = cx.active_window().map(|window| window.window_id());
    let handled = active_window_id
        .and_then(|window_id| {
            gitcomet_window_by_id(cx, window_id)?
                .view
                .update(cx, move |view, cx| {
                    view.request_close_window_or_warn(window_id, cx)
                })
                .ok()
        })
        .unwrap_or(false);
    if !handled {
        close_active_window(cx);
    }
}

/// What the next approved quit does instead of only quitting.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub(crate) enum PendingRestart {
    #[default]
    None,
    /// Starts `executable`, such as the one an update put in place, or this
    /// process's own when there is none.
    Restart {
        executable: Option<std::path::PathBuf>,
    },
}

impl PendingRestart {
    pub(crate) fn is_pending(&self) -> bool {
        *self != Self::None
    }
}
gitcomet_ui_kit::global_state!(PendingRestart);

#[cfg(target_os = "windows")]
pub(crate) fn request_restart(cx: &mut App) {
    if cx
        .try_global::<crate::windows_renderer::RendererSession>()
        .is_none_or(|session| !session.0.borrow().restart_allowed)
    {
        return;
    }
    gitcomet_ui_kit::globals::set(cx, PendingRestart::Restart { executable: None });
    quit_app_or_warn(cx);
}

/// Quits as the user's own quit does, every close guard asked, then starts
/// `executable`. Cancelling a guard's prompt cancels the restart with it.
pub(crate) fn request_restart_into(executable: std::path::PathBuf, cx: &mut App) {
    gitcomet_ui_kit::globals::set(
        cx,
        PendingRestart::Restart {
            executable: Some(executable),
        },
    );
    quit_app_or_warn(cx);
}

pub(crate) fn cancel_pending_restart(cx: &mut App) {
    if cx
        .try_global::<PendingRestart>()
        .is_some_and(PendingRestart::is_pending)
    {
        gitcomet_ui_kit::globals::set(cx, PendingRestart::None);
    }
}

/// Every approved application quit goes through this point, including close guards.
pub(crate) fn finish_quit_or_restart(cx: &mut App) {
    let restart = cx
        .try_global::<PendingRestart>()
        .cloned()
        .unwrap_or_default();
    gitcomet_ui_kit::globals::set(cx, PendingRestart::None);
    crate::view::close_deletes::quit_finished(cx);
    mark_clean_shutdown(cx);
    match restart {
        PendingRestart::None => quit(cx),
        PendingRestart::Restart { executable } => {
            if let Some(executable) = executable {
                cx.set_restart_path(executable);
            }
            cx.restart();
        }
    }
}

/// The first quit guard: deletes still running in any window are asked about
/// in one dialog, in the active window. Returns whether it took the quit over.
fn quit_deletes_take_over(cx: &mut App, entries: &[GitCometWindowEntry]) -> bool {
    use crate::view::close_deletes;
    let running = entries
        .iter()
        .filter_map(|entry| {
            entry
                .view
                .read_with(cx, |view, _| view.running_delete_rows())
                .ok()
        })
        .try_fold(Vec::new(), |mut all, rows| {
            all.extend(rows?);
            Some(all)
        });
    let active_window_id = cx.active_window().map(|window| window.window_id());
    let Some(prompt_entry) = entries
        .iter()
        .find(|entry| Some(entry.handle.window_id()) == active_window_id)
        .or_else(|| entries.first())
    else {
        return false;
    };
    let Some(shown_by) = close_deletes::request(
        close_deletes::CloseDeletesAction::QuitApp,
        running,
        prompt_entry.view.clone(),
        cx,
    ) else {
        return false;
    };
    // An attempt already asking keeps the window it first asked in.
    if let Some(entry) = entries.iter().find(|entry| entry.view == shown_by) {
        activate_gitcomet_window(cx, entry.handle);
    }
    true
}

/// A terminal or Git confirmation was accepted. The window that showed it
/// has released its root, so it participates just once in both passes.
pub(crate) fn confirm_quit(cx: &mut App) {
    if crate::view::settings_window::repository::guard_quit(cx) {
        return;
    }
    let entries = gitcomet_window_entries(cx);
    if quit_deletes_take_over(cx, &entries) {
        return;
    }
    for entry in entries {
        let _ = entry
            .view
            .read_with(cx, |view, _| view.shutdown_all_terminals());
    }
    finish_quit_or_restart(cx);
}

pub(crate) fn quit_app_or_warn(cx: &mut App) {
    if crate::view::settings_window::repository::guard_quit(cx) {
        return;
    }
    let entries = gitcomet_window_entries(cx);
    if entries.is_empty() {
        if crate::view::settings_window::close_guards::request_settings_only_quit(cx) {
            return;
        }
        finish_quit_or_restart(cx);
        return;
    }
    if quit_deletes_take_over(cx, &entries) {
        return;
    }

    // Unsaved editor buffers are asked about before the terminal summary, and
    // before the no-running-commands shortcut below: a quit with nothing running
    // is the common case and used to exit straight past them. Every window is
    // offered the prompt, because each holds its own buffers.
    for entry in &entries {
        let queued = entry
            .view
            .update(cx, |view, cx| {
                view.request_quit_unsaved_file_edits_prompt(cx)
            })
            .unwrap_or(false);
        if queued {
            entry
                .handle
                .update(cx, |_, window, _| window.activate_window())
                .ok();
            return;
        }
    }

    let mut terminal_count = 0usize;
    let mut running_command_count = 0usize;
    let mut repo_names: Vec<String> = Vec::new();
    for entry in &entries {
        if let Ok(summary) = entry
            .view
            .read_with(cx, |view, _cx| view.running_terminal_summary())
        {
            terminal_count += summary.terminal_count;
            running_command_count += summary.running_command_count;
            repo_names.extend(summary.repo_names);
        }
    }

    // Running Git operations and extension guards, gathered from every
    // window; asked after the terminal prompt when there is one.
    let mut late_reasons: Vec<gpui::SharedString> = Vec::new();
    if running_command_count == 0 {
        late_reasons.extend(crate::view::settings_window::close_guards::quit_reasons(cx));
        for entry in &entries {
            if let Ok(reasons) = entry
                .view
                .read_with(cx, |view, cx| view.quit_close_guard_reasons(cx))
            {
                for reason in reasons {
                    if !late_reasons.contains(&reason) {
                        late_reasons.push(reason);
                    }
                }
            }
        }
        if late_reasons.is_empty() {
            finish_quit_or_restart(cx);
            return;
        }
    }

    let active_window_id = cx.active_window().map(|window| window.window_id());
    let prompt_entry = active_window_id
        .and_then(|active_window_id| {
            entries
                .iter()
                .find(|entry| entry.handle.window_id() == active_window_id)
                .cloned()
        })
        .or_else(|| entries.first().cloned());

    if let Some(entry) = prompt_entry {
        if late_reasons.is_empty() {
            let other_views = entries
                .iter()
                .filter(|e| e.view != entry.view)
                .map(|e| e.view.clone())
                .collect();
            let _ = entry.view.update(cx, |view, cx| {
                view.request_quit_or_warn(
                    terminal_count,
                    running_command_count,
                    repo_names,
                    other_views,
                    cx,
                );
            });
        } else {
            let _ = entry.view.update(cx, |view, cx| {
                view.request_quit_close_guards(late_reasons, cx);
            });
            activate_gitcomet_window(cx, entry.handle);
        }
    } else {
        finish_quit_or_restart(cx);
    }
}

pub(super) fn find_normal_gitcomet_window(cx: &mut App) -> Option<GitCometWindowEntry> {
    let entries = gitcomet_window_entries(cx);
    if let Some(active) = cx.active_window() {
        let registry = cx
            .try_global::<GitCometWindowRegistry>()
            .expect("window registry global");
        let id = active.window_id();
        let owner = registry.normal_window_owner(id);
        if owner.is_some() || registry.external_diff_windows.contains_key(&id) {
            return owner.cloned();
        }
    }
    if let Some(last_focused) = last_focused_normal_window_id(cx)
        && let Some(entry) = entries
            .iter()
            .find(|entry| {
                entry.handle.window_id() == last_focused
                    && entry.view_mode == GitCometViewMode::Normal
            })
            .cloned()
    {
        return Some(entry);
    }
    entries
        .into_iter()
        .find(|entry| entry.view_mode == GitCometViewMode::Normal)
}

#[cfg(test)]
pub(super) fn find_normal_gitcomet_window_for_repo(
    cx: &mut App,
    path: &Path,
) -> Option<GitCometWindowEntry> {
    let active_window_id = cx.active_window().map(|window| window.window_id());
    let last_focused = last_focused_normal_window_id(cx);
    live_normal_windows(cx)
        .into_iter()
        .filter(|entry| entry_contains_repo_path(entry, path))
        .min_by_key(|entry| {
            let id = Some(entry.handle.window_id());
            (id != active_window_id, id != last_focused)
        })
}

pub(super) fn activate_gitcomet_window(cx: &mut App, window: gpui::AnyWindowHandle) {
    let _ = window.update(cx, |_view, window, _cx| {
        window.activate_window();
    });
}

pub(super) fn live_normal_windows(cx: &mut App) -> Vec<GitCometWindowEntry> {
    gitcomet_window_entries(cx)
        .into_iter()
        .filter(|entry| entry.view_mode == GitCometViewMode::Normal)
        .collect()
}

#[cfg(test)]
mod restart_tests {
    use super::*;
    #[gpui::test]
    async fn approved_restart_uses_the_existing_helper_without_replaying_arguments(
        cx: &mut gpui::TestAppContext,
    ) {
        let restart = cx.platform().expect_restart();
        cx.update(|cx| {
            gitcomet_ui_kit::globals::set(cx, PendingRestart::Restart { executable: None });
            finish_quit_or_restart(cx);
            assert!(
                !cx.try_global::<PendingRestart>()
                    .expect("PendingRestart global")
                    .is_pending()
            );
        });
        let (path, arguments) = restart.await.unwrap();
        assert!(path.is_none());
        assert!(arguments.is_empty());
    }

    #[gpui::test]
    async fn a_restart_into_another_executable_starts_that_one_once(cx: &mut gpui::TestAppContext) {
        let installed = std::path::PathBuf::from("/opt/example/example-app");
        let restart = cx.platform().expect_restart();
        cx.update(|cx| {
            request_restart_into(installed.clone(), cx);
            assert_eq!(
                cx.try_global::<PendingRestart>(),
                Some(&PendingRestart::None),
                "an approved restart is spent"
            );
        });
        let (path, arguments) = restart.await.unwrap();
        assert_eq!(path, Some(installed));
        assert!(arguments.is_empty());
    }

    #[gpui::test]
    fn a_cancelled_restart_into_another_executable_leaves_a_plain_quit(
        cx: &mut gpui::TestAppContext,
    ) {
        cx.update(|cx| {
            gitcomet_ui_kit::globals::set(
                cx,
                PendingRestart::Restart {
                    executable: Some("/opt/example/app".into()),
                },
            );
            cancel_pending_restart(cx);
            assert_eq!(
                cx.try_global::<PendingRestart>(),
                Some(&PendingRestart::None)
            );
        });
    }
    #[cfg(target_os = "windows")]
    #[gpui::test]
    fn cancellation_retains_saved_renderer_for_the_next_launch(cx: &mut gpui::TestAppContext) {
        use crate::windows_renderer::{RendererPreference, RendererSession, RendererState};
        cx.update(|cx| {
            let mut state = RendererState::new(RendererPreference::Auto, true);
            state.saved = RendererPreference::Dx11;
            let session = RendererSession(std::rc::Rc::new(std::cell::RefCell::new(state)));
            gitcomet_ui_kit::globals::set(cx, session.clone());
            gitcomet_ui_kit::globals::set(cx, PendingRestart::Restart { executable: None });
            cancel_pending_restart(cx);
            assert!(
                !cx.try_global::<PendingRestart>()
                    .expect("PendingRestart global")
                    .is_pending()
            );
            cancel_pending_restart(cx);
            assert!(
                !cx.try_global::<PendingRestart>()
                    .expect("PendingRestart global")
                    .is_pending()
            );
            assert_eq!(session.0.borrow().saved, RendererPreference::Dx11);
            assert!(session.0.borrow().restart_required());
        });
    }
}

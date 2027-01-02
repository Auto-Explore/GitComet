//! Handles to the host: weak references that fail cleanly once their window or
//! repository is gone.

use crate::id::{ContributionId, ExtensionId};
use crate::storage::StorageError;
use gitcomet_state::model::{AppState, RepoId};
use gitcomet_state::msg::Msg;
use gitcomet_ui_kit::gpui::{AnyView, App, HighlightStyle, SharedString, Window, WindowId};
use gitcomet_ui_kit::theme::AppTheme;
use std::cell::RefCell;
use std::fmt;
use std::ops::Range;
use std::path::{Path, PathBuf};
use std::rc::Rc;
use std::sync::Arc;

/// Why a handle could not do what was asked.
#[derive(Clone, Debug, PartialEq, Eq)]
#[non_exhaustive]
pub enum HostError {
    /// The handle's window has closed.
    WindowClosed,
    /// The handle's repository has closed, or its tab now holds another
    /// repository.
    RepositoryClosed,
    /// This window cannot do it (for example a focused mergetool window).
    Unsupported,
    /// The request itself was refused, such as a URL scheme that may not be
    /// opened.
    InvalidRequest(SharedString),
    /// The terminal tab has closed.
    TerminalClosed,
    PanelClosed,
}

impl fmt::Display for HostError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(match self {
            Self::WindowClosed => "the window has closed",
            Self::RepositoryClosed => "the repository has closed",
            Self::TerminalClosed => "the terminal has closed",
            Self::PanelClosed => "the side panel has closed",
            Self::Unsupported => "this window does not support the request",
            Self::InvalidRequest(reason) => reason,
        })
    }
}

impl std::error::Error for HostError {}

/// A locally detected editor. An extension stores its stable id, never a shell command.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ExternalEditor {
    pub id: String,
    pub label: String,
}

/// A tab of the embedded terminal, unique in its window while it is open.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub struct TerminalId(u64);

impl TerminalId {
    /// For hosts; extensions receive ids from [`WindowHost::terminals`].
    #[doc(hidden)]
    pub fn new(id: u64) -> Self {
        Self(id)
    }

    /// For hosts, to find the tab again.
    #[doc(hidden)]
    pub fn get(self) -> u64 {
        self.0
    }
}

/// One open tab of the embedded terminal.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct TerminalTab {
    pub repository: RepositoryHandle,
    pub id: TerminalId,
    /// The process the tab started, the user's shell; `None` when the
    /// platform did not report it.
    pub shell_pid: Option<u32>,
}

/// A repository in one window. `RepoId`s are per window and may be reused,
/// so the handle also carries the repository's lifetime token; a handle
/// never silently points at a different repository.
#[derive(Clone, Debug, PartialEq, Eq, Hash)]
pub struct RepositoryHandle {
    window: WindowId,
    repo_id: RepoId,
    lifetime: u64,
    workdir: PathBuf,
}

impl RepositoryHandle {
    /// For hosts; extensions receive handles from the host.
    #[doc(hidden)]
    pub fn new(window: WindowId, repo_id: RepoId, lifetime: u64, workdir: PathBuf) -> Self {
        Self {
            window,
            repo_id,
            lifetime,
            workdir,
        }
    }

    pub fn window(&self) -> WindowId {
        self.window
    }

    /// Meaningful only together with [`Self::window`] and [`Self::lifetime`].
    pub fn repo_id(&self) -> RepoId {
        self.repo_id
    }

    pub fn lifetime(&self) -> u64 {
        self.lifetime
    }

    pub fn workdir(&self) -> &std::path::Path {
        &self.workdir
    }
}

/// A dialog an extension opened; closing it returns focus to where it was.
pub struct DialogHandle {
    close: Box<dyn FnOnce(&mut App)>,
}

impl DialogHandle {
    #[doc(hidden)]
    pub fn new(close: impl FnOnce(&mut App) + 'static) -> Self {
        Self {
            close: Box::new(close),
        }
    }

    pub fn close(self, cx: &mut App) {
        (self.close)(cx)
    }
}

/// Builds a dialog's content once the host is ready to show it.
pub type DialogContent = Box<dyn FnOnce(&mut Window, &mut App) -> AnyView>;

/// Called after the window's state changes.
pub type StateObserver = Rc<dyn Fn(&WindowHost, &mut App)>;

/// Keeps a repository's file watcher running while it is not the active one
/// (a view of a linked worktree, say); dropping it releases the watch.
/// Watches count, so several views can hold one repository.
#[must_use = "dropping the watch releases it"]
pub struct RepositoryWatch {
    _lease: Box<dyn std::any::Any>,
}

impl RepositoryWatch {
    /// For hosts: wraps whatever keeps the watch alive.
    #[doc(hidden)]
    pub fn new(lease: Box<dyn std::any::Any>) -> Self {
        Self { _lease: lease }
    }
}

/// Keeps a state observer registered; dropping it unregisters the observer.
#[must_use = "dropping the subscription unregisters the observer"]
pub struct StateSubscription {
    host: WindowHost,
    id: u64,
}

impl Drop for StateSubscription {
    fn drop(&mut self) {
        self.host.0.unobserve_state(self.id);
    }
}

/// What the host implements behind a [`WindowHost`]. Every method is weak:
/// a closed window answers [`HostError::WindowClosed`].
#[doc(hidden)]
pub trait WindowHostImpl {
    fn repository_reader(&self) -> crate::RepositoryReader;
    fn kind(&self) -> gitcomet_core::identity::WindowKind;
    fn notifier(&self) -> crate::HostNotifier;
    fn navigate(
        &self,
        repository: &RepositoryHandle,
        target: crate::ViewTarget,
        place: Option<crate::Place>,
        cx: &mut App,
    ) -> Result<(), HostError>;
    fn side_panel_layout(
        &self,
        _feature: &ContributionId,
        _cx: &App,
    ) -> Result<crate::SidePanelLayout, HostError> {
        Err(HostError::Unsupported)
    }
    fn open_side_panel(
        &self,
        _repository: &RepositoryHandle,
        _request: crate::SidePanelRequest,
        _cx: &mut App,
    ) -> Result<crate::SidePanelHandle, HostError> {
        Err(HostError::Unsupported)
    }
    fn open_history_diff(
        &self,
        _repository: &RepositoryHandle,
        _target: gitcomet_core::domain::DiffTarget,
        _placement: Option<crate::SidePanelPlacement>,
        _cx: &mut App,
    ) -> Result<(), HostError> {
        Err(HostError::Unsupported)
    }
    fn record_place(
        &self,
        _repository: &RepositoryHandle,
        _view: &ContributionId,
        _place: crate::Place,
        _cx: &mut App,
    ) -> Result<(), HostError> {
        Err(HostError::Unsupported)
    }
    fn update_place(
        &self,
        _repository: &RepositoryHandle,
        _view: &ContributionId,
        _place: crate::Place,
        _cx: &mut App,
    ) -> Result<(), HostError> {
        Err(HostError::Unsupported)
    }
    fn places_changed(
        &self,
        _repository: &RepositoryHandle,
        _view: &ContributionId,
        _cx: &mut App,
    ) -> Result<(), HostError> {
        Err(HostError::Unsupported)
    }
    fn update_history_visit(
        &self,
        _repository: &RepositoryHandle,
        _contribution: &ContributionId,
        _data: Rc<dyn std::any::Any>,
        _cx: &mut App,
    ) -> Result<(), HostError> {
        Err(HostError::Unsupported)
    }
    fn open_settings_at(
        &self,
        target: crate::SettingsTarget,
        cx: &mut App,
    ) -> Result<(), HostError>;
    /// Selects a panel tab and reveals its panel, after the current update.
    fn show_panel_tab(
        &self,
        _repository: &RepositoryHandle,
        _area: crate::PanelArea,
        _tab: &ContributionId,
        _cx: &mut App,
    ) -> Result<(), HostError> {
        Err(HostError::Unsupported)
    }

    fn show_details_tab(
        &self,
        repository: &RepositoryHandle,
        tab: &ContributionId,
        cx: &mut App,
    ) -> Result<(), HostError> {
        self.show_panel_tab(repository, crate::PanelArea::Details, tab, cx)
    }

    fn show_sidebar_tab(
        &self,
        repository: &RepositoryHandle,
        tab: &ContributionId,
        cx: &mut App,
    ) -> Result<(), HostError> {
        self.show_panel_tab(repository, crate::PanelArea::Sidebar, tab, cx)
    }
    /// A read-only view that renders markdown.
    fn create_markdown_view(&self, _cx: &mut App) -> Result<crate::MarkdownView, HostError> {
        Err(HostError::Unsupported)
    }
    fn window_id(&self) -> WindowId;

    fn is_open(&self, cx: &App) -> bool;

    /// The active repository, if the window shows one.
    fn active_repository(&self, cx: &App) -> Result<Option<RepositoryHandle>, HostError>;

    /// The window's current state snapshot (revision-pinned).
    fn state(&self, cx: &App) -> Result<Arc<AppState>, HostError>;

    /// The window's theme; read it while rendering so views follow changes.
    fn theme(&self, cx: &App) -> AppTheme;

    /// Registers `observer`, returning its id. The host calls observers after
    /// state changes, at most once per update cycle however many changes
    /// land in it, and never polls while none are registered.
    fn observe_state(&self, observer: StateObserver) -> Result<u64, HostError>;

    fn unobserve_state(&self, id: u64);

    /// A diff pane on `target` in `repository`, owned by the returned handle.
    fn create_diff_pane(
        &self,
        repository: &RepositoryHandle,
        target: gitcomet_core::domain::DiffTarget,
        options: crate::panes::DiffPaneOptions,
        cx: &mut App,
    ) -> Result<crate::panes::DiffPane, HostError>;

    /// A diff pane over `snapshot`, with no repository behind it.
    fn create_snapshot_pane(
        &self,
        snapshot: crate::panes::DiffSnapshot,
        options: crate::panes::DiffPaneOptions,
        cx: &mut App,
    ) -> Result<crate::panes::DiffPane, HostError>;

    /// A file list of `source`'s changes in `repository`, owned by the
    /// returned handle; `on_select` runs when the user picks a file.
    fn create_file_list(
        &self,
        repository: &RepositoryHandle,
        source: gitcomet_state::diff_session::ChangeSource,
        on_select: crate::panes::FileSelected,
        cx: &mut App,
    ) -> Result<crate::panes::FileList, HostError>;

    /// Opens bottom panel `panel` for `repository` and shows it; records the
    /// open at once and builds the view after the current update.
    fn open_bottom_panel(
        &self,
        repository: &RepositoryHandle,
        panel: &ContributionId,
        cx: &mut App,
    ) -> Result<(), HostError>;

    fn close_bottom_panel(
        &self,
        repository: &RepositoryHandle,
        panel: &ContributionId,
        cx: &mut App,
    ) -> Result<(), HostError>;

    fn is_bottom_panel_open(
        &self,
        repository: &RepositoryHandle,
        panel: &ContributionId,
        cx: &App,
    ) -> bool;

    /// Records canvas overlay `overlay` as shown over `repository` at once,
    /// replacing any other shown there, and builds and draws it after the
    /// current update.
    fn show_canvas_overlay(
        &self,
        _repository: &RepositoryHandle,
        _overlay: &ContributionId,
        _cx: &mut App,
    ) -> Result<(), HostError> {
        Err(HostError::Unsupported)
    }

    /// Hides it at once, keeping its view; Ok when it was not shown.
    fn hide_canvas_overlay(
        &self,
        _repository: &RepositoryHandle,
        _overlay: &ContributionId,
        _cx: &mut App,
    ) -> Result<(), HostError> {
        Err(HostError::Unsupported)
    }

    /// Hides it if shown and drops its view; Ok when it was never shown.
    fn drop_canvas_overlay(
        &self,
        _repository: &RepositoryHandle,
        _overlay: &ContributionId,
        _cx: &mut App,
    ) -> Result<(), HostError> {
        Err(HostError::Unsupported)
    }

    fn is_canvas_overlay_shown(
        &self,
        _repository: &RepositoryHandle,
        _overlay: &ContributionId,
        _cx: &App,
    ) -> bool {
        false
    }

    /// Watches `repository` until the returned value drops.
    fn watch_repository(
        &self,
        repository: &RepositoryHandle,
        cx: &App,
    ) -> Result<RepositoryWatch, HostError>;

    fn watch_worktree(
        &self,
        repository: &RepositoryHandle,
        path: &Path,
        cx: &App,
    ) -> Result<RepositoryWatch, HostError>;

    /// Syntax highlights for one line of `path`'s text in the window's
    /// theme; empty when the language is unknown.
    fn highlight_line(
        &self,
        path: &Path,
        text: &str,
        cx: &App,
    ) -> Vec<(Range<usize>, HighlightStyle)>;

    /// Whether `repository` is still the repository it named when issued.
    fn is_current(&self, repository: &RepositoryHandle, cx: &App) -> bool;

    /// Dispatches an existing message to the window's store.
    fn set_commit_identity_resolver(
        &self,
        _resolver: Option<crate::CommitIdentityResolver>,
        _cx: &mut App,
    ) -> Result<(), HostError> {
        Err(HostError::Unsupported)
    }
    fn set_branch_search(
        &self,
        _query: String,
        _options: gitcomet_core::text_search::TextSearchOptions,
        _cx: &mut App,
    ) -> Result<(), HostError> {
        Err(HostError::Unsupported)
    }
    fn set_commit_message(
        &self,
        _repository: &RepositoryHandle,
        _message: String,
        _cx: &mut App,
    ) -> Result<(), HostError> {
        Err(HostError::Unsupported)
    }
    fn external_editors(&self, _cx: &App) -> Vec<ExternalEditor> {
        Vec::new()
    }
    fn set_external_editor(&self, _id: Option<String>, _cx: &mut App) -> Result<(), HostError> {
        Err(HostError::Unsupported)
    }
    fn open_workspace(
        &self,
        _paths: Vec<PathBuf>,
        _opened: OnWorkspaceOpened,
        _cx: &mut App,
    ) -> Result<(), HostError> {
        Err(HostError::Unsupported)
    }
    fn open_clone_dialog(&self, _address: &str, _cx: &mut App) -> Result<(), HostError> {
        Err(HostError::Unsupported)
    }
    fn main_window(&self, _cx: &mut App) -> Result<WindowHost, HostError> {
        Err(HostError::Unsupported)
    }
    fn activate(&self, _cx: &mut App) -> Result<(), HostError> {
        Err(HostError::Unsupported)
    }
    fn terminals(&self, _cx: &App) -> Vec<TerminalTab> {
        Vec::new()
    }
    fn focus_terminal(&self, _terminal: &TerminalTab, _cx: &mut App) -> Result<(), HostError> {
        Err(HostError::Unsupported)
    }
    fn reveal_commit(
        &self,
        _repository: &RepositoryHandle,
        _commit: &gitcomet_core::domain::CommitId,
        _cx: &mut App,
    ) -> Result<(), HostError> {
        Err(HostError::Unsupported)
    }

    /// See [`WindowHost::open_terminal`]; `command`, when given, is typed
    /// with Enter into an embedded terminal's new tab.
    fn open_terminal(
        &self,
        _repository: &RepositoryHandle,
        _cwd: &Path,
        _command: Option<&str>,
        _cx: &mut App,
    ) -> Result<(), HostError> {
        Err(HostError::Unsupported)
    }

    fn dispatch(&self, msg: Msg, cx: &mut App) -> Result<(), HostError>;

    /// Shows `content` in a modal dialog titled `title`, deferred to the next
    /// update so it never re-enters the host's render.
    fn open_dialog(
        &self,
        title: SharedString,
        content: DialogContent,
        cx: &mut App,
    ) -> Result<DialogHandle, HostError>;

    fn open_popover(
        &self,
        title: SharedString,
        anchor: gitcomet_ui_kit::gpui::Point<gitcomet_ui_kit::gpui::Pixels>,
        content: DialogContent,
        cx: &mut App,
    ) -> Result<DialogHandle, HostError>;

    /// The host's standard actions for a changed-file row.
    fn open_file_context_menu(
        &self,
        _repository: &RepositoryHandle,
        _source: crate::ChangeSource,
        _file: gitcomet_core::domain::CommitFileChange,
        _anchor: gitcomet_ui_kit::gpui::Point<gitcomet_ui_kit::gpui::Pixels>,
        _cx: &mut App,
    ) -> Result<(), HostError> {
        Err(HostError::Unsupported)
    }

    fn open_menu(
        &self,
        anchor: gitcomet_ui_kit::gpui::Point<gitcomet_ui_kit::gpui::Pixels>,
        items: Vec<crate::HostedMenuItem>,
        cx: &mut App,
    ) -> Result<DialogHandle, HostError>;

    fn open_menu_with_on_closed(
        &self,
        _anchor: gitcomet_ui_kit::gpui::Point<gitcomet_ui_kit::gpui::Pixels>,
        _items: Vec<crate::HostedMenuItem>,
        _on_closed: OnMenuClosed,
        _cx: &mut App,
    ) -> Result<DialogHandle, HostError> {
        Err(HostError::Unsupported)
    }

    fn toast(
        &self,
        kind: crate::NotificationKind,
        message: SharedString,
        actions: Vec<crate::HostedAction>,
        cx: &mut App,
    ) -> Result<(), HostError>;

    /// Shows a progress card until its handle closes or drops. A window
    /// with no place for one answers [`HostError::Unsupported`].
    fn progress(
        &self,
        spec: crate::ProgressCardSpec,
        cx: &mut App,
    ) -> Result<crate::ProgressCard, HostError>;

    /// Opens a window of its own showing `content`, titled `title`.
    fn open_window(
        &self,
        title: SharedString,
        content: WindowContent,
        on_closed: OnWindowClosed,
        cx: &mut App,
    ) -> Result<PopOutWindow, HostError>;

    /// Shows a transient notification.
    fn notify(&self, message: SharedString, cx: &mut App) -> Result<(), HostError>;

    fn open_url(&self, url: &str, cx: &mut App) -> Result<(), HostError>;

    fn open_path(&self, path: &Path, cx: &mut App) -> Result<(), HostError>;

    /// Quits through the close guards, then starts `executable`.
    fn request_restart(&self, executable: PathBuf, cx: &mut App) -> Result<(), HostError>;

    /// The extension's saved state for this window's workspace.
    fn workspace_state(
        &self,
        extension: &ExtensionId,
        cx: &App,
    ) -> Result<Option<serde_json::Value>, HostError>;

    /// Saves the extension's state for this window's workspace.
    fn set_workspace_state(
        &self,
        extension: &ExtensionId,
        value: serde_json::Value,
        cx: &mut App,
    ) -> Result<Result<(), StorageError>, HostError>;
}

/// Builds a pop-out window's content.
pub type WindowContent = Box<dyn FnOnce(&mut Window, &mut App) -> AnyView>;

/// Runs once when a pop-out window closes, however it closes.
pub type OnWindowClosed = Box<dyn FnOnce(&mut App)>;

/// Runs once with the host of a window that [`WindowHost::open_workspace`]
/// opened, or with why it has none.
pub type OnWorkspaceOpened = Box<dyn FnOnce(Result<WindowHost, HostError>, &mut App)>;

/// Runs once when a menu closes, however it closes.
pub type OnMenuClosed = Box<dyn FnOnce(&mut App)>;

/// What the host implements behind a [`PopOutWindow`].
#[doc(hidden)]
pub trait PopOutImpl {
    fn close(&self, cx: &mut App);
    fn is_open(&self, cx: &App) -> bool;
}

/// A window opened with [`WindowHost::open_window`]. Dropping the handle
/// leaves it open; it closes with the window that opened it.
#[derive(Clone)]
pub struct PopOutWindow(Rc<dyn PopOutImpl>);

impl PopOutWindow {
    #[doc(hidden)]
    pub fn new(window: Rc<dyn PopOutImpl>) -> Self {
        Self(window)
    }

    pub fn close(&self, cx: &mut App) {
        self.0.close(cx)
    }

    pub fn is_open(&self, cx: &App) -> bool {
        self.0.is_open(cx)
    }
}

/// A weak handle to one window of the host.
///
/// A Settings window ([`WindowKind::Settings`](gitcomet_core::identity::WindowKind))
/// has no repository: its state is empty, and navigation, repository panes
/// and file lists, bottom panels, watches, `dispatch`, and workspace state
/// answer [`HostError::Unsupported`]. Dialogs, popovers, menus, toasts,
/// snapshot panes, pop-out windows, and syntax highlighting work there.
#[derive(Clone)]
pub struct WindowHost(Rc<dyn WindowHostImpl>);

/// The incident recovered by this process at startup.
#[doc(hidden)]
pub struct RecoveredExit(pub crate::StartupExitReport);
gitcomet_ui_kit::global_state!(RecoveredExit);

impl WindowHost {
    /// The local incident currently offered for review by this window.
    pub fn startup_exit_report(&self, cx: &App) -> Option<crate::StartupExitReport> {
        if !self.is_open(cx) {
            return None;
        }
        cx.try_global::<RecoveredExit>()
            .map(|exit| exit.0.clone())
            .filter(|report| !report.acknowledged())
    }

    /// Refreshes the banner after its snapshot has been acknowledged.
    pub fn refresh_startup_exit_report(&self, cx: &mut App) {
        cx.refresh_windows();
    }

    #[doc(hidden)]
    pub fn new(host: Rc<dyn WindowHostImpl>) -> Self {
        Self(host)
    }

    pub fn repository_reader(&self) -> crate::RepositoryReader {
        self.0.repository_reader()
    }

    pub fn store_view(&self) -> crate::StoreView {
        crate::StoreView(self.clone())
    }

    pub fn syntax(&self) -> crate::SyntaxService {
        crate::SyntaxService(self.clone())
    }

    pub fn id(&self) -> WindowId {
        self.0.window_id()
    }

    pub fn kind(&self) -> gitcomet_core::identity::WindowKind {
        self.0.kind()
    }

    pub fn notifier(&self) -> crate::HostNotifier {
        self.0.notifier()
    }

    /// Requests History or a registered view. Pass `None` to open the view.
    /// Named places require a registered [`PlaceHandler`](crate::PlaceHandler).
    /// Unsupported targets return [`HostError::Unsupported`]. A successful
    /// request for a named place still awaits the owner's decision.
    pub fn navigate(
        &self,
        repository: &RepositoryHandle,
        target: crate::ViewTarget,
        place: Option<crate::Place>,
        cx: &mut App,
    ) -> Result<(), HostError> {
        self.check(repository, cx)?;
        self.0.navigate(repository, target, place, cx)
    }

    pub fn side_panel_layout(
        &self,
        feature: &ContributionId,
        cx: &App,
    ) -> Result<crate::SidePanelLayout, HostError> {
        if !self.is_open(cx) {
            return Err(HostError::WindowClosed);
        }
        self.0.side_panel_layout(feature, cx)
    }

    pub fn open_side_panel(
        &self,
        repository: &RepositoryHandle,
        request: crate::SidePanelRequest,
        cx: &mut App,
    ) -> Result<crate::SidePanelHandle, HostError> {
        self.check(repository, cx)?;
        self.0.open_side_panel(repository, request, cx)
    }

    pub fn open_history_diff(
        &self,
        repository: &RepositoryHandle,
        target: gitcomet_core::domain::DiffTarget,
        placement: Option<crate::SidePanelPlacement>,
        cx: &mut App,
    ) -> Result<(), HostError> {
        self.check(repository, cx)?;
        if target.worktree().is_some() {
            return Err(HostError::InvalidRequest(
                "Open a linked worktree diff in a hosted pane".into(),
            ));
        }
        self.0.open_history_diff(repository, target, placement, cx)
    }

    /// Records a deliberate visit in a view with a place handler. A visible
    /// visit can branch the timeline. The host remembers offscreen visits
    /// for the next time it shows the view. A missing handler returns
    /// [`HostError::Unsupported`].
    pub fn record_place(
        &self,
        repository: &RepositoryHandle,
        view: &ContributionId,
        place: crate::Place,
        cx: &mut App,
    ) -> Result<(), HostError> {
        self.check(repository, cx)?;
        self.0.record_place(repository, view, place, cx)
    }

    /// Refreshes a known place's label and data by key, or names an unnamed
    /// initial root. A new key under preparation stays staged until acceptance.
    /// The cursor and forward visits stay in place. A missing
    /// handler returns [`HostError::Unsupported`].
    pub fn update_place(
        &self,
        repository: &RepositoryHandle,
        view: &ContributionId,
        place: crate::Place,
        cx: &mut App,
    ) -> Result<(), HostError> {
        self.check(repository, cx)?;
        self.0.update_place(repository, view, place, cx)
    }

    /// Reconsiders declined places for this repository and view after the
    /// owner's availability changes. A missing handler returns [`HostError::Unsupported`].
    pub fn places_changed(
        &self,
        repository: &RepositoryHandle,
        view: &ContributionId,
        cx: &mut App,
    ) -> Result<(), HostError> {
        self.check(repository, cx)?;
        self.0.places_changed(repository, view, cx)
    }

    /// Keeps `data` with the History visit `repository` is on now, in place of
    /// what `contribution` kept there before. The visit is the repository's
    /// current History entry, also while a view is in front of History. When
    /// Back, Forward or the history menu returns to that visit, the
    /// contribution's [`HistoryVisitHandler`](crate::HistoryVisitHandler) gets
    /// the data back. A missing handler returns [`HostError::Unsupported`].
    pub fn update_history_visit(
        &self,
        repository: &RepositoryHandle,
        contribution: &ContributionId,
        data: impl std::any::Any,
        cx: &mut App,
    ) -> Result<(), HostError> {
        self.check(repository, cx)?;
        self.0
            .update_history_visit(repository, contribution, Rc::new(data), cx)
    }

    pub fn open_settings_at(
        &self,
        target: crate::SettingsTarget,
        cx: &mut App,
    ) -> Result<(), HostError> {
        self.0.open_settings_at(target, cx)
    }

    /// Reveals a registered tab in a repository panel. Navigation is deferred
    /// and checks the repository lifetime again before changing the panel.
    pub fn show_panel_tab(
        &self,
        repository: &RepositoryHandle,
        area: crate::PanelArea,
        tab: &ContributionId,
        cx: &mut App,
    ) -> Result<(), HostError> {
        self.check(repository, cx)?;
        self.0.show_panel_tab(repository, area, tab, cx)
    }

    /// Selects details tab `tab` (a [`crate::DetailsTabDescriptor`] listed in
    /// the current view) for `repository`, and shows the details pane if it
    /// is hidden. [`HostError::Unsupported`] when no such tab is listed.
    pub fn show_details_tab(
        &self,
        repository: &RepositoryHandle,
        tab: &ContributionId,
        cx: &mut App,
    ) -> Result<(), HostError> {
        self.check(repository, cx)?;
        self.0.show_details_tab(repository, tab, cx)
    }

    /// Selects sidebar tab `tab` (a [`crate::SidebarTabDescriptor`] listed in
    /// the current view) for `repository`, and shows the sidebar if it is
    /// hidden. [`HostError::Unsupported`] when no such tab is listed.
    pub fn show_sidebar_tab(
        &self,
        repository: &RepositoryHandle,
        tab: &ContributionId,
        cx: &mut App,
    ) -> Result<(), HostError> {
        self.check(repository, cx)?;
        self.0.show_sidebar_tab(repository, tab, cx)
    }

    /// A read-only markdown view to place in the extension's own views; set
    /// its text with [`crate::MarkdownView::set_source`].
    pub fn create_markdown_view(&self, cx: &mut App) -> Result<crate::MarkdownView, HostError> {
        self.0.create_markdown_view(cx)
    }

    /// Invalidates only the owner of the given slot, after this update.
    pub fn invalidate(&self, slot: crate::Slot, _cx: &mut App) {
        self.0.notifier().notify(slot);
    }

    pub fn storage_dir(&self, extension: &ExtensionId) -> Option<PathBuf> {
        crate::storage::storage_dir(extension)
    }

    pub fn is_open(&self, cx: &App) -> bool {
        self.0.is_open(cx)
    }

    pub fn active_repository(&self, cx: &App) -> Result<Option<RepositoryHandle>, HostError> {
        self.0.active_repository(cx)
    }

    pub fn state(&self, cx: &App) -> Result<Arc<AppState>, HostError> {
        self.0.state(cx)
    }

    /// The window's theme, or its last one once the window has closed.
    pub fn theme(&self, cx: &App) -> AppTheme {
        self.0.theme(cx)
    }

    /// Fails with [`HostError::RepositoryClosed`] when `repository` no longer
    /// names what it named when issued.
    pub fn check(&self, repository: &RepositoryHandle, cx: &App) -> Result<(), HostError> {
        if repository.window() != self.id() {
            return Err(HostError::Unsupported);
        }
        if !self.is_open(cx) {
            return Err(HostError::WindowClosed);
        }
        if self.0.is_current(repository, cx) {
            Ok(())
        } else {
            Err(HostError::RepositoryClosed)
        }
    }

    /// Resolve commit identity independently in this window, at operation time.
    /// Set this window's editable branch search without changing saved Git configuration.
    pub fn set_branch_search(
        &self,
        query: String,
        options: gitcomet_core::text_search::TextSearchOptions,
        cx: &mut App,
    ) -> Result<(), HostError> {
        self.0.set_branch_search(query, options, cx)
    }
    /// Replaces `repository`'s commit message, draft included, as choosing a
    /// previous commit message does, without moving focus. A repository that
    /// is not on screen gets it as the draft it shows when selected.
    pub fn set_commit_message(
        &self,
        repository: &RepositoryHandle,
        message: String,
        cx: &mut App,
    ) -> Result<(), HostError> {
        self.check(repository, cx)?;
        self.0.set_commit_message(repository, message, cx)
    }
    pub fn external_editors(&self, cx: &App) -> Vec<ExternalEditor> {
        self.0.external_editors(cx)
    }
    /// Override the editor for this window; `None` restores the global preference.
    pub fn set_external_editor(&self, id: Option<String>, cx: &mut App) -> Result<(), HostError> {
        self.0.set_external_editor(id, cx)
    }

    /// The embedded terminal's open tabs in this window, for every
    /// repository, as of the window's last update.
    pub fn terminals(&self, cx: &App) -> Vec<TerminalTab> {
        self.0.terminals(cx)
    }

    /// Shows `terminal` once this update ends: makes its repository the
    /// active one, brings the terminal to the front of the bottom panel,
    /// selects and focuses the tab and activates the window.
    /// [`HostError::TerminalClosed`] when the tab is no longer open.
    pub fn focus_terminal(&self, terminal: &TerminalTab, cx: &mut App) -> Result<(), HostError> {
        self.check(&terminal.repository, cx)?;
        self.0.focus_terminal(terminal, cx)
    }

    /// Opens History and shows the details of `commit` once this update ends.
    /// History scrolls to the row, switching to all branches and keeping that
    /// mode if needed. If the commit exists but has no visible row, History
    /// explains why and keeps its details open. Hidden refs stay hidden.
    pub fn reveal_commit(
        &self,
        repository: &RepositoryHandle,
        commit: &gitcomet_core::domain::CommitId,
        cx: &mut App,
    ) -> Result<(), HostError> {
        self.check(repository, cx)?;
        self.0.reveal_commit(repository, commit, cx)
    }

    /// While a resolver is installed, the commit form does not show who Git
    /// would record, since the resolver decides that when a commit starts.
    pub fn set_commit_identity_resolver(
        &self,
        resolver: Option<crate::CommitIdentityResolver>,
        cx: &mut App,
    ) -> Result<(), HostError> {
        self.0.set_commit_identity_resolver(resolver, cx)
    }
    /// Opens a terminal at `cwd` once this update ends, as the user's
    /// terminal button would: a new tab of `repository`'s embedded terminal,
    /// brought to the front and focused, or the external terminal they
    /// chose. A relative `cwd` is joined to the workdir; one that is not a
    /// folder opens nothing, and the window says so. The repository's own
    /// terminal still opens in its workdir.
    pub fn open_terminal(
        &self,
        repository: &RepositoryHandle,
        cwd: &Path,
        cx: &mut App,
    ) -> Result<(), HostError> {
        self.check(repository, cx)?;
        self.0.open_terminal(repository, cwd, None, cx)
    }

    /// Like [`Self::open_terminal`], then types `command` and Enter once the
    /// new tab first prints, so it runs as the user's own: text for whatever
    /// shell they use, kept in its history. Quoting what goes into it is the
    /// caller's. One line only: a command with a control character (a line
    /// break, an escape) is [`HostError::InvalidRequest`]. Only the embedded
    /// terminal can be handed a command: [`HostError::Unsupported`] when the
    /// user's terminal button opens an external one.
    pub fn open_terminal_with_command(
        &self,
        repository: &RepositoryHandle,
        cwd: &Path,
        command: &str,
        cx: &mut App,
    ) -> Result<(), HostError> {
        self.check(repository, cx)?;
        self.0.open_terminal(repository, cwd, Some(command), cx)
    }

    /// Open these repositories together in a new main window, from any host
    /// kind including Settings. Repository entry gates still run normally.
    /// The window opens after this call: `opened` gets its host then.
    pub fn open_workspace(
        &self,
        paths: Vec<PathBuf>,
        opened: impl FnOnce(Result<WindowHost, HostError>, &mut App) + 'static,
        cx: &mut App,
    ) -> Result<(), HostError> {
        self.0.open_workspace(paths, Box::new(opened), cx)
    }

    /// Open the Clone dialog with `address` filled in, once the current
    /// update ends. The user still chooses where the clone goes. Nothing
    /// opens while the window lets no repository in, as behind a gate. Only
    /// a main window has a Clone dialog; any other kind answers
    /// [`HostError::Unsupported`]: ask its [`main_window`](Self::main_window).
    pub fn open_clone_dialog(&self, address: &str, cx: &mut App) -> Result<(), HostError> {
        self.0.open_clone_dialog(address, cx)
    }

    /// The main window work started here belongs in: this window when it is
    /// a main window, otherwise the one the app routes its own commands to,
    /// which is the main window in front or the one last worked in. Its host
    /// does everything a main window's does, so a Settings page can open a
    /// repository, the Clone dialog or a view there.
    ///
    /// [`HostError::WindowClosed`] when no main window is open;
    /// [`open_workspace`](Self::open_workspace) opens one.
    pub fn main_window(&self, cx: &mut App) -> Result<WindowHost, HostError> {
        self.0.main_window(cx)
    }

    /// Bring this window to the front, once the current update ends.
    pub fn activate(&self, cx: &mut App) -> Result<(), HostError> {
        self.0.activate(cx)
    }

    pub fn dispatch(&self, msg: Msg, cx: &mut App) -> Result<(), HostError> {
        self.0.dispatch(msg, cx)
    }

    /// A diff pane on `target`, independent of History and every other pane.
    pub fn create_diff_pane(
        &self,
        repository: &RepositoryHandle,
        target: gitcomet_core::domain::DiffTarget,
        options: crate::panes::DiffPaneOptions,
        cx: &mut App,
    ) -> Result<crate::panes::DiffPane, HostError> {
        self.check(repository, cx)?;
        self.0.create_diff_pane(repository, target, options, cx)
    }

    /// A diff pane over two texts rather than a repository; blame is
    /// unavailable.
    pub fn create_snapshot_pane(
        &self,
        snapshot: crate::panes::DiffSnapshot,
        options: crate::panes::DiffPaneOptions,
        cx: &mut App,
    ) -> Result<crate::panes::DiffPane, HostError> {
        self.0.create_snapshot_pane(snapshot, options, cx)
    }

    /// A file list of `source`'s changes; `on_select` gets each pick's target.
    pub fn create_file_list(
        &self,
        repository: &RepositoryHandle,
        source: gitcomet_state::diff_session::ChangeSource,
        on_select: impl Fn(
            &gitcomet_core::domain::CommitFileChange,
            gitcomet_core::domain::DiffTarget,
            &mut App,
        ) + 'static,
        cx: &mut App,
    ) -> Result<crate::panes::FileList, HostError> {
        self.check(repository, cx)?;
        self.0
            .create_file_list(repository, source, Rc::new(on_select), cx)
    }

    /// Opens this extension's bottom panel `panel` for `repository` and
    /// brings it to the front. [`HostError::Unsupported`] when no bottom
    /// panel has that id.
    pub fn open_bottom_panel(
        &self,
        repository: &RepositoryHandle,
        panel: &ContributionId,
        cx: &mut App,
    ) -> Result<(), HostError> {
        self.check(repository, cx)?;
        self.0.open_bottom_panel(repository, panel, cx)
    }

    /// Closes the panel and drops its view.
    pub fn close_bottom_panel(
        &self,
        repository: &RepositoryHandle,
        panel: &ContributionId,
        cx: &mut App,
    ) -> Result<(), HostError> {
        self.check(repository, cx)?;
        self.0.close_bottom_panel(repository, panel, cx)
    }

    pub fn is_bottom_panel_open(
        &self,
        repository: &RepositoryHandle,
        panel: &ContributionId,
        cx: &App,
    ) -> bool {
        self.0.is_bottom_panel_open(repository, panel, cx)
    }

    /// Shows canvas overlay `overlay` over `repository`'s main canvas,
    /// hiding any other overlay shown there. [`HostError::Unsupported`] when
    /// no canvas overlay has that id or the window has no repository chrome
    /// (a focused diff, settings).
    pub fn show_canvas_overlay(
        &self,
        repository: &RepositoryHandle,
        overlay: &ContributionId,
        cx: &mut App,
    ) -> Result<(), HostError> {
        self.check(repository, cx)?;
        self.0.show_canvas_overlay(repository, overlay, cx)
    }

    /// Returns to the view behind; the overlay's view is kept.
    pub fn hide_canvas_overlay(
        &self,
        repository: &RepositoryHandle,
        overlay: &ContributionId,
        cx: &mut App,
    ) -> Result<(), HostError> {
        self.check(repository, cx)?;
        self.0.hide_canvas_overlay(repository, overlay, cx)
    }

    /// Hides the overlay and drops its view; the next show builds it again.
    pub fn drop_canvas_overlay(
        &self,
        repository: &RepositoryHandle,
        overlay: &ContributionId,
        cx: &mut App,
    ) -> Result<(), HostError> {
        self.check(repository, cx)?;
        self.0.drop_canvas_overlay(repository, overlay, cx)
    }

    /// Whether the overlay covers `repository`'s canvas now (recorded at
    /// once, before the host draws it). False once the repository has closed.
    pub fn is_canvas_overlay_shown(
        &self,
        repository: &RepositoryHandle,
        overlay: &ContributionId,
        cx: &App,
    ) -> bool {
        self.0.is_canvas_overlay_shown(repository, overlay, cx)
    }

    /// Keeps `repository`'s file watcher running (and its changes delivered)
    /// while it is not the active repository, until the watch drops.
    pub fn watch_repository(
        &self,
        repository: &RepositoryHandle,
        cx: &App,
    ) -> Result<RepositoryWatch, HostError> {
        self.check(repository, cx)?;
        self.0.watch_repository(repository, cx)
    }

    /// Watches a linked worktree until the returned lease drops.
    pub fn watch_worktree(
        &self,
        repository: &RepositoryHandle,
        path: &Path,
        cx: &App,
    ) -> Result<RepositoryWatch, HostError> {
        self.check(repository, cx)?;
        self.0.watch_worktree(repository, path, cx)
    }

    /// Calls `observer` after this window's state changes, coalesced to once
    /// per update cycle, until the subscription is dropped.
    pub fn observe_state(
        &self,
        observer: impl Fn(&WindowHost, &mut App) + 'static,
    ) -> Result<StateSubscription, HostError> {
        let id = self.0.observe_state(Rc::new(observer))?;
        Ok(StateSubscription {
            host: self.clone(),
            id,
        })
    }

    /// Like [`Self::observe_state`], but calls `observer` only when
    /// `select`'s result differs from the one it last saw (the current state's
    /// at subscription), and hands it that result.
    pub fn observe_selected<K: PartialEq + 'static>(
        &self,
        select: impl Fn(&AppState) -> K + 'static,
        observer: impl Fn(&WindowHost, &K, &mut App) + 'static,
        cx: &App,
    ) -> Result<StateSubscription, HostError> {
        let last = RefCell::new(select(self.state(cx)?.as_ref()));
        self.observe_state(move |host, cx| {
            let Ok(state) = host.state(cx) else {
                return;
            };
            let next = select(&state);
            if *last.borrow() == next {
                return;
            }
            observer(host, &next, cx);
            *last.borrow_mut() = next;
        })
    }

    /// Syntax highlights for one line of `path`'s text in the window's
    /// theme, for views that draw file text themselves.
    pub fn highlight_line(
        &self,
        path: &Path,
        text: &str,
        cx: &App,
    ) -> Vec<(Range<usize>, HighlightStyle)> {
        self.0.highlight_line(path, text, cx)
    }

    pub fn open_dialog(
        &self,
        title: impl Into<SharedString>,
        content: impl FnOnce(&mut Window, &mut App) -> AnyView + 'static,
        cx: &mut App,
    ) -> Result<DialogHandle, HostError> {
        self.0.open_dialog(title.into(), Box::new(content), cx)
    }

    pub fn open_popover(
        &self,
        title: impl Into<SharedString>,
        anchor: gitcomet_ui_kit::gpui::Point<gitcomet_ui_kit::gpui::Pixels>,
        content: impl FnOnce(&mut Window, &mut App) -> AnyView + 'static,
        cx: &mut App,
    ) -> Result<DialogHandle, HostError> {
        self.0
            .open_popover(title.into(), anchor, Box::new(content), cx)
    }

    /// Open the same file actions as the host's built-in changed-file lists.
    pub fn open_file_context_menu(
        &self,
        repository: &RepositoryHandle,
        source: crate::ChangeSource,
        file: gitcomet_core::domain::CommitFileChange,
        anchor: gitcomet_ui_kit::gpui::Point<gitcomet_ui_kit::gpui::Pixels>,
        cx: &mut App,
    ) -> Result<(), HostError> {
        self.0
            .open_file_context_menu(repository, source, file, anchor, cx)
    }

    pub fn open_menu(
        &self,
        anchor: gitcomet_ui_kit::gpui::Point<gitcomet_ui_kit::gpui::Pixels>,
        items: Vec<crate::HostedMenuItem>,
        cx: &mut App,
    ) -> Result<DialogHandle, HostError> {
        self.0.open_menu(anchor, items, cx)
    }

    /// Opens a menu as [`Self::open_menu`] does, and runs `on_closed` once
    /// it has closed, however it closed: an item chosen, Escape, a click
    /// away, another popover opening in its place, or its window closing.
    /// It runs on a later turn of the app, never inside the update that
    /// closed the menu. So an extension can show what the menu was opened
    /// from as open until then.
    pub fn open_menu_with_on_closed(
        &self,
        anchor: gitcomet_ui_kit::gpui::Point<gitcomet_ui_kit::gpui::Pixels>,
        items: Vec<crate::HostedMenuItem>,
        on_closed: impl FnOnce(&mut App) + 'static,
        cx: &mut App,
    ) -> Result<DialogHandle, HostError> {
        self.0
            .open_menu_with_on_closed(anchor, items, Box::new(on_closed), cx)
    }

    pub fn toast(
        &self,
        kind: crate::NotificationKind,
        message: impl Into<SharedString>,
        actions: Vec<crate::HostedAction>,
        cx: &mut App,
    ) -> Result<(), HostError> {
        self.0.toast(kind, message.into(), actions, cx)
    }

    pub fn report_error(
        &self,
        message: impl Into<SharedString>,
        actions: Vec<crate::HostedAction>,
        cx: &mut App,
    ) -> Result<(), HostError> {
        self.toast(crate::NotificationKind::Error, message, actions, cx)
    }

    /// Shows a progress card for the extension's own long work, drawn as
    /// the host draws fetch and pull. Update it through the handle; closing or
    /// dropping the handle removes the card. A Settings window has no place
    /// for one and answers [`HostError::Unsupported`].
    pub fn progress(
        &self,
        spec: crate::ProgressCardSpec,
        cx: &mut App,
    ) -> Result<crate::ProgressCard, HostError> {
        self.0.progress(spec, cx)
    }

    /// Opens a window of its own showing `content`, such as a pane's view
    /// popped out of the extension's layout (mount a view in one window at a
    /// time). It closes with this window; `on_closed` runs once when it
    /// closes, however it closes.
    pub fn open_window(
        &self,
        title: impl Into<SharedString>,
        content: impl FnOnce(&mut Window, &mut App) -> AnyView + 'static,
        on_closed: impl FnOnce(&mut App) + 'static,
        cx: &mut App,
    ) -> Result<PopOutWindow, HostError> {
        self.0
            .open_window(title.into(), Box::new(content), Box::new(on_closed), cx)
    }

    pub fn notify(&self, message: impl Into<SharedString>, cx: &mut App) -> Result<(), HostError> {
        self.0.notify(message.into(), cx)
    }

    /// Opens `url` in the default browser once this update ends, off the UI
    /// thread. Schemes that run code or reach local files are refused with
    /// [`HostError::InvalidRequest`]; a failed launch is reported in the
    /// window.
    pub fn open_url(&self, url: &str, cx: &mut App) -> Result<(), HostError> {
        self.0.open_url(url, cx)
    }

    /// Opens `path` with its default application, like [`Self::open_url`].
    pub fn open_path(&self, path: &Path, cx: &mut App) -> Result<(), HostError> {
        self.0.open_path(path, cx)
    }

    /// Quits the application once this update ends, as the user's own quit
    /// does, then starts `executable`: the installed path of a build an
    /// update has just put in place. The running process cannot stand in for
    /// it, since its own path may by then name the file that was replaced.
    ///
    /// Every close guard is asked first, and cancelling one's prompt cancels
    /// the restart. The caller answers for the file being there to start: the
    /// host checks only that the path is absolute, and a relative one is
    /// [`HostError::InvalidRequest`].
    pub fn request_restart(&self, executable: PathBuf, cx: &mut App) -> Result<(), HostError> {
        self.0.request_restart(executable, cx)
    }

    pub fn workspace_state(
        &self,
        extension: &ExtensionId,
        cx: &App,
    ) -> Result<Option<serde_json::Value>, HostError> {
        self.0.workspace_state(extension, cx)
    }

    pub fn set_workspace_state(
        &self,
        extension: &ExtensionId,
        value: serde_json::Value,
        cx: &mut App,
    ) -> Result<Result<(), StorageError>, HostError> {
        self.0.set_workspace_state(extension, value, cx)
    }
}

impl fmt::Debug for WindowHost {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_tuple("WindowHost").field(&self.id()).finish()
    }
}

impl PartialEq for WindowHost {
    fn eq(&self, other: &Self) -> bool {
        self.id() == other.id()
    }
}

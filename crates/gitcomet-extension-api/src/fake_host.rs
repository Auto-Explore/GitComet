//! A stand-in window host for extension tests (`test-support` feature).
//!
//! It keeps workspace state in memory and records what an extension asked the
//! host to show or do. Requests that need a real window, such as diff panes
//! and file lists, fail with [`HostError::Unsupported`]; dialogs, popovers,
//! menus and pop-out windows are recorded by title without building content.

use crate::host::{
    DialogContent, DialogHandle, HostError, OnWindowClosed, OnWorkspaceOpened, PopOutImpl,
    PopOutWindow, RepositoryHandle, RepositoryWatch, StateObserver, WindowContent, WindowHost,
    WindowHostImpl,
};
use crate::id::{ContributionId, ExtensionId};
use crate::navigation::{HistoryVisitHandler, Place};
use crate::storage::StorageError;
use crate::{HostNotifier, HostedAction, HostedMenuItem, NotificationKind, RepositoryReader};
use crate::{SettingsTarget, ViewTarget};
use gitcomet_core::identity::WindowKind;
use gitcomet_state::model::AppState;
use gitcomet_state::msg::Msg;
use gitcomet_ui_kit::gpui::{App, HighlightStyle, Pixels, Point, SharedString, WindowId};
use gitcomet_ui_kit::theme::AppTheme;
use std::cell::{Cell, RefCell};
use std::collections::{BTreeMap, HashMap, HashSet};
use std::ops::Range;
use std::path::{Path, PathBuf};
use std::rc::Rc;
use std::sync::Arc;

mod places;
mod side_panels;
use places::FakePlaces;

/// A host operation and its result. A named `Navigate` is recorded on selection.
#[derive(Clone, Debug, PartialEq)]
#[non_exhaustive]
pub enum HostRequest {
    Navigate {
        repository: RepositoryHandle,
        target: ViewTarget,
        place: Option<Place>,
    },
    RecordPlace {
        repository: RepositoryHandle,
        view: ContributionId,
        place: Place,
    },
    UpdatePlace {
        repository: RepositoryHandle,
        view: ContributionId,
        place: Place,
    },
    PlacesChanged {
        repository: RepositoryHandle,
        view: ContributionId,
    },
    PlaceDeclined {
        repository: RepositoryHandle,
        view: ContributionId,
        place: Place,
    },
    PlaceCancelled {
        repository: RepositoryHandle,
        view: ContributionId,
        place: Place,
    },
    UpdateHistoryVisit {
        repository: RepositoryHandle,
        contribution: ContributionId,
    },
    OpenSettings(SettingsTarget),
    SetCommitMessage {
        repository: RepositoryHandle,
        message: String,
    },
    OpenHistoryDiff {
        repository: RepositoryHandle,
        target: gitcomet_core::domain::DiffTarget,
        placement: Option<crate::SidePanelPlacement>,
    },
    OpenSidePanel {
        repository: RepositoryHandle,
        feature: ContributionId,
        owner: crate::SidePanelOwner,
        placement: crate::SidePanelPlacement,
    },
    MoveSidePanel {
        repository: RepositoryHandle,
        feature: ContributionId,
        placement: crate::SidePanelPlacement,
    },
    CloseSidePanel {
        repository: RepositoryHandle,
        feature: ContributionId,
    },
    OpenBottomPanel {
        repository: RepositoryHandle,
        panel: ContributionId,
    },
    CloseBottomPanel {
        repository: RepositoryHandle,
        panel: ContributionId,
    },
    ShowCanvasOverlay {
        repository: RepositoryHandle,
        overlay: ContributionId,
    },
    HideCanvasOverlay {
        repository: RepositoryHandle,
        overlay: ContributionId,
    },
    DropCanvasOverlay {
        repository: RepositoryHandle,
        overlay: ContributionId,
    },
    Dialog {
        title: SharedString,
    },
    Popover {
        title: SharedString,
    },
    Menu {
        items: usize,
    },
    Toast {
        kind: NotificationKind,
        message: SharedString,
    },
    /// `card` counts this host's progress cards from 1, and names the card
    /// in its updates and its removal.
    Progress {
        card: u64,
        spec: crate::ProgressCardSpec,
    },
    ProgressSet {
        card: u64,
        update: crate::ProgressUpdate,
    },
    ProgressClosed {
        card: u64,
    },
    Window {
        title: SharedString,
    },
    Notify(SharedString),
    OpenUrl(String),
    OpenCloneDialog(String),
    OpenWorkspace(Vec<PathBuf>),
    Activate,
    OpenPath(PathBuf),
    Restart(PathBuf),
    OpenTerminal {
        repository: RepositoryHandle,
        cwd: PathBuf,
        command: Option<String>,
    },
    RevealCommit {
        repository: RepositoryHandle,
        commit: gitcomet_core::domain::CommitId,
    },
}

/// A window host for tests. Pass [`FakeWindowHost::host`] to extension code
/// and read back what it did with [`FakeWindowHost::requests`],
/// [`FakeWindowHost::take_dispatched`] and the workspace state accessors.
pub struct FakeWindowHost {
    weak: std::rc::Weak<Self>,
    window: WindowId,
    kind: WindowKind,
    theme: AppTheme,
    state: RefCell<Arc<AppState>>,
    active: RefCell<Option<RepositoryHandle>>,
    open: RefCell<Vec<RepositoryHandle>>,
    places: RefCell<FakePlaces>,
    workspace: RefCell<BTreeMap<ExtensionId, serde_json::Value>>,
    side_panels: RefCell<Vec<Rc<side_panels::Panel>>>,
    side_panel_layouts: RefCell<BTreeMap<ContributionId, crate::SidePanelLayout>>,
    open_panels: RefCell<HashSet<(RepositoryHandle, ContributionId)>>,
    /// The canvas overlay shown over each repository.
    shown_overlays: RefCell<HashMap<RepositoryHandle, ContributionId>>,
    overlays: RefCell<HashMap<ContributionId, crate::CanvasOverlayDescriptor>>,
    overlay_entries: RefCell<HashSet<(RepositoryHandle, ContributionId)>>,
    history_visit_handlers: RefCell<HashMap<ContributionId, HistoryVisitHandler>>,
    /// What each contribution last kept with a repository's one History visit.
    history_visits: RefCell<HashMap<(RepositoryHandle, ContributionId), Rc<dyn std::any::Any>>>,
    requests: RefCell<Vec<HostRequest>>,
    dispatched: RefCell<Vec<Msg>>,
    observers: RefCell<Vec<(u64, StateObserver)>>,
    next_observer: Cell<u64>,
    next_repo: Cell<u64>,
    next_progress: Cell<u64>,
    /// What each menu still open runs once closed.
    menus_open: RefCell<Vec<crate::OnMenuClosed>>,
    main_window: RefCell<FakeMainWindow>,
}

/// What a fake answers for its main window.
#[derive(Default)]
enum FakeMainWindow {
    #[default]
    Own,
    Other(WindowHost),
    Closed,
}

impl FakeWindowHost {
    /// A main window with the default dark theme, an empty state and no
    /// active repository.
    pub fn new(window: WindowId) -> Rc<Self> {
        Rc::new_cyclic(|weak| Self {
            weak: weak.clone(),
            window,
            kind: WindowKind::Main,
            theme: AppTheme::gitcomet_dark(),
            state: RefCell::default(),
            active: RefCell::default(),
            open: RefCell::default(),
            places: RefCell::default(),
            workspace: RefCell::default(),
            side_panels: RefCell::default(),
            side_panel_layouts: RefCell::default(),
            open_panels: RefCell::default(),
            shown_overlays: RefCell::default(),
            overlays: RefCell::default(),
            overlay_entries: RefCell::default(),
            history_visit_handlers: RefCell::default(),
            history_visits: RefCell::default(),
            requests: RefCell::default(),
            dispatched: RefCell::default(),
            observers: RefCell::default(),
            next_observer: Cell::new(1),
            next_repo: Cell::new(1),
            next_progress: Cell::new(0),
            menus_open: RefCell::default(),
            main_window: RefCell::default(),
        })
    }

    /// The handle extension code receives.
    pub fn host(self: &Rc<Self>) -> WindowHost {
        WindowHost::new(self.clone())
    }

    /// A repository handle in this window, made the active repository. Those
    /// opened before stay open, as tabs do.
    pub fn open_repository(&self, workdir: impl Into<PathBuf>) -> RepositoryHandle {
        self.cancel_navigation();
        let repo_id = gitcomet_state::model::RepoId(self.next_repo.get());
        self.next_repo.set(repo_id.0 + 1);
        let handle = RepositoryHandle::new(self.window, repo_id, 1, workdir.into());
        self.open.borrow_mut().push(handle.clone());
        *self.active.borrow_mut() = Some(handle.clone());
        handle
    }

    /// Makes an open repository the active one, as selecting its tab does.
    pub fn select_repository(&self, repository: &RepositoryHandle) {
        assert!(
            self.open.borrow().contains(repository),
            "select_repository: {repository:?} is not open in this fake window"
        );
        self.cancel_navigation();
        *self.active.borrow_mut() = Some(repository.clone());
    }

    /// Closes a repository: its handle stops being current, and no repository
    /// is active if it was.
    pub fn close_repository(&self, repository: &RepositoryHandle, cx: &mut App) {
        self.forget_repository_places(repository);
        self.side_panels
            .borrow_mut()
            .retain(|panel| &panel.repository != repository);
        self.open.borrow_mut().retain(|open| open != repository);
        let mut active = self.active.borrow_mut();
        if active.as_ref() == Some(repository) {
            *active = None;
        }
        drop(active);
        self.shown_overlays.borrow_mut().remove(repository);
        self.history_visits
            .borrow_mut()
            .retain(|(repo, _), _| repo != repository);
        let dropped: Vec<_> = self
            .overlay_entries
            .borrow()
            .iter()
            .filter(|(repo, _)| repo == repository)
            .map(|(_, id)| id.clone())
            .collect();
        self.overlay_entries
            .borrow_mut()
            .retain(|(repo, _)| repo != repository);
        for id in dropped {
            self.announce_overlay(repository, &id, crate::CanvasOverlayVisibility::Dropped, cx);
        }
    }

    pub fn register_canvas_overlay(
        &self,
        id: ContributionId,
        descriptor: crate::CanvasOverlayDescriptor,
    ) {
        self.overlays.borrow_mut().insert(id, descriptor);
    }

    pub fn register_history_visit_handler(&self, id: ContributionId, handler: HistoryVisitHandler) {
        self.history_visit_handlers.borrow_mut().insert(id, handler);
    }

    /// What `contribution` last kept with `repository`'s History visit, to hand
    /// to its handler's restore. The fake has one History visit per repository.
    pub fn history_visit_data(
        &self,
        repository: &RepositoryHandle,
        contribution: &ContributionId,
    ) -> Option<Rc<dyn std::any::Any>> {
        self.history_visits
            .borrow()
            .get(&(repository.clone(), contribution.clone()))
            .cloned()
    }

    fn check_overlay(&self, id: &ContributionId) -> Result<(), HostError> {
        if self.kind == WindowKind::Main && self.overlays.borrow().contains_key(id) {
            Ok(())
        } else {
            Err(HostError::Unsupported)
        }
    }

    fn announce_overlay(
        &self,
        repository: &RepositoryHandle,
        id: &ContributionId,
        visibility: crate::CanvasOverlayVisibility,
        cx: &mut App,
    ) {
        let observer = self
            .overlays
            .borrow()
            .get(id)
            .and_then(|descriptor| descriptor.on_visibility.clone());
        if let Some(observer) = observer {
            let context = crate::RepositoryViewContext {
                window: WindowHost::new(self.weak.upgrade().expect("live fake host")),
                repository: repository.clone(),
            };
            cx.defer(move |cx| observer(context, visibility, cx));
        }
    }

    /// Replaces the state snapshot and runs the registered observers, as the
    /// host does after a store update.
    pub fn set_state(self: &Rc<Self>, state: Arc<AppState>, cx: &mut App) {
        *self.state.borrow_mut() = state;
        let observers: Vec<StateObserver> = self
            .observers
            .borrow()
            .iter()
            .map(|(_, observer)| observer.clone())
            .collect();
        let host = self.host();
        for observer in observers {
            observer(&host, cx);
        }
    }

    /// Closes every menu opened with a close callback, running each.
    pub fn close_menus(&self, cx: &mut App) {
        let menus = std::mem::take(&mut *self.menus_open.borrow_mut());
        for on_closed in menus {
            on_closed(cx);
        }
    }

    /// Makes `main_window` answer `main`, as a Settings window answers the
    /// main window beside it, or [`HostError::WindowClosed`] for `None`.
    pub fn set_main_window(&self, main: Option<WindowHost>) {
        *self.main_window.borrow_mut() = match main {
            Some(main) => FakeMainWindow::Other(main),
            None => FakeMainWindow::Closed,
        };
    }

    /// Recorded operations and navigation outcomes, oldest first.
    pub fn requests(&self) -> Vec<HostRequest> {
        self.requests.borrow().clone()
    }

    /// The messages dispatched since the last call.
    pub fn take_dispatched(&self) -> Vec<Msg> {
        std::mem::take(&mut self.dispatched.borrow_mut())
    }

    /// The saved state of `extension` for this window's workspace.
    pub fn saved_workspace_state(&self, extension: &ExtensionId) -> Option<serde_json::Value> {
        self.workspace.borrow().get(extension).cloned()
    }

    fn record(&self, request: HostRequest) {
        self.requests.borrow_mut().push(request);
    }

    fn forget_overlay(&self, repository: &RepositoryHandle, overlay: &ContributionId) {
        let mut shown = self.shown_overlays.borrow_mut();
        if shown.get(repository) == Some(overlay) {
            shown.remove(repository);
        }
    }

    fn activate_repository_canvas(&self, repository: &RepositoryHandle, cx: &mut App) {
        *self.active.borrow_mut() = Some(repository.clone());
        if let Some(overlay) = self.shown_overlays.borrow_mut().remove(repository) {
            self.announce_overlay(
                repository,
                &overlay,
                crate::CanvasOverlayVisibility::Hidden,
                cx,
            );
        }
    }
}

struct FakePopOut(Cell<bool>);

impl PopOutImpl for FakePopOut {
    fn close(&self, _cx: &mut App) {
        self.0.set(false);
    }

    fn is_open(&self, _cx: &App) -> bool {
        self.0.get()
    }
}

/// A recorded card: each update and its one removal reach the host's
/// requests under the card's number.
struct FakeProgress {
    host: std::rc::Weak<FakeWindowHost>,
    card: u64,
    open: Cell<bool>,
}

impl crate::progress::ProgressCardImpl for FakeProgress {
    fn set(&self, update: crate::ProgressUpdate, _cx: &mut App) {
        if let Some(host) = self.host.upgrade().filter(|_| self.open.get()) {
            host.record(HostRequest::ProgressSet {
                card: self.card,
                update,
            });
        }
    }

    fn close(&self, _cx: &mut App) {
        self.release();
    }

    fn release(&self) {
        if let Some(host) = self.host.upgrade().filter(|_| self.open.replace(false)) {
            host.record(HostRequest::ProgressClosed { card: self.card });
        }
    }
}

impl WindowHostImpl for FakeWindowHost {
    fn repository_reader(&self) -> RepositoryReader {
        RepositoryReader::new(self.window, |_, _| None)
    }

    fn kind(&self) -> WindowKind {
        self.kind
    }

    fn notifier(&self) -> HostNotifier {
        HostNotifier::new(|| {})
    }

    fn navigate(
        &self,
        repository: &RepositoryHandle,
        target: ViewTarget,
        place: Option<Place>,
        cx: &mut App,
    ) -> Result<(), HostError> {
        self.navigate_to(repository, target, place, cx)
    }

    fn side_panel_layout(
        &self,
        feature: &ContributionId,
        _cx: &App,
    ) -> Result<crate::SidePanelLayout, HostError> {
        Ok(self
            .side_panel_layouts
            .borrow()
            .get(feature)
            .copied()
            .unwrap_or_default())
    }

    fn open_side_panel(
        &self,
        repository: &RepositoryHandle,
        request: crate::SidePanelRequest,
        cx: &mut App,
    ) -> Result<crate::SidePanelHandle, HostError> {
        if cx
            .windows()
            .iter()
            .any(|handle| handle.window_id() == self.window)
        {
            self.watch_window_close(cx);
        }
        self.add_panel(repository, request)
    }

    fn open_history_diff(
        &self,
        repository: &RepositoryHandle,
        target: gitcomet_core::domain::DiffTarget,
        placement: Option<crate::SidePanelPlacement>,
        cx: &mut App,
    ) -> Result<(), HostError> {
        self.navigate_to(repository, ViewTarget::History, None, cx)?;
        self.record(HostRequest::OpenHistoryDiff {
            repository: repository.clone(),
            target: target.clone(),
            placement,
        });
        self.dispatch(
            Msg::SelectDiff {
                repo_id: repository.repo_id(),
                target,
            },
            cx,
        )
    }

    fn record_place(
        &self,
        repository: &RepositoryHandle,
        view: &ContributionId,
        place: Place,
        _cx: &mut App,
    ) -> Result<(), HostError> {
        self.visit(repository, view, place)
    }

    fn update_place(
        &self,
        repository: &RepositoryHandle,
        view: &ContributionId,
        place: Place,
        _cx: &mut App,
    ) -> Result<(), HostError> {
        self.refresh_place(repository, view, place)
    }

    fn places_changed(
        &self,
        repository: &RepositoryHandle,
        view: &ContributionId,
        _cx: &mut App,
    ) -> Result<(), HostError> {
        self.refresh_availability(repository, view)
    }

    fn update_history_visit(
        &self,
        repository: &RepositoryHandle,
        contribution: &ContributionId,
        data: Rc<dyn std::any::Any>,
        _cx: &mut App,
    ) -> Result<(), HostError> {
        if !self
            .history_visit_handlers
            .borrow()
            .contains_key(contribution)
        {
            return Err(HostError::Unsupported);
        }
        self.record(HostRequest::UpdateHistoryVisit {
            repository: repository.clone(),
            contribution: contribution.clone(),
        });
        self.history_visits
            .borrow_mut()
            .insert((repository.clone(), contribution.clone()), data);
        Ok(())
    }

    fn open_settings_at(&self, target: SettingsTarget, _cx: &mut App) -> Result<(), HostError> {
        self.record(HostRequest::OpenSettings(target));
        Ok(())
    }

    fn set_commit_message(
        &self,
        repository: &RepositoryHandle,
        message: String,
        _cx: &mut App,
    ) -> Result<(), HostError> {
        self.record(HostRequest::SetCommitMessage {
            repository: repository.clone(),
            message,
        });
        Ok(())
    }

    fn reveal_commit(
        &self,
        repository: &RepositoryHandle,
        commit: &gitcomet_core::domain::CommitId,
        cx: &mut App,
    ) -> Result<(), HostError> {
        self.cancel_navigation();
        self.select_history(repository, cx);
        self.record(HostRequest::RevealCommit {
            repository: repository.clone(),
            commit: commit.clone(),
        });
        Ok(())
    }

    fn window_id(&self) -> WindowId {
        self.window
    }

    fn is_open(&self, cx: &App) -> bool {
        self.navigation_window_open(cx)
    }

    fn active_repository(&self, _cx: &App) -> Result<Option<RepositoryHandle>, HostError> {
        Ok(self.active.borrow().clone())
    }

    fn state(&self, _cx: &App) -> Result<Arc<AppState>, HostError> {
        Ok(self.state.borrow().clone())
    }

    fn theme(&self, _cx: &App) -> AppTheme {
        self.theme
    }

    fn observe_state(&self, observer: StateObserver) -> Result<u64, HostError> {
        let id = self.next_observer.get();
        self.next_observer.set(id + 1);
        self.observers.borrow_mut().push((id, observer));
        Ok(id)
    }

    fn unobserve_state(&self, id: u64) {
        self.observers
            .borrow_mut()
            .retain(|(observer, _)| *observer != id);
    }

    fn create_diff_pane(
        &self,
        _repository: &RepositoryHandle,
        _target: gitcomet_core::domain::DiffTarget,
        _options: crate::panes::DiffPaneOptions,
        _cx: &mut App,
    ) -> Result<crate::panes::DiffPane, HostError> {
        Err(HostError::Unsupported)
    }

    fn create_snapshot_pane(
        &self,
        _snapshot: crate::panes::DiffSnapshot,
        _options: crate::panes::DiffPaneOptions,
        _cx: &mut App,
    ) -> Result<crate::panes::DiffPane, HostError> {
        Err(HostError::Unsupported)
    }

    fn create_file_list(
        &self,
        _repository: &RepositoryHandle,
        _source: gitcomet_state::diff_session::ChangeSource,
        _on_select: crate::panes::FileSelected,
        _cx: &mut App,
    ) -> Result<crate::panes::FileList, HostError> {
        Err(HostError::Unsupported)
    }

    fn open_bottom_panel(
        &self,
        repository: &RepositoryHandle,
        panel: &ContributionId,
        _cx: &mut App,
    ) -> Result<(), HostError> {
        self.open_panels
            .borrow_mut()
            .insert((repository.clone(), panel.clone()));
        self.record(HostRequest::OpenBottomPanel {
            repository: repository.clone(),
            panel: panel.clone(),
        });
        Ok(())
    }

    fn close_bottom_panel(
        &self,
        repository: &RepositoryHandle,
        panel: &ContributionId,
        _cx: &mut App,
    ) -> Result<(), HostError> {
        self.open_panels
            .borrow_mut()
            .remove(&(repository.clone(), panel.clone()));
        self.record(HostRequest::CloseBottomPanel {
            repository: repository.clone(),
            panel: panel.clone(),
        });
        Ok(())
    }

    fn is_bottom_panel_open(
        &self,
        repository: &RepositoryHandle,
        panel: &ContributionId,
        _cx: &App,
    ) -> bool {
        self.open_panels
            .borrow()
            .contains(&(repository.clone(), panel.clone()))
    }

    fn show_canvas_overlay(
        &self,
        repository: &RepositoryHandle,
        overlay: &ContributionId,
        cx: &mut App,
    ) -> Result<(), HostError> {
        self.check_overlay(overlay)?;
        if self.active.borrow().as_ref() == Some(repository) {
            self.cancel_navigation();
        }
        self.overlay_entries
            .borrow_mut()
            .insert((repository.clone(), overlay.clone()));
        let previous = self
            .shown_overlays
            .borrow_mut()
            .insert(repository.clone(), overlay.clone());
        if previous.as_ref() != Some(overlay) {
            if let Some(previous) = previous {
                self.announce_overlay(
                    repository,
                    &previous,
                    crate::CanvasOverlayVisibility::Hidden,
                    cx,
                );
            }
            self.announce_overlay(
                repository,
                overlay,
                crate::CanvasOverlayVisibility::Shown,
                cx,
            );
        }
        self.record(HostRequest::ShowCanvasOverlay {
            repository: repository.clone(),
            overlay: overlay.clone(),
        });
        Ok(())
    }

    fn hide_canvas_overlay(
        &self,
        repository: &RepositoryHandle,
        overlay: &ContributionId,
        cx: &mut App,
    ) -> Result<(), HostError> {
        self.check_overlay(overlay)?;
        let shown = self.shown_overlays.borrow().get(repository) == Some(overlay);
        self.forget_overlay(repository, overlay);
        if shown {
            self.announce_overlay(
                repository,
                overlay,
                crate::CanvasOverlayVisibility::Hidden,
                cx,
            );
        }
        self.record(HostRequest::HideCanvasOverlay {
            repository: repository.clone(),
            overlay: overlay.clone(),
        });
        Ok(())
    }

    fn drop_canvas_overlay(
        &self,
        repository: &RepositoryHandle,
        overlay: &ContributionId,
        cx: &mut App,
    ) -> Result<(), HostError> {
        self.check_overlay(overlay)?;
        self.forget_overlay(repository, overlay);
        self.side_panels.borrow_mut().retain(|panel| {
            &panel.repository != repository || !matches!(&panel.owner, crate::SidePanelOwner::CanvasOverlay(id) if id == overlay)
        });
        if self
            .overlay_entries
            .borrow_mut()
            .remove(&(repository.clone(), overlay.clone()))
        {
            self.announce_overlay(
                repository,
                overlay,
                crate::CanvasOverlayVisibility::Dropped,
                cx,
            );
        }
        self.record(HostRequest::DropCanvasOverlay {
            repository: repository.clone(),
            overlay: overlay.clone(),
        });
        Ok(())
    }

    fn is_canvas_overlay_shown(
        &self,
        repository: &RepositoryHandle,
        overlay: &ContributionId,
        cx: &App,
    ) -> bool {
        self.is_current(repository, cx)
            && self.shown_overlays.borrow().get(repository) == Some(overlay)
    }

    fn watch_repository(
        &self,
        _repository: &RepositoryHandle,
        _cx: &App,
    ) -> Result<RepositoryWatch, HostError> {
        Ok(RepositoryWatch::new(Box::new(())))
    }

    fn watch_worktree(
        &self,
        _repository: &RepositoryHandle,
        _path: &Path,
        _cx: &App,
    ) -> Result<RepositoryWatch, HostError> {
        Ok(RepositoryWatch::new(Box::new(())))
    }

    fn highlight_line(
        &self,
        _path: &Path,
        _text: &str,
        _cx: &App,
    ) -> Vec<(Range<usize>, HighlightStyle)> {
        Vec::new()
    }

    fn is_current(&self, repository: &RepositoryHandle, _cx: &App) -> bool {
        self.open.borrow().contains(repository)
    }

    fn dispatch(&self, msg: Msg, _cx: &mut App) -> Result<(), HostError> {
        self.dispatched.borrow_mut().push(msg);
        Ok(())
    }

    fn open_dialog(
        &self,
        title: SharedString,
        _content: DialogContent,
        _cx: &mut App,
    ) -> Result<DialogHandle, HostError> {
        self.record(HostRequest::Dialog { title });
        Ok(DialogHandle::new(|_| {}))
    }

    fn open_popover(
        &self,
        title: SharedString,
        _anchor: Point<Pixels>,
        _content: DialogContent,
        _cx: &mut App,
    ) -> Result<DialogHandle, HostError> {
        self.record(HostRequest::Popover { title });
        Ok(DialogHandle::new(|_| {}))
    }

    fn open_menu(
        &self,
        _anchor: Point<Pixels>,
        items: Vec<HostedMenuItem>,
        _cx: &mut App,
    ) -> Result<DialogHandle, HostError> {
        self.record(HostRequest::Menu { items: items.len() });
        Ok(DialogHandle::new(|_| {}))
    }

    fn open_menu_with_on_closed(
        &self,
        _anchor: Point<Pixels>,
        items: Vec<HostedMenuItem>,
        on_closed: crate::OnMenuClosed,
        _cx: &mut App,
    ) -> Result<DialogHandle, HostError> {
        self.record(HostRequest::Menu { items: items.len() });
        self.menus_open.borrow_mut().push(on_closed);
        Ok(DialogHandle::new(|_| {}))
    }

    fn toast(
        &self,
        kind: NotificationKind,
        message: SharedString,
        _actions: Vec<HostedAction>,
        _cx: &mut App,
    ) -> Result<(), HostError> {
        self.record(HostRequest::Toast { kind, message });
        Ok(())
    }

    fn progress(
        &self,
        spec: crate::ProgressCardSpec,
        _cx: &mut App,
    ) -> Result<crate::ProgressCard, HostError> {
        let card = self.next_progress.get() + 1;
        self.next_progress.set(card);
        self.record(HostRequest::Progress { card, spec });
        Ok(crate::ProgressCard::new(Rc::new(FakeProgress {
            host: self.weak.clone(),
            card,
            open: Cell::new(true),
        })))
    }

    fn open_window(
        &self,
        title: SharedString,
        _content: WindowContent,
        _on_closed: OnWindowClosed,
        _cx: &mut App,
    ) -> Result<PopOutWindow, HostError> {
        self.record(HostRequest::Window { title });
        Ok(PopOutWindow::new(Rc::new(FakePopOut(Cell::new(true)))))
    }

    fn notify(&self, message: SharedString, _cx: &mut App) -> Result<(), HostError> {
        self.record(HostRequest::Notify(message));
        Ok(())
    }

    fn open_url(&self, url: &str, _cx: &mut App) -> Result<(), HostError> {
        self.record(HostRequest::OpenUrl(url.to_string()));
        Ok(())
    }

    fn open_clone_dialog(&self, address: &str, _cx: &mut App) -> Result<(), HostError> {
        self.record(HostRequest::OpenCloneDialog(address.to_string()));
        Ok(())
    }

    /// Answers this fake's own window until `set_main_window` says otherwise.
    fn main_window(&self, _cx: &mut App) -> Result<WindowHost, HostError> {
        match &*self.main_window.borrow() {
            FakeMainWindow::Own => Ok(WindowHost::new(
                self.weak.upgrade().expect("live fake host"),
            )),
            FakeMainWindow::Other(main) => Ok(main.clone()),
            FakeMainWindow::Closed => Err(HostError::WindowClosed),
        }
    }

    fn activate(&self, _cx: &mut App) -> Result<(), HostError> {
        self.record(HostRequest::Activate);
        Ok(())
    }

    /// Records the paths and gives `opened` this fake's own window, since it
    /// opens no other. As in the app, that happens after the current update.
    fn open_workspace(
        &self,
        paths: Vec<PathBuf>,
        opened: OnWorkspaceOpened,
        cx: &mut App,
    ) -> Result<(), HostError> {
        self.record(HostRequest::OpenWorkspace(paths));
        let window = WindowHost::new(self.weak.upgrade().expect("live fake host"));
        cx.defer(move |cx| opened(Ok(window), cx));
        Ok(())
    }

    fn open_path(&self, path: &Path, _cx: &mut App) -> Result<(), HostError> {
        self.record(HostRequest::OpenPath(path.to_path_buf()));
        Ok(())
    }

    fn request_restart(&self, executable: PathBuf, _cx: &mut App) -> Result<(), HostError> {
        self.record(HostRequest::Restart(executable));
        Ok(())
    }

    fn open_terminal(
        &self,
        repository: &RepositoryHandle,
        cwd: &Path,
        command: Option<&str>,
        _cx: &mut App,
    ) -> Result<(), HostError> {
        self.record(HostRequest::OpenTerminal {
            repository: repository.clone(),
            cwd: cwd.to_path_buf(),
            command: command.map(str::to_owned),
        });
        Ok(())
    }

    fn workspace_state(
        &self,
        extension: &ExtensionId,
        _cx: &App,
    ) -> Result<Option<serde_json::Value>, HostError> {
        Ok(self.saved_workspace_state(extension))
    }

    fn set_workspace_state(
        &self,
        extension: &ExtensionId,
        value: serde_json::Value,
        _cx: &mut App,
    ) -> Result<Result<(), StorageError>, HostError> {
        self.workspace.borrow_mut().insert(extension.clone(), value);
        Ok(Ok(()))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[gpui::test]
    fn opening_a_workspace_is_recorded_with_its_paths(cx: &mut gpui::TestAppContext) {
        let fake = FakeWindowHost::new(WindowId::from(3));
        let host = fake.host();
        let paths = vec![PathBuf::from("/work/api"), PathBuf::from("/work/web")];

        let opened = Rc::new(RefCell::new(None));
        let record = Rc::clone(&opened);

        cx.update(|cx| {
            host.open_workspace(
                paths.clone(),
                move |window, _| *record.borrow_mut() = Some(window.map(|window| window.id())),
                cx,
            )
            .unwrap();
            assert!(opened.borrow().is_none());
        });

        assert_eq!(*opened.borrow(), Some(Ok(host.id())));
        assert_eq!(fake.requests(), [HostRequest::OpenWorkspace(paths)]);
    }

    #[gpui::test]
    fn the_main_window_is_the_fakes_own_and_bringing_it_forward_is_recorded(
        cx: &mut gpui::TestAppContext,
    ) {
        let fake = FakeWindowHost::new(WindowId::from(3));
        let host = fake.host();

        let main = cx.update(|cx| host.main_window(cx)).unwrap();
        cx.update(|cx| main.activate(cx)).unwrap();

        assert_eq!(main.id(), host.id());
        assert_eq!(fake.requests(), [HostRequest::Activate]);
    }

    #[gpui::test]
    fn a_fake_answers_the_main_window_a_test_names_or_none(cx: &mut gpui::TestAppContext) {
        let settings = FakeWindowHost::new(WindowId::from(3));
        let main = FakeWindowHost::new(WindowId::from(4));
        let host = settings.host();

        settings.set_main_window(Some(main.host()));
        let named = cx.update(|cx| host.main_window(cx));
        settings.set_main_window(None);
        let closed = cx.update(|cx| host.main_window(cx));

        assert_eq!(named.map(|window| window.id()), Ok(main.host().id()));
        assert_eq!(
            closed.map(|window| window.id()),
            Err(HostError::WindowClosed)
        );
    }

    #[gpui::test]
    fn history_visit_data_is_kept_for_registered_handlers_until_the_repository_closes(
        cx: &mut gpui::TestAppContext,
    ) {
        let fake = FakeWindowHost::new(WindowId::from(3));
        let host = fake.host();
        let lens = ExtensionId::new("com.example.visits")
            .unwrap()
            .contribution("lens")
            .unwrap();
        let repository = fake.open_repository("/tmp/repository");
        cx.update(|cx| {
            assert_eq!(
                host.update_history_visit(&repository, &lens, "unregistered", cx),
                Err(HostError::Unsupported)
            );
        });
        assert!(fake.requests().is_empty());

        fake.register_history_visit_handler(
            lens.clone(),
            HistoryVisitHandler::new(|_, _, _: &mut gitcomet_ui_kit::gpui::Window, _: &mut App| {
                panic!("the fake never restores")
            }),
        );
        cx.update(|cx| {
            host.update_history_visit(&repository, &lens, "first", cx)
                .unwrap();
            host.update_history_visit(&repository, &lens, "second", cx)
                .unwrap();
        });
        let kept = fake.history_visit_data(&repository, &lens).expect("kept");
        assert_eq!(kept.downcast_ref::<&str>(), Some(&"second"));
        let update = HostRequest::UpdateHistoryVisit {
            repository: repository.clone(),
            contribution: lens.clone(),
        };
        assert_eq!(fake.requests(), [update.clone(), update]);

        cx.update(|cx| fake.close_repository(&repository, cx));
        assert!(fake.history_visit_data(&repository, &lens).is_none());
    }

    #[gpui::test]
    fn repositories_stay_current_until_closed(cx: &mut gpui::TestAppContext) {
        let fake = FakeWindowHost::new(WindowId::from(3));
        let host = fake.host();
        let first = fake.open_repository("/tmp/first");
        let second = fake.open_repository("/tmp/second");
        cx.update(|cx| {
            assert_eq!(host.active_repository(cx), Ok(Some(second.clone())));
            assert_eq!(
                host.set_commit_message(&first, "Off screen".into(), cx),
                Ok(())
            );

            fake.select_repository(&first);
            assert_eq!(host.active_repository(cx), Ok(Some(first.clone())));

            fake.close_repository(&first, cx);
            assert_eq!(host.active_repository(cx), Ok(None));
            assert_eq!(
                host.set_commit_message(&first, "Too late".into(), cx),
                Err(HostError::RepositoryClosed)
            );
            assert_eq!(host.check(&second, cx), Ok(()));
        });
        let refused = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
            fake.select_repository(&first)
        }));
        assert!(refused.is_err(), "a closed repository cannot be selected");
        assert_eq!(
            fake.requests(),
            [HostRequest::SetCommitMessage {
                repository: first,
                message: "Off screen".into(),
            }]
        );
    }

    #[gpui::test]
    fn overlay_registration_and_drop_notifications_match_the_host(cx: &mut gpui::TestAppContext) {
        let fake = FakeWindowHost::new(WindowId::from(3));
        let host = fake.host();
        let id = ExtensionId::new("com.example.overlays")
            .unwrap()
            .contribution("first")
            .unwrap();
        let repository = fake.open_repository("/tmp/repository");
        cx.update(|cx| {
            assert_eq!(
                host.show_canvas_overlay(&repository, &id, cx),
                Err(HostError::Unsupported)
            );
            assert_eq!(
                host.hide_canvas_overlay(&repository, &id, cx),
                Err(HostError::Unsupported)
            );
            assert_eq!(
                host.drop_canvas_overlay(&repository, &id, cx),
                Err(HostError::Unsupported)
            );
        });
        assert!(fake.requests().is_empty());
        let events = Rc::new(RefCell::new(Vec::new()));
        let log = events.clone();
        fake.register_canvas_overlay(
            id.clone(),
            crate::CanvasOverlayDescriptor::new(|_, _, _| panic!("no views"))
                .on_visibility(move |_, visibility, _| log.borrow_mut().push(visibility)),
        );
        cx.update(|cx| {
            host.show_canvas_overlay(&repository, &id, cx).unwrap();
            host.hide_canvas_overlay(&repository, &id, cx).unwrap();
            host.drop_canvas_overlay(&repository, &id, cx).unwrap();
            host.drop_canvas_overlay(&repository, &id, cx).unwrap();
            host.show_canvas_overlay(&repository, &id, cx).unwrap();
            fake.close_repository(&repository, cx);
        });
        cx.run_until_parked();
        use crate::CanvasOverlayVisibility::{Dropped, Hidden, Shown};
        assert_eq!(
            *events.borrow(),
            vec![Shown, Hidden, Dropped, Shown, Dropped]
        );
    }

    #[gpui::test]
    fn canvas_overlays_are_one_per_repository_and_recorded(cx: &mut gpui::TestAppContext) {
        let fake = FakeWindowHost::new(WindowId::from(3));
        let host = fake.host();
        let extension = ExtensionId::new("com.example.overlays").unwrap();
        let first = extension.contribution("first").unwrap();
        let second = extension.contribution("second").unwrap();
        for id in [&first, &second] {
            fake.register_canvas_overlay(
                id.clone(),
                crate::CanvasOverlayDescriptor::new(|_, _, _| panic!("fake does not build views")),
            );
        }
        let repository = fake.open_repository("/tmp/repository");
        cx.update(|cx| {
            assert_eq!(host.show_canvas_overlay(&repository, &first, cx), Ok(()));
            assert_eq!(host.show_canvas_overlay(&repository, &second, cx), Ok(()));
            assert!(!host.is_canvas_overlay_shown(&repository, &first, cx));
            assert!(host.is_canvas_overlay_shown(&repository, &second, cx));

            assert_eq!(host.hide_canvas_overlay(&repository, &first, cx), Ok(()));
            assert!(
                host.is_canvas_overlay_shown(&repository, &second, cx),
                "hiding an overlay that is not shown leaves the shown one"
            );
            assert_eq!(host.hide_canvas_overlay(&repository, &second, cx), Ok(()));
            assert!(!host.is_canvas_overlay_shown(&repository, &second, cx));

            assert_eq!(host.show_canvas_overlay(&repository, &first, cx), Ok(()));
            assert_eq!(host.drop_canvas_overlay(&repository, &first, cx), Ok(()));
            assert!(!host.is_canvas_overlay_shown(&repository, &first, cx));

            assert_eq!(host.show_canvas_overlay(&repository, &second, cx), Ok(()));
        });
        cx.update(|cx| {
            assert_eq!(host.show_canvas_overlay(&repository, &second, cx), Ok(()));
        });
        let next = fake.open_repository("/tmp/next");
        cx.update(|cx| {
            assert!(!host.is_canvas_overlay_shown(&next, &second, cx));
            assert_eq!(host.show_canvas_overlay(&next, &first, cx), Ok(()));
            assert!(
                host.is_canvas_overlay_shown(&repository, &second, cx),
                "each repository has its own overlay"
            );
        });
        cx.update(|cx| fake.close_repository(&repository, cx));
        cx.update(|cx| {
            assert!(
                !host.is_canvas_overlay_shown(&repository, &second, cx),
                "a closed repository shows no overlay"
            );
            assert_eq!(
                host.show_canvas_overlay(&repository, &first, cx),
                Err(HostError::RepositoryClosed)
            );
            assert!(host.is_canvas_overlay_shown(&next, &first, cx));
        });

        let show = |overlay: &ContributionId| HostRequest::ShowCanvasOverlay {
            repository: repository.clone(),
            overlay: overlay.clone(),
        };
        assert_eq!(
            fake.requests(),
            [
                show(&first),
                show(&second),
                HostRequest::HideCanvasOverlay {
                    repository: repository.clone(),
                    overlay: first.clone(),
                },
                HostRequest::HideCanvasOverlay {
                    repository: repository.clone(),
                    overlay: second.clone(),
                },
                show(&first),
                HostRequest::DropCanvasOverlay {
                    repository: repository.clone(),
                    overlay: first.clone(),
                },
                show(&second),
                show(&second),
                HostRequest::ShowCanvasOverlay {
                    repository: next,
                    overlay: first,
                },
            ]
        );
    }

    #[gpui::test]
    fn a_progress_card_records_its_updates_and_its_one_removal(cx: &mut gpui::TestAppContext) {
        let fake = FakeWindowHost::new(WindowId::from(3));
        let host = fake.host();
        let spec = crate::ProgressCardSpec {
            title: "Downloading update…".into(),
            subtitle: "Example 1.2.3".into(),
            stop: None,
        };
        let update = crate::ProgressUpdate {
            phase: "Receiving".into(),
            percent: Some(40),
            detail: Some(crate::ProgressDetail::Transfer { done: 4, total: 10 }),
        };
        cx.update(|cx| {
            let card = host.progress(spec.clone(), cx).unwrap();
            card.set(update.clone(), cx);
            card.close(cx);
            drop(host.progress(spec.clone(), cx).unwrap());
        });
        assert_eq!(
            fake.requests(),
            [
                HostRequest::Progress {
                    card: 1,
                    spec: spec.clone(),
                },
                HostRequest::ProgressSet { card: 1, update },
                HostRequest::ProgressClosed { card: 1 },
                HostRequest::Progress { card: 2, spec },
                HostRequest::ProgressClosed { card: 2 },
            ]
        );
    }
}

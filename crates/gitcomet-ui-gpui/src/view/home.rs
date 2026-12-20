//! The Home page: what a window shows while it has no repository open.

use super::*;
use crate::kit::click::PointerClickExt as _;
use crate::kit::interaction::{self as controls, ControlInteractionExt as _};
use crate::kit::{Scrollbar, ScrollbarAxis};
use crate::view::panels::popover::picker_nav::{
    PickerNavKeys, PickerNavOutcome, handle_picker_nav,
};
use gitcomet_extension_api::{
    ListedRepository, RepositoryListing, RepositoryListingBody, RepositoryMenu, RepositorySource,
    SetupStep, WindowHost,
};
use gitcomet_state::session::{Workspace, WorkspaceId};
use gpui::{
    EventEmitter, ScrollHandle, ScrollStrategy, Stateful, UniformListScrollHandle, uniform_list,
};
use std::cell::{Cell, RefCell};
use std::path::{Path, PathBuf};
use std::rc::Rc;
use std::sync::Arc;

/// The page's width for each column Home shows.
const HOME_COLUMN_WIDTH_PX: f32 = 480.0;
/// The narrowest a column gets before the last one goes under the others.
const HOME_COLUMN_MIN_WIDTH_PX: f32 = 340.0;
/// How tall a control in a column's title line is.
const HOME_HEADER_CONTROL_HEIGHT_PX: f32 = 20.0;
/// How wide the button for a listed repository's menu is.
const LISTED_MENU_BUTTON_SIZE_PX: f32 = 24.0;
/// Rows a list shows before it scrolls; also the Page Up/Down step.
pub(super) const HOME_LIST_MAX_ROWS: usize = 8;

/// The filtered Home rows, in keyboard order: workspaces, repositories, then
/// what an extension lists.
#[derive(Default)]
pub(super) struct HomeRows {
    pub(super) workspaces: Vec<Workspace>,
    pub(super) repositories: Vec<PathBuf>,
    pub(super) listed: Vec<ListedRow>,
    inputs: Option<HomeRowsInputs>,
}

/// A row of the column an extension lists: a repository, or a step that gets
/// the listing started.
#[derive(Clone)]
pub(super) enum ListedRow {
    Step(SetupStep),
    Repository(ListedRepository),
}

impl ListedRow {
    /// What tells this row from the others of its kind in a later listing.
    fn key(&self) -> (bool, &SharedString) {
        match self {
            Self::Step(step) => (true, step.action.label()),
            Self::Repository(repository) => (false, &repository.id),
        }
    }
}

/// The extension that lists repositories, and the listing it last gave.
struct ListedRepositories {
    host: WindowHost,
    source: RepositorySource,
    /// The listing, with the signal's revision when it was asked for.
    asked: Option<(u64, RepositoryListing)>,
}

impl ListedRepositories {
    fn revision(&self) -> Option<u64> {
        self.asked.as_ref().map(|(revision, _)| *revision)
    }

    fn listing(&self) -> Option<&RepositoryListing> {
        self.asked.as_ref().map(|(_, listing)| listing)
    }
}

/// Repaints (including the search caret) reuse filtered rows. Only these
/// inputs can change their contents or ordering.
struct HomeRowsInputs {
    workspace_revision: Option<u64>,
    label_revision: u64,
    own: Option<WorkspaceId>,
    query: String,
    pinned: Vec<PathBuf>,
    recent: Vec<PathBuf>,
    listed_revision: Option<u64>,
}

impl HomeRows {
    fn len(&self) -> usize {
        self.columns().iter().sum()
    }

    /// How many rows each column holds, in keyboard order.
    fn columns(&self) -> [usize; 3] {
        [
            self.workspaces.len(),
            self.repositories.len(),
            self.listed.len(),
        ]
    }

    fn remap_selection(&self, index: usize, next: &Self) -> Option<usize> {
        if let Some(workspace) = self.workspaces.get(index) {
            return next
                .workspaces
                .iter()
                .position(|row| row.id == workspace.id);
        }
        let index = index - self.workspaces.len();
        if let Some(path) = self.repositories.get(index) {
            return next
                .repositories
                .iter()
                .position(|row| row == path)
                .map(|ix| next.workspaces.len() + ix);
        }
        let listed = self.listed.get(index - self.repositories.len())?;
        next.listed
            .iter()
            .position(|row| row.key() == listed.key())
            .map(|ix| next.workspaces.len() + next.repositories.len() + ix)
    }
}

/// The row Left or Right moves to from `selected`: the same place in the
/// nearest column that way which has rows, or `selected` where none has.
fn sideways(selected: usize, columns: [usize; 3], right: bool) -> usize {
    let starts = [0, columns[0], columns[0] + columns[1]];
    let Some(column) = (0..columns.len())
        .rev()
        .find(|ix| columns[*ix] > 0 && selected >= starts[*ix])
    else {
        return selected;
    };
    let has_rows = |ix: &usize| columns[*ix] > 0;
    let target = if right {
        (column + 1..columns.len()).find(has_rows)
    } else {
        (0..column).rev().find(has_rows)
    };
    target.map_or(selected, |target| {
        starts[target] + (selected - starts[column]).min(columns[target] - 1)
    })
}

struct HomeColumn {
    title: SharedString,
    /// A control at the end of the title's line.
    header: Option<AnyElement>,
    /// A line over the rows.
    note: Option<SharedString>,
    frame_id: &'static str,
    list_id: &'static str,
    scrollbar_id: &'static str,
    /// What the column says while it has no rows.
    empty_text: Option<&'static str>,
}

type HomeRowsRenderer = fn(
    &mut HomeView,
    std::ops::Range<usize>,
    &mut Window,
    &mut gpui::Context<HomeView>,
) -> Vec<AnyElement>;

/// Scrolls `page` just far enough to show all of `row`, and says whether it
/// had to.
fn scroll_into_view(page: &ScrollHandle, row: Bounds<Pixels>) -> bool {
    let view = page.bounds();
    let mut offset = page.offset();
    if row.bottom() > view.bottom() {
        offset.y -= row.bottom() - view.bottom();
    } else if row.top() < view.top() {
        offset.y += view.top() - row.top();
    } else {
        return false;
    }
    page.set_offset(offset);
    true
}

/// What activating a listed repository does, in a word: its own activation's
/// label, else whether the host opens or clones it.
pub(super) fn listed_verb(repository: &ListedRepository) -> SharedString {
    match (&repository.activation, &repository.local) {
        (Some(activation), _) => activation.label().clone(),
        (None, Some(_)) => "Open".into(),
        (None, None) => "Clone".into(),
    }
}

fn listed_row_id(repository: &ListedRepository) -> SharedString {
    format!("home_listed_{}", repository.id).into()
}

fn matches_query(query: &str, haystacks: &[&str]) -> bool {
    query.is_empty()
        || haystacks
            .iter()
            .any(|haystack| haystack.to_lowercase().contains(query))
}

fn matches_repository(query: &str, path: &Path, names: &repository_names::RepositoryNames) -> bool {
    query.is_empty()
        || matches_query(
            query,
            &[
                names.custom_name(path).unwrap_or_default(),
                &path.to_string_lossy(),
                &path_display::home_relative_display(path),
            ],
        )
}

/// Open workspaces first, then most recently used; the window's own one is left
/// out because it is already here.
pub(super) fn home_workspaces(cx: &App, own: Option<WorkspaceId>) -> Vec<Workspace> {
    let mut workspaces = crate::workspaces::workspaces(cx);
    workspaces.retain(|workspace| Some(workspace.id) != own);
    crate::workspaces::sort_workspaces(&mut workspaces);
    workspaces
}

/// Pinned repositories first, then recents, each listed once.
pub(super) fn home_repositories(pinned: &[PathBuf], recent: &[PathBuf]) -> Vec<PathBuf> {
    let mut repositories = pinned.to_vec();
    for path in recent {
        if !repositories.contains(path) {
            repositories.push(path.clone());
        }
    }
    repositories
}

/// Work Home requests from its window.
pub(super) enum HomeEvent {
    OpenWorkspace(WorkspaceId),
    OpenRepository(PathBuf),
    ForgetRepository(PathBuf),
}

/// Home's search box and lists: the window's other workspaces, pinned and
/// recent repositories, then the repositories an extension lists, with one
/// keyboard selection across them all.
pub(super) struct HomeView {
    window_handle: gpui::AnyWindowHandle,
    root_view: WeakEntity<GitCometView>,
    tooltip_host: WeakEntity<TooltipHost>,
    /// The window's own workspace, which the list leaves out.
    workspace_id: Option<WorkspaceId>,
    /// Whether the window shows Home's lists; keys reaching a hidden search
    /// box do nothing.
    active: bool,
    pub(super) search_input: Entity<components::TextInput>,
    _search_input_subscription: gpui::Subscription,
    pub(super) search_query: String,
    pub(super) rows: HomeRows,
    /// Index into `rows` in keyboard order (workspaces, repositories, listed).
    pub(super) selected: Option<usize>,
    workspaces_scroll: UniformListScrollHandle,
    repositories_scroll: UniformListScrollHandle,
    listed_scroll: UniformListScrollHandle,
    /// The page's own scroll, which holds every list.
    page_scroll: ScrollHandle,
    /// Where the selected row was last painted.
    selected_bounds: Rc<Cell<Option<Bounds<Pixels>>>>,
    /// The keyboard moved the selection, so the page shows it once painted.
    reveal_selection: Rc<Cell<bool>>,
    listed: Option<ListedRepositories>,
    pub(super) pinned_repos: Vec<PathBuf>,
    pub(super) recent_repos: Vec<PathBuf>,
}

impl EventEmitter<HomeEvent> for HomeView {}

impl HomeView {
    pub(super) fn new(
        window_handle: gpui::AnyWindowHandle,
        root_view: WeakEntity<GitCometView>,
        tooltip_host: WeakEntity<TooltipHost>,
        host: Option<WindowHost>,
        pinned_repos: Vec<PathBuf>,
        recent_repos: Vec<PathBuf>,
        cx: &mut gpui::Context<Self>,
    ) -> Self {
        let listed = host
            .zip(
                crate::view::extension_host::registry(cx)
                    .and_then(|registry| registry.repository_source().cloned()),
            )
            .map(|(host, source)| ListedRepositories {
                host,
                source,
                asked: None,
            });
        gitcomet_ui_kit::globals::subscribe::<repository_names::RepositoryNames, _>(
            cx,
            |this, cx| {
                if this.active {
                    this.sync_rows(cx);
                    cx.notify();
                }
            },
        )
        .detach();
        gitcomet_ui_kit::globals::subscribe::<super::workspace_sync_badge::WorkspaceSyncBadges, _>(
            cx,
            |this, cx| {
                if this.active {
                    cx.notify();
                }
            },
        )
        .detach();
        let search_input = cx.new(|cx| {
            components::TextInput::new(
                components::TextInputOptions {
                    placeholder: "Search workspaces and repositories".into(),
                    // Tab walks the results.
                    tab: components::TextInputTab::Report,
                    ..Default::default()
                },
                cx,
            )
        });
        let search_input_subscription = cx.observe(&search_input, |this, input, cx| {
            this.handle_search_input(&input, cx);
        });
        Self {
            window_handle,
            root_view,
            tooltip_host,
            workspace_id: None,
            active: false,
            search_input,
            _search_input_subscription: search_input_subscription,
            search_query: String::new(),
            rows: HomeRows::default(),
            selected: None,
            workspaces_scroll: UniformListScrollHandle::new(),
            repositories_scroll: UniformListScrollHandle::new(),
            listed_scroll: UniformListScrollHandle::new(),
            page_scroll: ScrollHandle::new(),
            selected_bounds: Rc::default(),
            reveal_selection: Rc::default(),
            listed,
            pinned_repos,
            recent_repos,
        }
    }

    pub(super) fn page_scroll(&self) -> &ScrollHandle {
        &self.page_scroll
    }

    /// How wide the page may grow: a fixed width for each column.
    pub(super) fn max_width_px(&self) -> f32 {
        let columns = if self.listed.is_some() { 3.0 } else { 2.0 };
        columns * HOME_COLUMN_WIDTH_PX
    }

    pub(super) fn set_workspace_id(&mut self, id: Option<WorkspaceId>) {
        self.workspace_id = id;
    }

    pub(super) fn set_active(&mut self, active: bool, cx: &mut App) {
        if active && !self.active {
            self.load_names(cx);
            self.tell_the_source_its_list_is_shown(cx);
        }
        self.active = active;
    }

    fn load_names(&self, cx: &mut App) {
        repository_names::refresh_names(self.pinned_repos.iter().chain(&self.recent_repos), cx);
    }

    /// Runs once the caller's update ends, since the extension may ask the
    /// window for something.
    fn tell_the_source_its_list_is_shown(&self, cx: &mut App) {
        if let Some(listed) = &self.listed
            && let Some(shown) = listed.source.shown.clone()
        {
            let host = listed.host.clone();
            cx.defer(move |cx| shown(&host, cx));
        }
    }

    /// Reload pinned and recent repositories from the session file. Called on
    /// entering Home and on window activation, never from render.
    pub(super) fn refresh_repositories(&mut self, cx: &mut gpui::Context<Self>) {
        let session = session::load();
        self.pinned_repos = session.pinned_repos;
        self.recent_repos = session.recent_repos;
        self.load_names(cx);
        // Entering Home tells the source as Home becomes active.
        if self.active {
            self.tell_the_source_its_list_is_shown(cx);
        }
    }

    /// Entering Home after closing `closed`: the store records them as recent
    /// in the background, so promote them here rather than race that write.
    pub(super) fn enter(&mut self, closed: &[PathBuf], cx: &mut gpui::Context<Self>) {
        self.refresh_repositories(cx);
        for path in closed.iter().rev() {
            session::promote_recent_repo(&mut self.recent_repos, path);
        }
        self.selected = None;
    }

    /// A column's title line. `header_height` is how tall a header control
    /// is where any column may have one, so every title sits on one line.
    fn section(
        title: SharedString,
        header: Option<AnyElement>,
        header_height: Option<Pixels>,
        theme: AppTheme,
    ) -> gpui::Div {
        div()
            .pt(px(8.0))
            .pb(px(4.0))
            .px(px(4.0))
            .flex()
            .items_center()
            .justify_between()
            .gap(px(8.0))
            .when_some(header_height, |section, height| {
                section.h(height + px(12.0))
            })
            .child(
                div()
                    .min_w(px(0.0))
                    .truncate()
                    .text_size(theme.ui_text(12.0))
                    .font_weight(FontWeight::SEMIBOLD)
                    .text_color(theme.colors.foreground.secondary)
                    .child(title),
            )
            .children(header)
    }

    fn list_frame(id: &'static str, theme: AppTheme) -> Stateful<gpui::Div> {
        div()
            .id(id)
            .debug_selector(move || id.to_string())
            .relative()
            .w_full()
            .min_w(px(0.0))
            .p(px(4.0))
            .rounded(px(theme.radii.panel))
            .border_1()
            .border_color(theme.colors.stroke.subtle)
            .bg(theme.colors.surface.panel)
    }

    fn empty(text: impl Into<SharedString>, theme: AppTheme) -> gpui::Div {
        div()
            .px(px(8.0))
            .py(px(8.0))
            .text_size(theme.ui_text(13.0))
            .text_color(theme.colors.foreground.secondary)
            .child(text.into())
    }

    /// Every row has this height: `uniform_list` measures only the first one.
    /// Two text lines plus padding, in rems so it follows the font size.
    fn row_height(theme: AppTheme) -> gpui::Rems {
        theme.ui_text(18.0 + 16.0 + 12.0)
    }

    fn compute_rows(&self, names: &repository_names::RepositoryNames, cx: &App) -> HomeRows {
        let query = self.search_query.trim().to_lowercase();
        let workspaces = home_workspaces(cx, self.workspace_id)
            .into_iter()
            .filter(|workspace| {
                matches_query(&query, &[&workspace.display_name()])
                    || workspace
                        .repositories
                        .iter()
                        .any(|path| matches_repository(&query, path, names))
            })
            .collect();
        let repositories = home_repositories(&self.pinned_repos, &self.recent_repos)
            .into_iter()
            .filter(|path| matches_repository(&query, path, names))
            .collect();
        let listing = self.listed.as_ref().and_then(ListedRepositories::listing);
        let listed = match listing.map(|listing| &listing.body) {
            Some(RepositoryListingBody::Setup { steps, .. }) => steps
                .iter()
                .filter(|step| {
                    matches_query(
                        &query,
                        &[
                            step.action.label(),
                            step.detail.as_deref().unwrap_or_default(),
                        ],
                    )
                })
                .cloned()
                .map(ListedRow::Step)
                .collect(),
            Some(RepositoryListingBody::Repositories { rows, .. }) => rows
                .iter()
                .filter(|row| {
                    matches_query(
                        &query,
                        &[&row.name, row.detail.as_deref().unwrap_or_default()],
                    )
                })
                .cloned()
                .map(ListedRow::Repository)
                .collect(),
            _ => Vec::new(),
        };
        HomeRows {
            workspaces,
            repositories,
            listed,
            inputs: Some(HomeRowsInputs {
                workspace_revision: crate::workspaces::revision(cx),
                label_revision: names.label_revision,
                own: self.workspace_id,
                query: self.search_query.clone(),
                pinned: self.pinned_repos.clone(),
                recent: self.recent_repos.clone(),
                listed_revision: self.listed.as_ref().and_then(ListedRepositories::revision),
            }),
        }
    }

    /// Asks the extension for its listing again once its signal has moved.
    /// Only drawing calls it, so no key handler or observer runs the
    /// extension.
    fn sync_listing(&mut self, cx: &App) {
        let Some(listed) = &mut self.listed else {
            return;
        };
        let revision = listed.source.signal.revision();
        if listed.revision() != Some(revision) {
            crate::view::perf::extension_dispatch();
            let listing = (listed.source.listing)(&listed.host, cx);
            listed.asked = Some((revision, listing));
        }
    }

    /// Refresh the filtered rows and keep a row selected while any exist.
    pub(super) fn sync_rows(&mut self, cx: &App) {
        let names = repository_names::RepositoryNames::snapshot(cx);
        let listed_revision = self.listed.as_ref().and_then(ListedRepositories::revision);
        let current = self.rows.inputs.as_ref().is_some_and(|inputs| {
            inputs.workspace_revision == crate::workspaces::revision(cx)
                && inputs.label_revision == names.label_revision
                && inputs.own == self.workspace_id
                && inputs.query == self.search_query
                && inputs.pinned == self.pinned_repos
                && inputs.recent == self.recent_repos
                && inputs.listed_revision == listed_revision
        });
        let previous = self.selected;
        if !current {
            let next = self.compute_rows(&names, cx);
            // The index counts rows across all three columns, so a change
            // to any of them can move the selected row. Where the row is
            // gone, one a new name or listing took out selects the first
            // row, and one the user removed leaves its neighbour selected.
            if let Some(ix) = previous {
                let relisted = self.rows.inputs.as_ref().is_some_and(|inputs| {
                    inputs.label_revision != names.label_revision
                        || inputs.listed_revision != listed_revision
                });
                let without_its_row = previous.filter(|_| !relisted);
                self.selected = self.rows.remap_selection(ix, &next).or(without_its_row);
            }
            self.rows = next;
        }
        // A selection that followed its row, or stayed put, moves nothing on
        // screen. One that had to land on another row is scrolled to.
        let placed = self.selected;
        let count = self.rows.len();
        self.selected = (count > 0).then(|| self.selected.unwrap_or(0).min(count - 1));
        if previous.is_some() && self.selected != placed {
            self.scroll_selection_into_view();
        }
    }

    fn scroll_selection_into_view(&self) {
        let Some(ix) = self.selected else {
            return;
        };
        self.reveal_selection.set(true);
        let [workspaces, repositories, _] = self.rows.columns();
        if ix < workspaces {
            self.workspaces_scroll
                .scroll_to_item(ix, ScrollStrategy::Nearest);
        } else if ix < workspaces + repositories {
            self.repositories_scroll
                .scroll_to_item(ix - workspaces, ScrollStrategy::Nearest);
        } else {
            self.listed_scroll
                .scroll_to_item(ix - workspaces - repositories, ScrollStrategy::Nearest);
        }
    }

    fn activate_row(&mut self, ix: usize, cx: &mut gpui::Context<Self>) {
        let [workspaces, repositories, _] = self.rows.columns();
        if let Some(workspace) = self.rows.workspaces.get(ix) {
            cx.emit(HomeEvent::OpenWorkspace(workspace.id));
        } else if let Some(path) = self.rows.repositories.get(ix - workspaces).cloned() {
            cx.emit(HomeEvent::OpenRepository(path));
        } else if let Some(row) = self
            .rows
            .listed
            .get(ix - workspaces - repositories)
            .cloned()
        {
            self.activate_listed(&row, cx);
        }
    }

    /// Runs a step or a repository's own activation. A repository without
    /// one is opened where it is cloned, and offered for cloning otherwise.
    fn activate_listed(&self, row: &ListedRow, cx: &mut gpui::Context<Self>) {
        let repository = match row {
            ListedRow::Step(step) => return step.action.invoke(cx),
            ListedRow::Repository(repository) => repository,
        };
        if let Some(activation) = &repository.activation {
            return activation.invoke(cx);
        }
        match (&repository.local, &self.listed) {
            (Some(path), _) => cx.emit(HomeEvent::OpenRepository(path.clone())),
            (None, Some(listed)) => {
                let _ = listed.host.open_clone_dialog(&repository.address, cx);
            }
            (None, None) => {}
        }
    }

    /// Opens `menu` at `anchor` once the caller's update ends.
    fn open_menu(
        &self,
        menu: &RepositoryMenu,
        invoker: SharedString,
        anchor: Point<Pixels>,
        window: &Window,
        cx: &mut App,
    ) {
        let items = menu(cx);
        if items.is_empty() {
            return;
        }
        crate::view::gitcomet_view_requests::open_hosted_menu_deferred(
            self.root_view.clone(),
            items,
            invoker,
            anchor,
            window,
            cx,
        );
    }

    /// Shift+F10 opens the selected listed repository's menu at its row.
    fn open_selected_menu(&self, window: &Window, cx: &mut App) -> bool {
        let [workspaces, repositories, _] = self.rows.columns();
        let Some(ListedRow::Repository(repository)) = self
            .selected
            .and_then(|ix| ix.checked_sub(workspaces + repositories))
            .and_then(|ix| self.rows.listed.get(ix))
        else {
            return false;
        };
        let (Some(menu), Some(bounds)) = (&repository.menu, self.selected_bounds.get()) else {
            return false;
        };
        self.open_menu(
            menu,
            listed_row_id(repository),
            bounds.bottom_left(),
            window,
            cx,
        );
        true
    }

    /// The search box's keys: typing filters and selects the first match,
    /// Up/Down walk the lists as one run, Left/Right (with the caret at that
    /// edge) jump to the same position in the next list that way, Enter opens.
    fn handle_search_input(
        &mut self,
        input: &Entity<components::TextInput>,
        cx: &mut gpui::Context<Self>,
    ) {
        let (keys, left, right, text) = input.update(cx, |input, _| {
            (
                PickerNavKeys::take(input),
                input.take_arrow_left_at_start_pressed(),
                input.take_arrow_right_at_end_pressed(),
                input.text().to_string(),
            )
        });
        if self.search_query != text {
            if self.search_query.is_empty() && !text.is_empty() {
                let workspaces = home_workspaces(cx, self.workspace_id);
                repository_names::refresh_names(
                    workspaces
                        .iter()
                        .flat_map(|workspace| &workspace.repositories),
                    cx,
                );
            }
            self.search_query = text;
            self.selected = None;
            self.sync_rows(cx);
            self.workspaces_scroll
                .scroll_to_item_strict(0, ScrollStrategy::Top);
            self.repositories_scroll
                .scroll_to_item_strict(0, ScrollStrategy::Top);
            self.listed_scroll
                .scroll_to_item_strict(0, ScrollStrategy::Top);
            self.page_scroll.set_offset(Point::default());
            cx.notify();
            return;
        }
        if !self.active {
            return;
        }
        self.sync_rows(cx);

        if left || right {
            if let Some(ix) = self.selected {
                self.selected = Some(sideways(ix, self.rows.columns(), right));
                self.scroll_selection_into_view();
                cx.notify();
            }
            return;
        }

        match handle_picker_nav(
            &keys,
            &mut self.selected,
            self.rows.len(),
            HOME_LIST_MAX_ROWS,
        ) {
            PickerNavOutcome::Navigated => {
                self.scroll_selection_into_view();
                cx.notify();
            }
            PickerNavOutcome::Enter => {
                if let Some(ix) = self.selected {
                    self.activate_row(ix, cx);
                }
            }
            PickerNavOutcome::Escape => {
                if !self.search_query.is_empty() {
                    input.update(cx, |input, cx| input.set_text("", cx));
                }
            }
            PickerNavOutcome::Idle => {}
        }
    }

    /// Focus the search box (entering Home) or release it (leaving Home) once
    /// the snapshot has been applied; this path has no `Window`.
    pub(super) fn defer_search_focus(&self, focus: bool, cx: &mut gpui::Context<Self>) {
        let handle = self.search_input.read(cx).focus_handle();
        let window_handle = self.window_handle;
        cx.defer(move |cx| {
            let _ = window_handle.update(cx, |_root, window, cx| {
                if focus {
                    window.focus(&handle, cx);
                } else if handle.is_focused(window) {
                    window.blur(cx);
                }
            });
        });
    }

    pub(super) fn search_focus_handle(&self, cx: &App) -> gpui::FocusHandle {
        self.search_input.read(cx).focus_handle()
    }

    fn remove_workspace(&mut self, id: WorkspaceId, cx: &mut gpui::Context<Self>) {
        let view = cx.entity().downgrade();
        cx.defer(move |cx| {
            crate::app::delete_workspace(cx, id);
            let _ = view.update(cx, |this, cx| {
                this.sync_rows(cx);
                cx.notify();
            });
        });
    }

    /// Drop a repository from Home: forget it and, if pinned, unpin it too,
    /// since a pin would otherwise keep it listed.
    fn remove_repository(&mut self, path: &Path, cx: &mut gpui::Context<Self>) {
        if self.pinned_repos.iter().any(|pinned| pinned == path) {
            let _ = crate::session_writes::remove_pinned_repo(path);
            self.pinned_repos.retain(|pinned| pinned != path);
        }
        cx.emit(HomeEvent::ForgetRepository(path.to_owned()));
        self.recent_repos.retain(|recent| recent != path);
        self.sync_rows(cx);
        cx.notify();
    }

    /// The Enter pill (selected row only) and the remove cross, which shows on
    /// hover and stays visible on the selected row for keyboard users.
    fn row_trailing(
        &self,
        row_group: SharedString,
        index: usize,
        selected: bool,
        theme: AppTheme,
        ui_scale: crate::ui_scale::UiScale,
        remove: Option<(
            &'static str,
            SharedString,
            Arc<components::OnRemoveFn<Self>>,
        )>,
        cx: &gpui::Context<Self>,
    ) -> Vec<AnyElement> {
        let mut trailing = Vec::new();
        if selected {
            trailing.push(
                components::selected_hint_pill(theme, ui_scale, "Enter".into())
                    .debug_selector(|| "home_enter_hint".to_string())
                    .into_any_element(),
            );
        }
        if let Some((id_prefix, tooltip, on_remove)) = remove {
            trailing.push(
                components::remove_row_button(
                    id_prefix,
                    theme,
                    ui_scale,
                    index,
                    row_group,
                    selected,
                    Some(tooltip),
                    Some(self.tooltip_host.clone()),
                    on_remove,
                    cx,
                )
                .into_any_element(),
            );
        }
        trailing
    }

    fn row(
        id: SharedString,
        leading: AnyElement,
        text: (impl IntoElement, impl IntoElement),
        selected: bool,
        trailing: Vec<AnyElement>,
        theme: AppTheme,
    ) -> Stateful<gpui::Div> {
        let (title, detail) = text;
        let debug_id = id.clone();
        let group = id.clone();
        div()
            .group(group)
            .id(id)
            .debug_selector(move || debug_id.to_string())
            .relative()
            .w_full()
            .min_w(px(0.0))
            .h(Self::row_height(theme))
            .px(px(8.0))
            .flex()
            .items_center()
            .gap(px(10.0))
            .rounded(px(theme.radii.row))
            .control_interaction(
                components::InteractionStyle::new(theme).selection_outline(false),
                components::InteractionState::default().selected(selected, theme.active_overlay()),
            )
            .child(leading)
            .child(
                div()
                    .flex_1()
                    .min_w(px(0.0))
                    .flex()
                    .flex_col()
                    .child(
                        div()
                            .text_size(theme.ui_text(13.0))
                            .line_height(theme.ui_text(18.0))
                            .text_color(theme.colors.foreground.primary)
                            .truncate()
                            .child(title),
                    )
                    .child(
                        div()
                            .text_size(theme.ui_text(12.0))
                            .line_height(theme.ui_text(16.0))
                            .text_color(theme.colors.foreground.secondary)
                            .child(detail),
                    ),
            )
            .children(trailing)
    }

    fn render_workspace_rows(
        this: &mut Self,
        range: std::ops::Range<usize>,
        _window: &mut Window,
        cx: &mut gpui::Context<Self>,
    ) -> Vec<AnyElement> {
        let theme = AppTheme::current(cx);
        let ui_scale = crate::ui_scale::UiScale::from_percent(crate::ui_scale::current(cx).percent);
        range
            .filter_map(|ix| this.rows.workspaces.get(ix).cloned().map(|w| (ix, w)))
            .map(|(ix, workspace)| {
                let id = workspace.id;
                let row_id: SharedString = format!("home_workspace_{id}").into();
                let selected = this.selected == Some(ix);
                // A workspace open in another window would reappear at once.
                let remove = (!crate::workspaces::is_open_in_a_window(cx, id)).then(|| {
                    let on_remove: Arc<components::OnRemoveFn<Self>> =
                        Arc::new(move |this: &mut Self, _ix, _window, cx| {
                            this.remove_workspace(id, cx);
                        });
                    (
                        "home_workspace_remove",
                        SharedString::from("Delete workspace"),
                        on_remove,
                    )
                });
                let trailing =
                    this.row_trailing(row_id.clone(), ix, selected, theme, ui_scale, remove, cx);
                let sync = super::workspace_sync_badge::label(cx, id).map(|label| {
                    div()
                        .flex_none()
                        .text_xs()
                        .text_color(theme.colors.foreground.secondary)
                        .debug_selector(|| "home_workspace_sync_badge".to_string())
                        .child(label)
                });
                let row = components::picker_row(
                    theme,
                    ui_scale,
                    &crate::view::workspace_picker::workspace_picker_item(&workspace),
                    components::PickerRowSpec {
                        id: row_id.clone().into(),
                        selector_prefix: "home",
                        key: components::PickerRowKey::Text(id.to_string().into()),
                        row_selector: Some(row_id.clone()),
                        selected,
                        marked: false,
                        match_range: None,
                        leading_icon: None,
                    },
                    Some(this.tooltip_host.clone()),
                    cx,
                )
                .group(row_id)
                .children(sync)
                .children(trailing)
                .on_activate(
                    false,
                    controls::ControlActivation::PreserveFocus,
                    cx.listener(move |this, _e: &ClickEvent, _window, cx| {
                        this.selected = Some(ix);
                        cx.emit(HomeEvent::OpenWorkspace(id));
                    }),
                )
                .into_any_element();
                this.placed(selected, row)
            })
            .collect()
    }

    fn render_repository_rows(
        this: &mut Self,
        range: std::ops::Range<usize>,
        _window: &mut Window,
        cx: &mut gpui::Context<Self>,
    ) -> Vec<AnyElement> {
        let theme = AppTheme::current(cx);
        let scale = crate::ui_scale::UiScale::from_percent(crate::ui_scale::current(cx).percent);
        let offset = this.rows.workspaces.len();
        let names = repository_names::RepositoryNames::snapshot(cx);
        range
            .filter_map(|ix| this.rows.repositories.get(ix).cloned().map(|p| (ix, p)))
            .map(|(ix, path)| {
                let selected = this.selected == Some(offset + ix);
                let (name, parent) = if let Some(name) = names.alias(&path) {
                    (
                        name.to_string(),
                        path_display::home_relative_display(&path).to_string(),
                    )
                } else {
                    (
                        path_display::repo_path_name(&path).to_string(),
                        path.parent()
                            .map(|parent| path_display::home_relative_display(parent).to_string())
                            .unwrap_or_default(),
                    )
                };
                let pinned = this.pinned_repos.contains(&path);
                let submodule = names.is_submodule(&path);
                let detail = div()
                    .id("home_repository_path")
                    .flex()
                    .min_w_0()
                    .overflow_hidden()
                    .when(pinned, |row| {
                        row.child(div().flex_none().child("Pinned · "))
                    })
                    .child(
                        div()
                            .min_w_0()
                            .truncate()
                            .when(submodule, |path| path.text_ellipsis_start())
                            .child(parent),
                    )
                    .when(submodule, |row| {
                        row.gitcomet_tooltip(theme, path_display::home_relative_display(&path))
                    });
                let badge = components::RepositoryBadge::for_name(
                    names.custom_name(&path).unwrap_or(&name),
                    submodule,
                )
                .render(theme, scale, selected, None)
                .into_any_element();
                let row_id: SharedString =
                    format!("home_recent_{}", session::path_storage_key(&path)).into();
                let remove_path = path.clone();
                let on_remove: Arc<components::OnRemoveFn<Self>> =
                    Arc::new(move |this: &mut Self, _ix, _window, cx| {
                        this.remove_repository(&remove_path, cx);
                    });
                let tooltip = if pinned {
                    "Unpin and remove from recent repositories"
                } else {
                    "Remove from recent repositories"
                };
                let trailing = this.row_trailing(
                    row_id.clone(),
                    ix,
                    selected,
                    theme,
                    scale,
                    Some(("home_recent_remove", tooltip.into(), on_remove)),
                    cx,
                );
                let row = Self::row(row_id, badge, (name, detail), selected, trailing, theme)
                    .on_activate(
                        false,
                        controls::ControlActivation::PreserveFocus,
                        cx.listener(move |this, _e: &ClickEvent, _window, cx| {
                            this.selected = Some(offset + ix);
                            cx.emit(HomeEvent::OpenRepository(path.clone()));
                        }),
                    )
                    .into_any_element();
                this.placed(selected, row)
            })
            .collect()
    }

    /// A row as its list draws it. The selected one records where it is
    /// painted, and the page scrolls to it when the keyboard chose it.
    fn placed(&self, selected: bool, row: AnyElement) -> AnyElement {
        if !selected {
            return row;
        }
        let painted = self.selected_bounds.clone();
        let reveal = self.reveal_selection.clone();
        let page = self.page_scroll.clone();
        div()
            .w_full()
            .on_children_prepainted(move |children, window, _cx| {
                let row = children.first().copied();
                painted.set(row);
                if let Some(row) = row
                    && reveal.take()
                    && scroll_into_view(&page, row)
                {
                    window.request_animation_frame();
                }
            })
            .child(row)
            .into_any_element()
    }

    /// A column: header plus a list capped at `HOME_LIST_MAX_ROWS` rows that
    /// renders only what is in view.
    fn column(
        &self,
        labels: HomeColumn,
        count: usize,
        row_height: gpui::AbsoluteLength,
        scroll: UniformListScrollHandle,
        rows: HomeRowsRenderer,
        cx: &mut gpui::Context<Self>,
    ) -> gpui::Div {
        let theme = AppTheme::current(cx);
        let frame = Self::list_frame(labels.frame_id, theme)
            .children(labels.note.map(|note| Self::note(note, theme)));
        let body = if count == 0 {
            frame.children(labels.empty_text.map(|text| Self::empty(text, theme)))
        } else {
            let visible = count.min(HOME_LIST_MAX_ROWS) as f32;
            let height: gpui::AbsoluteLength = match row_height {
                gpui::AbsoluteLength::Pixels(row) => (row * visible).into(),
                gpui::AbsoluteLength::Rems(row) => (row * visible).into(),
            };
            let gutter = Scrollbar::visible_gutter(&scroll, ScrollbarAxis::Vertical);
            let list = uniform_list(labels.list_id, count, cx.processor(rows))
                .h(height)
                .pr(gutter)
                .track_scroll(&scroll);
            frame.child(
                div()
                    .relative()
                    .w_full()
                    .h(height)
                    .min_w(px(0.0))
                    .child(restrict_scroll_to_vertical_axis(list))
                    .child(Scrollbar::new(labels.scrollbar_id, scroll).render(theme)),
            )
        };
        div()
            .flex_1()
            .min_w(crate::ui_scale::UiScale::current(cx).px(HOME_COLUMN_MIN_WIDTH_PX))
            .flex()
            .flex_col()
            .child(Self::section(
                labels.title,
                labels.header,
                self.listed.as_ref().map(|_| {
                    crate::ui_scale::UiScale::current(cx).px(HOME_HEADER_CONTROL_HEIGHT_PX)
                }),
                theme,
            ))
            .child(body)
    }

    /// A line over a column's rows.
    fn note(text: SharedString, theme: AppTheme) -> gpui::Div {
        div()
            .debug_selector(|| "home_column_note".to_string())
            .px(px(8.0))
            .pt(px(6.0))
            .pb(px(4.0))
            .text_size(theme.ui_text(12.0))
            .line_height(theme.ui_text(16.0))
            .text_color(theme.colors.foreground.secondary)
            .child(text)
    }

    /// An icon where a row's badge goes, and as large.
    fn leading_icon(
        path: SharedString,
        theme: AppTheme,
        scale: crate::ui_scale::UiScale,
    ) -> AnyElement {
        let size = scale.px(components::REPOSITORY_BADGE_SIZE_PX);
        div()
            .flex_none()
            .size(size)
            .flex()
            .items_center()
            .justify_center()
            .child(gitcomet_ui_kit::icons::svg_icon(
                path,
                theme.colors.foreground.secondary,
                size,
            ))
            .into_any_element()
    }

    /// A listed repository's picture, else its icon, else its initials.
    fn listed_leading(
        repository: &ListedRepository,
        selected: bool,
        theme: AppTheme,
        scale: crate::ui_scale::UiScale,
    ) -> AnyElement {
        let icon = repository.icon.clone();
        let name = repository.name.clone();
        let without_picture = move || match icon.clone() {
            Some(path) => Self::leading_icon(path, theme, scale),
            None => components::RepositoryBadge::for_name(&name, false)
                .render(theme, scale, selected, None)
                .into_any_element(),
        };
        match repository.image.clone() {
            Some(image) => gpui::img(image)
                .flex_none()
                .size(scale.px(components::REPOSITORY_BADGE_SIZE_PX))
                .rounded(px(theme.radii.row))
                .with_loading(without_picture.clone())
                .with_fallback(without_picture)
                .into_any_element(),
            None => without_picture(),
        }
    }

    fn step_row(
        &self,
        ix: usize,
        step: &SetupStep,
        selected: bool,
        theme: AppTheme,
        scale: crate::ui_scale::UiScale,
        cx: &gpui::Context<Self>,
    ) -> Stateful<gpui::Div> {
        let row_id: SharedString = format!("home_listed_step_{ix}").into();
        let icon = step.icon.clone().unwrap_or_else(|| "icons/plus.svg".into());
        let detail = div()
            .min_w_0()
            .truncate()
            .child(step.detail.clone().unwrap_or_default());
        let trailing = self.row_trailing(row_id.clone(), ix, selected, theme, scale, None, cx);
        Self::row(
            row_id,
            Self::leading_icon(icon, theme, scale),
            (step.action.label().to_string(), detail),
            selected,
            trailing,
            theme,
        )
    }

    /// A listed repository: where it is cloned or else its note, what
    /// activating it does, and the button for its menu.
    fn listed_repository_row(
        &self,
        ix: usize,
        position: usize,
        repository: &ListedRepository,
        selected: bool,
        theme: AppTheme,
        scale: crate::ui_scale::UiScale,
        cx: &gpui::Context<Self>,
    ) -> Stateful<gpui::Div> {
        let row_id = listed_row_id(repository);
        let detail = match &repository.local {
            Some(path) => div()
                .min_w_0()
                .truncate()
                .text_ellipsis_start()
                .child(path_display::home_relative_display(path)),
            None => div()
                .min_w_0()
                .truncate()
                .child(repository.detail.clone().unwrap_or_default()),
        };
        let mut trailing = self.row_trailing(row_id.clone(), ix, selected, theme, scale, None, cx);
        trailing.push(
            div()
                .flex_none()
                .text_size(theme.ui_text(12.0))
                .text_color(theme.colors.foreground.secondary)
                .child(listed_verb(repository))
                .into_any_element(),
        );
        let button_size = scale.px(LISTED_MENU_BUTTON_SIZE_PX);
        trailing.push(match repository.menu.clone() {
            Some(menu) => {
                let button_id: SharedString = format!("{row_id}_menu").into();
                let selector = button_id.clone();
                let invoker = button_id.clone();
                let group = row_id.clone();
                components::inline_icon_button(
                    button_id,
                    theme,
                    button_size,
                    "icons/more_vertical.svg",
                    scale.px(14.0),
                    theme.colors.foreground.secondary,
                    true,
                )
                .debug_selector(move || selector.to_string())
                .flex_none()
                .when(!selected, |button| {
                    button
                        .invisible()
                        .group_hover_style(group, |style| style.visible())
                })
                .gitcomet_tooltip(theme, "More actions".into())
                .on_activate(
                    false,
                    controls::ControlActivation::Nested,
                    cx.listener(move |this, e: &ClickEvent, window, cx| {
                        this.open_menu(&menu, invoker.clone(), e.position(), window, cx);
                    }),
                )
                .into_any_element()
            }
            // The same room, so every row's action sits in one column.
            None => div().flex_none().size(button_size).into_any_element(),
        });
        // Cut at its start, so repositories of one owner stay told apart.
        let name = div()
            .id(SharedString::from(format!("{row_id}_name")))
            .min_w_0()
            .truncate()
            .text_ellipsis_start()
            .child(repository.name.clone())
            .gitcomet_tooltip(theme, repository.name.clone());
        let row = Self::row(
            row_id.clone(),
            Self::listed_leading(repository, selected, theme, scale),
            (name, detail),
            selected,
            trailing,
            theme,
        );
        let Some(menu) = repository.menu.clone() else {
            return row;
        };
        row.on_pointer_click(
            gpui::MouseButton::Right,
            cx.listener(move |this, e: &gpui::MouseDownEvent, window, cx| {
                cx.stop_propagation();
                this.selected = Some(position);
                this.open_menu(&menu, row_id.clone(), e.position, window, cx);
                cx.notify();
            }),
        )
    }

    fn render_listed_rows(
        this: &mut Self,
        range: std::ops::Range<usize>,
        _window: &mut Window,
        cx: &mut gpui::Context<Self>,
    ) -> Vec<AnyElement> {
        let theme = AppTheme::current(cx);
        let scale = crate::ui_scale::UiScale::from_percent(crate::ui_scale::current(cx).percent);
        let [workspaces, repositories, _] = this.rows.columns();
        let offset = workspaces + repositories;
        range
            .filter_map(|ix| this.rows.listed.get(ix).cloned().map(|row| (ix, row)))
            .map(|(ix, listed)| {
                let position = offset + ix;
                let selected = this.selected == Some(position);
                let row = match &listed {
                    ListedRow::Step(step) => this.step_row(ix, step, selected, theme, scale, cx),
                    ListedRow::Repository(repository) => this.listed_repository_row(
                        ix, position, repository, selected, theme, scale, cx,
                    ),
                }
                .on_activate(
                    false,
                    controls::ControlActivation::PreserveFocus,
                    cx.listener(move |this, _e: &ClickEvent, _window, cx| {
                        this.selected = Some(position);
                        this.activate_listed(&listed, cx);
                    }),
                );
                this.placed(selected, row.into_any_element())
            })
            .collect()
    }

    /// The listing's own menu, as a button that names what is chosen now.
    /// It is as small as the title beside it, which no kit button is.
    fn header_menu_button(
        label: SharedString,
        items: RepositoryMenu,
        theme: AppTheme,
        cx: &mut gpui::Context<Self>,
    ) -> AnyElement {
        const ID: &str = "home_listed_menu";
        let scale = crate::ui_scale::UiScale::current(cx);
        div()
            .id(ID)
            .debug_selector(|| ID.to_string())
            .h(scale.px(HOME_HEADER_CONTROL_HEIGHT_PX))
            .min_w(px(0.0))
            .px(px(6.0))
            .flex()
            .items_center()
            .gap(px(4.0))
            .rounded(px(theme.radii.row))
            .text_size(theme.ui_text(12.0))
            .text_color(theme.colors.foreground.secondary)
            .control_interaction(
                components::InteractionStyle::header(theme),
                components::InteractionState::default(),
            )
            .child(div().min_w(px(0.0)).truncate().child(label))
            .child(
                gitcomet_ui_kit::icons::svg_icon(
                    "icons/chevron_down.svg",
                    theme.colors.foreground.secondary,
                    scale.px(10.0),
                )
                .flex_none(),
            )
            .on_activate(
                false,
                controls::ControlActivation::Action,
                cx.listener(move |this, e: &ClickEvent, window, cx| {
                    this.open_menu(&items, ID.into(), e.position(), window, cx);
                }),
            )
            .into_any_element()
    }
}

impl Render for HomeView {
    fn render(&mut self, _window: &mut Window, cx: &mut gpui::Context<Self>) -> impl IntoElement {
        let theme = AppTheme::current(cx);
        let percent = crate::ui_scale::current(cx).percent;
        let scaled_px = crate::ui_scale::scaler(percent);
        self.sync_listing(cx);
        self.sync_rows(cx);
        self.selected_bounds.set(None);
        let filtering = !self.search_query.trim().is_empty();
        let workspaces_column = self.column(
            HomeColumn {
                title: "Workspaces".into(),
                header: None,
                note: None,
                frame_id: "home_workspaces_list",
                list_id: "home_workspaces_rows",
                scrollbar_id: "home_workspaces_scrollbar",
                empty_text: Some(if filtering {
                    "No matching workspaces."
                } else {
                    "No saved workspaces."
                }),
            },
            self.rows.workspaces.len(),
            // Workspace rows are the shared picker rows, repositories Home's own.
            components::picker_row_height(crate::ui_scale::UiScale::from_percent(percent), true)
                .into(),
            self.workspaces_scroll.clone(),
            Self::render_workspace_rows,
            cx,
        );
        let repositories_column = self.column(
            HomeColumn {
                title: "Recent repositories".into(),
                header: None,
                note: None,
                frame_id: "home_recent_list",
                list_id: "home_recent_rows",
                scrollbar_id: "home_recent_scrollbar",
                empty_text: Some(if filtering {
                    "No matching repositories."
                } else {
                    "No recent repositories."
                }),
            },
            self.rows.repositories.len(),
            Self::row_height(theme).into(),
            self.repositories_scroll.clone(),
            Self::render_repository_rows,
            cx,
        );
        let listing = self
            .listed
            .as_ref()
            .and_then(ListedRepositories::listing)
            .cloned();
        let listed_column = match listing {
            Some(listing) => {
                let header = listing
                    .header_menu
                    .map(|menu| Self::header_menu_button(menu.label, menu.items, theme, cx));
                let (note, empty_text) = match listing.body {
                    // A search that leaves no step says so in the message's place.
                    RepositoryListingBody::Setup { .. }
                        if filtering && self.rows.listed.is_empty() =>
                    {
                        (None, Some("No matching repositories."))
                    }
                    RepositoryListingBody::Setup { message, .. } => (Some(message), None),
                    RepositoryListingBody::Repositories { caption, .. } => (
                        caption,
                        Some(if filtering {
                            "No matching repositories."
                        } else {
                            "No repositories."
                        }),
                    ),
                    _ => (None, Some("Loading…")),
                };
                Some(self.column(
                    HomeColumn {
                        title: listing.title,
                        header,
                        note,
                        frame_id: "home_listed_list",
                        list_id: "home_listed_rows",
                        scrollbar_id: "home_listed_scrollbar",
                        empty_text,
                    },
                    self.rows.listed.len(),
                    Self::row_height(theme).into(),
                    self.listed_scroll.clone(),
                    Self::render_listed_rows,
                    cx,
                ))
            }
            None => None,
        };
        div()
            .w_full()
            .flex()
            .flex_col()
            .gap(scaled_px(12.0))
            .on_key_down(cx.listener(|this, e: &gpui::KeyDownEvent, window, cx| {
                let key = &e.keystroke;
                if key.key == "f10"
                    && key.modifiers.shift
                    && key.modifiers.number_of_modifiers() == 1
                    && this.open_selected_menu(window, cx)
                {
                    cx.stop_propagation();
                }
            }))
            .child(
                div()
                    .id("home_search")
                    .debug_selector(|| "home_search".to_string())
                    .w_full()
                    .child(self.search_input.clone()),
            )
            .child(
                div()
                    .id("home_columns")
                    .debug_selector(|| "home_columns".to_string())
                    .w_full()
                    .flex()
                    .flex_wrap()
                    .items_start()
                    .gap(scaled_px(16.0))
                    .child(workspaces_column)
                    .child(repositories_column)
                    .children(listed_column),
            )
    }
}

impl GitCometView {
    /// The window's Home view over what the session remembers.
    pub(super) fn new_home(
        window: &Window,
        tooltip_host: &Entity<TooltipHost>,
        extension_window: Option<&super::extension_host::ExtensionWindow>,
        pinned_repos: Vec<PathBuf>,
        recent_repos: Vec<PathBuf>,
        workspace_id: Option<WorkspaceId>,
        cx: &mut gpui::Context<Self>,
    ) -> Entity<HomeView> {
        let window_handle = window.window_handle();
        let root_view = cx.weak_entity();
        cx.new(|cx| {
            let mut home = HomeView::new(
                window_handle,
                root_view,
                tooltip_host.downgrade(),
                extension_window.map(super::extension_host::ExtensionWindow::host),
                pinned_repos,
                recent_repos,
                cx,
            );
            home.set_workspace_id(workspace_id);
            home
        })
    }

    fn home_title(&self) -> gpui::Stateful<gpui::Div> {
        let theme = self.theme;
        let scaled_px = crate::ui_scale::scaler(self.ui_scale_percent);
        div()
            .id("home_title")
            .debug_selector(|| "home_title".to_string())
            .flex()
            .items_center()
            .gap(scaled_px(10.0))
            .child(Self::interstitial_logo(theme, scaled_px(28.0)))
            .child(
                div()
                    .text_size(theme.ui_text(22.0))
                    .font_weight(FontWeight::SEMIBOLD)
                    .text_color(theme.colors.interstitial.text)
                    .child(crate::view::product_name()),
            )
    }

    pub(super) fn handle_home_event(
        &mut self,
        _: Entity<HomeView>,
        event: &HomeEvent,
        cx: &mut gpui::Context<Self>,
    ) {
        match event {
            HomeEvent::OpenWorkspace(id) => self.open_workspace_from_home(*id, cx),
            HomeEvent::OpenRepository(path) => self.open_repo_path(path.clone(), cx),
            HomeEvent::ForgetRepository(path) => {
                crate::session_writes::remove_recent_repo(&self.store, path)
            }
        }
    }

    /// Opens the Clone dialog with `address` in its URL field, unless the
    /// window lets no repository in just now.
    pub(super) fn open_clone_dialog(
        &mut self,
        address: String,
        window: &mut Window,
        cx: &mut gpui::Context<Self>,
    ) {
        if self.blocks_repository_management_actions() {
            return;
        }
        self.popover_host
            .update(cx, |host, cx| host.set_clone_address(address, cx));
        self.open_popover_centered(PopoverKind::CloneRepo, window, cx);
    }

    pub(super) fn open_workspace_from_home(
        &mut self,
        id: WorkspaceId,
        cx: &mut gpui::Context<Self>,
    ) {
        let window_id = self.window_handle.window_id();
        // Adoption updates this view, so leave the listener first.
        cx.defer(move |cx| crate::app::open_workspace_in_window(cx, window_id, id));
    }

    /// Records the window's workspace, which Home leaves out of its list.
    pub(super) fn set_workspace_id(
        &mut self,
        id: Option<WorkspaceId>,
        cx: &mut gpui::Context<Self>,
    ) {
        self.workspace_id = id;
        self.home.update(cx, |home, _| home.set_workspace_id(id));
    }

    pub(super) fn home_screen(&mut self, cx: &mut gpui::Context<Self>) -> AnyElement {
        if matches!(
            self.state.git_runtime.availability,
            gitcomet_core::process::GitExecutableAvailability::Checking
        ) {
            return self.startup_repository_loading_screen();
        }
        if self.git_runtime_unavailable() {
            return self.git_unavailable_splash(cx);
        }

        let theme = self.theme;
        let scaled_px = crate::ui_scale::scaler(self.ui_scale_percent);
        let colors = theme.colors.interstitial;
        let cta_scale = crate::ui_scale::UiScale::from_percent(self.ui_scale_percent);

        let open_button = components::interstitial_cta_button(
            "home_open_repo",
            "Open Repository",
            "icons/folder.svg",
            true,
            theme,
            cta_scale,
        )
        .gitcomet_tooltip(theme, "Open an existing repository".into())
        .on_activate(
            false,
            controls::ControlActivation::Action,
            cx.listener(|this, _e, window, cx| this.prompt_open_repo(window, cx)),
        );

        let clone_button = {
            let last_bounds: Rc<RefCell<Option<Bounds<Pixels>>>> = Rc::new(RefCell::new(None));
            let last_bounds_for_prepaint = Rc::clone(&last_bounds);
            let last_bounds_for_click = Rc::clone(&last_bounds);
            let button = components::interstitial_cta_button(
                "home_clone_repo",
                "Clone Repository",
                "icons/cloud.svg",
                false,
                theme,
                cta_scale,
            )
            .gitcomet_tooltip(theme, "Clone a repository from a URL".into())
            .on_activate(
                false,
                controls::ControlActivation::Action,
                cx.listener(move |this, e: &ClickEvent, window, cx| {
                    let bounds = (*last_bounds_for_click.borrow())
                        .unwrap_or_else(|| Bounds::new(e.position(), size(px(0.0), px(0.0))));
                    this.open_popover_for_bounds(PopoverKind::CloneRepo, bounds, window, cx);
                }),
            );
            div()
                .on_children_prepainted(move |children_bounds, _window, _cx| {
                    if let Some(bounds) = children_bounds.first() {
                        *last_bounds_for_prepaint.borrow_mut() = Some(*bounds);
                    }
                })
                .child(button)
        };

        let init_button = (!self.blocks_repository_management_actions()).then(|| {
            components::interstitial_cta_button(
                "home_init_repo",
                "Initialize Repository",
                "icons/git_branch.svg",
                false,
                theme,
                cta_scale,
            )
            .gitcomet_tooltip(theme, "Create a new repository in a folder".into())
            .on_activate(
                false,
                controls::ControlActivation::Action,
                cx.listener(|this, _e, window, cx| this.prompt_init_repo(window, cx)),
            )
        });

        let open_repo_fallback = self.open_repo_panel.then(|| {
            div()
                .w_full()
                .child(
                    div()
                        .pb(scaled_px(8.0))
                        .text_size(theme.ui_text(11.0))
                        .text_color(colors.muted)
                        .text_center()
                        .child(
                            "Native folder picker unavailable. Enter a repository path manually.",
                        ),
                )
                .child(self.open_repo_panel(cx))
        });

        let page_scroll = self.home.read(cx).page_scroll().clone();
        div()
            .id("repository_entry_screen")
            .debug_selector(|| "repository_entry_screen".to_string())
            .relative()
            .flex()
            .flex_1()
            .min_h(px(0.0))
            .overflow_hidden()
            .bg(self.splash_backdrop_base())
            .on_drop(
                cx.listener(|this, paths: &gpui::ExternalPaths, _window, cx| {
                    this.submit_external_drag_payload_from_home(paths.clone(), cx);
                }),
            )
            .child(self.interstitial_backdrop())
            .child(
                div()
                    .id("home_scroll")
                    .debug_selector(|| "home_scroll".to_string())
                    .relative()
                    .size_full()
                    .overflow_y_scroll()
                    .track_scroll(&page_scroll)
                    .flex()
                    .items_start()
                    .justify_center()
                    .px_4()
                    .pt(scaled_px(40.0))
                    .pb(scaled_px(24.0))
                    .child(
                        div()
                            .w_full()
                            .max_w(scaled_px(self.home.read(cx).max_width_px()))
                            .flex()
                            .flex_col()
                            .gap(scaled_px(12.0))
                            .child(self.home_title())
                            .when_some(
                                gitcomet_core::identity::current().branding().tagline,
                                |home, tagline| {
                                    home.child(
                                        div()
                                            .id("home_tagline")
                                            .debug_selector(|| "home_tagline".to_string())
                                            .mt(scaled_px(-8.0))
                                            .text_size(theme.ui_text(14.0))
                                            .text_color(colors.muted)
                                            .child(tagline),
                                    )
                                },
                            )
                            .child(
                                div()
                                    .flex()
                                    .flex_wrap()
                                    .gap(scaled_px(10.0))
                                    .child(
                                        div()
                                            .id("home_open_repo_action")
                                            .debug_selector(|| "home_open_repo_action".to_string())
                                            .child(open_button),
                                    )
                                    .child(
                                        div()
                                            .id("home_clone_repo_action")
                                            .debug_selector(|| "home_clone_repo_action".to_string())
                                            .child(clone_button),
                                    )
                                    .children(init_button.map(|button| {
                                        div()
                                            .id("home_init_repo_action")
                                            .debug_selector(|| "home_init_repo_action".to_string())
                                            .child(button)
                                    })),
                            )
                            .children(open_repo_fallback)
                            .child(self.home.clone()),
                    ),
            )
            // Drawn in the page's own side padding, so nothing moves for it.
            .child(Scrollbar::new("home_page_scrollbar", page_scroll).render(theme))
            .into_any_element()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn left_and_right_move_to_the_nearest_column_that_has_rows() {
        for (selected, columns, right, moved) in [
            (1, [2, 2, 2], true, 3),
            (3, [2, 2, 2], true, 5),
            (5, [2, 2, 2], true, 5),
            (5, [2, 2, 2], false, 3),
            (0, [2, 2, 2], false, 0),
            (0, [1, 0, 2], true, 1),
            (2, [1, 0, 2], false, 0),
            (2, [3, 1, 0], true, 3),
            (3, [3, 1, 0], true, 3),
            (4, [0, 3, 3], false, 1),
            (1, [0, 3, 3], false, 1),
        ] {
            assert_eq!(
                sideways(selected, columns, right),
                moved,
                "{selected} in {columns:?}, right: {right}"
            );
        }
    }

    #[test]
    fn pinned_repositories_lead_and_recents_are_not_repeated() {
        let pinned = vec![PathBuf::from("/r/b")];
        let recent = vec![PathBuf::from("/r/a"), PathBuf::from("/r/b")];
        assert_eq!(
            home_repositories(&pinned, &recent),
            vec![PathBuf::from("/r/b"), PathBuf::from("/r/a")]
        );
    }

    #[test]
    fn an_empty_query_matches_everything_and_matching_ignores_case() {
        assert!(matches_query("", &["anything"]));
        assert!(matches_query("comet", &["GitComet"]));
        assert!(!matches_query("zzz", &["GitComet", "/home/repos"]));
    }
}

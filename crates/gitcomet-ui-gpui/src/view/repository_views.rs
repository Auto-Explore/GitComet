//! Extension views built per repository: the repository-view router
//! (History or one of the extensions' repository views in the main area,
//! chosen from tabs in the action bar), details tabs beside the details
//! pane's own content, sidebar tabs after Branches and Files, and sidebar
//! sections below the sidebar's own. A details or sidebar tab can belong to
//! one repository view: it is listed only with that view, and may open
//! whenever the view does.
//!
//! Each exists only when an extension registers that kind; otherwise its
//! area renders exactly as before. A view is built on first use for a
//! repository and kept until that repository closes; an unselected built-in
//! pane is not rendered but keeps its state.

use super::extension_panels::{RepoKey, repo_key};
use super::*;
use gitcomet_extension_api::{
    ContributionId, DetailsTabDescriptor, PanelArea, PanelContentPolicy, PanelTabDescriptor,
    RepositoryViewContext, RepositoryViewDescriptor, SidebarTabDescriptor, ViewBuilder, ViewTarget,
};
use std::rc::Rc;

/// The details pane's own tab.
const DETAILS_TAB_ICON: &str = "icons/side_panel_right.svg";

/// The details tabs listed for the active repository: the contributions in
/// its view, the selected one, and whether the details pane's own tab leads.
pub(in crate::view) struct DetailsListing {
    tabs: Vec<(usize, SharedString, Option<SharedString>)>,
    selected: Option<usize>,
    own: bool,
}

/// A contribution built per repository: its title, tab icon and builder.
pub(in crate::view) trait RoutedContribution {
    fn title(&self) -> SharedString;
    fn icon(&self) -> Option<SharedString>;
    fn builder(&self) -> ViewBuilder<RepositoryViewContext>;
    /// The repository view the contribution is listed with; `None` is every
    /// view.
    fn view(&self) -> Option<&ViewTarget> {
        None
    }
    /// Selected whenever its view is.
    fn opens_with_view(&self) -> bool {
        false
    }
}

macro_rules! routed_contribution {
    ($descriptor:ty, |$this:ident| $icon:expr) => {
        impl RoutedContribution for $descriptor {
            fn title(&self) -> SharedString {
                self.title.clone()
            }

            fn icon(&self) -> Option<SharedString> {
                let $this = self;
                $icon
            }

            fn builder(&self) -> ViewBuilder<RepositoryViewContext> {
                Rc::clone(&self.build)
            }
        }
    };
}

routed_contribution!(RepositoryViewDescriptor, |view| (!view.icon.is_empty())
    .then(|| view.icon.clone()));

macro_rules! view_scoped_contribution {
    ($descriptor:ty, |$this:ident| $icon:expr) => {
        impl RoutedContribution for $descriptor {
            fn title(&self) -> SharedString {
                self.title.clone()
            }

            fn icon(&self) -> Option<SharedString> {
                let $this = self;
                $icon
            }

            fn builder(&self) -> ViewBuilder<RepositoryViewContext> {
                Rc::clone(&self.build)
            }

            fn view(&self) -> Option<&ViewTarget> {
                self.view.as_ref()
            }

            fn opens_with_view(&self) -> bool {
                self.opens_with_view
            }
        }
    };
}

view_scoped_contribution!(PanelTabDescriptor, |tab| tab.icon.clone());

/// Built views of one contribution kind per repository, and which one each
/// repository shows (absent: the built-in content).
pub(in crate::view) struct ViewRouter<D> {
    views: Rc<[(ContributionId, D)]>,
    selected: FxHashMap<RepoKey, usize>,
    built: FxHashMap<(RepoKey, usize), gpui::AnyView>,
    /// Repository views' action-bar contexts, built with their views.
    action_bars: FxHashMap<(RepoKey, usize), gpui::AnyView>,
    /// What each repository showed before a view's own tab opened with it,
    /// to come back to when the view is left.
    returns: FxHashMap<RepoKey, Option<usize>>,
}

pub(in crate::view) type RepositoryViewRouter = ViewRouter<RepositoryViewDescriptor>;

impl<D: RoutedContribution + Clone> ViewRouter<D> {
    /// `None` when nothing of this kind is registered.
    fn new(views: &[(ContributionId, D)]) -> Option<Self> {
        if views.is_empty() {
            return None;
        }
        Some(Self {
            views: views.to_vec().into(),
            selected: FxHashMap::default(),
            built: FxHashMap::default(),
            action_bars: FxHashMap::default(),
            returns: FxHashMap::default(),
        })
    }

    /// Whether contribution `index` is listed while `active` is the view.
    fn listed(&self, index: usize, active: &ViewTarget) -> bool {
        self.views
            .get(index)
            .is_some_and(|(_, view)| view.view().is_none_or(|view| view == active))
    }

    /// The tabs listed while `active` is the view, with their positions.
    fn listed_tabs(&self, active: &ViewTarget) -> Vec<(usize, SharedString, Option<SharedString>)> {
        self.views
            .iter()
            .enumerate()
            .filter(|(index, _)| self.listed(*index, active))
            .map(|(index, (_, view))| (index, view.title(), view.icon()))
            .collect()
    }

    fn index_of(&self, id: &ContributionId) -> Option<usize> {
        self.views.iter().position(|(candidate, _)| candidate == id)
    }

    /// What `repo` should show once `active` is its view: `Some` when the
    /// selection changes. A tab that opens with the view is selected, keeping
    /// what to return to; a tab no longer listed gives way to that.
    fn follow(&mut self, repo: &RepoState, active: &ViewTarget) -> Option<Option<usize>> {
        let key = repo_key(repo);
        let current = self.selected(repo);
        let opener = self
            .views
            .iter()
            .position(|(_, view)| view.opens_with_view() && view.view() == Some(active));
        if let Some(open) = opener {
            if current == Some(open) {
                return None;
            }
            // Leaving one view's tab for another's keeps the first return.
            let back = match current {
                Some(current) if !self.listed(current, active) => {
                    self.returns.get(&key).copied().flatten()
                }
                current => current,
            };
            self.returns.insert(key, back);
            return Some(Some(open));
        }
        let current = current?;
        if self.listed(current, active) {
            return None;
        }
        let back = self
            .returns
            .remove(&key)
            .flatten()
            .filter(|back| self.listed(*back, active));
        Some(back)
    }

    pub(in crate::view) fn len(&self) -> usize {
        self.views.len()
    }

    /// The selected view for `repo`: `None` is the built-in content.
    pub(in crate::view) fn selected(&self, repo: &RepoState) -> Option<usize> {
        self.selected.get(&repo_key(repo)).copied()
    }

    /// The id the selected view for `repo` is registered under.
    pub(in crate::view) fn selected_id(&self, repo: &RepoState) -> Option<&ContributionId> {
        self.views.get(self.selected(repo)?).map(|(id, _)| id)
    }

    /// The view to show instead of the built-in content, if one is selected.
    pub(in crate::view) fn active_view(&self, repo: &RepoState) -> Option<gpui::AnyView> {
        self.built(repo, self.selected(repo)?)
    }

    pub(in crate::view) fn built(&self, repo: &RepoState, index: usize) -> Option<gpui::AnyView> {
        self.built.get(&(repo_key(repo), index)).cloned()
    }

    /// The selected view's action-bar context, if it has one.
    fn active_action_bar(&self, repo: &RepoState) -> Option<gpui::AnyView> {
        let index = self.selected(repo)?;
        self.action_bars.get(&(repo_key(repo), index)).cloned()
    }

    /// Forgets views and selections of repositories no longer open.
    pub(in crate::view) fn retain_open(&mut self, state: &AppState) {
        if self.selected.is_empty() && self.built.is_empty() && self.returns.is_empty() {
            return;
        }
        let open = |key: &RepoKey| {
            state
                .repos
                .iter()
                .any(|repo| repo.id == key.0 && repo.lifetime() == key.1)
        };
        self.selected.retain(|key, _| open(key));
        self.returns.retain(|key, _| open(key));
        self.built.retain(|(key, _), _| open(key));
        self.action_bars.retain(|(key, _), _| open(key));
    }
}

/// Which router a selection belongs to.
#[derive(Clone, Copy)]
pub(in crate::view) enum RoutedArea {
    Main,
    Details,
    Sidebar,
}

/// A registered repository view as the action bar's tabs show it.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(in crate::view) struct ViewTab {
    /// The view's position among the registered views.
    pub(in crate::view) index: usize,
    pub(in crate::view) title: SharedString,
    pub(in crate::view) icon: Option<SharedString>,
    /// Listed in the More menu rather than as a tab.
    pub(in crate::view) under_more: bool,
}

/// The active repository's views for the action bar: History, then each
/// registered view, and which one is showing.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(in crate::view) struct ViewTabs {
    pub(in crate::view) views: Vec<ViewTab>,
    /// The selected view's index; `None` is History.
    pub(in crate::view) selected: Option<usize>,
}

/// What fills a repository's main slot, first match wins.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(in crate::view) enum MainSlot {
    /// A standalone document.
    Document,
    /// An extension's canvas overlay, built or not yet.
    Overlay(usize),
    /// The selected repository view.
    View(usize),
    History,
}

/// The More tab's invoker, so the tab shows open while its menu does.
pub(in crate::view) const MORE_VIEWS_INVOKER: &str = "repository_view_more";

impl GitCometView {
    /// The context extensions get for `repo` in this window.
    pub(in crate::view) fn repository_view_context(
        &self,
        repo: &RepoState,
    ) -> Option<RepositoryViewContext> {
        Some(RepositoryViewContext {
            window: self.extension_window.as_ref()?.host(),
            repository: super::extension_host::repository_handle(
                self.window_handle.window_id(),
                repo,
            ),
        })
    }

    /// How repository view `index` shows its places again, if it does.
    pub(in crate::view) fn place_handler(
        &self,
        index: usize,
    ) -> Option<gitcomet_extension_api::PlaceHandler> {
        self.repository_views
            .as_ref()?
            .views
            .get(index)?
            .1
            .places
            .clone()
    }

    pub(in crate::view) fn ensure_repository_view(
        &mut self,
        repo: &RepoState,
        index: usize,
        window: &mut Window,
        cx: &mut gpui::Context<Self>,
    ) -> bool {
        let Some(router) = self.repository_views.as_ref() else {
            return false;
        };
        if router.built(repo, index).is_some() {
            return true;
        }
        let Some((_, descriptor)) = router.views.get(index) else {
            return false;
        };
        let bar = descriptor.action_bar.clone();
        let Some(view) = self.build_routed(descriptor.builder(), repo, window, cx) else {
            return false;
        };
        let bar = bar.and_then(|build| self.build_routed(build, repo, window, cx));
        let router = self.repository_views.as_mut().expect("registered view");
        let key = (repo_key(repo), index);
        router.built.insert(key, view);
        if let Some(bar) = bar {
            router.action_bars.insert(key, bar);
        }
        true
    }

    pub(in crate::view) fn repository_view_title(&self, index: usize) -> Option<SharedString> {
        self.repository_views
            .as_ref()?
            .views
            .get(index)
            .map(|(_, view)| view.title.clone())
    }

    pub(in crate::view) fn repository_view_id(&self, index: usize) -> Option<&ContributionId> {
        self.repository_views
            .as_ref()?
            .views
            .get(index)
            .map(|(id, _)| id)
    }

    pub(in crate::view) fn sync_extension_navigation(&self, cx: &mut gpui::Context<Self>) {
        let active_view = self
            .active_repo()
            .map_or(ViewTarget::History, |repo| self.active_view_target(repo));
        let view_selected = active_view != ViewTarget::History;
        self.bottom_status_bar
            .update(cx, |bar, cx| bar.set_active_view(active_view.clone(), cx));
        let covered = match self.main_slot() {
            MainSlot::Overlay(_) => true,
            MainSlot::Document | MainSlot::View(_) | MainSlot::History => false,
        };
        let enabled = !self.window_gated && !view_selected && !covered;
        let slot = self
            .active_repo()
            .zip(self.repository_views.as_ref())
            .and_then(|(repo, router)| router.active_action_bar(repo));
        let tabs = self.repository_view_tabs();
        self.action_bar.update(cx, |bar, cx| {
            bar.set_active_view(active_view, slot, cx);
            bar.set_view_tabs(tabs, cx);
            bar.set_canvas_covered(covered, cx);
        });
        crate::app::set_diff_fallback_enabled(self.window_handle.window_id(), enabled, cx);
    }

    /// The action bar's view tabs for the active repository: `None` when no
    /// view is registered or no repository is open, so the bar is as before.
    pub(in crate::view) fn repository_view_tabs(&self) -> Option<ViewTabs> {
        let router = self.repository_views.as_ref()?;
        let repo = self.active_repo()?;
        Some(ViewTabs {
            views: router
                .views
                .iter()
                .enumerate()
                .map(|(index, (_, view))| ViewTab {
                    index,
                    title: view.title(),
                    icon: view.icon(),
                    under_more: view.under_more,
                })
                .collect(),
            selected: router.selected(repo),
        })
    }

    /// The views listed under More, as a menu below `anchor`.
    pub(in crate::view) fn open_more_views_menu(
        &mut self,
        anchor: Bounds<Pixels>,
        window: &mut Window,
        cx: &mut gpui::Context<Self>,
    ) {
        use gitcomet_extension_api::{HostedAction, HostedMenuItem};
        // A hosted menu survives the gate; the views behind it must not.
        if self.window_gated {
            return;
        }
        let Some(tabs) = self.repository_view_tabs() else {
            return;
        };
        let root = cx.weak_entity();
        let window_handle = window.window_handle();
        let items: Vec<HostedMenuItem> = tabs
            .views
            .into_iter()
            .filter(|view| view.under_more)
            .map(|view| {
                let root = root.clone();
                let index = view.index;
                let item = HostedMenuItem::action(HostedAction::new(view.title, move |cx| {
                    let root = root.clone();
                    let _ = window_handle.update(cx, |_, window, cx| {
                        let _ = root.update(cx, |root, cx| {
                            root.select_routed_view(RoutedArea::Main, Some(index), window, cx)
                        });
                    });
                }));
                match view.icon {
                    Some(icon) => item.with_icon(icon),
                    None => item,
                }
            })
            .collect();
        if items.is_empty() {
            return;
        }
        let id = super::extension_host::next_dialog_id();
        self.popover_host
            .update(cx, |host, _| host.set_hosted_menu(id, items));
        self.open_popover_for_bounds(
            PopoverKind::Hosted { id, menu: true }.invoked_by(MORE_VIEWS_INVOKER.into()),
            anchor,
            window,
            cx,
        );
    }

    pub(in crate::view) fn repository_view_router(cx: &App) -> Option<RepositoryViewRouter> {
        ViewRouter::new(super::extension_host::registry(cx)?.repository_views())
    }

    pub(in crate::view) fn details_tab_router(
        cx: &App,
    ) -> Option<ViewRouter<DetailsTabDescriptor>> {
        ViewRouter::new(super::extension_host::registry(cx)?.details_tabs())
    }

    pub(in crate::view) fn sidebar_tab_router(
        cx: &App,
    ) -> Option<ViewRouter<SidebarTabDescriptor>> {
        ViewRouter::new(super::extension_host::registry(cx)?.sidebar_tabs())
    }

    pub(in crate::view) fn retain_open_repository_views(&mut self) {
        if let Some(router) = self.repository_views.as_mut() {
            router.retain_open(&self.state);
        }
        if let Some(router) = self.details_tabs.as_mut() {
            router.retain_open(&self.state);
        }
        if let Some(router) = self.sidebar_tabs.as_mut() {
            router.retain_open(&self.state);
        }
    }

    /// Builds `build` for `repo` with a context naming this window.
    fn build_routed(
        &self,
        build: ViewBuilder<RepositoryViewContext>,
        repo: &RepoState,
        window: &mut Window,
        cx: &mut gpui::Context<Self>,
    ) -> Option<gpui::AnyView> {
        let host = self
            .extension_window
            .as_ref()
            .map(super::extension_host::ExtensionWindow::host)?;
        let context = RepositoryViewContext {
            window: host,
            repository: super::extension_host::repository_handle(
                self.window_handle.window_id(),
                repo,
            ),
        };
        super::perf::extension_dispatch();
        Some(build(context, window, cx))
    }

    fn panel_content_policy(&self, repo: &RepoState, area: PanelArea) -> PanelContentPolicy {
        self.repository_views
            .as_ref()
            .and_then(|router| {
                router
                    .selected(repo)
                    .and_then(|index| router.views.get(index))
            })
            .map_or(PanelContentPolicy::default(), |(_, view)| {
                view.panel_content(area)
            })
    }

    fn panel_router(&self, area: PanelArea) -> Option<&ViewRouter<PanelTabDescriptor>> {
        match area {
            PanelArea::Details => self.details_tabs.as_ref(),
            PanelArea::Sidebar => self.sidebar_tabs.as_ref(),
            _ => None,
        }
    }

    fn panel_has_host_tabs(&self, repo: &RepoState, area: PanelArea) -> bool {
        self.panel_content_policy(repo, area) != PanelContentPolicy::ExtensionsOnly
            || self.panel_router(area).is_none_or(|router| {
                router
                    .listed_tabs(&self.active_view_target(repo))
                    .is_empty()
            })
    }

    pub(in crate::view) fn active_view_target(&self, repo: &RepoState) -> ViewTarget {
        self.repository_views
            .as_ref()
            .and_then(|router| {
                let index = router.selected(repo)?;
                router.views.get(index).map(|(id, _)| id.clone())
            })
            .map(ViewTarget::Extension)
            .unwrap_or(ViewTarget::History)
    }

    /// `repo` changed views: its view's own details and sidebar tabs open,
    /// and tabs of the view it left give way.
    fn follow_view(&mut self, repo: &RepoState, window: &mut Window, cx: &mut gpui::Context<Self>) {
        let active = self.active_view_target(repo);
        for area in [PanelArea::Details, PanelArea::Sidebar] {
            let replaces = !self.panel_has_host_tabs(repo, area);
            let router = match area {
                PanelArea::Details => self.details_tabs.as_mut(),
                PanelArea::Sidebar => self.sidebar_tabs.as_mut(),
                _ => continue,
            };
            let Some(router) = router else { continue };
            let next = router.follow(repo, &active).or_else(|| {
                (replaces && router.selected(repo).is_none()).then(|| {
                    router
                        .views
                        .iter()
                        .enumerate()
                        .find(|(index, _)| router.listed(*index, &active))
                        .map(|(index, _)| index)
                })
            });
            if let Some(index) = next {
                let routed = match area {
                    PanelArea::Details => RoutedArea::Details,
                    PanelArea::Sidebar => RoutedArea::Sidebar,
                    _ => continue,
                };
                self.select_routed_for_repo(repo.clone(), routed, index, window, cx);
            }
        }
    }

    /// The active repository's sidebar tabs, as its sidebar draws them.
    pub(in crate::view) fn sync_sidebar_tabs(&self, cx: &mut gpui::Context<Self>) {
        let tabs = self
            .sidebar_tabs
            .as_ref()
            .zip(self.active_repo())
            .map(|(router, repo)| {
                let active = self.active_view_target(repo);
                crate::view::panes::SidebarExtensionTabs {
                    tabs: router.listed_tabs(&active),
                    selected: router.selected(repo),
                    view: router.active_view(repo),
                    host_tabs: self.panel_has_host_tabs(repo, PanelArea::Sidebar),
                }
            });
        self.sidebar_pane
            .update(cx, |pane, cx| pane.set_extension_tabs(tabs, cx));
    }

    /// Panel tabs share repository routing and lifetime checks; revealing
    /// differs only by placement.
    pub(in crate::view) fn show_panel_tab(
        &mut self,
        repository: &gitcomet_extension_api::RepositoryHandle,
        area: PanelArea,
        id: &ContributionId,
        window: &mut Window,
        cx: &mut gpui::Context<Self>,
    ) -> bool {
        let Some(repo) = self.repository_state(repository).cloned() else {
            return false;
        };
        let active = self.active_view_target(&repo);
        let Some(index) = self.panel_router(area).and_then(|router| {
            router
                .index_of(id)
                .filter(|index| router.listed(*index, &active))
        }) else {
            return false;
        };
        match area {
            PanelArea::Details => {
                self.select_routed_for_repo(repo, RoutedArea::Details, Some(index), window, cx);
                self.set_details_collapsed(false, cx);
            }
            PanelArea::Sidebar => {
                self.select_routed_for_repo(repo, RoutedArea::Sidebar, Some(index), window, cx);
                self.set_sidebar_collapsed(false, cx);
            }
            _ => return false,
        }
        true
    }

    /// The repository `repository` names, while it is still the one it named.
    pub(in crate::view) fn repository_state(
        &self,
        repository: &gitcomet_extension_api::RepositoryHandle,
    ) -> Option<&RepoState> {
        super::extension_host::repo_for(&self.state, repository)
    }

    /// Shows the built-in content (`None`) or contribution `index` in
    /// `area` for the active repository, building the view the first time it
    /// is chosen.
    pub(in crate::view) fn select_routed_view(
        &mut self,
        area: RoutedArea,
        index: Option<usize>,
        window: &mut Window,
        cx: &mut gpui::Context<Self>,
    ) {
        let previous = if matches!(area, RoutedArea::Main) {
            self.consume_visits_before_input();
            self.shown_place()
        } else {
            None
        };
        let Some(repo) = self.active_repo().cloned() else {
            return;
        };
        if matches!(area, RoutedArea::Main) {
            if let Some(index) = index
                && !self.ensure_repository_view(&repo, index, window, cx)
            {
                return;
            }
            self.show_repository_canvas(cx);
        }
        self.select_routed_for_repo(repo, area, index, window, cx);
        if matches!(area, RoutedArea::Main) {
            self.record_shown_place(previous);
            self.sync_timeline_navigation(cx);
        }
    }

    pub(in crate::view) fn repository_view_index(&self, id: &ContributionId) -> Option<usize> {
        self.repository_views
            .as_ref()?
            .views
            .iter()
            .position(|(candidate, _)| candidate == id)
    }

    pub(in crate::view) fn select_repository_view(
        &mut self,
        repository: &gitcomet_extension_api::RepositoryHandle,
        index: Option<usize>,
        window: &mut Window,
        cx: &mut gpui::Context<Self>,
    ) {
        let Some(repo) = self.repository_state(repository).cloned() else {
            return;
        };
        self.select_routed_for_repo(repo, RoutedArea::Main, index, window, cx);
    }

    pub(in crate::view) fn review_local_changes(
        &mut self,
        repo_id: RepoId,
        window: &mut Window,
        cx: &mut gpui::Context<Self>,
    ) {
        let Some(repo) = self
            .state
            .repos
            .iter()
            .find(|repo| repo.id == repo_id)
            .cloned()
        else {
            return;
        };
        if self.defer_review_local_changes(repo_key(&repo)) {
            return;
        }
        let jump = self.begin_history_jump(repo_id);
        self.show_repository_canvas(cx);
        self.select_routed_for_repo(repo.clone(), RoutedArea::Main, None, window, cx);
        self.select_routed_for_repo(repo, RoutedArea::Details, None, window, cx);
        self.set_details_collapsed(false, cx);
        self.store.dispatch(Msg::SetActiveRepo { repo_id });
        self.store.dispatch(Msg::ClearCommitSelection {
            request_id: None,
            repo_id,
            close_diff: false,
        });
        self.finish_history_jump(jump);
        let section = match self.change_tracking_view {
            ChangeTrackingView::Combined => StatusSection::CombinedUnstaged,
            ChangeTrackingView::SplitUntracked => StatusSection::Unstaged,
        };
        self.details_pane.update(cx, |pane, cx| {
            pane.focus_status_section(section, window, cx);
        });
        cx.notify();
    }

    pub(in crate::view) fn select_routed_for_repo(
        &mut self,
        repo: RepoState,
        area: RoutedArea,
        index: Option<usize>,
        window: &mut Window,
        cx: &mut gpui::Context<Self>,
    ) {
        let key = repo_key(&repo);
        // Asking for the main canvas, even the view already behind an
        // overlay, uncovers it.
        if matches!(area, RoutedArea::Main) {
            self.hide_canvas_overlay_for(key, cx);
        }
        let (count, current, build) = match area {
            RoutedArea::Main => {
                let Some(router) = self.repository_views.as_ref() else {
                    return;
                };
                (router.len(), router.selected(&repo), None)
            }
            RoutedArea::Details => {
                let Some(router) = self.details_tabs.as_ref() else {
                    return;
                };
                let build = index
                    .filter(|index| router.built(&repo, *index).is_none())
                    .and_then(|index| router.views.get(index))
                    .map(|(_, view)| view.builder());
                (router.len(), router.selected(&repo), build)
            }
            RoutedArea::Sidebar => {
                let Some(router) = self.sidebar_tabs.as_ref() else {
                    return;
                };
                let build = index
                    .filter(|index| router.built(&repo, *index).is_none())
                    .and_then(|index| router.views.get(index))
                    .map(|(_, view)| view.builder());
                (router.len(), router.selected(&repo), build)
            }
        };
        if current == index || index.is_some_and(|index| index >= count) {
            return;
        }
        if matches!(area, RoutedArea::Main)
            && let Some(index) = index
            && !self.ensure_repository_view(&repo, index, window, cx)
        {
            return;
        }
        // Built before the router is borrowed again: the builder may reach
        // the router through the host.
        let built = build.and_then(|build| self.build_routed(build, &repo, window, cx));
        let (selected, views) = match area {
            RoutedArea::Main => match self.repository_views.as_mut() {
                Some(router) => (&mut router.selected, &mut router.built),
                None => return,
            },
            RoutedArea::Details => match self.details_tabs.as_mut() {
                Some(router) => (&mut router.selected, &mut router.built),
                None => return,
            },
            RoutedArea::Sidebar => match self.sidebar_tabs.as_mut() {
                Some(router) => (&mut router.selected, &mut router.built),
                None => return,
            },
        };
        match index {
            Some(index) => {
                if let Some(view) = built {
                    views.insert((key, index), view);
                }
                if !views.contains_key(&(key, index)) {
                    return;
                }
                selected.insert(key, index);
            }
            None => {
                selected.remove(&key);
            }
        }
        if matches!(area, RoutedArea::Main) {
            self.follow_view(&repo, window, cx);
            // The old view may have hidden the field that held focus. Give
            // it to the newly selected view even before its first frame.
            self.focus_main_view(&repo, window, cx);
        }
        self.sync_sidebar_tabs(cx);
        self.sync_extension_navigation(cx);
        if let Some(extension) = &self.extension_window {
            extension.emit(gitcomet_extension_api::ShellEvent::ViewChanged, cx);
            if matches!(area, RoutedArea::Main) {
                extension.emit(gitcomet_extension_api::ShellEvent::MainViewChanged, cx);
            }
        }
        cx.notify();
    }

    /// Gives the keyboard to `repo`'s main view: the selected extension view's
    /// own focus, its scope, or History's diff.
    pub(in crate::view) fn focus_main_view(
        &self,
        repo: &RepoState,
        window: &mut Window,
        cx: &mut gpui::Context<Self>,
    ) {
        if self.main_slot() == MainSlot::Document {
            self.documents
                .update(cx, |documents, cx| documents.focus_active(window, cx));
            return;
        }
        let selected = self
            .repository_views
            .as_ref()
            .and_then(|router| router.selected(repo));
        let focus = self.repository_views.as_ref().and_then(|router| {
            let index = selected?;
            let (_, descriptor) = router.views.get(index)?;
            let view = router.built(repo, index)?;
            descriptor.focus.as_ref()?.as_ref()(&view, cx)
        });
        if let Some(focus) = focus {
            window.focus(&focus, cx);
        } else if selected.is_some() {
            window.focus(&self.repository_view_focus, cx);
        } else {
            let focus = self.diff_renderer.read(cx).diff_panel_focus_handle.clone();
            window.focus(&focus, cx);
        }
    }

    /// What the details header lists for the active repository; `None`
    /// when its view lists no contributed details tab, and the details pane
    /// mounts without a header.
    pub(in crate::view) fn details_listing(&self) -> Option<DetailsListing> {
        let router = self.details_tabs.as_ref()?;
        let repo = self.active_repo()?;
        let tabs = router.listed_tabs(&self.active_view_target(repo));
        if tabs.is_empty() {
            return None;
        }
        Some(DetailsListing {
            selected: router.selected(repo),
            own: self.panel_has_host_tabs(repo, PanelArea::Details),
            tabs,
        })
    }

    /// The details area's header: the details pane's own tab first when it
    /// leads, then each contribution, with the router index each tab selects.
    pub(in crate::view) fn details_header(
        listing: &DetailsListing,
        cx: &mut App,
    ) -> (components::PanelHeader, Vec<Option<usize>>) {
        let builtin = (
            "details_tab_details".to_string(),
            SharedString::from("Details"),
            Some(SharedString::from(DETAILS_TAB_ICON)),
            None,
        );
        let mut header = components::PanelHeader::new("details_tab_control", cx);
        let mut targets = Vec::with_capacity(listing.tabs.len() + 1);
        for (id, title, icon, index) in
            listing
                .own
                .then_some(builtin)
                .into_iter()
                .chain(listing.tabs.iter().map(|(index, title, icon)| {
                    (
                        format!("details_tab_{index}"),
                        title.clone(),
                        icon.clone(),
                        Some(*index),
                    )
                }))
        {
            header = header.tab(id, title.clone(), icon, listing.selected == index, title);
            targets.push(index);
        }
        (header, targets)
    }

    /// What fills the active repository's main slot. Drawing, the diff keys,
    /// Back and Forward and the action bar all follow this one answer.
    pub(in crate::view) fn main_slot(&self) -> MainSlot {
        // A standalone document takes the main slot; the panes around it stay.
        if self.documents_active {
            return MainSlot::Document;
        }
        if let Some(index) = self.shown_canvas_overlay() {
            return MainSlot::Overlay(index);
        }
        let selected = self
            .repository_views
            .as_ref()
            .zip(self.active_repo())
            .and_then(|(router, repo)| router.selected(repo));
        match selected {
            Some(index) => MainSlot::View(index),
            None => MainSlot::History,
        }
    }

    pub(in crate::view) fn mounted_slot(&self) -> MainSlot {
        match self.main_slot() {
            MainSlot::View(index)
                if self
                    .repository_views
                    .as_ref()
                    .zip(self.active_repo())
                    .and_then(|(router, repo)| router.built(repo, index))
                    .is_none() =>
            {
                MainSlot::History
            }
            slot => slot,
        }
    }

    /// The main area for the active repository, as [`Self::main_slot`] says.
    pub(in crate::view) fn repository_main_content(&mut self, cx: &App) -> AnyElement {
        match self.main_slot() {
            // Review cycling lands keyboard focus on this scope.
            MainSlot::Document => div()
                .size_full()
                .track_focus(&self.repository_view_focus)
                .child(stable_cached_fill_view(self.documents.clone()))
                .into_any_element(),
            // The view behind stays built and is drawn again once uncovered;
            // until the overlay's first build, the slot stays empty.
            MainSlot::Overlay(index) => {
                let slot = div().size_full().track_focus(&self.canvas_overlay_focus);
                match self.canvas_overlay_view(index) {
                    Some(overlay) => slot.child(overlay),
                    None => slot,
                }
                .into_any_element()
            }
            // The scope `diff_shortcut_target` searches for hosted panes.
            MainSlot::View(index) => {
                let view = self
                    .active_repo()
                    .zip(self.repository_views.as_ref())
                    .and_then(|(repo, router)| router.built(repo, index));
                match view {
                    Some(view) => div()
                        .size_full()
                        .track_focus(&self.repository_view_focus)
                        .child(view)
                        .into_any_element(),
                    None => MainPaneView::mount(&self.main_pane, cx),
                }
            }
            MainSlot::History => MainPaneView::mount(&self.main_pane, cx),
        }
    }

    /// The details area with extension tabs, or `None` when no extension
    /// tab is listed in the active repository's view (the details pane then
    /// mounts exactly as before).
    pub(in crate::view) fn details_tab_content(
        &mut self,
        cx: &mut gpui::Context<Self>,
    ) -> Option<AnyElement> {
        self.details_tabs.as_ref()?;
        let details = || {
            div()
                .flex_1()
                .min_h(px(0.0))
                .child(stable_cached_fill_view(self.details_pane.clone()))
                .into_any_element()
        };
        if self.active_repo().is_none() {
            return Some(details());
        }
        let listing = self.details_listing()?;
        // A view whose tabs replace Details shows one of them; the tab that
        // opens with it is selected when it opens.
        let active = self.active_details_view();
        let (header, targets) = Self::details_header(&listing, cx);
        let theme = self.theme;
        let strip = header
            .render(
                theme,
                ui_scale::UiScale::current(cx),
                crate::theme::content_header_bg(theme),
                Vec::new(),
                cx,
                move |this, segment, window, cx| {
                    this.select_routed_view(RoutedArea::Details, targets[segment], window, cx);
                },
            )
            .id("details_tab_strip")
            .debug_selector(|| "details_tab_strip".to_string());
        let body = match active {
            Some(view) => div().flex_1().min_h(px(0.0)).child(view).into_any_element(),
            None => details(),
        };
        Some(
            div()
                .flex_1()
                .min_h(px(0.0))
                .flex()
                .flex_col()
                .child(strip)
                .child(body)
                .into_any_element(),
        )
    }

    pub(in crate::view) fn active_details_view(&self) -> Option<gpui::AnyView> {
        let router = self.details_tabs.as_ref()?;
        let repo = self.active_repo()?;
        let listing = self.details_listing()?;
        router.active_view(repo).or_else(|| {
            (!listing.own)
                .then(|| {
                    listing
                        .tabs
                        .iter()
                        .find_map(|(index, ..)| router.built(repo, *index))
                })
                .flatten()
        })
    }
}

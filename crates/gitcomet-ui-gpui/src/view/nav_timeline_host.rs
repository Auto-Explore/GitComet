//! The root view's side of the window's Back/Forward timeline: it records
//! the place the window shows when the user gets there, and opens the place
//! Back or Forward leads to.

use super::extension_panels::{RepoKey, repo_key};
use super::nav_timeline::{Destination, Entry, NavigationRow, Opens, VisitId};
use super::repository_views::RoutedArea;
use super::{
    App, AppState, Arc, GitCometView, Pixels, Point, PopoverKind, RepoId, RepoState, Window,
};
use gitcomet_core::domain::CommitId;
use gitcomet_extension_api::{ContributionId, Place, PlaceDecision, PlaceRestore, ShowPlace};
use gitcomet_state::model::{
    EntryFate, MainViewSnapshot, NavEntryId, NavRequestId, NavigationOutcome, NavigationTarget,
    NavigationVisitKind, ViewNavDir,
};
use gitcomet_state::msg::NavigationMsg;
use gitcomet_state::store::AppStore;
use rustc_hash::FxHashMap;
use std::rc::Rc;

mod diff_visits;
pub(in crate::view) mod history_visit_data;
mod input_order;
mod menu;
use history_visit_data::SharedHistoryVisits;
use input_order::WindowCommand;

pub(super) enum PlaceChange {
    Visit(Place),
    Update(Place),
    Availability,
}

#[derive(Default)]
pub(super) struct WindowNavigation {
    pub(super) timeline: super::nav_timeline::NavTimeline,
    diff_visits: diff_visits::DiffVisits,
    order: input_order::InputOrder,
    guard: Option<input_order::InputGuard>,
    seen_visit: u64,
    preparation: Option<gpui::Task<()>>,
    store_request: Option<StoreNavigation>,
    places: FxHashMap<(RepoKey, ContributionId), Place>,
    reveal: Option<RevealJump>,
    /// What extensions kept with History visits, shared with the window's host.
    pub(super) visit_data: SharedHistoryVisits,
}

struct RevealJump {
    repo: RepoKey,
    reference: CommitId,
    request: NavRequestId,
}

impl WindowNavigation {
    pub(super) fn new(seen_visit: u64, visit_data: SharedHistoryVisits) -> Self {
        Self {
            seen_visit,
            visit_data,
            ..Self::default()
        }
    }

    fn bind_new_history_roots(&mut self, previous: &AppState, next: &AppState) {
        for (index, repo) in next.repos.iter().enumerate() {
            if let Some(id) = repo.navigation.initial_history_entry()
                && !previous.repos.get(index).is_some_and(|before| {
                    repo_key(before) == repo_key(repo)
                        && before.navigation.initial_history_entry() == Some(id)
                })
            {
                self.timeline.bind_initial_history(repo_key(repo), id);
                self.visit_data.borrow_mut().bind_root(repo_key(repo), id);
            }
        }
    }

    /// Visits, and what extensions kept with them, continue at the step that
    /// replaced theirs in place; data kept with a dropped step goes. Runs after
    /// a publication's visits are recorded, since a later reduce in the same
    /// publication can rewrite their steps.
    fn follow_history(&mut self, state: &AppState) {
        for repo in &state.repos {
            let history = &repo.navigation.main_history;
            self.timeline
                .follow_replacements(repo_key(repo), |id| match history.fate(id) {
                    EntryFate::Replaced(to) => Some(to),
                    EntryFate::Held | EntryFate::Dropped | EntryFate::Unissued => None,
                });
            self.visit_data
                .borrow_mut()
                .follow(repo_key(repo), |id| history.fate(id));
        }
    }
}

/// The state a navigation input acts on: the store's newest, unless its
/// navigation publication was cancelled or a reduce holds it, else the one
/// shown.
fn navigation_snapshot(store: &AppStore, shown: &Arc<AppState>) -> Arc<AppState> {
    unless_cancelled(store.try_snapshot(), shown)
}

/// [`navigation_snapshot`] that waits out a reduce in progress, for an
/// update that must name the store's newest History entry.
pub(super) fn newest_navigation_snapshot(store: &AppStore, shown: &Arc<AppState>) -> Arc<AppState> {
    unless_cancelled(Some(store.snapshot()), shown)
}

fn unless_cancelled(newest: Option<Arc<AppState>>, shown: &Arc<AppState>) -> Arc<AppState> {
    newest
        .filter(|state| !state.navigation_publication_cancelled())
        .unwrap_or_else(|| Arc::clone(shown))
}

#[derive(Clone)]
pub(super) enum HistoryAction {
    Reveal(CommitId),
    OpenDiff {
        target: gitcomet_core::domain::DiffTarget,
        placement: Option<gitcomet_state::session::SidePanelPlacement>,
    },
}

enum Presentation {
    Extension(ShowPlace),
    History(HistoryAction),
}

struct StoreNavigation {
    request: NavRequestId,
    presentation: Option<Presentation>,
}

fn store_target(destination: &Destination) -> NavigationTarget {
    match destination {
        Destination::History(Some(entry)) => NavigationTarget::HistoryEntry(*entry),
        Destination::History(None) => NavigationTarget::HistoryRoot,
        Destination::View { .. } => NavigationTarget::KeepHistory,
    }
}

impl GitCometView {
    /// The place the active repository shows: its selected view, or the
    /// current entry of its own history. A document or a canvas overlay over
    /// it is not a place.
    pub(in crate::view) fn shown_place(&self) -> Option<Entry> {
        let repo = self.active_repo()?;
        Some(self.repo_place(repo, repo.navigation.history_entry()))
    }

    fn ordered_repo_place(&self, repo: &RepoState, history: Option<NavEntryId>) -> Option<Entry> {
        self.repositories
            .navigation
            .order
            .place_at(repo_key(repo), history, || self.repo_place(repo, history))
    }

    fn repo_place(&self, repo: &RepoState, history: Option<NavEntryId>) -> Entry {
        let view = self
            .repository_views
            .as_ref()
            .and_then(|router| router.selected_id(repo));
        let key = repo_key(repo);
        Entry {
            repo: key,
            destination: match view {
                Some(id) => Destination::View {
                    id: id.clone(),
                    place: self
                        .repositories
                        .navigation
                        .places
                        .get(&(key, id.clone()))
                        .cloned(),
                },
                None => Destination::History(history),
            },
        }
    }

    /// The user chose what the active repository shows.
    pub(in crate::view) fn record_shown_place(&mut self, previous: Option<Entry>) {
        self.cancel_navigation();
        if let Some(place) = self.shown_place() {
            match previous {
                Some(previous) => self
                    .store
                    .dispatch(self.repositories.navigation.order.enqueue(previous, place)),
                None => self.repositories.navigation.timeline.record(place),
            }
        }
    }

    fn consume_visits(&mut self, state: &AppState, through: u64) {
        let seen = self.repositories.navigation.seen_visit;
        if through <= seen {
            return;
        }
        for visit in state
            .nav_visits_after(seen)
            .iter()
            .take_while(|visit| visit.seq <= through)
        {
            self.repositories.navigation.seen_visit = visit.seq;
            let key = (visit.repo_id, visit.lifetime);
            if let NavigationVisitKind::WindowInput(id) = visit.kind {
                let navigation = &mut self.repositories.navigation;
                if let Some(place) = navigation.order.receive(id, visit.entry)
                    && state.repos.iter().any(|repo| repo_key(repo) == key)
                {
                    navigation.timeline.record(place);
                }
                continue;
            }
            let Some(repo) = state.repos.iter().find(|repo| repo_key(repo) == key) else {
                continue;
            };
            let Some(place) = self.ordered_repo_place(repo, visit.entry) else {
                continue;
            };
            let navigation = &mut self.repositories.navigation;
            if let Some(reveal) = navigation.reveal.take_if(|reveal| {
                reveal.repo == key && matches!(&visit.kind, NavigationVisitKind::CommitRevealed(reference) if *reference == reveal.reference)
            }) {
                navigation.timeline.acknowledge(Some(reveal.request));
                navigation.timeline.rewrite_current(place);
                continue;
            }
            if visit.kind == NavigationVisitKind::RepositoryActivated
                || matches!(place.destination, Destination::History(_))
            {
                if navigation.reveal.as_ref().is_some_and(|reveal| {
                    reveal.repo != key
                        || (state.nav_ack == Some(reveal.request)
                            && visit.seq > state.nav_ack_through)
                }) {
                    navigation.reveal = None;
                }
                navigation.timeline.record(place);
            }
        }
    }

    fn navigation_snapshot(&self) -> Arc<AppState> {
        navigation_snapshot(&self.store, &self.state)
    }

    pub(in crate::view) fn consume_visits_before_input(&mut self) -> Arc<AppState> {
        let state = self.navigation_snapshot();
        self.repositories
            .navigation
            .bind_new_history_roots(&self.state, &state);
        self.consume_with_acknowledgement(&state, state.nav_visit_seq);
        self.repositories.navigation.follow_history(&state);
        state
    }

    fn consume_with_acknowledgement(&mut self, state: &AppState, through: u64) {
        let navigation = &mut self.repositories.navigation;
        let missed_local_visit = navigation
            .order
            .discard_evicted(state, navigation.seen_visit);
        if state.nav_ack_through <= through {
            self.consume_visits(state, state.nav_ack_through);
            self.repositories
                .navigation
                .timeline
                .acknowledge(state.nav_ack);
        }
        self.consume_visits(state, through);
        if missed_local_visit
            && self.repositories.navigation.timeline.pending().is_none()
            && let Some(repo) = self.repositories.active.get(state)
            && let Some(place) = self.ordered_repo_place(repo, repo.navigation.history_entry())
        {
            self.repositories.navigation.timeline.record(place);
        }
        if self.input_interrupted() {
            self.finish_input_interruption(state);
        } else if self.repositories.navigation.timeline.pending().is_none() {
            self.repositories.navigation.preparation = None;
            self.cancel_store_navigation();
        }
    }

    fn finish_input_interruption(&mut self, state: &AppState) {
        // A close may need the pending search position when its publication arrives.
        if self.state.nav_dispatch_ack != self.store.navigation_input_epoch() {
            return;
        }
        self.interrupt_pending_navigation();
        let timeline = &mut self.repositories.navigation.timeline;
        if let Some(Entry {
            repo: key,
            destination: Destination::History(old),
        }) = timeline.current()
            && let Some(repo) = self.repositories.active.get(state)
            && *key == repo_key(repo)
            && *old != repo.navigation.history_entry()
        {
            // Clearing the selected file can fold its entry into its parent.
            timeline.rewrite_current(Entry {
                repo: *key,
                destination: Destination::History(repo.navigation.history_entry()),
            });
        }
    }

    pub(in crate::view) fn observe_published_place(
        &mut self,
        previous: &AppState,
        window: &mut Window,
        cx: &mut gpui::Context<Self>,
    ) {
        let state = Arc::clone(&self.state);
        self.repositories
            .navigation
            .bind_new_history_roots(previous, &state);
        if !previous
            .repos
            .iter()
            .map(repo_key)
            .eq(state.repos.iter().map(repo_key))
        {
            self.retain_open_navigation(&state, window, cx);
        }
        let result = state.nav_result.filter(|result| {
            self.repositories
                .navigation
                .store_request
                .as_ref()
                .is_some_and(|work| work.request == result.request)
        });
        // Any later deliberate visit has priority over the outstanding presentation.
        self.consume_with_acknowledgement(&state, state.nav_visit_seq);
        self.repositories.navigation.follow_history(&state);
        if self
            .repositories
            .navigation
            .reveal
            .as_ref()
            .is_some_and(|reveal| {
                state.nav_ack == Some(reveal.request)
                    && !state.repos.iter().any(|repo| {
                        repo_key(repo) == reveal.repo && repo.history_state.reveal_target.is_some()
                    })
            })
        {
            self.repositories.navigation.reveal = None;
        }
        if let Some(result) = result {
            self.finish_navigation(
                result.request,
                result.outcome == NavigationOutcome::Applied,
                window,
                cx,
            );
            return;
        }

        if previous.nav_result == state.nav_result
            && self.repositories.navigation.seen_visit <= state.nav_visit_seq
            && self.repositories.navigation.timeline.pending().is_none()
            && let Some(repo) = self.active_repo()
            && let Some(place) = self.ordered_repo_place(repo, repo.navigation.history_entry())
        {
            let previous_repo = previous
                .repos
                .iter()
                .find(|repo| Some(repo.id) == previous.active_repo);
            if self.repositories.navigation.timeline.current().is_none()
                || previous_repo.map(repo_key) != Some(place.repo)
            {
                self.repositories.navigation.timeline.record(place);
            } else if let Destination::History(entry) = place.destination
                && previous_repo.is_some_and(|repo| repo.navigation.history_entry() != entry)
            {
                self.repositories.navigation.timeline.rewrite_current(place);
            }
        }
    }

    fn retain_open_navigation(
        &mut self,
        state: &AppState,
        window: &mut Window,
        cx: &mut gpui::Context<Self>,
    ) {
        let open = |key| state.repos.iter().any(|repo| repo_key(repo) == key);
        // Keep the search position while the closed visit is still in the timeline.
        let retry = self
            .repositories
            .navigation
            .timeline
            .pending()
            .and_then(|pending| {
                let dir = pending.direction?;
                if open(pending.entry.repo)
                    || !open(self.repositories.navigation.timeline.current()?.repo)
                {
                    return None;
                }
                Some((self.next_after(state, pending.target?, dir, cx)?, dir))
            });
        self.repositories.navigation.timeline.retain_repos(open);
        self.repositories
            .navigation
            .places
            .retain(|(key, _), _| open(*key));
        self.repositories
            .navigation
            .visit_data
            .borrow_mut()
            .retain_repos(open);
        if let Some((visit, dir)) = retry {
            self.start_visit(visit, Some(dir), window, cx);
        }
    }

    /// What `entry` opens today; `None` when its repository's tab is closed,
    /// its view is no longer registered, or the view says its place cannot
    /// be shown.
    fn place_opens(&self, state: &AppState, entry: &Entry, cx: &App) -> Option<Opens> {
        let repo = state
            .repos
            .iter()
            .find(|repo| repo_key(repo) == entry.repo)?;
        Some(match &entry.destination {
            Destination::History(id) => {
                if !store_target(&entry.destination).available_in(repo) {
                    return None;
                }
                Opens::History {
                    repo: entry.repo,
                    entry: *id,
                    working_tree_root: id.is_none_or(|id| {
                        repo.navigation.main_history.get(id) == Some(&MainViewSnapshot::default())
                    }),
                }
            }
            Destination::View { id, place } => {
                let view = self.repository_view_index(id)?;
                match place {
                    Some(place) => {
                        let handler = self.place_handler(view)?;
                        if !(handler.available)(&self.repository_view_context(repo)?, place, cx) {
                            return None;
                        }
                    }
                    None if self
                        .repositories
                        .navigation
                        .places
                        .contains_key(&(entry.repo, id.clone())) =>
                    {
                        return None;
                    }
                    None => {}
                }
                Opens::View {
                    repo: entry.repo,
                    id: id.clone(),
                    place: place.as_ref().map(|place| place.key.clone()),
                }
            }
        })
    }

    /// The entry Back or Forward leads to, and what it opens.
    pub(in crate::view) fn timeline_step(
        &self,
        dir: ViewNavDir,
        cx: &App,
    ) -> Option<(VisitId, Opens)> {
        self.timeline_step_in(&self.state, dir, cx)
    }

    fn timeline_step_in(
        &self,
        state: &AppState,
        dir: ViewNavDir,
        cx: &App,
    ) -> Option<(VisitId, Opens)> {
        self.repositories
            .navigation
            .timeline
            .steps(dir, |entry| self.place_opens(state, entry, cx))
            .next()
    }

    /// The places Back or Forward leads to, nearest first, named for their
    /// list.
    #[cfg(test)]
    pub(in crate::view) fn navigation_rows(&self, forward: bool, cx: &App) -> Vec<NavigationRow> {
        self.navigation_rows_in(&self.state, forward, cx)
    }

    /// Lists the places Back or Forward leads to in a menu at `at`.
    pub(in crate::view) fn open_navigation_menu(
        &mut self,
        forward: bool,
        at: Point<Pixels>,
        window: &mut Window,
        cx: &mut gpui::Context<Self>,
    ) {
        let state = self.consume_visits_before_input();
        if !self.timeline_actions_allowed(cx) || self.canvas_overlay_shown() {
            return;
        }
        if self.defer_navigation_command(&state, || WindowCommand::Menu { forward, at }) {
            return;
        }
        let rows = self.navigation_rows_in(&state, forward, cx);
        if rows.is_empty() {
            return;
        }
        self.open_popover_at(
            PopoverKind::NavigationMenu {
                forward,
                rows: rows.into(),
            },
            at,
            window,
            cx,
        );
    }

    pub(in crate::view) fn navigate_to_row(
        &mut self,
        forward: bool,
        row: NavigationRow,
        window: &mut Window,
        cx: &mut gpui::Context<Self>,
    ) {
        let state = self.consume_visits_before_input();
        let dir = if forward {
            ViewNavDir::Forward
        } else {
            ViewNavDir::Back
        };
        if !self.timeline_actions_allowed(cx) || self.canvas_overlay_shown() {
            return;
        }
        if self.defer_navigation_command(&state, || WindowCommand::Row {
            forward,
            row: row.clone(),
        }) {
            return;
        }
        let timeline = &self.repositories.navigation.timeline;
        let pending_row = timeline.pending().is_some_and(|pending| {
            pending.target == Some(row.entry)
                && self.place_opens(&state, &pending.entry, cx).is_some()
        });
        let listed = pending_row
            || timeline
                .steps(dir, |entry| self.place_opens(&state, entry, cx))
                .any(|(visit, _)| visit == row.entry);
        if listed {
            self.start_visit(row.entry, None, window, cx);
        } else {
            self.cancel_navigation();
            self.sync_timeline_navigation(cx);
        }
    }

    fn timeline_actions_allowed(&self, cx: &App) -> bool {
        self.shell_action_allowed(super::shell_policy::ShellAction::Repository)
            && self.pending_unsaved_file_edits_prompt.is_none()
            && !self
                .popover_host
                .read(cx)
                .showing_unsaved_file_edits_prompt()
    }

    pub(in crate::view) fn sync_timeline_navigation(&self, cx: &mut gpui::Context<Self>) {
        let available = if self.repositories.navigation.order.branched() {
            [true, false]
        } else {
            [ViewNavDir::Back, ViewNavDir::Forward].map(|dir| self.timeline_step(dir, cx).is_some())
        };
        self.action_bar
            .update(cx, |bar, cx| bar.set_timeline_navigation(available, cx));
    }

    pub(in crate::view) fn cancel_navigation(&mut self) {
        self.repositories.navigation.order.cancel_commands();
        self.interrupt_pending_navigation();
    }

    fn interrupt_pending_navigation(&mut self) {
        self.repositories.navigation.reveal = None;
        self.repositories.navigation.preparation = None;
        self.cancel_store_navigation();
        self.repositories.navigation.timeline.interrupt();
    }

    fn cancel_store_navigation(&mut self) {
        let navigation = &mut self.repositories.navigation;
        navigation.guard = None;
        navigation.store_request = None;
    }

    pub(in crate::view) fn step_timeline(
        &mut self,
        dir: ViewNavDir,
        window: &mut Window,
        cx: &mut gpui::Context<Self>,
    ) {
        let state = self.consume_visits_before_input();
        if !self.timeline_actions_allowed(cx) {
            return;
        }
        if dir == ViewNavDir::Back && self.back_to_search_results(window, cx) {
            return;
        }
        if self.canvas_overlay_shown() {
            if dir == ViewNavDir::Back {
                self.hide_active_canvas_overlay(cx);
            }
            return;
        }
        if self.defer_navigation_command(&state, || WindowCommand::Step(dir)) {
            return;
        }
        if let Some((visit, _)) = self.timeline_step_in(&state, dir, cx) {
            self.start_visit(visit, Some(dir), window, cx);
        }
    }

    fn start_visit(
        &mut self,
        visit: VisitId,
        direction: Option<ViewNavDir>,
        window: &mut Window,
        cx: &mut gpui::Context<Self>,
    ) {
        if self.repositories.navigation.timeline.current_id() == Some(visit)
            && self.repositories.navigation.timeline.pending().is_some()
        {
            self.cancel_navigation();
            self.sync_timeline_navigation(cx);
            return;
        }
        if let Some(pending) = self
            .repositories
            .navigation
            .timeline
            .prepare_existing(visit, direction)
        {
            self.prepare_destination(pending.request, pending.entry, window, cx);
        }
    }

    fn prepare_destination(
        &mut self,
        request: NavRequestId,
        entry: Entry,
        window: &mut Window,
        cx: &mut gpui::Context<Self>,
    ) {
        self.repositories.navigation.reveal = None;
        self.repositories.navigation.preparation = None;
        self.cancel_store_navigation();
        self.repositories.navigation.guard =
            Some(input_order::InputGuard::arm(&self.store, request));
        self.sync_timeline_navigation(cx);
        let Some(repo) = self
            .store
            .snapshot()
            .repos
            .iter()
            .find(|repo| repo_key(repo) == entry.repo)
            .cloned()
        else {
            self.decline_navigation(request, window, cx);
            return;
        };
        let Destination::View { id, place } = entry.destination else {
            self.activate_destination(request, None, cx);
            return;
        };
        let Some(index) = self.repository_view_index(&id) else {
            self.decline_navigation(request, window, cx);
            return;
        };
        if !self.ensure_repository_view(&repo, index, window, cx) {
            self.decline_navigation(request, window, cx);
            return;
        }
        let Some(place) = place else {
            self.activate_destination(request, None, cx);
            return;
        };
        let Some((handler, context)) = self
            .place_handler(index)
            .zip(self.repository_view_context(&repo))
        else {
            self.decline_navigation(request, window, cx);
            return;
        };
        if !(handler.available)(&context, &place, cx) {
            self.decline_navigation(request, window, cx);
            return;
        }
        let (send, receive) = futures::channel::oneshot::channel();
        let decision = PlaceRestore::new(move |decision| {
            let _ = send.send(decision);
        });
        self.repositories.navigation.preparation =
            Some(cx.spawn_in(window, async move |root, cx| {
                let decision = receive.await;
                let _ = root.update_in(cx, |root, window, cx| {
                    if !root
                        .repositories
                        .navigation
                        .timeline
                        .pending()
                        .is_some_and(|p| p.request == request)
                    {
                        return;
                    }
                    if root.input_interrupted() {
                        return;
                    }
                    if !root.timeline_actions_allowed(cx) {
                        root.cancel_navigation();
                        root.sync_timeline_navigation(cx);
                        return;
                    }
                    match decision {
                        Ok(PlaceDecision::Show(show)) => root.activate_destination(
                            request,
                            Some(Presentation::Extension(show)),
                            cx,
                        ),
                        Ok(PlaceDecision::Decline) => root.decline_navigation(request, window, cx),
                        Err(_) => {
                            root.cancel_navigation();
                            root.sync_timeline_navigation(cx);
                        }
                    }
                });
            }));
        super::perf::extension_dispatch();
        let root = cx.weak_entity();
        window.defer(cx, move |window, cx| {
            if root.upgrade().is_some_and(|root| {
                let root = root.read(cx);
                !root.input_interrupted()
                    && root
                        .repositories
                        .navigation
                        .timeline
                        .pending()
                        .is_some_and(|p| p.request == request)
            }) {
                (handler.restore)(context, &place, decision, window, cx);
            }
        });
    }

    fn activate_destination(
        &mut self,
        request: NavRequestId,
        presentation: Option<Presentation>,
        cx: &mut gpui::Context<Self>,
    ) {
        let Some(pending) = self
            .repositories
            .navigation
            .timeline
            .pending()
            .filter(|p| p.request == request)
        else {
            return;
        };
        let (repo_id, lifetime) = pending.entry.repo;
        let target = store_target(&pending.entry.destination);
        let stream_file = pending
            .target
            .and_then(|id| self.repositories.navigation.diff_visits.stream_file(id));
        let origin = self.navigation_origin();
        let guard = self
            .repositories
            .navigation
            .guard
            .get_or_insert_with(|| input_order::InputGuard::arm(&self.store, request));
        let cancellation = guard.token.clone();
        self.store
            .arm_navigation_input(request, cancellation.clone(), origin);
        if cancellation.is_cancelled() {
            return;
        }
        self.store.dispatch(NavigationMsg::Restore {
            request,
            repo_id,
            lifetime,
            target,
            stream_file,
            cancellation,
        });
        self.repositories.navigation.store_request = Some(StoreNavigation {
            request,
            presentation,
        });
        self.sync_timeline_navigation(cx);
    }

    fn input_interrupted(&self) -> bool {
        self.repositories
            .navigation
            .guard
            .as_ref()
            .is_some_and(|guard| guard.token.is_cancelled())
    }

    fn navigation_origin(&self) -> Option<(RepoId, u64, NavigationTarget)> {
        let origin = self.repositories.navigation.timeline.current()?;
        let target = match &origin.destination {
            Destination::History(_) => store_target(&origin.destination),
            Destination::View { .. } => self
                .navigation_snapshot()
                .repos
                .iter()
                .find(|repo| repo_key(repo) == origin.repo)?
                .navigation
                .history_entry()
                .map_or(
                    NavigationTarget::HistoryRoot,
                    NavigationTarget::HistoryEntry,
                ),
        };
        Some((origin.repo.0, origin.repo.1, target))
    }

    fn finish_navigation(
        &mut self,
        request: NavRequestId,
        accepted: bool,
        window: &mut Window,
        cx: &mut gpui::Context<Self>,
    ) {
        if !self
            .repositories
            .navigation
            .store_request
            .as_ref()
            .is_some_and(|work| work.request == request)
        {
            return;
        }
        let Some(pending) = self
            .repositories
            .navigation
            .timeline
            .pending()
            .filter(|p| p.request == request)
            .cloned()
        else {
            return;
        };
        if self.input_interrupted() {
            return;
        }
        if !self.timeline_actions_allowed(cx) {
            self.cancel_navigation();
            self.sync_timeline_navigation(cx);
            return;
        }
        if !accepted {
            self.decline_navigation(request, window, cx);
            return;
        }
        let Some(repo) = self
            .active_repo()
            .filter(|repo| repo_key(repo) == pending.entry.repo)
            .cloned()
        else {
            self.cancel_navigation();
            self.sync_timeline_navigation(cx);
            return;
        };
        let view = match &pending.entry.destination {
            Destination::History(entry)
                if *entry == repo.navigation.history_entry()
                    && store_target(&pending.entry.destination).available_in(&repo) =>
            {
                None
            }
            Destination::History(_) => {
                self.decline_navigation(request, window, cx);
                return;
            }
            Destination::View { id, .. } => {
                let Some(index) = self.repository_view_index(id) else {
                    self.decline_navigation(request, window, cx);
                    return;
                };
                Some(index)
            }
        };
        let input_epoch = self.store.navigation_input_epoch();
        let navigation = &mut self.repositories.navigation;
        if pending
            .target
            .is_some_and(|visit| navigation.timeline.entry(visit) != Some(&pending.entry))
            || !navigation
                .guard
                .take()
                .is_some_and(input_order::InputGuard::claim)
        {
            self.cancel_navigation();
            self.sync_timeline_navigation(cx);
            return;
        }
        let presentation = navigation
            .store_request
            .take()
            .and_then(|work| work.presentation);
        match &presentation {
            Some(Presentation::History(_)) => navigation.timeline.accept_history_jump(request),
            _ => navigation.timeline.accept(request),
        }
        .expect("current request and target");
        if let Destination::View {
            id,
            place: Some(place),
        } = &pending.entry.destination
        {
            self.repositories
                .navigation
                .places
                .insert((pending.entry.repo, id.clone()), place.clone());
        }
        self.repositories.navigation.preparation = None;
        self.show_repository_canvas(cx);
        if let (Destination::History(entry), Some(visit)) =
            (&pending.entry.destination, pending.target)
        {
            self.restore_diff_visit(visit, window, cx);
            self.restore_history_visit(&repo, *entry, window, cx);
        }
        self.select_routed_for_repo(repo, RoutedArea::Main, view, window, cx);
        match presentation {
            Some(Presentation::Extension(show)) => show(window, cx),
            Some(Presentation::History(action)) => {
                let key = pending.entry.repo;
                cx.defer_in(window, move |root, window, cx| {
                    root.consume_visits_before_input();
                    if root.store.navigation_input_epoch() == input_epoch
                        && root.active_repo().map(repo_key) == Some(key)
                        && root.timeline_actions_allowed(cx)
                        && let Some(group) = root
                            .repositories
                            .navigation
                            .timeline
                            .continue_accepted_history(request)
                    {
                        root.apply_history_action(key, action, Some(group), window, cx);
                    } else {
                        root.repositories
                            .navigation
                            .timeline
                            .acknowledge(Some(request));
                    }
                });
            }
            None => {}
        }
        self.sync_timeline_navigation(cx);
        cx.notify();
    }

    /// Hands each contribution back what it kept with the History visit that
    /// Back, Forward or the history menu just showed. Deferred, so state
    /// observers see the arrival first. The visit's own data is kept again
    /// before the handlers run, over whatever an observer kept with it on
    /// arrival from the state it was leaving.
    fn restore_history_visit(
        &self,
        repo: &RepoState,
        entry: Option<NavEntryId>,
        window: &mut Window,
        cx: &mut gpui::Context<Self>,
    ) {
        let key = repo_key(repo);
        let kept = self
            .repositories
            .navigation
            .visit_data
            .borrow()
            .kept(key, entry);
        if kept.is_empty() {
            return;
        }
        let (Some(visit), Some(registry), Some(context)) = (
            self.repositories.navigation.timeline.current_id(),
            super::extension_host::registry(cx),
            self.repository_view_context(repo),
        ) else {
            return;
        };
        let visit_data = Rc::clone(&self.repositories.navigation.visit_data);
        let root = cx.weak_entity();
        window.defer(cx, move |window, cx| {
            for (contribution, data) in &kept {
                visit_data
                    .borrow_mut()
                    .keep(key, entry, contribution.clone(), Rc::clone(data));
            }
            let arrived = root.upgrade().is_some_and(|root| {
                let timeline = &root.read(cx).repositories.navigation.timeline;
                timeline.current_id() == Some(visit) && timeline.pending().is_none()
            });
            if !arrived {
                return;
            }
            for (id, handler) in registry.history_visit_handlers() {
                if let Some((_, data)) = kept.iter().find(|(contribution, _)| contribution == id) {
                    (handler.restore)(context.clone(), data.as_ref(), window, cx);
                }
            }
        });
    }

    fn decline_navigation(
        &mut self,
        request: NavRequestId,
        window: &mut Window,
        cx: &mut gpui::Context<Self>,
    ) {
        let Some(declined) = self.repositories.navigation.timeline.decline(request) else {
            return;
        };
        self.repositories.navigation.preparation = None;
        self.cancel_store_navigation();
        if let (Some(visit), Some(dir)) = (declined.target, declined.direction)
            && let Some(next) = self.next_after(&self.store.snapshot(), visit, dir, cx)
        {
            self.start_visit(next, Some(dir), window, cx);
            return;
        }
        self.sync_timeline_navigation(cx);
    }

    fn next_after(
        &self,
        state: &AppState,
        visit: VisitId,
        dir: ViewNavDir,
        cx: &App,
    ) -> Option<VisitId> {
        self.repositories
            .navigation
            .timeline
            .steps_after(visit, dir, |entry| self.place_opens(state, entry, cx))
            .next()
            .map(|(visit, _)| visit)
    }

    pub(in crate::view) fn navigate_to_view(
        &mut self,
        repository: &gitcomet_extension_api::RepositoryHandle,
        view: Option<usize>,
        place: Option<Place>,
        window: &mut Window,
        cx: &mut gpui::Context<Self>,
    ) {
        let state = self.consume_visits_before_input();
        if !self.timeline_actions_allowed(cx) {
            return;
        }
        let key = (repository.repo_id(), repository.lifetime());
        if place.is_none()
            && self.rendered_active_matches(&state)
            && self.active_repo().map(repo_key) == Some(key)
        {
            self.select_routed_view(RoutedArea::Main, view, window, cx);
            return;
        }
        if self.defer_navigation_command(&state, || WindowCommand::View {
            repository: repository.clone(),
            view,
            place: place.clone(),
        }) {
            return;
        }
        let Some(repo) = self.repository_state(repository) else {
            return;
        };
        let destination = match view {
            Some(view) => {
                let Some(id) = self.repository_view_id(view).cloned() else {
                    return;
                };
                let place = place.or_else(|| {
                    self.repositories
                        .navigation
                        .places
                        .get(&(key, id.clone()))
                        .cloned()
                });
                Destination::View { id, place }
            }
            None => Destination::History(repo.navigation.history_entry()),
        };
        let pending = self.repositories.navigation.timeline.prepare_new(Entry {
            repo: key,
            destination,
        });
        self.prepare_destination(pending.request, pending.entry, window, cx);
    }

    pub(in crate::view) fn apply_place_change(
        &mut self,
        repository: &gitcomet_extension_api::RepositoryHandle,
        view: ContributionId,
        change: PlaceChange,
        cx: &mut gpui::Context<Self>,
    ) {
        self.consume_visits_before_input();
        let Some(repo) = self.repository_state(repository) else {
            return;
        };
        let key = repo_key(repo);
        let visible = self.active_repo().map(repo_key) == Some(key)
            && matches!(self.main_slot(), super::repository_views::MainSlot::View(index)
                if self.repository_view_id(index) == Some(&view));
        let previous = visible.then(|| self.repo_place(repo, repo.navigation.history_entry()));
        let navigation = &mut self.repositories.navigation;
        match change {
            PlaceChange::Visit(place) => {
                let entry = Entry {
                    repo: key,
                    destination: Destination::View {
                        id: view.clone(),
                        place: Some(place.clone()),
                    },
                };
                navigation.timeline.place_visited(&entry);
                navigation.places.insert((key, view), place);
                if let Some(previous) = previous {
                    self.cancel_navigation();
                    self.store
                        .dispatch(self.repositories.navigation.order.enqueue(previous, entry));
                }
            }
            PlaceChange::Update(place) => {
                let preparing = navigation.timeline.pending().is_some_and(|pending|
                    pending.entry.repo == key && matches!(&pending.entry.destination,
                        Destination::View { id, place: Some(target) } if id == &view && target == &place));
                let name_current = visible && !preparing && !navigation.order.branched();
                navigation
                    .order
                    .update_place(key, &view, &place, visible && !preparing);
                navigation
                    .timeline
                    .update_place(key, &view, &place, name_current);
                let owner = (key, view);
                if navigation
                    .places
                    .get(&owner)
                    .map_or(!preparing, |last| *last == place)
                {
                    navigation.places.insert(owner, place);
                }
            }
            PlaceChange::Availability => navigation.timeline.places_changed(key, &view),
        }
        self.sync_timeline_navigation(cx);
    }

    /// Opens an act for a move the host makes to `repo_id`'s History through
    /// several messages, such as revealing a commit from another view or
    /// repository: one step, however many changes it takes. The caller
    /// sends the messages, then [`Self::finish_history_jump`].
    pub(in crate::view) fn begin_history_jump(
        &mut self,
        repo_id: RepoId,
    ) -> Option<gitcomet_state::model::NavRequestId> {
        self.consume_visits_before_input();
        self.cancel_navigation();
        let repo = self.state.repos.iter().find(|repo| repo.id == repo_id)?;
        Some(self.repositories.navigation.timeline.jump_to(Entry {
            repo: repo_key(repo),
            destination: Destination::History(repo.navigation.history_entry()),
        }))
    }

    pub(in crate::view) fn finish_history_jump(
        &self,
        request: Option<gitcomet_state::model::NavRequestId>,
    ) {
        if let Some(request) = request {
            self.store.dispatch(NavigationMsg::Acknowledge { request });
        }
    }

    pub(in crate::view) fn reveal_repository_commit(
        &mut self,
        repository: &gitcomet_extension_api::RepositoryHandle,
        reference: CommitId,
        window: &mut Window,
        cx: &mut gpui::Context<Self>,
    ) {
        self.navigate_to_history(repository, HistoryAction::Reveal(reference), window, cx);
    }

    pub(in crate::view) fn navigate_to_history(
        &mut self,
        repository: &gitcomet_extension_api::RepositoryHandle,
        action: HistoryAction,
        window: &mut Window,
        cx: &mut gpui::Context<Self>,
    ) {
        let state = self.consume_visits_before_input();
        if !self.timeline_actions_allowed(cx) {
            return;
        }
        if self.defer_navigation_command(&state, || WindowCommand::History {
            repository: repository.clone(),
            action: action.clone(),
        }) {
            return;
        }
        let Some(repo) = self.repository_state(repository).cloned() else {
            return;
        };
        self.cancel_navigation();
        let key = repo_key(&repo);
        if self.active_repo().map(repo_key) != Some(key) {
            let pending = self.repositories.navigation.timeline.prepare_new(Entry {
                repo: key,
                destination: Destination::History(repo.navigation.history_entry()),
            });
            self.activate_destination(pending.request, Some(Presentation::History(action)), cx);
            return;
        }
        let group = if self.active_view_target(&repo) != gitcomet_extension_api::ViewTarget::History
        {
            self.begin_history_jump(key.0)
        } else {
            None
        };
        self.show_repository_canvas(cx);
        self.select_repository_view(repository, None, window, cx);
        self.apply_history_action(key, action, group, window, cx);
    }

    fn apply_history_action(
        &mut self,
        repo: RepoKey,
        action: HistoryAction,
        group: Option<NavRequestId>,
        window: &mut Window,
        cx: &mut gpui::Context<Self>,
    ) {
        match action {
            HistoryAction::Reveal(reference) => {
                if let Some(active) = self.active_repo().cloned() {
                    self.select_routed_for_repo(active, RoutedArea::Details, None, window, cx);
                    self.set_details_collapsed(false, cx);
                }
                if let Some(request) = group {
                    self.repositories.navigation.reveal = Some(RevealJump {
                        repo,
                        reference: reference.clone(),
                        request,
                    });
                }
                self.main_pane.update(cx, |pane, cx| {
                    pane.reveal_history_commit(
                        repo.0,
                        reference,
                        Some(gitcomet_core::domain::LogScope::AllBranches),
                        cx,
                    );
                });
            }
            HistoryAction::OpenDiff { target, placement } => {
                if let Some(placement) = placement {
                    self.set_diff_placement(super::DiffPlacement::Side(placement), cx);
                }
                self.store.dispatch(gitcomet_state::msg::Msg::SelectDiff {
                    repo_id: repo.0,
                    target,
                });
            }
        }
        self.finish_history_jump(group);
    }
}

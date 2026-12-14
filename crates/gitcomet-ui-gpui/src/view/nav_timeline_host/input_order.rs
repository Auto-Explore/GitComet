use super::{
    ContributionId, Destination, Entry, GitCometView, NavigationMsg, NavigationRow, Pixels, Place,
    Point, RepoKey, ViewNavDir, Window, repo_key,
};
use gitcomet_core::{domain::CommitId, services::CancellationToken};
use gitcomet_extension_api::RepositoryHandle;
use gitcomet_state::model::{
    AppState, NAV_HISTORY_CAP, NavEntryId, NavInputId, NavigationVisitKind,
};
use gitcomet_state::{model::NavRequestId, store::AppStore};
use std::collections::VecDeque;
use std::{
    any::Any,
    rc::{Rc, Weak},
    sync::Arc,
};

pub(super) struct InputGuard {
    request: NavRequestId,
    pub(super) token: CancellationToken,
    store: Arc<AppStore>,
}

impl InputGuard {
    pub(super) fn arm(store: &Arc<AppStore>, request: NavRequestId) -> Self {
        let token = CancellationToken::new();
        store.arm_navigation_input(request, token.clone(), None);
        Self {
            request,
            token,
            store: Arc::clone(store),
        }
    }

    pub(super) fn claim(self) -> bool {
        self.store.disarm_navigation_input(self.request)
    }
}

impl Drop for InputGuard {
    fn drop(&mut self) {
        self.store.interrupt_navigation_input(self.request);
    }
}

struct LocalVisit {
    id: NavInputId,
    previous: Entry,
    previous_data: Option<Weak<dyn Any>>,
    shown: Entry,
}

impl LocalVisit {
    fn new(id: NavInputId, mut previous: Entry, shown: Entry) -> Self {
        // The older visit or its owner already holds its data. Each queued input
        // keeps only the new extension payload alive.
        let previous_data = match &mut previous.destination {
            Destination::View {
                place: Some(place), ..
            } => place.data.take().map(|data| Rc::downgrade(&data)),
            _ => None,
        };
        Self {
            id,
            previous,
            previous_data,
            shown,
        }
    }

    fn previous_at(&self, history: Option<NavEntryId>) -> Option<Entry> {
        let mut entry = self.previous.clone();
        match &mut entry.destination {
            Destination::History(id) => *id = history,
            Destination::View {
                place: Some(place), ..
            } => {
                if let Some(data) = &self.previous_data {
                    place.data = Some(data.upgrade()?);
                }
            }
            Destination::View { place: None, .. } => {}
        }
        Some(entry)
    }
}

#[derive(Default)]
pub(super) struct InputOrder {
    next: u64,
    queued: VecDeque<LocalVisit>,
    commands: VecDeque<DeferredCommand>,
    received: Option<NavInputId>,
}

struct DeferredCommand {
    input: NavInputId,
    epoch: u64,
    repository: RepoKey,
    command: WindowCommand,
}

pub(super) enum WindowCommand {
    Step(ViewNavDir),
    Menu {
        forward: bool,
        at: Point<Pixels>,
    },
    Row {
        forward: bool,
        row: NavigationRow,
    },
    View {
        repository: RepositoryHandle,
        view: Option<usize>,
        place: Option<Place>,
    },
    Reveal {
        repository: RepositoryHandle,
        reference: CommitId,
    },
    LocalChanges(RepoKey),
}

impl WindowCommand {
    fn target_repository(&self) -> Option<RepoKey> {
        match self {
            Self::View { repository, .. } | Self::Reveal { repository, .. } => {
                Some((repository.repo_id(), repository.lifetime()))
            }
            Self::LocalChanges(repo) => Some(*repo),
            Self::Step(_) | Self::Menu { .. } | Self::Row { .. } => None,
        }
    }
}

impl InputOrder {
    fn next_id(&mut self) -> NavInputId {
        // A new visit clears any commands. While both queues have entries,
        // the oldest outstanding input is therefore a visit.
        if self.queued.len() + self.commands.len() == NAV_HISTORY_CAP {
            if self.queued.is_empty() {
                self.commands.pop_front();
            } else {
                self.queued.pop_front();
            }
        }
        self.next = self
            .next
            .checked_add(1)
            .expect("exhausted window input IDs");
        NavInputId(self.next)
    }

    pub(super) fn enqueue(&mut self, previous: Entry, shown: Entry) -> NavigationMsg {
        self.commands.clear();
        let id = self.next_id();
        let (repo_id, lifetime) = shown.repo;
        self.queued.push_back(LocalVisit::new(id, previous, shown));
        NavigationMsg::WindowVisit {
            input: id,
            repo_id,
            lifetime,
        }
    }

    pub(super) fn branched(&self) -> bool {
        self.queued
            .iter()
            .any(|local| local.previous != local.shown)
    }

    pub(super) fn cancel_commands(&mut self) {
        self.commands.clear();
    }

    pub(super) fn place_at(
        &self,
        repo: RepoKey,
        history: Option<NavEntryId>,
        shown: impl FnOnce() -> Entry,
    ) -> Option<Entry> {
        match self.queued.iter().find(|input| input.previous.repo == repo) {
            Some(input) => input.previous_at(history),
            None => Some(shown()),
        }
    }

    pub(super) fn discard_evicted(&mut self, state: &AppState, seen: u64) -> bool {
        let Some(ack) = state.nav_input_ack else {
            return false;
        };
        self.next = self.next.max(ack.0);
        let visits = state.nav_visits_after(seen);
        if !visits
            .first()
            .is_some_and(|visit| visit.seq > seen.saturating_add(1))
        {
            return false;
        }
        let first = visits.iter().find_map(|visit| match visit.kind {
            NavigationVisitKind::WindowInput(id) => Some(id),
            _ => None,
        });
        let evicted = |id| id <= ack && first.is_none_or(|first| id < first);
        let previous = self.queued.len();
        self.queued.retain(|input| !evicted(input.id));
        self.commands
            .retain(|command| Some(command.input) <= self.received || !evicted(command.input));
        self.queued.len() < previous
    }

    pub(super) fn receive(&mut self, id: NavInputId, history: Option<NavEntryId>) -> Option<Entry> {
        self.received = Some(id);
        while self.queued.front().is_some_and(|input| input.id < id) {
            self.queued.pop_front();
        }
        if self.queued.front()?.id != id {
            return None;
        }
        let mut shown = self.queued.pop_front()?.shown;
        if let Destination::History(entry) = &mut shown.destination {
            *entry = history;
        }
        Some(shown)
    }

    pub(super) fn update_place(
        &mut self,
        repo: RepoKey,
        view: &ContributionId,
        place: &Place,
        visible: bool,
    ) {
        let last = self
            .queued
            .iter()
            .rposition(|input| input.shown.repo == repo);
        for (index, input) in self.queued.iter_mut().enumerate() {
            for (entry, previous) in [(&mut input.previous, true), (&mut input.shown, false)] {
                let name_root = !previous && visible && Some(index) == last;
                if entry.repo == repo
                    && let Destination::View { id, place: saved } = &mut entry.destination
                    && id == view
                    && saved.as_ref().map_or(name_root, |old| old == place)
                {
                    let mut updated = place.clone();
                    if previous {
                        input.previous_data = updated.data.take().map(|data| Rc::downgrade(&data));
                    }
                    *saved = Some(updated);
                }
            }
        }
    }
}

impl GitCometView {
    pub(super) fn rendered_active_matches(&self, state: &AppState) -> bool {
        self.active_repo().map(repo_key) == self.repositories.active.get(state).map(repo_key)
    }

    fn inputs_before(&self, state: &AppState, epoch: u64) -> bool {
        let nav = &self.repositories.navigation;
        !nav.order.queued.is_empty()
            || !nav.order.commands.is_empty()
            || epoch != state.nav_dispatch_ack
            || (self.input_interrupted() && self.state.nav_dispatch_ack != state.nav_dispatch_ack)
            || nav.seen_visit > state.nav_visit_seq
    }

    pub(in crate::view) fn navigation_input_pending(&self, shown: &AppState) -> bool {
        self.repositories.navigation.guard.is_some()
            || self.inputs_before(shown, self.store.navigation_input_epoch())
    }

    pub(super) fn defer_navigation_command(
        &mut self,
        state: &AppState,
        command: impl FnOnce() -> WindowCommand,
    ) -> bool {
        let epoch = self.store.navigation_input_epoch();
        let earlier_input = self.inputs_before(state, epoch);
        if !earlier_input && self.rendered_active_matches(state) {
            return false;
        }
        let command = command();
        let target = command.target_repository();
        if !earlier_input && target.is_none() {
            return false;
        }
        let Some((repo_id, lifetime)) = target.or_else(|| self.active_repo().map(repo_key)) else {
            return false;
        };
        let order = &mut self.repositories.navigation.order;
        let id = order.next_id();
        order.commands.push_back(DeferredCommand {
            input: id,
            epoch,
            repository: (repo_id, lifetime),
            command,
        });
        self.store.dispatch(NavigationMsg::WindowInput {
            input: id,
            repo_id,
            lifetime,
        });
        true
    }

    pub(in crate::view) fn run_ordered_navigation(
        &mut self,
        window: &mut Window,
        cx: &mut gpui::Context<Self>,
    ) {
        let order = &mut self.repositories.navigation.order;
        let Some(last) = order.commands.back() else {
            return;
        };
        if order.received < Some(last.input) || self.state.nav_input_ack < Some(last.input) {
            return;
        }
        let current_epoch = self.store.navigation_input_epoch();
        for deferred in std::mem::take(&mut order.commands) {
            if deferred.epoch != current_epoch
                || !self
                    .state
                    .repos
                    .iter()
                    .any(|repo| repo_key(repo) == deferred.repository)
            {
                continue;
            }
            match deferred.command {
                WindowCommand::Step(dir) => self.step_timeline(dir, window, cx),
                WindowCommand::Menu { forward, at } => {
                    self.open_navigation_menu(forward, at, window, cx)
                }
                WindowCommand::Row { forward, row } => {
                    self.navigate_to_row(forward, row, window, cx)
                }
                WindowCommand::View {
                    repository,
                    view,
                    place,
                } => self.navigate_to_view(&repository, view, place, window, cx),
                WindowCommand::Reveal {
                    repository,
                    reference,
                } => self.reveal_repository_commit(&repository, reference, window, cx),
                WindowCommand::LocalChanges(key) => self.review_local_changes(key.0, window, cx),
            }
        }
    }

    pub(in crate::view) fn defer_review_local_changes(&mut self, repo: RepoKey) -> bool {
        let state = self.consume_visits_before_input();
        self.defer_navigation_command(&state, || WindowCommand::LocalChanges(repo))
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use gitcomet_extension_api::ExtensionId;
    use gitcomet_state::model::{NavigationVisit, RepoId};

    #[test]
    fn queued_visits_release_evicted_payloads_before_any_receipts_arrive() {
        let repo = (RepoId(1), 1);
        let view = ExtensionId::new("com.example.order")
            .unwrap()
            .contribution("page")
            .unwrap();
        let mut order = InputOrder::default();
        let mut previous = Entry {
            repo,
            destination: Destination::History(None),
        };
        let mut payloads = Vec::new();
        for index in 0..=NAV_HISTORY_CAP {
            let place = Place::new(index.to_string(), "page").with_data(index);
            payloads.push(Rc::downgrade(place.data.as_ref().unwrap()));
            let shown = Entry {
                repo,
                destination: Destination::View {
                    id: view.clone(),
                    place: Some(place),
                },
            };
            order.enqueue(previous, shown.clone());
            previous = shown;
        }
        assert!(payloads[0].upgrade().is_none());
        assert_eq!(
            payloads
                .iter()
                .filter(|data| data.strong_count() > 0)
                .count(),
            NAV_HISTORY_CAP
        );
        assert!(order.receive(NavInputId(1), None).is_none());
        let second = order.receive(NavInputId(2), None).unwrap();
        let Destination::View {
            place: Some(recalled),
            ..
        } = second.destination
        else {
            panic!("expected a page")
        };
        assert_eq!(recalled.data::<usize>(), Some(&1));
    }

    #[test]
    fn store_visits_can_evict_the_receipt_of_the_only_local_input() {
        let repo = (RepoId(1), 1);
        let mut order = InputOrder::default();
        let entry = Entry {
            repo,
            destination: Destination::History(None),
        };
        order.enqueue(entry.clone(), entry);
        let state = AppState {
            nav_input_ack: Some(NavInputId(1)),
            nav_visit_seq: 65,
            nav_visits: Arc::new(
                (2..=65)
                    .map(|seq| NavigationVisit {
                        seq,
                        repo_id: repo.0,
                        lifetime: repo.1,
                        entry: None,
                        kind: NavigationVisitKind::History,
                    })
                    .collect(),
            ),
            ..AppState::default()
        };
        order.discard_evicted(&state, 0);
        assert!(order.queued.is_empty());
        assert!(order.receive(NavInputId(1), None).is_none());
    }
}

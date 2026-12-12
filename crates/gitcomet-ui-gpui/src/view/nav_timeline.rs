//! The window's Back/Forward timeline: every place the user has been, across
//! repository tabs and their views, in the order visited.
//!
//! The timeline holds no view state. An entry names a place its owner can
//! open again: an entry of a repository's own global history, or an
//! extension's repository view. The host records a place when the user gets
//! there and opens one when the user steps to it; [`Opens`] is what an entry
//! opens today, which the host answers and the timeline compares.

use super::extension_panels::RepoKey;
use gitcomet_extension_api::ContributionId;
use gitcomet_extension_api::navigation::Place;
use gitcomet_state::model::{NAV_HISTORY_CAP, NavEntryId, NavRequestId, ViewNavDir};
use gpui::SharedString;
use std::ops::Range;

/// Where an entry leads inside its repository.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(in crate::view) enum Destination {
    History(Option<NavEntryId>),
    /// An extension's repository view, at the place it last recorded; `None`
    /// is the view as it is, for one that has recorded no place.
    View {
        id: ContributionId,
        place: Option<Place>,
    },
}

/// One place of the timeline.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(in crate::view) struct Entry {
    pub(in crate::view) repo: RepoKey,
    pub(in crate::view) destination: Destination,
}

/// What an entry opens today. Entries that open the same thing are one step.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(in crate::view) enum Opens {
    History {
        repo: RepoKey,
        entry: Option<NavEntryId>,
        working_tree_root: bool,
    },
    View {
        repo: RepoKey,
        id: ContributionId,
        /// The key of the place shown.
        place: Option<SharedString>,
    },
}

impl Opens {
    fn same_place(&self, other: &Self) -> bool {
        match (self, other) {
            (
                Self::History {
                    repo,
                    working_tree_root: true,
                    ..
                },
                Self::History {
                    repo: other_repo,
                    working_tree_root: true,
                    ..
                },
            ) => repo == other_repo,
            _ => self == other,
        }
    }
}

/// A place Back or Forward leads to, as their list shows it.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(in crate::view) struct NavigationRow {
    /// The timeline entry the row opens.
    pub(in crate::view) entry: VisitId,
    /// The place's name.
    pub(in crate::view) label: SharedString,
    /// Its repository and view.
    pub(in crate::view) context: SharedString,
}

#[derive(Clone, Copy, Debug, Eq, Hash, Ord, PartialEq, PartialOrd)]
pub(in crate::view) struct VisitId(pub(in crate::view) u64);

#[derive(Debug)]
struct Visit {
    id: VisitId,
    entry: Entry,
    declined: bool,
}

impl Visit {
    fn opens(&self, shown: bool, resolve: &impl Fn(&Entry) -> Option<Opens>) -> Option<Opens> {
        if shown {
            return Some(
                self.entry
                    .resolve(resolve)
                    .unwrap_or_else(|| self.entry.as_recorded()),
            );
        }
        if self.declined {
            return None;
        }
        self.entry.resolve(resolve)
    }
}

#[derive(Clone, Debug, Eq, PartialEq)]
pub(in crate::view) struct Pending {
    pub(in crate::view) request: NavRequestId,
    pub(in crate::view) target: Option<VisitId>,
    pub(in crate::view) entry: Entry,
    pub(in crate::view) direction: Option<ViewNavDir>,
}

#[derive(Clone, Copy, Debug)]
struct HistoryJump {
    request: NavRequestId,
    repo: RepoKey,
    origin: Option<VisitId>,
}

impl HistoryJump {
    fn groups(self, entry: &Entry) -> bool {
        self.repo == entry.repo
    }
}

#[derive(Debug, Default)]
pub(in crate::view) struct NavTimeline {
    visits: Vec<Visit>,
    cursor: usize,
    next_visit: u64,
    next_request: u64,
    pending: Option<Pending>,
    accepted_history: Option<(VisitId, HistoryJump)>,
    jump: Option<HistoryJump>,
}

impl Entry {
    fn resolve(&self, opens: &impl Fn(&Entry) -> Option<Opens>) -> Option<Opens> {
        opens(self).filter(|resolved| match (&self.destination, resolved) {
            (Destination::History(expected), Opens::History { repo, entry, .. }) => {
                *repo == self.repo && (expected.is_none() || expected == entry)
            }
            (Destination::History(_), _) => false,
            (Destination::View { .. }, _) => true,
        })
    }

    fn as_recorded(&self) -> Opens {
        match &self.destination {
            Destination::History(entry) => Opens::History {
                repo: self.repo,
                entry: *entry,
                working_tree_root: entry.is_none(),
            },
            Destination::View { id, place } => Opens::View {
                repo: self.repo,
                id: id.clone(),
                place: place.as_ref().map(|place| place.key.clone()),
            },
        }
    }

    fn is_view(&self, repo: RepoKey, view: &ContributionId) -> bool {
        self.repo == repo && matches!(&self.destination, Destination::View { id, .. } if id == view)
    }

    fn refresh_place(
        &mut self,
        repo: RepoKey,
        view: &ContributionId,
        place: &Place,
        name_root: bool,
    ) {
        if self.repo == repo
            && let Destination::View { id, place: old } = &mut self.destination
            && id == view
            && old.as_ref().map_or(name_root, |old| old.key == place.key)
        {
            *old = Some(place.clone());
        }
    }
}

impl NavTimeline {
    fn index_of(&self, visit: VisitId) -> Option<usize> {
        self.visits
            .binary_search_by_key(&visit, |visit| visit.id)
            .ok()
    }

    pub(in crate::view) fn entry(&self, visit: VisitId) -> Option<&Entry> {
        Some(&self.visits[self.index_of(visit)?].entry)
    }

    pub(in crate::view) fn current(&self) -> Option<&Entry> {
        self.visits.get(self.cursor).map(|visit| &visit.entry)
    }

    pub(in crate::view) fn current_id(&self) -> Option<VisitId> {
        self.visits.get(self.cursor).map(|visit| visit.id)
    }

    pub(in crate::view) fn pending(&self) -> Option<&Pending> {
        self.pending.as_ref()
    }

    fn mint_request(&mut self) -> NavRequestId {
        self.next_request = self
            .next_request
            .checked_add(1)
            .expect("exhausted window request IDs");
        NavRequestId(self.next_request)
    }

    fn push(&mut self, entry: Entry) {
        self.next_visit = self
            .next_visit
            .checked_add(1)
            .expect("exhausted window visit IDs");
        self.visits.truncate(self.cursor + 1);
        self.visits.push(Visit {
            id: VisitId(self.next_visit),
            entry,
            declined: false,
        });
        if self.visits.len() > NAV_HISTORY_CAP {
            self.visits.remove(0);
        }
        self.cursor = self.visits.len() - 1;
    }

    pub(in crate::view) fn prepare_existing(
        &mut self,
        visit: VisitId,
        direction: Option<ViewNavDir>,
    ) -> Option<Pending> {
        let index = self.index_of(visit)?;
        if self.is_current_stop(index) {
            self.cancel_pending();
            return None;
        }
        if let Some(pending) = &mut self.pending
            && pending.target == Some(visit)
        {
            pending.direction = direction;
            return None;
        }
        let target = &self.visits[index];
        if target.declined {
            return None;
        }
        let entry = target.entry.clone();
        Some(self.prepare(Some(visit), entry, direction))
    }

    pub(in crate::view) fn prepare_new(&mut self, entry: Entry) -> Pending {
        self.prepare(None, entry, None)
    }

    fn prepare(
        &mut self,
        target: Option<VisitId>,
        entry: Entry,
        direction: Option<ViewNavDir>,
    ) -> Pending {
        self.interrupt();
        let pending = Pending {
            request: self.mint_request(),
            target,
            entry,
            direction,
        };
        self.pending = Some(pending.clone());
        pending
    }

    pub(in crate::view) fn cancel_pending(&mut self) -> Option<Pending> {
        self.pending.take()
    }

    pub(in crate::view) fn interrupt(&mut self) {
        self.cancel_pending();
        self.accepted_history = None;
        self.jump = None;
    }

    pub(in crate::view) fn accept(&mut self, request: NavRequestId) -> Option<Pending> {
        let pending = self.pending.take_if(|pending| pending.request == request)?;
        if let Some(visit) = pending.target {
            let index = self.index_of(visit)?;
            if self.visits[index].entry != pending.entry {
                return None;
            }
            self.cursor = index;
        } else {
            self.record(pending.entry.clone());
        }
        Some(pending)
    }

    pub(in crate::view) fn decline(&mut self, request: NavRequestId) -> Option<Pending> {
        let pending = self.pending.take_if(|pending| pending.request == request)?;
        if let Some(visit) = pending.target {
            let index = self.index_of(visit)?;
            self.visits[index].declined = true;
        }
        Some(pending)
    }

    pub(in crate::view) fn place_visited(&mut self, entry: &Entry) {
        for visit in &mut self.visits {
            if &visit.entry == entry {
                visit.declined = false;
            }
        }
    }

    pub(in crate::view) fn places_changed(&mut self, repo: RepoKey, view: &ContributionId) {
        for visit in &mut self.visits {
            if visit.entry.is_view(repo, view) {
                visit.declined = false;
            }
        }
    }

    pub(in crate::view) fn bind_initial_history(&mut self, repo: RepoKey, id: NavEntryId) {
        let visits = self.visits.iter_mut().map(|visit| &mut visit.entry);
        let pending = self.pending.as_mut().map(|pending| &mut pending.entry);
        for entry in visits.chain(pending) {
            if entry.repo == repo && matches!(entry.destination, Destination::History(None)) {
                entry.destination = Destination::History(Some(id));
            }
        }
    }

    /// `repo`'s History rewrote steps in place: the visits naming one, and a
    /// request heading for one, continue at the entry `replacement` names.
    pub(in crate::view) fn follow_replacements(
        &mut self,
        repo: RepoKey,
        replacement: impl Fn(NavEntryId) -> Option<NavEntryId>,
    ) {
        let follow = |entry: &mut Entry| {
            if entry.repo != repo {
                return false;
            }
            let Destination::History(Some(id)) = entry.destination else {
                return false;
            };
            let Some(to) = replacement(id) else {
                return false;
            };
            entry.destination = Destination::History(Some(to));
            true
        };
        let mut followed = false;
        for visit in &mut self.visits {
            if follow(&mut visit.entry) {
                visit.declined = false;
                followed = true;
            }
        }
        if let Some(pending) = &mut self.pending {
            followed |= follow(&mut pending.entry);
        }
        if followed {
            self.cancel_redundant_target();
        }
    }

    pub(in crate::view) fn update_place(
        &mut self,
        repo: RepoKey,
        view: &ContributionId,
        place: &Place,
        name_current_root: bool,
    ) {
        for (index, visit) in self.visits.iter_mut().enumerate() {
            visit
                .entry
                .refresh_place(repo, view, place, name_current_root && index == self.cursor);
        }
        if let Some(pending) = &mut self.pending {
            pending
                .entry
                .refresh_place(repo, view, place, pending.target.is_none());
        }
        self.cancel_redundant_target();
    }

    fn replace_current(&mut self, entry: Entry) {
        let current = &mut self.visits[self.cursor];
        if current.entry != entry {
            current.declined = false;
        }
        current.entry = entry;
        if let Some(previous) = self.cursor.checked_sub(1)
            && self
                .jump
                .is_some_and(|jump| jump.origin == Some(self.visits[previous].id))
            && self.visits[previous].entry == self.visits[self.cursor].entry
        {
            let landed = self.visits.remove(self.cursor);
            self.cursor = previous;
            self.visits[previous].entry = landed.entry;
        }
        self.cancel_redundant_target();
    }

    pub(in crate::view) fn record(&mut self, entry: Entry) {
        self.cancel_pending();
        self.accepted_history = None;
        self.jump = self.jump.filter(|jump| jump.groups(&entry));
        if self.current() == Some(&entry) {
            self.visits[self.cursor].entry = entry;
        } else if self
            .jump
            .is_some_and(|jump| jump.origin != self.current_id())
        {
            self.replace_current(entry);
        } else {
            self.push(entry);
        }
    }

    pub(in crate::view) fn rewrite_current(&mut self, entry: Entry) {
        match self.current() {
            None => self.record(entry),
            Some(current) if current.repo != entry.repo => {}
            Some(_) if self.jump.is_some_and(|jump| jump.groups(&entry)) => self.record(entry),
            Some(_) => {
                self.jump = None;
                self.replace_current(entry);
            }
        }
    }

    pub(in crate::view) fn jump_to(&mut self, entry: Entry) -> NavRequestId {
        self.jump = None;
        let jump = HistoryJump {
            request: self.mint_request(),
            repo: entry.repo,
            origin: self.current_id(),
        };
        self.record(entry);
        self.jump = Some(jump);
        jump.request
    }

    pub(in crate::view) fn accept_history_reveal(
        &mut self,
        request: NavRequestId,
    ) -> Option<Pending> {
        let pending = self.pending()?;
        if pending.target.is_some() || !matches!(pending.entry.destination, Destination::History(_))
        {
            return None;
        }
        let origin = self.current_id();
        let pending = self.accept(request)?;
        let jump = HistoryJump {
            request,
            repo: pending.entry.repo,
            origin,
        };
        self.accepted_history = Some((self.current_id()?, jump));
        Some(pending)
    }

    pub(in crate::view) fn continue_accepted_history(
        &mut self,
        request: NavRequestId,
    ) -> Option<NavRequestId> {
        let (landing, jump) = self
            .accepted_history
            .take_if(|(_, jump)| jump.request == request)?;
        let current = self.visits.get(self.cursor)?;
        if current.id != landing || !matches!(current.entry.destination, Destination::History(_)) {
            return None;
        }
        self.jump = Some(jump);
        Some(request)
    }

    pub(in crate::view) fn acknowledge(&mut self, handled: Option<NavRequestId>) {
        self.jump = self.jump.filter(|jump| Some(jump.request) > handled);
        self.accepted_history = self
            .accepted_history
            .filter(|(_, jump)| Some(jump.request) > handled);
    }

    fn is_current_stop(&self, index: usize) -> bool {
        let current = &self.visits[self.cursor].entry;
        self.visits[index.min(self.cursor)..=index.max(self.cursor)]
            .iter()
            .all(|visit| &visit.entry == current)
    }

    fn cancel_redundant_target(&mut self) {
        if let Some(target) = self.pending().and_then(|pending| pending.target)
            && self
                .index_of(target)
                .is_none_or(|index| self.is_current_stop(index))
        {
            self.cancel_pending();
        }
    }

    pub(in crate::view) fn retain_repos(&mut self, open: impl Fn(RepoKey) -> bool) {
        self.jump = self.jump.filter(|jump| open(jump.repo));
        if self
            .pending
            .as_ref()
            .is_some_and(|pending| !open(pending.entry.repo))
        {
            self.cancel_pending();
        }
        let Some(current) = self.current_id() else {
            return;
        };
        let len = self.visits.len();
        self.visits.retain(|visit| open(visit.entry.repo));
        if self.visits.len() == len {
            return;
        }
        self.cursor = self
            .visits
            .partition_point(|visit| visit.id <= current)
            .saturating_sub(1);
        if self.current_id() != Some(current) {
            self.interrupt();
        } else {
            self.cancel_redundant_target();
        }
    }

    pub(in crate::view) fn steps<'a>(
        &'a self,
        dir: ViewNavDir,
        opens: impl Fn(&Entry) -> Option<Opens> + 'a,
    ) -> impl Iterator<Item = (VisitId, Opens)> + 'a {
        let (range, last) = match self.pending() {
            Some(Pending {
                target: Some(visit),
                ..
            }) => self.after_visit(*visit, dir, &opens),
            Some(Pending {
                target: None,
                entry,
                ..
            }) if self.current() != Some(entry) => {
                let range = match dir {
                    ViewNavDir::Back => 0..(self.cursor + 1).min(self.visits.len()),
                    ViewNavDir::Forward => 0..0,
                };
                (range, entry.resolve(&opens))
            }
            _ => (
                self.range_after(self.cursor, dir),
                self.visits
                    .get(self.cursor)
                    .and_then(|visit| visit.opens(true, &opens)),
            ),
        };
        self.distinct_steps(range, dir, last, opens)
    }

    pub(in crate::view) fn steps_after<'a>(
        &'a self,
        visit: VisitId,
        dir: ViewNavDir,
        opens: impl Fn(&Entry) -> Option<Opens> + 'a,
    ) -> impl Iterator<Item = (VisitId, Opens)> + 'a {
        let (range, last) = self.after_visit(visit, dir, &opens);
        self.distinct_steps(range, dir, last, opens)
    }

    fn after_visit(
        &self,
        visit: VisitId,
        dir: ViewNavDir,
        opens: &impl Fn(&Entry) -> Option<Opens>,
    ) -> (Range<usize>, Option<Opens>) {
        let Some(index) = self.index_of(visit) else {
            return (0..0, None);
        };
        let current = self.visits[self.cursor].id;
        let available = |visit: &Visit| visit.opens(visit.id == current, opens);
        let last = match dir {
            ViewNavDir::Back => self.visits[index..].iter().find_map(available),
            ViewNavDir::Forward => self.visits[..=index].iter().rev().find_map(available),
        };
        (self.range_after(index, dir), last)
    }

    fn range_after(&self, index: usize, dir: ViewNavDir) -> Range<usize> {
        match dir {
            ViewNavDir::Back => 0..index,
            ViewNavDir::Forward => (index + 1).min(self.visits.len())..self.visits.len(),
        }
    }

    fn distinct_steps<'a>(
        &'a self,
        range: Range<usize>,
        dir: ViewNavDir,
        mut last: Option<Opens>,
        opens: impl Fn(&Entry) -> Option<Opens> + 'a,
    ) -> impl Iterator<Item = (VisitId, Opens)> + 'a {
        let current = self.current_id().filter(|_| range.contains(&self.cursor));
        let mut visits = self.visits[range].iter();
        let mut resolved = std::iter::from_fn(move || match dir {
            ViewNavDir::Back => visits.next_back(),
            ViewNavDir::Forward => visits.next(),
        })
        .filter_map(move |visit| Some((visit.id, visit.opens(Some(visit.id) == current, &opens)?)))
        .peekable();
        let mut approaching = current;
        std::iter::from_fn(move || {
            loop {
                let (mut visit, here) = resolved.next()?;
                if let Some(committed) = approaching {
                    while visit != committed
                        && let Some((equal, _)) =
                            resolved.next_if(|(_, next)| next.same_place(&here))
                    {
                        if equal == committed {
                            visit = committed;
                        }
                    }
                    if visit == committed {
                        approaching = None;
                    }
                }
                if Some(visit) != current
                    && last.as_ref().is_some_and(|last| last.same_place(&here))
                {
                    continue;
                }
                last = Some(here.clone());
                return Some((visit, here));
            }
        })
    }
}

#[cfg(test)]
mod tests;

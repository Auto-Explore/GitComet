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
use gitcomet_extension_api::navigation::{Place, PlaceRestoreWatch};
use gitcomet_state::model::{NAV_HISTORY_CAP, NavEntryId, NavRequestId, ViewNavDir};
use gpui::SharedString;

/// Where an entry leads inside its repository.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(in crate::view) enum Destination {
    /// An entry of the repository's global history; `None` is the tab as it
    /// is, which is also what an entry the history dropped opens.
    History(Option<NavEntryId>),
    /// An extension's repository view, at the place it last recorded; `None`
    /// is the view as it is, for one that has recorded no place.
    View {
        id: ContributionId,
        place: Option<Place>,
    },
}

impl Destination {
    /// Whether `self` is a view shown before it recorded a place, and
    /// `other` that view's first place: the same visit, now named.
    fn awaits_place_of(&self, other: &Self) -> bool {
        match (self, other) {
            (
                Self::View { id, place: None },
                Self::View {
                    id: named,
                    place: Some(_),
                },
            ) => id == named,
            _ => false,
        }
    }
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
    },
    View {
        repo: RepoKey,
        id: ContributionId,
        /// The key of the place shown.
        place: Option<SharedString>,
    },
}

/// A place Back or Forward leads to, as their list shows it.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(in crate::view) struct NavigationRow {
    /// The timeline entry the row opens.
    pub(in crate::view) entry: usize,
    /// The place's name.
    pub(in crate::view) label: SharedString,
    /// Its repository and view.
    pub(in crate::view) context: SharedString,
}

/// A move the host started that reaches the timeline as several
/// observations: what is recorded while it is open is where the move landed,
/// not a step after it.
#[derive(Debug)]
struct Act {
    repo: RepoKey,
    /// Acknowledged by the store once it has handled the move's messages;
    /// `None` once it has.
    request: Option<NavRequestId>,
    /// A view still showing the place the move asked it for.
    restore: Option<PlaceRestoreWatch>,
}

impl Act {
    fn open(&self) -> bool {
        self.request.is_some()
            || self
                .restore
                .as_ref()
                .is_some_and(PlaceRestoreWatch::pending)
    }
}

#[derive(Debug, Default)]
pub(in crate::view) struct NavTimeline {
    entries: Vec<Entry>,
    cursor: usize,
    act: Option<Act>,
    next_request: u64,
}

impl NavTimeline {
    pub(in crate::view) fn entry(&self, index: usize) -> Option<&Entry> {
        self.entries.get(index)
    }

    pub(in crate::view) fn current(&self) -> Option<&Entry> {
        self.entries.get(self.cursor)
    }

    /// Closes an act nothing holds open any more, joining the entry it
    /// landed on with an equal one before it.
    fn settle(&mut self) {
        if self.act.as_ref().is_none_or(Act::open) {
            return;
        }
        self.act = None;
        if self.cursor > 0 && self.entries[self.cursor - 1] == self.entries[self.cursor] {
            self.entries.remove(self.cursor);
            self.cursor -= 1;
        }
    }

    /// The user is at `entry`: a new step that drops what was ahead, unless
    /// it is the place already current or a move is still landing.
    pub(in crate::view) fn record(&mut self, entry: Entry) {
        self.settle();
        match self.entries.get_mut(self.cursor) {
            Some(current)
                if self.act.is_some()
                    || *current == entry
                    || (current.repo == entry.repo
                        && current.destination.awaits_place_of(&entry.destination)) =>
            {
                *current = entry
            }
            _ => self.push(entry),
        }
    }

    /// The place the user is at is now `entry`, with no step taken: the
    /// current entry, while it is of `entry`'s repository, is rewritten.
    pub(in crate::view) fn rewrite_current(&mut self, entry: Entry) {
        match self.entries.get_mut(self.cursor) {
            Some(current) if current.repo == entry.repo => *current = entry,
            Some(_) => {}
            None => self.record(entry),
        }
    }

    /// Moves to entry `index` at once and opens an act for the messages that
    /// take the window there; the request is the one to acknowledge after
    /// them.
    pub(in crate::view) fn go_to(&mut self, index: usize) -> Option<NavRequestId> {
        let repo = self.entries.get(index)?.repo;
        self.cursor = index;
        Some(self.open_act(repo))
    }

    /// Adds `entry` as a step at once and opens an act for the messages
    /// that take the window there. The step is added even from a place equal
    /// to it, since those messages may make a step of their own that then
    /// lands on it; one that stays equal is joined when the act closes.
    pub(in crate::view) fn jump_to(&mut self, entry: Entry) -> NavRequestId {
        let repo = entry.repo;
        self.act = None;
        self.push(entry);
        self.open_act(repo)
    }

    fn push(&mut self, entry: Entry) {
        self.entries.truncate(self.cursor + 1);
        self.entries.push(entry);
        if self.entries.len() > NAV_HISTORY_CAP {
            let overflow = self.entries.len() - NAV_HISTORY_CAP;
            self.entries.drain(0..overflow);
        }
        self.cursor = self.entries.len() - 1;
    }

    fn open_act(&mut self, repo: RepoKey) -> NavRequestId {
        self.next_request += 1;
        let request = NavRequestId(self.next_request);
        self.act = Some(Act {
            repo,
            request: Some(request),
            restore: None,
        });
        request
    }

    /// Keeps the open act open while a view shows the place it was asked
    /// for.
    pub(in crate::view) fn hold(&mut self, restore: PlaceRestoreWatch) {
        if let Some(act) = &mut self.act {
            act.restore = Some(restore);
        }
    }

    /// The store has handled every message sent before `handled`.
    pub(in crate::view) fn acknowledge(&mut self, handled: Option<NavRequestId>) {
        if let Some(act) = &mut self.act
            && act.request.is_some_and(|request| handled >= Some(request))
        {
            act.request = None;
        }
        self.settle();
    }

    /// Drops the entries of repositories no longer open. The cursor stays on
    /// its entry, or moves to the nearest one before it.
    pub(in crate::view) fn retain_repos(&mut self, open: impl Fn(RepoKey) -> bool) {
        if self.act.as_ref().is_some_and(|act| !open(act.repo)) {
            self.act = None;
        }
        if self.entries.iter().all(|entry| open(entry.repo)) {
            return;
        }
        let mut kept: Vec<Entry> = Vec::with_capacity(self.entries.len());
        let mut cursor = 0;
        for (index, entry) in std::mem::take(&mut self.entries).into_iter().enumerate() {
            if !open(entry.repo) {
                continue;
            }
            if kept.last() != Some(&entry) {
                kept.push(entry);
            }
            if index <= self.cursor {
                cursor = kept.len() - 1;
            }
        }
        self.entries = kept;
        self.cursor = cursor;
    }

    /// The entries Back or Forward leads to, nearest first: each entry that
    /// opens, once per run of entries that open the same thing, the place the
    /// user is at included.
    pub(in crate::view) fn steps<'a>(
        &'a self,
        dir: ViewNavDir,
        opens: impl Fn(&Entry) -> Option<Opens> + 'a,
    ) -> impl Iterator<Item = (usize, Opens)> + 'a {
        let indices: Box<dyn Iterator<Item = usize>> = match dir {
            ViewNavDir::Back => Box::new((0..self.cursor.min(self.entries.len())).rev()),
            ViewNavDir::Forward => Box::new(self.cursor + 1..self.entries.len()),
        };
        let mut last = self.current().and_then(&opens);
        indices.filter_map(move |index| {
            let here = opens(&self.entries[index])?;
            if last.as_ref() == Some(&here) {
                return None;
            }
            last = Some(here.clone());
            Some((index, here))
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use gitcomet_state::model::{NavStack, RepoId};

    const A: RepoKey = (RepoId(1), 1);
    const B: RepoKey = (RepoId(2), 1);

    /// Ids of a history's entries, oldest first.
    fn history_ids(count: usize) -> Vec<NavEntryId> {
        let mut stack = NavStack::<usize>::default();
        (0..count)
            .map(|entry| {
                stack.record(entry);
                stack.current_id().expect("a recorded entry has an id")
            })
            .collect()
    }

    fn history(repo: RepoKey, id: NavEntryId) -> Entry {
        Entry {
            repo,
            destination: Destination::History(Some(id)),
        }
    }

    fn view(repo: RepoKey, local: &'static str) -> Entry {
        Entry {
            repo,
            destination: Destination::View {
                id: gitcomet_extension_api::ExtensionId::new("com.example.timeline")
                    .unwrap()
                    .contribution(local)
                    .unwrap(),
                place: None,
            },
        }
    }

    fn view_at(repo: RepoKey, local: &'static str, place: &'static str) -> Entry {
        let mut entry = view(repo, local);
        if let Destination::View { place: at, .. } = &mut entry.destination {
            *at = Some(Place::new(place, place));
        }
        entry
    }

    /// Every entry opens, as itself.
    fn as_recorded(entry: &Entry) -> Option<Opens> {
        Some(match &entry.destination {
            Destination::History(id) => Opens::History {
                repo: entry.repo,
                entry: *id,
            },
            Destination::View { id, place } => Opens::View {
                repo: entry.repo,
                id: id.clone(),
                place: place.as_ref().map(|place| place.key.clone()),
            },
        })
    }

    fn back(timeline: &NavTimeline) -> Vec<usize> {
        timeline
            .steps(ViewNavDir::Back, as_recorded)
            .map(|(index, _)| index)
            .collect()
    }

    fn forward(timeline: &NavTimeline) -> Vec<usize> {
        timeline
            .steps(ViewNavDir::Forward, as_recorded)
            .map(|(index, _)| index)
            .collect()
    }

    fn timeline_of(entries: impl IntoIterator<Item = Entry>) -> NavTimeline {
        let mut timeline = NavTimeline::default();
        for entry in entries {
            timeline.record(entry);
        }
        timeline
    }

    #[test]
    fn test_record_adds_a_step_and_collapses_a_repeat() {
        let ids = history_ids(2);
        let mut timeline = timeline_of([history(A, ids[0]), history(B, ids[0])]);
        timeline.record(history(B, ids[0]));
        assert_eq!(back(&timeline), [0]);
        timeline.record(history(B, ids[1]));
        assert_eq!(back(&timeline), [1, 0]);
        assert_eq!(timeline.current(), Some(&history(B, ids[1])));
    }

    #[test]
    fn test_record_after_stepping_back_drops_what_was_ahead() {
        let ids = history_ids(3);
        let mut timeline = timeline_of(ids.iter().map(|id| history(A, *id)));
        timeline.go_to(0);
        timeline.acknowledge(Some(NavRequestId(1)));
        assert_eq!(forward(&timeline), [1, 2]);

        timeline.record(view(A, "review"));
        assert_eq!(forward(&timeline), [] as [usize; 0]);
        assert_eq!(back(&timeline), [0]);
    }

    #[test]
    fn test_record_caps_the_timeline_at_the_oldest_end() {
        let ids = history_ids(NAV_HISTORY_CAP + 3);
        let timeline = timeline_of(ids.iter().map(|id| history(A, *id)));
        assert_eq!(back(&timeline).len(), NAV_HISTORY_CAP - 1);
        assert_eq!(
            timeline.entries.first(),
            Some(&history(A, ids[3])),
            "the oldest entries are the ones dropped"
        );
        assert_eq!(timeline.current(), Some(&history(A, *ids.last().unwrap())));
    }

    #[test]
    fn test_record_while_an_act_is_open_replaces_the_place_it_moved_to() {
        let ids = history_ids(3);
        let mut timeline = timeline_of(ids.iter().map(|id| history(A, *id)));
        let request = timeline.go_to(1).expect("the entry exists");

        // What the move's messages change lands on the entry moved to.
        timeline.record(history(B, ids[0]));
        assert_eq!(timeline.current(), Some(&history(B, ids[0])));
        assert_eq!(forward(&timeline), [2], "Forward survives the move");

        // An older acknowledgement leaves the act open.
        timeline.acknowledge(None);
        timeline.record(view(B, "review"));
        assert_eq!(forward(&timeline), [2]);

        timeline.acknowledge(Some(request));
        timeline.record(history(B, ids[1]));
        assert_eq!(forward(&timeline), [] as [usize; 0]);
        assert_eq!(back(&timeline), [1, 0]);
    }

    #[test]
    fn test_jump_to_is_one_step_however_many_observations_follow() {
        let ids = history_ids(2);
        let mut timeline = timeline_of([view(A, "explore")]);
        let request = timeline.jump_to(history(A, ids[0]));
        timeline.record(history(B, ids[0]));
        timeline.record(history(B, ids[1]));
        timeline.acknowledge(Some(request));

        assert_eq!(timeline.current(), Some(&history(B, ids[1])));
        assert_eq!(back(&timeline), [0]);
    }

    #[test]
    fn test_jump_to_a_place_equal_to_the_current_one_keeps_a_step_made_on_the_way() {
        let ids = history_ids(2);
        let mut timeline = timeline_of([view(A, "explore"), history(A, ids[0])]);
        let request = timeline.jump_to(history(A, ids[0]));
        timeline.record(history(A, ids[1]));
        timeline.acknowledge(Some(request));
        assert_eq!(back(&timeline), [1, 0], "Back returns to the place left");

        // A jump that changes nothing leaves no second entry.
        let request = timeline.jump_to(history(A, ids[1]));
        timeline.acknowledge(Some(request));
        assert_eq!(back(&timeline), [1, 0]);
        assert_eq!(timeline.current(), Some(&history(A, ids[1])));
    }

    #[test]
    fn test_a_views_first_place_names_the_visit_and_later_ones_are_steps() {
        let ids = history_ids(1);
        let mut timeline = timeline_of([history(A, ids[0]), view(A, "review")]);
        timeline.record(view_at(A, "review", "pull/7"));
        assert_eq!(
            back(&timeline),
            [0],
            "the visit and its first place are one"
        );

        timeline.record(view_at(A, "review", "pull/7"));
        assert_eq!(back(&timeline), [0], "the same key is the same place");
        timeline.record(view_at(A, "review", "pull/8"));
        assert_eq!(back(&timeline), [1, 0]);

        // Another view's place does not name this visit.
        timeline.record(view(A, "explore"));
        timeline.record(view_at(A, "review", "pull/9"));
        assert_eq!(back(&timeline), [3, 2, 1, 0]);
    }

    #[test]
    fn test_places_recorded_during_a_restore_replace_the_place_restored() {
        let mut timeline = timeline_of([
            view_at(A, "review", "pull/7"),
            view_at(A, "review", "pull/8"),
            view_at(A, "review", "pull/9"),
        ]);
        let request = timeline.go_to(1).expect("the entry exists");
        let (restore, watch) = gitcomet_extension_api::PlaceRestore::begin();
        timeline.hold(watch);
        timeline.acknowledge(Some(request));

        // The view loads, then lands beside the place asked for.
        timeline.record(view_at(A, "review", "pull/8b"));
        assert_eq!(timeline.current(), Some(&view_at(A, "review", "pull/8b")));
        assert_eq!(forward(&timeline), [2], "Forward survives the restore");

        drop(restore);
        timeline.record(view_at(A, "review", "pull/10"));
        assert_eq!(forward(&timeline), [] as [usize; 0]);
        assert_eq!(back(&timeline), [1, 0]);
    }

    #[test]
    fn test_a_later_acknowledgement_closes_an_earlier_act() {
        let ids = history_ids(2);
        let mut timeline = timeline_of(ids.iter().map(|id| history(A, *id)));
        let request = timeline.go_to(0).expect("the entry exists");
        timeline.acknowledge(Some(NavRequestId(request.0 + 5)));
        timeline.record(view(A, "review"));
        assert_eq!(back(&timeline), [0], "the record is a step again");
    }

    #[test]
    fn test_rewrite_current_changes_the_place_without_a_step() {
        let ids = history_ids(3);
        let mut timeline = timeline_of([history(A, ids[0]), history(A, ids[1])]);
        timeline.rewrite_current(history(A, ids[2]));
        assert_eq!(timeline.current(), Some(&history(A, ids[2])));
        assert_eq!(back(&timeline), [0]);

        timeline.rewrite_current(history(B, ids[0]));
        assert_eq!(
            timeline.current(),
            Some(&history(A, ids[2])),
            "another repository's place is not this entry's"
        );
    }

    #[test]
    fn test_steps_skip_entries_that_do_not_open() {
        let ids = history_ids(1);
        let timeline = timeline_of([
            history(A, ids[0]),
            view(B, "gone"),
            view(A, "review"),
            history(B, ids[0]),
        ]);
        let registered = |entry: &Entry| {
            as_recorded(entry)
                .filter(|opens| !matches!(opens, Opens::View { id, .. } if id.local() == "gone"))
        };
        let steps: Vec<usize> = timeline
            .steps(ViewNavDir::Back, registered)
            .map(|(index, _)| index)
            .collect();
        assert_eq!(steps, [2, 0]);
    }

    #[test]
    fn test_steps_take_entries_that_open_the_same_thing_as_one() {
        let ids = history_ids(4);
        let timeline = timeline_of([
            history(B, ids[0]),
            history(A, ids[0]),
            history(A, ids[1]),
            view(A, "review"),
            history(A, ids[2]),
            history(A, ids[3]),
        ]);
        // A's history kept only its newest entry: every older one opens the
        // tab as it is.
        let dropped = |entry: &Entry| {
            Some(match as_recorded(entry)? {
                Opens::History { repo, .. } if repo == A => Opens::History {
                    repo,
                    entry: Some(ids[3]),
                },
                opens => opens,
            })
        };
        let steps: Vec<usize> = timeline
            .steps(ViewNavDir::Back, dropped)
            .map(|(index, _)| index)
            .collect();
        assert_eq!(
            steps,
            [3, 2, 0],
            "the entry beside the current place opens what is shown; the two before the view are one step"
        );
    }

    #[test]
    fn test_retain_repos_drops_a_closed_tabs_entries_and_keeps_the_cursor() {
        let ids = history_ids(2);
        let mut timeline = timeline_of([
            history(A, ids[0]),
            history(B, ids[0]),
            history(A, ids[1]),
            history(B, ids[1]),
        ]);
        timeline.go_to(2);
        timeline.acknowledge(Some(NavRequestId(1)));

        timeline.retain_repos(|repo| repo == A);
        assert_eq!(timeline.current(), Some(&history(A, ids[1])));
        assert_eq!(back(&timeline), [0]);
        assert_eq!(forward(&timeline), [] as [usize; 0]);
    }

    #[test]
    fn test_retain_repos_moves_the_cursor_off_a_closed_tab_and_joins_equal_neighbours() {
        let ids = history_ids(1);
        let mut timeline = timeline_of([
            history(A, ids[0]),
            history(B, ids[0]),
            history(A, ids[0]),
            history(B, ids[0]),
        ]);
        timeline.retain_repos(|repo| repo == A);
        assert_eq!(timeline.current(), Some(&history(A, ids[0])));
        assert_eq!(back(&timeline), [] as [usize; 0], "the two entries are one");
    }

    #[test]
    fn test_retain_repos_closes_the_act_of_a_closed_tab() {
        let ids = history_ids(2);
        let mut timeline = timeline_of([history(A, ids[0]), history(B, ids[0])]);
        timeline.go_to(1);
        timeline.retain_repos(|repo| repo == A);
        timeline.record(history(A, ids[1]));
        assert_eq!(back(&timeline), [0], "the record is a step again");
    }
}

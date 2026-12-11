//! What extensions keep with History visits: opaque data per repository,
//! History entry and contribution. It follows its entry when History rewrites
//! the step in place, and goes once History drops the entry.

use super::super::extension_panels::RepoKey;
use gitcomet_extension_api::ContributionId;
use gitcomet_state::model::{EntryFate, NavEntryId};
use rustc_hash::FxHashMap;
use std::any::Any;
use std::cell::RefCell;
use std::collections::hash_map::Entry;
use std::rc::Rc;

#[cfg(test)]
mod tests;

/// Shared by the window's host, which records an update when an extension
/// makes it, and the window's navigation, which follows History and hands the
/// data back on arrival.
pub(in crate::view) type SharedHistoryVisits = Rc<RefCell<HistoryVisitData>>;

type Key = (RepoKey, Option<NavEntryId>, ContributionId);

#[derive(Default)]
pub(in crate::view) struct HistoryVisitData {
    kept: FxHashMap<Key, Rc<dyn Any>>,
}

impl HistoryVisitData {
    /// `contribution` keeps `data` with `entry`, in place of what it kept there.
    pub(in crate::view) fn keep(
        &mut self,
        repo: RepoKey,
        entry: Option<NavEntryId>,
        contribution: ContributionId,
        data: Rc<dyn Any>,
    ) {
        self.kept.insert((repo, entry, contribution), data);
    }

    /// What each contribution kept with `entry`.
    pub(in crate::view) fn kept(
        &self,
        repo: RepoKey,
        entry: Option<NavEntryId>,
    ) -> Vec<(ContributionId, Rc<dyn Any>)> {
        self.kept
            .iter()
            .filter(|((owner, kept_with, _), _)| *owner == repo && *kept_with == entry)
            .map(|((_, _, contribution), data)| (contribution.clone(), Rc::clone(data)))
            .collect()
    }

    /// The unrecorded History root became entry `id`.
    pub(in crate::view) fn bind_root(&mut self, repo: RepoKey, id: NavEntryId) {
        self.move_entries(repo, |entry| entry.is_none().then_some(Some(id)));
    }

    /// Follows what became of each recorded entry: data moves to the entry that
    /// replaced its own, and goes with an entry History dropped.
    pub(in crate::view) fn follow(
        &mut self,
        repo: RepoKey,
        fate: impl Fn(NavEntryId) -> EntryFate,
    ) {
        self.kept.retain(|(owner, entry, _), _| {
            *owner != repo || entry.is_none_or(|id| fate(id) != EntryFate::Dropped)
        });
        self.move_entries(repo, |entry| match fate(entry?) {
            EntryFate::Replaced(to) => Some(Some(to)),
            EntryFate::Held | EntryFate::Dropped | EntryFate::Unissued => None,
        });
    }

    /// Moves `repo`'s data from each entry `destination` names a new entry for.
    /// What a contribution kept at the destination is newer and stays; of
    /// several of its entries moving to one destination, the newest moves.
    fn move_entries(
        &mut self,
        repo: RepoKey,
        destination: impl Fn(Option<NavEntryId>) -> Option<Option<NavEntryId>>,
    ) {
        let mut arriving = FxHashMap::<Key, (Option<NavEntryId>, Rc<dyn Any>)>::default();
        self.kept.retain(|(owner, entry, contribution), data| {
            if *owner != repo {
                return true;
            }
            let Some(to) = destination(*entry) else {
                return true;
            };
            match arriving.entry((repo, to, contribution.clone())) {
                Entry::Occupied(mut newest) => {
                    if newest.get().0 < *entry {
                        newest.insert((*entry, Rc::clone(data)));
                    }
                }
                Entry::Vacant(first) => {
                    first.insert((*entry, Rc::clone(data)));
                }
            }
            false
        });
        for (key, (_, data)) in arriving {
            self.kept.entry(key).or_insert(data);
        }
    }

    /// Drops what was kept for repositories that closed.
    pub(in crate::view) fn retain_repos(&mut self, open: impl Fn(RepoKey) -> bool) {
        self.kept.retain(|(repo, _, _), _| open(*repo));
    }
}

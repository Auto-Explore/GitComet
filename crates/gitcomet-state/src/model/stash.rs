use super::{RepoId, RepoLifetime, RepoState};
use gitcomet_core::domain::{CommitId, StashEntry};
use rustc_hash::FxHashMap;
use std::sync::Arc;

/// Only the newest entries are displayed. Remember identical older copies
/// outside that page so command targets use the same ordinals as Git.
#[derive(Clone, Debug, Default)]
pub struct LoadedStashes {
    pub(crate) entries: Vec<StashEntry>,
    pub(super) older_copies: Option<Arc<[usize]>>,
}

fn identity(entry: &StashEntry) -> (&CommitId, Option<std::time::SystemTime>, &str) {
    (&entry.id, entry.created_at, &entry.message)
}

impl LoadedStashes {
    pub(crate) fn new(mut entries: Vec<StashEntry>, limit: usize) -> Self {
        let older_copies = if entries.len() > limit {
            let (page, older) = entries.split_at(limit);
            let mut counts: FxHashMap<_, usize> =
                page.iter().map(|entry| (identity(entry), 0)).collect();
            for entry in older {
                if let Some(count) = counts.get_mut(&identity(entry)) {
                    *count += 1;
                }
            }
            Some(page.iter().map(|entry| counts[&identity(entry)]).collect())
        } else {
            None
        };
        entries.truncate(limit);
        entries.shrink_to_fit();
        Self {
            entries,
            older_copies,
        }
    }
}

/// Identity of one stash across changes to its position in the reflog.
#[derive(Clone, Debug, Eq, Hash, PartialEq)]
pub struct StashKey {
    pub id: CommitId,
    pub message: Arc<str>,
    pub created_at: Option<std::time::SystemTime>,
    pub older_copies: usize,
}

impl StashKey {
    pub fn new(entry: &StashEntry, older_copies: usize) -> Self {
        Self {
            id: entry.id.clone(),
            message: entry.message.clone(),
            created_at: entry.created_at,
            older_copies,
        }
    }

    fn matches(&self, entry: &StashEntry) -> bool {
        entry.id == self.id && entry.created_at == self.created_at && entry.message == self.message
    }

    fn copies(&self, entries: &[StashEntry]) -> usize {
        entries.iter().filter(|entry| self.matches(entry)).count()
    }

    pub fn find(entries: &[StashEntry], matches: impl Fn(&StashEntry) -> bool) -> Option<Self> {
        let mut entries = entries.iter();
        let mut key = Self::new(entries.find(|entry| matches(entry))?, 0);
        key.older_copies = entries.filter(|entry| key.matches(entry)).count();
        Some(key)
    }

    pub fn resolve<'a>(&self, entries: &'a [StashEntry]) -> Option<&'a StashEntry> {
        entries
            .iter()
            .rev()
            .filter(|entry| self.matches(entry))
            .nth(self.older_copies)
    }
}

/// The exact stash a command was initiated for. An index alone may refer to a
/// different stash by the time the command runs, even within the same tab.
#[derive(Clone, Debug, Eq, Hash, PartialEq)]
pub struct StashTarget {
    pub index: usize,
    pub key: StashKey,
    copies: usize,
    // Targets made from the tab's snapshot cannot move to another opening.
    opening: Option<RepoLifetime>,
}

impl StashTarget {
    /// Number of indistinguishable entries in the full reflog.
    pub fn copy_count(&self) -> usize {
        self.copies
    }

    fn belongs_to(&self, repo: &RepoState) -> bool {
        self.opening.is_none_or(|id| id == repo.lifetime_id())
    }

    /// A target captured from a tab is an action on the displayed checkout.
    /// Callers with a complete raw reflog can address a repository directly.
    pub(crate) fn can_act_in(&self, repo: &RepoState, active: Option<RepoId>) -> bool {
        self.belongs_to(repo) && (self.opening.is_none() || active == Some(repo.id))
    }

    /// Build all targets in two linear passes, counting indistinguishable
    /// entries from the oldest end, where a new stash won't move them.
    fn list<'a>(
        opening: RepoLifetime,
        entries: &'a [StashEntry],
        older: &'a [usize],
    ) -> impl Iterator<Item = Self> {
        let mut counts = FxHashMap::default();
        for (i, entry) in entries.iter().enumerate() {
            let count = counts
                .entry(identity(entry))
                .or_insert((older.get(i).copied().unwrap_or(0), 0));
            count.0 += 1;
        }
        entries.iter().map(move |entry| {
            let (copies, seen) = counts.get_mut(&identity(entry)).unwrap();
            *seen += 1;
            Self {
                index: entry.index,
                key: StashKey::new(entry, *copies - *seen),
                copies: *copies,
                opening: Some(opening),
            }
        })
    }

    /// Capture an entry from a complete stash list. For paged data use
    /// [`RepoState::stash_targets`] so older copies are included.
    pub fn at(entries: &[StashEntry], index: usize) -> Option<Self> {
        let key = StashKey::find(entries, |entry| entry.index == index)?;
        let copies = key.copies(entries);
        Some(Self {
            key,
            copies,
            index,
            opening: None,
        })
    }

    pub fn resolve<'a>(&self, entries: &'a [StashEntry]) -> Option<&'a StashEntry> {
        if self.key.copies(entries) != self.copies {
            return None;
        }
        self.key.resolve(entries)
    }
}

impl RepoState {
    pub fn stash_targets(&self) -> impl Iterator<Item = StashTarget> {
        let entries = self.stashes.ready().map_or(&[][..], |v| v.as_slice());
        StashTarget::list(
            self.lifetime_id(),
            entries,
            self.stash_older_copies.as_deref().unwrap_or_default(),
        )
    }

    pub fn resolve_stash(&self, target: &StashTarget) -> Option<StashTarget> {
        if !target.belongs_to(self) {
            return None;
        }
        self.stash_targets()
            .find(|stash| stash.key == target.key && stash.copies == target.copies)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::model::{Loadable, RepoId};
    use gitcomet_core::domain::RepoSpec;

    fn stash(index: usize, id: &str) -> StashEntry {
        StashEntry {
            index,
            id: CommitId(id.into()),
            message: "same message".into(),
            created_at: None,
        }
    }

    #[test]
    fn stash_targets_count_identical_entries_beyond_the_visible_page() {
        let mut entries: Vec<_> = (0..51).map(|i| stash(i, "a")).collect();
        entries[1] = stash(1, "b");
        let mut repo = RepoState::new_opening(
            RepoId(1),
            RepoSpec {
                workdir: "repo".into(),
            },
        );
        repo.set_stashes(Loadable::Ready(LoadedStashes::new(entries.clone(), 50)));
        let target = repo.stash_targets().next().unwrap();
        assert_eq!(repo.stash_targets().count(), 50);
        assert!(repo.resolve_stash(&target).is_some());
        assert_eq!(target.resolve(&entries), Some(&entries[0]));
        assert_eq!(target.key.older_copies, 49);

        // A queued repeat must not consume the next copy even when the
        // visible page contains exactly the same set of stash identities.
        entries.pop();
        assert!(target.resolve(&entries).is_none());
        let rev = repo.stashes_rev;
        repo.set_stashes(Loadable::Ready(LoadedStashes::new(entries, 50)));
        assert_ne!(repo.stashes_rev, rev);
        assert!(repo.resolve_stash(&target).is_none());
    }
}

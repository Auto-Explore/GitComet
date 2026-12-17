use gitcomet_core::domain::{CommitId, StashEntry};
use rustc_hash::FxHashMap;
use std::sync::Arc;

/// Identity of one stash across changes to its position in the reflog.
#[derive(Clone, Debug, Eq, PartialEq)]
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
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct StashTarget {
    pub index: usize,
    pub key: StashKey,
    copies: usize,
}

impl StashTarget {
    /// Build all targets in two linear passes, counting indistinguishable
    /// entries from the oldest end, where a new stash won't move them.
    pub fn list(entries: &[StashEntry]) -> impl Iterator<Item = Self> {
        let mut counts = FxHashMap::default();
        for entry in entries {
            let count = counts
                .entry((&entry.id, entry.created_at, &entry.message))
                .or_insert((0, 0));
            count.0 += 1;
        }
        entries.iter().map(move |entry| {
            let (copies, seen) = counts
                .get_mut(&(&entry.id, entry.created_at, &entry.message))
                .unwrap();
            *seen += 1;
            Self {
                index: entry.index,
                key: StashKey::new(entry, *copies - *seen),
                copies: *copies,
            }
        })
    }

    pub fn at(entries: &[StashEntry], index: usize) -> Option<Self> {
        let key = StashKey::find(entries, |entry| entry.index == index)?;
        let copies = key.copies(entries);
        Some(Self { key, copies, index })
    }

    pub fn resolve<'a>(&self, entries: &'a [StashEntry]) -> Option<&'a StashEntry> {
        if self.key.copies(entries) != self.copies {
            return None;
        }
        self.key.resolve(entries)
    }
}

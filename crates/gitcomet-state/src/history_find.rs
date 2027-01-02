//! Find-in-history over every row of an indexed history, not only the rows
//! whose text the viewport has loaded.
use crate::model::RepoId;
use gitcomet_core::error::Error;
use gitcomet_core::history_find::HistoryFindQuery;
use gitcomet_core::history_index::{HistoryIndex, HistoryIndexHandle, HistoryProjection};
use gitcomet_core::services::{CancellationToken, Result};
use std::sync::{Arc, Mutex, Weak};

mod cache;
mod changed_lines;
pub(crate) use cache::HistoryFindCache;
use changed_lines::ChangedLinesCache;

/// Thread-name prefix of the scan worker, so its reads are identifiable.
pub const HISTORY_FIND_THREAD: &str = "gitcomet-history-find";

#[derive(Clone, Debug, Default)]
pub struct HistoryFindState {
    pub query: Option<HistoryFindQuery>,
    pub stashes_rev: u64,
    /// Identity only: finished results must not keep obsolete indexes alive.
    pub index: Option<Weak<HistoryIndex>>,
    /// Matching raw index rows in ascending (display) order, in the chunks
    /// the scan reported them. A search only ever appends chunks, so a reader
    /// can resume after the ones it has already seen, and publishing a new
    /// chunk copies the chunk list rather than every match found so far.
    pub matches: Arc<Vec<Arc<[u32]>>>,
    /// Same matches in the list's coordinates, excluding stash helpers.
    pub visible: Arc<HistoryMatchRows>,
    /// Every visible row before this one was searched.
    pub searched_to: usize,
    pub done: bool,
    pub error: Option<Error>,
    pub rev: u64,
    pub(crate) seq: u64,
    pub(crate) cancellation: CancellationToken,
    pub(crate) cache: Option<Arc<Mutex<HistoryFindCache>>>,
    /// Apart from `cache`: a cancelled scan can hold its cache a little
    /// longer, and freeing the other must not wait for it.
    pub(crate) changed_lines: Option<Arc<Mutex<ChangedLinesCache>>>,
}

impl HistoryFindState {
    /// Repository loads were cancelled (a tab switch, a finished action, a
    /// reload). The scan's reply is dropped with them, so an unfinished search
    /// would otherwise wait forever; clearing it lets the view ask again.
    /// Finished results stay, since they still describe their index.
    pub(crate) fn interrupt(&mut self) {
        self.cancellation.cancel();
        if self.query.is_some() && !self.done && self.error.is_none() {
            self.stop();
        }
    }

    /// Clears the results but keeps what the next query can reuse.
    pub(crate) fn stop(&mut self) {
        self.cancellation.cancel();
        *self = Self {
            seq: self.seq.wrapping_add(1),
            rev: self.rev.wrapping_add(1),
            cache: self.cache.take(),
            changed_lines: self.changed_lines.take(),
            ..Self::default()
        };
    }

    /// Another repository is searched: stop and free the commit text. The
    /// changed-line answers are small and slow to find again, so they stay.
    pub(crate) fn release_text(&mut self) {
        if self.query.is_some() || self.cache.is_some() {
            self.stop();
            self.cache = None;
        }
    }

    /// The find bar closed: stop searching and free everything.
    pub(crate) fn close(&mut self) {
        self.release_text();
        self.changed_lines = None;
    }

    /// Identifies one search; its `matches` only grow while it lasts.
    pub fn generation(&self) -> u64 {
        self.seq
    }

    /// Every matching raw row, in order.
    pub fn match_rows(&self) -> impl Iterator<Item = usize> + '_ {
        self.matches
            .iter()
            .flat_map(|chunk| chunk.iter().map(|&row| row as usize))
    }

    /// Whether these results answer this query, index and stash-row revision.
    /// A stash list can change the displayed text without replacing the index.
    pub fn is_for(
        &self,
        query: &HistoryFindQuery,
        index: &HistoryIndexHandle,
        stashes_rev: u64,
    ) -> bool {
        self.stashes_rev == stashes_rev
            && self.query.as_ref() == Some(query)
            && self
                .index
                .as_ref()
                .is_some_and(|known| known.ptr_eq(&Arc::downgrade(index)))
    }
}

/// Compact visible rows from the search worker. The end offsets let
/// navigation address a match by rank without flattening the chunks.
#[derive(Clone, Debug, Default)]
pub struct HistoryMatchRows {
    chunks: Vec<(usize, Arc<[u32]>)>,
}

impl HistoryMatchRows {
    pub fn len(&self) -> usize {
        self.chunks.last().map_or(0, |(end, _)| *end)
    }

    pub fn is_empty(&self) -> bool {
        self.chunks.is_empty()
    }

    pub fn get(&self, rank: usize) -> Option<usize> {
        let ix = self.chunks.partition_point(|(end, _)| *end <= rank);
        let (end, rows) = self.chunks.get(ix)?;
        Some(rows[rank - (end - rows.len())] as usize)
    }

    pub fn partition_point(&self, before: impl Fn(usize) -> bool) -> usize {
        let ix = self
            .chunks
            .partition_point(|(_, rows)| before(rows[rows.len() - 1] as usize));
        let Some((end, rows)) = self.chunks.get(ix) else {
            return self.len();
        };
        end - rows.len() + rows.partition_point(|&row| before(row as usize))
    }

    pub fn iter(&self) -> impl Iterator<Item = usize> + '_ {
        self.chunks
            .iter()
            .flat_map(|(_, rows)| rows.iter().map(|&row| row as usize))
    }

    pub(crate) fn append(&mut self, rows: Arc<[u32]>) {
        if !rows.is_empty() {
            self.chunks.push((self.len() + rows.len(), rows));
        }
    }
}

#[derive(Clone, Debug)]
pub struct HistoryFindChunk {
    /// Newly found raw rows, all greater than any row reported before.
    /// Index rows fit in `u32` (see `HistoryIndexBuilder::push`).
    pub matches: Arc<[u32]>,
    pub(crate) visible: Arc<[u32]>,
    /// The visible rows searched so far: every one before this.
    pub(crate) searched_to: usize,
    pub done: bool,
}

impl HistoryFindChunk {
    /// Project while still on the scan worker. Even a single hidden helper
    /// can shift millions of following matches. A straight-through chunk
    /// keeps the original allocation all the way to the find bar.
    pub fn new(matches: Arc<[u32]>, done: bool, projection: &HistoryProjection) -> Self {
        let visible = if matches
            .last()
            .is_none_or(|&row| projection.visible_position(row as usize) == Some(row as usize))
        {
            matches.clone()
        } else {
            matches
                .iter()
                .filter_map(|&row| {
                    projection
                        .visible_position(row as usize)
                        .map(|pos| pos as u32)
                })
                .collect()
        };
        let searched_to = if done {
            projection.len()
        } else {
            visible.last().map_or(0, |&row| row as usize + 1)
        };
        Self {
            matches,
            visible,
            searched_to,
            done,
        }
    }

    /// For a scan that goes on past its last match: every index row before
    /// `row` was searched.
    pub fn searched_before(mut self, row: usize, projection: &HistoryProjection) -> Self {
        self.searched_to = projection.visible_position_at_or_after(row);
        self
    }
}

/// Search the topology and labels currently displayed together. A failed
/// refresh can leave these visible well after the store receives newer refs.
#[derive(Clone, Debug)]
pub struct HistoryFindRequest {
    pub query: HistoryFindQuery,
    pub projection: HistoryProjection,
    pub stashes_rev: u64,
    pub stashes: Arc<Vec<gitcomet_core::domain::StashEntry>>,
}

#[derive(Debug)]
pub enum HistoryFindMsg {
    /// Start a search, or with `request: None` stop searching and clear results.
    /// Stopping keeps text for the next query in this repo. Searching another
    /// repo releases it, as does `Close`.
    Find {
        repo_id: RepoId,
        request: Option<HistoryFindRequest>,
    },
    Found {
        repo_id: RepoId,
        seq: u64,
        result: Result<HistoryFindChunk>,
    },
    /// The find bar closed: stop every repository's search and free the
    /// commit text kept for the next query.
    Close,
}

#[derive(Clone, Debug)]
pub struct HistoryFindEffect {
    pub repo_id: RepoId,
    pub seq: u64,
    pub request: HistoryFindRequest,
    pub cancellation: CancellationToken,
    pub(crate) cache: FindCache,
}

/// What a search reuses and fills, by what it matches.
#[derive(Clone, Debug)]
pub(crate) enum FindCache {
    Commits(Arc<Mutex<HistoryFindCache>>),
    ChangedLines(Arc<Mutex<ChangedLinesCache>>),
}

impl HistoryFindEffect {
    pub fn failed(self, error: gitcomet_core::error::Error) -> HistoryFindMsg {
        HistoryFindMsg::Found {
            repo_id: self.repo_id,
            seq: self.seq,
            result: Err(error),
        }
    }
}

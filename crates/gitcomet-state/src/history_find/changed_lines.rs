//! Which commits changed a matching line, kept across queries and index
//! replacements: reading the contents again would take minutes.

use super::HistoryFindChunk;
use super::cache::{CHUNK_ROWS, REPORT_INTERVAL, ReportTimer, merge_ascending};
use gitcomet_core::domain::CommitId;
use gitcomet_core::error::{Error, ErrorKind};
use gitcomet_core::history_find::HistoryFindQuery;
use gitcomet_core::history_index::{
    HISTORY_BLOCK_SIZE, HistoryIndex, HistoryIndexHandle, HistoryProjection,
};
use gitcomet_core::services::{CancellationToken, ChangedLineMatch, ParentComparison, Result};
use std::sync::Arc;
use std::time::Duration;

#[derive(Debug)]
pub(crate) struct ChangedLinesCache {
    /// Kept alive, unlike the text cache's: no file holds the commit ids that
    /// map the answers onto the next index.
    index: Option<HistoryIndexHandle>,
    finished: Option<Answer>,
    /// Apart from `finished`, so cancelling never costs a complete answer.
    interrupted: Option<Answer>,
    report_interval: Duration,
}

impl Default for ChangedLinesCache {
    fn default() -> Self {
        Self {
            index: None,
            finished: None,
            interrupted: None,
            report_interval: REPORT_INTERVAL,
        }
    }
}

/// What is known for a query, in ascending rows of the cache's index. Rows
/// neither matching nor unchecked are known not to match.
#[derive(Clone, Debug)]
struct Answer {
    query: HistoryFindQuery,
    matches: Vec<Arc<[u32]>>,
    /// Scattered unchecked rows, all before `unchecked_from`. A commit that
    /// had nothing to compare with stays one, since a deepened clone may have
    /// its parent.
    unchecked: Vec<u32>,
    /// Nothing from this row on was checked.
    unchecked_from: u32,
}

impl Answer {
    fn nothing(query: &HistoryFindQuery) -> Self {
        Self {
            query: query.clone(),
            matches: Vec::new(),
            unchecked: Vec::new(),
            unchecked_from: 0,
        }
    }

    fn matches(&self) -> impl Iterator<Item = u32> + '_ {
        self.matches.iter().flat_map(|chunk| chunk.iter().copied())
    }

    /// How many rows a search for `query` still has to read from here.
    fn left(&self, query: &HistoryFindQuery, rows: usize) -> usize {
        let matches = self.matches.iter().map(|chunk| chunk.len()).sum::<usize>();
        let recheck = if self.query == *query { 0 } else { matches };
        recheck + self.unchecked.len() + (rows - self.unchecked_from as usize)
    }

    /// The same answer on `next`, where commits this one never saw are
    /// unchecked. `rows` gives each old row's place there.
    fn on(&self, next: &HistoryIndex, rows: &[Option<u32>]) -> Self {
        let mut unchecked = vec![true; next.len()];
        let mut skipped = self.unchecked.iter().copied().peekable();
        for (old, new) in rows.iter().enumerate().take(self.unchecked_from as usize) {
            let skip = skipped.next_if_eq(&(old as u32)).is_some();
            if let Some(new) = new
                && !skip
            {
                unchecked[*new as usize] = false;
            }
        }
        let from = unchecked
            .iter()
            .rposition(|&unchecked| !unchecked)
            .map_or(0, |last| last + 1);
        let mut matches: Vec<_> = self
            .matches()
            .filter_map(|row| rows[row as usize])
            .collect();
        matches.sort_unstable();
        Self {
            query: self.query.clone(),
            matches: matches.chunks(CHUNK_ROWS).map(Arc::from).collect(),
            unchecked: (0..from as u32)
                .filter(|&row| unchecked[row as usize])
                .collect(),
            unchecked_from: from as u32,
        }
    }
}

impl ChangedLinesCache {
    /// Unlike the commits' text, a stash row's answer does not depend on the
    /// stash list: only on whether the index holds it as a stash.
    pub(crate) fn search(
        &mut self,
        projection: &HistoryProjection,
        query: &HistoryFindQuery,
        cancellation: &CancellationToken,
        mut changes: impl FnMut(&CommitId, ParentComparison) -> Result<ChangedLineMatch>,
        report: impl FnMut(HistoryFindChunk),
    ) -> Result<()> {
        let index = &projection.index;
        self.move_to(index, cancellation)?;
        let answers = || self.finished.iter().chain(&self.interrupted);
        let start = answers()
            .filter(|answer| answer.query == *query)
            .min_by_key(|answer| answer.left(query, index.len()))
            .or_else(|| {
                answers()
                    .filter(|answer| query.is_refinement_of(&answer.query))
                    .min_by_key(|answer| answer.left(query, index.len()))
            })
            .cloned()
            .unwrap_or_else(|| Answer::nothing(query));
        let matches = |row: usize| {
            let commit = index.commit_id(row).ok_or_else(|| {
                Error::new(ErrorKind::Backend("Incomplete history search index".into()))
            })?;
            let compare = if index.is_probable_stash(row) {
                ParentComparison::FirstParent
            } else {
                ParentComparison::EveryParent
            };
            changes(&commit, compare)
        };
        let timer = ReportTimer::start(self.report_interval);
        let (answer, stopped) = scan(
            projection,
            query,
            &start,
            timer,
            cancellation,
            matches,
            report,
        );
        if stopped.is_ok() {
            self.finished = Some(answer);
            self.interrupted = None;
        } else {
            self.interrupted = Some(answer);
        }
        stopped
    }

    fn move_to(
        &mut self,
        index: &HistoryIndexHandle,
        cancellation: &CancellationToken,
    ) -> Result<()> {
        let Some(old) = &self.index else {
            self.index = Some(index.clone());
            return Ok(());
        };
        if Arc::ptr_eq(old, index) {
            return Ok(());
        }
        let mut rows = Vec::with_capacity(old.len());
        for row in 0..old.len() {
            if row.is_multiple_of(HISTORY_BLOCK_SIZE) {
                cancellation.check_cancelled()?;
            }
            let new = old.id_bytes(row).and_then(|id| index.position_bytes(id));
            rows.push(new.map(|new| new as u32));
        }
        for answer in [&mut self.finished, &mut self.interrupted] {
            *answer = answer.as_ref().map(|answer| answer.on(index, &rows));
        }
        self.index = Some(index.clone());
        Ok(())
    }
}

/// Goes on from `start` and returns what is known when it ends or stops.
fn scan(
    projection: &HistoryProjection,
    query: &HistoryFindQuery,
    start: &Answer,
    mut timer: ReportTimer,
    cancellation: &CancellationToken,
    mut matches: impl FnMut(usize) -> Result<ChangedLineMatch>,
    mut report: impl FnMut(HistoryFindChunk),
) -> (Answer, Result<()>) {
    let rows = projection.index.len();
    let same = start.query == *query;
    let mut found: Vec<Arc<[u32]>> = Vec::new();
    let mut pending: Vec<u32> = Vec::new();
    let unchecked = start
        .unchecked
        .iter()
        .copied()
        .chain(start.unchecked_from..rows as u32);
    let mut skipped: Vec<u32> = Vec::new();
    let mut stopped = None;
    for (visited, (row, matched)) in merge_ascending(start.matches(), unchecked).enumerate() {
        let searched = if visited.is_multiple_of(HISTORY_BLOCK_SIZE) {
            cancellation.check_cancelled()
        } else {
            Ok(())
        }
        .and_then(|()| match matched && same {
            true => Ok(ChangedLineMatch::Match),
            false => matches(row as usize),
        });
        match searched {
            Ok(ChangedLineMatch::Match) => pending.push(row),
            Ok(ChangedLineMatch::NoMatch) => {}
            Ok(ChangedLineMatch::NothingToCompare) => skipped.push(row),
            Err(error) => {
                stopped = Some((row, error));
                break;
            }
        }
        if pending.len() == CHUNK_ROWS || timer.is_due() {
            let rows: Arc<[u32]> = std::mem::take(&mut pending).into();
            report(
                HistoryFindChunk::new(rows.clone(), false, projection)
                    .searched_before(row as usize + 1, projection),
            );
            found.extend((!rows.is_empty()).then_some(rows));
            timer.restart();
        }
    }
    let last: Arc<[u32]> = pending.into();
    let chunk = HistoryFindChunk::new(last.clone(), stopped.is_none(), projection);
    found.extend((!last.is_empty()).then_some(last));
    let Some((row, error)) = stopped else {
        report(chunk);
        let answer = Answer {
            query: query.clone(),
            matches: found,
            unchecked: skipped,
            unchecked_from: rows as u32,
        };
        return (answer, Ok(()));
    };
    report(chunk.searched_before(row as usize, projection));
    let ahead = start.matches().filter(|&ahead| ahead >= row);
    let unread = start.unchecked.iter().copied().filter(|&skip| skip >= row);
    if same {
        // Known from before, so a failed search still shows them.
        for rows in ahead.collect::<Vec<_>>().chunks(CHUNK_ROWS) {
            let rows: Arc<[u32]> = rows.into();
            report(
                HistoryFindChunk::new(rows.clone(), false, projection)
                    .searched_before(row as usize, projection),
            );
            found.push(rows);
        }
        skipped.extend(unread);
    } else {
        skipped.extend(merge_ascending(ahead, unread).map(|(row, _)| row));
    }
    let answer = Answer {
        query: query.clone(),
        matches: found,
        unchecked: skipped,
        unchecked_from: start.unchecked_from.max(row),
    };
    (answer, Err(error))
}

#[cfg(test)]
mod tests;

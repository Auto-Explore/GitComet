//! Deep search state: one search per repository tab, and one per window
//! across every open repository (the workspace search).
//!
//! A search runs on the store's deep-search worker and streams chunks back.
//! Results only grow while a search lasts, so readers can resume after the
//! chunks they have seen. A running tab search pins its tab against parking,
//! and finished results survive parking: they are not cheap to reload. A
//! workspace search pins nothing: it reads a parked repository through a
//! handle of its own.

use crate::model::RepoId;
use gitcomet_core::deep_search::{
    DeepSearchChunk, DeepSearchEvent, DeepSearchProgress, DeepSearchQuery, DeepSearchRequest,
    DeepSearchSource, DeepSearchSources,
};
use gitcomet_core::services::{CancellationToken, Result};
use std::path::Path;
use std::sync::Arc;

/// Whose search a message is about.
#[derive(Clone, Copy, Debug, Eq, Hash, PartialEq)]
pub enum DeepSearchScope {
    /// A repository tab's own search.
    Repository(RepoId),
    /// The window's search across every open repository.
    Workspace,
}

/// One repository a search reads, in order.
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct DeepSearchTarget {
    pub repo_id: RepoId,
    pub workdir: Arc<Path>,
    /// Whether to read its history. Tabs of one repository share their
    /// history, so only the first of them reads it.
    pub history: bool,
}

/// A repository a workspace search has moved on to.
#[derive(Clone, Debug)]
pub struct DeepSearchTargetStart {
    pub index: usize,
    pub workdir: Arc<Path>,
    pub sources: DeepSearchSources,
}

#[derive(Clone, Debug, Default, Eq, PartialEq)]
pub enum DeepSearchStatus {
    #[default]
    Idle,
    Running,
    Done,
    Cancelled,
    Failed(String),
}

/// The results of one search, in the order they were found.
#[derive(Clone, Debug, Default)]
pub struct DeepSearchResults {
    pub chunks: Vec<Arc<DeepSearchChunk>>,
    pub hits: usize,
    pub groups: usize,
    /// Hits per source, indexed by [`DeepSearchSource::index`].
    pub hits_by_source: [usize; 4],
}

impl DeepSearchResults {
    pub(crate) fn push(&mut self, chunk: DeepSearchChunk) {
        if chunk.is_empty() {
            return;
        }
        self.hits += chunk.hits.len();
        self.groups += chunk.groups.len();
        for group in &chunk.groups {
            self.hits_by_source[group.source.index()] +=
                (group.hits.end - group.hits.start) as usize;
        }
        self.chunks.push(Arc::new(chunk));
    }
}

#[derive(Clone, Debug, Default)]
pub struct DeepSearchState {
    pub query: Option<DeepSearchQuery>,
    pub status: DeepSearchStatus,
    /// Latest progress per source, indexed by [`DeepSearchSource::index`].
    pub progress: [Option<DeepSearchProgress>; 4],
    pub sources_done: [bool; 4],
    pub results: Arc<DeepSearchResults>,
    pub warnings: Arc<Vec<String>>,
    /// Whether this search only looked where the previous one found matches.
    pub refined: bool,
    /// Repositories this search reads: one for a tab's search.
    pub targets: usize,
    /// Repositories finished, and the one being read with what it reads.
    pub targets_done: usize,
    pub current_target: Option<Arc<Path>>,
    pub current_sources: Option<DeepSearchSources>,
    /// Bumped on every change, so views can skip unchanged snapshots.
    pub rev: u64,
    pub(crate) seq: u64,
    pub(crate) cancellation: CancellationToken,
}

impl DeepSearchState {
    pub fn is_running(&self) -> bool {
        self.status == DeepSearchStatus::Running
    }

    /// Identifies one search; its results only grow while it lasts.
    pub fn generation(&self) -> u64 {
        self.seq
    }

    /// What the repository being read is searched for.
    fn reading(&self) -> Option<DeepSearchSources> {
        let query = self.query.as_ref()?;
        Some(self.current_sources.unwrap_or(query.sources))
    }

    /// The source being read now: the first requested one not yet done.
    pub fn current_source(&self) -> Option<DeepSearchSource> {
        let sources = self.reading()?;
        DeepSearchSource::ALL
            .into_iter()
            .find(|source| sources.includes(*source) && !self.sources_done[source.index()])
    }

    /// Whether this search reads more than one repository.
    pub fn is_workspace(&self) -> bool {
        self.targets > 1
    }

    /// Overall progress, 0.0 to 1.0. Each repository counts equally, and
    /// within one each requested source does, except commit changes, which
    /// take far longer and count as three.
    pub fn fraction(&self) -> f32 {
        let target = self.target_fraction();
        if self.targets <= 1 {
            return target;
        }
        ((self.targets_done as f32 + target) / self.targets as f32).clamp(0.0, 1.0)
    }

    fn target_fraction(&self) -> f32 {
        let Some(sources) = self.reading() else {
            return 0.0;
        };
        let weight = |source: DeepSearchSource| match source {
            DeepSearchSource::Change => 3.0,
            _ => 1.0,
        };
        let (mut done, mut total) = (0.0f32, 0.0f32);
        for source in DeepSearchSource::ALL {
            if !sources.includes(source) {
                continue;
            }
            total += weight(source);
            done += weight(source)
                * if self.sources_done[source.index()] {
                    1.0
                } else {
                    self.progress[source.index()]
                        .and_then(|progress| {
                            progress
                                .total
                                .filter(|total| *total > 0)
                                .map(|total| progress.scanned as f32 / total as f32)
                        })
                        .unwrap_or(0.0)
                };
        }
        if total == 0.0 {
            // Nothing to read here: a repository whose history another tab
            // reads, searched only for what it never asked for.
            0.0
        } else {
            (done / total).clamp(0.0, 1.0)
        }
    }

    /// Stops a running search, keeping what it found.
    pub(crate) fn cancel(&mut self) {
        self.cancellation.cancel();
        if self.is_running() {
            self.status = DeepSearchStatus::Cancelled;
            self.seq = self.seq.wrapping_add(1);
            self.rev = self.rev.wrapping_add(1);
        }
    }

    /// Stops searching and forgets the results.
    pub(crate) fn clear(&mut self) {
        self.cancellation.cancel();
        *self = Self {
            seq: self.seq.wrapping_add(1),
            rev: self.rev.wrapping_add(1),
            ..Self::default()
        };
    }
}

/// What a worker reports between two publications.
#[derive(Clone, Debug, Default)]
pub struct DeepSearchUpdate {
    /// The repository this update moves on to, before anything else in it.
    pub started: Option<DeepSearchTargetStart>,
    pub chunks: Vec<DeepSearchChunk>,
    pub progress: Vec<DeepSearchProgress>,
    pub done: Vec<DeepSearchSource>,
    pub warnings: Vec<String>,
}

impl DeepSearchUpdate {
    pub fn is_empty(&self) -> bool {
        self.started.is_none()
            && self.chunks.is_empty()
            && self.progress.is_empty()
            && self.done.is_empty()
            && self.warnings.is_empty()
    }

    pub(crate) fn record(&mut self, event: DeepSearchEvent) {
        match event {
            DeepSearchEvent::Chunk(chunk) => match self.chunks.last_mut() {
                // Merge small chunks so the store applies one per publication.
                Some(last)
                    if last.hit_count() < 4 * gitcomet_core::deep_search::CHUNK_TARGET_HITS =>
                {
                    last.append(chunk)
                }
                _ => self.chunks.push(chunk),
            },
            DeepSearchEvent::Progress(progress) => {
                self.progress
                    .retain(|known| known.source != progress.source);
                self.progress.push(progress);
            }
            DeepSearchEvent::SourceDone(source) => self.done.push(source),
            DeepSearchEvent::Warning(message) => self.warnings.push(message),
        }
    }
}

#[derive(Debug)]
pub enum DeepSearchMsg {
    /// Start a search, replacing the scope's previous one. An empty query
    /// clears the results instead.
    Start {
        scope: DeepSearchScope,
        query: DeepSearchQuery,
    },
    /// Stop the running search and keep what it found.
    Cancel { scope: DeepSearchScope },
    /// Stop and forget the results.
    Clear { scope: DeepSearchScope },
    /// Put a query first in the repository's search history.
    Remember { repo_id: RepoId, text: String },
    /// Results and progress from the worker.
    Update {
        scope: DeepSearchScope,
        seq: u64,
        update: DeepSearchUpdate,
    },
    /// The worker is done, successfully or not.
    Finished {
        scope: DeepSearchScope,
        seq: u64,
        result: Result<()>,
    },
}

#[derive(Clone, Debug)]
pub struct DeepSearchEffect {
    pub scope: DeepSearchScope,
    pub seq: u64,
    pub request: DeepSearchRequest,
    /// The repositories to read, in order.
    pub targets: Vec<DeepSearchTarget>,
    /// Results of the search this one refines; the worker narrows the
    /// request to where they found anything.
    pub previous: Option<Arc<DeepSearchResults>>,
    pub cancellation: CancellationToken,
}

impl DeepSearchEffect {
    pub fn failed(self, error: gitcomet_core::error::Error) -> DeepSearchMsg {
        DeepSearchMsg::Finished {
            scope: self.scope,
            seq: self.seq,
            result: Err(error),
        }
    }
}

#[cfg(test)]
mod tests;

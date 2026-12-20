//! Deep search: one query over a repository's file paths, file contents,
//! commit messages and the lines commits added or removed.
//!
//! This module holds the contract shared by the backend, which runs a search
//! ([`crate::services::GitRepository::deep_search`]), and the store, which
//! keeps its results. Results stream as [`DeepSearchChunk`]s: compact records
//! whose text lives in one arena per chunk, so a search with millions of hits
//! costs a few allocations per chunk rather than several per hit.
//!
//! Matching is per line: a match never spans a line break. That keeps
//! line-aligned block scanning of large files exact.

use crate::domain::CommitId;
use rustc_hash::FxHashSet;
use std::ops::Range;
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::time::SystemTime;

mod extract;
mod filter;
mod matcher;

pub use extract::{LineScan, count_line_breaks, scan_lines};
pub use filter::PathFilter;
pub use matcher::ByteSearchMatcher;

pub use crate::text_search::TextSearchOptions;

/// Display window for one hit's line. A display choice only: every match is
/// still found and counted, however long its line.
pub const SNIPPET_MAX_BYTES: usize = 320;
/// Bytes of context kept before the first match when a line is cut.
pub const SNIPPET_LEAD_BYTES: usize = 96;
/// Hits a chunk collects before the backend hands it over.
pub const CHUNK_TARGET_HITS: usize = 1024;

/// Which kinds of content a search reads.
#[derive(Clone, Copy, Debug, Eq, Hash, PartialEq)]
pub struct DeepSearchSources {
    pub paths: bool,
    pub contents: bool,
    pub messages: bool,
    pub changes: bool,
}

impl Default for DeepSearchSources {
    /// Everything but commit contents, the one source that reads every
    /// changed blob in history.
    fn default() -> Self {
        Self {
            paths: true,
            contents: true,
            messages: true,
            changes: false,
        }
    }
}

impl DeepSearchSources {
    pub fn any(self) -> bool {
        self.paths || self.contents || self.messages || self.changes
    }

    pub fn includes(self, source: DeepSearchSource) -> bool {
        match source {
            DeepSearchSource::Path => self.paths,
            DeepSearchSource::Content => self.contents,
            DeepSearchSource::Message => self.messages,
            DeepSearchSource::Change => self.changes,
        }
    }
}

/// Which checkouts a search covers.
#[derive(Clone, Copy, Debug, Default, Eq, Hash, PartialEq)]
pub enum DeepSearchReach {
    /// The repository tab's own checkout and the history it has checked out.
    #[default]
    CurrentWorktree,
    /// Every worktree of the repository, and history from every branch.
    AllWorktrees,
    /// Every repository open in the window: each tab's own checkout and the
    /// history it has checked out. A backend searches one repository at a
    /// time and reads this as [`DeepSearchReach::CurrentWorktree`].
    Workspace,
}

/// What to search for and where.
#[derive(Clone, Debug, Eq, Hash, PartialEq)]
pub struct DeepSearchQuery {
    pub text: String,
    pub options: TextSearchOptions,
    pub sources: DeepSearchSources,
    pub reach: DeepSearchReach,
    /// Files Git does not track yet.
    pub include_untracked: bool,
    /// Files `.gitignore` excludes.
    pub include_ignored: bool,
    /// Glob patterns a file path must match one of; empty matches all.
    pub include: Vec<String>,
    /// Glob patterns that exclude a file path.
    pub exclude: Vec<String>,
    /// Search history reachable from every branch, not only `HEAD`.
    pub all_branches: bool,
    /// Also search the lines merge commits changed against their first parent.
    pub include_merges: bool,
}

impl Default for DeepSearchQuery {
    fn default() -> Self {
        Self {
            text: String::new(),
            options: TextSearchOptions::default(),
            sources: DeepSearchSources::default(),
            reach: DeepSearchReach::default(),
            include_untracked: true,
            include_ignored: false,
            include: Vec::new(),
            exclude: Vec::new(),
            all_branches: false,
            include_merges: false,
        }
    }
}

impl DeepSearchQuery {
    /// Whether history is searched across every branch.
    pub fn searches_all_branches(&self) -> bool {
        self.all_branches || self.reach == DeepSearchReach::AllWorktrees
    }

    /// Whether every match of `self` is also a match of `previous`, so a
    /// search for `self` only has to look where `previous` found something.
    ///
    /// True for a literal query that extends the previous literal query,
    /// with the same options and scope. Whole-word queries never qualify:
    /// `foo_bar` as a word does not contain `foo` as a word.
    pub fn refines(&self, previous: &DeepSearchQuery) -> bool {
        if self.options != previous.options
            || self.options.regex
            || self.options.whole_word
            || previous.text.is_empty()
            || self.text.len() <= previous.text.len()
        {
            return false;
        }
        let same_scope = Self {
            text: String::new(),
            ..self.clone()
        } == Self {
            text: String::new(),
            ..previous.clone()
        };
        if !same_scope {
            return false;
        }
        if self.options.match_case {
            self.text.contains(previous.text.as_str())
        } else {
            self.text
                .to_lowercase()
                .contains(previous.text.to_lowercase().as_str())
        }
    }
}

/// Where a finished search found anything, so a refining search can skip
/// everything else.
#[derive(Clone, Debug, Default)]
pub struct DeepSearchCandidates {
    /// Files with a content hit: (worktree root, repository-relative path).
    pub files: FxHashSet<(Arc<Path>, PathBuf)>,
    /// Commits with a message hit.
    pub messages: FxHashSet<CommitId>,
    /// Commits with a changed-line hit.
    pub changes: FxHashSet<CommitId>,
}

impl DeepSearchCandidates {
    /// Collects the candidates from finished results.
    pub fn from_chunks<'a>(chunks: impl IntoIterator<Item = &'a DeepSearchChunk>) -> Self {
        let mut candidates = Self::default();
        for chunk in chunks {
            for group in &chunk.groups {
                match group.source {
                    DeepSearchSource::Path => {}
                    DeepSearchSource::Content => {
                        if let Some(path) = &group.path {
                            candidates
                                .files
                                .insert((group.worktree.clone(), path.clone()));
                        }
                    }
                    DeepSearchSource::Message => {
                        if let Some(commit) = &group.commit {
                            candidates.messages.insert(commit.id.clone());
                        }
                    }
                    DeepSearchSource::Change => {
                        if let Some(commit) = &group.commit {
                            candidates.changes.insert(commit.id.clone());
                        }
                    }
                }
            }
        }
        candidates
    }
}

/// A query plus what the backend may skip.
#[derive(Clone, Debug, Default)]
pub struct DeepSearchRequest {
    pub query: DeepSearchQuery,
    /// Set when the query refines a finished search: only these can match.
    pub within: Option<Arc<DeepSearchCandidates>>,
}

/// The kind of content a hit was found in, in the order sources run.
#[derive(Clone, Copy, Debug, Eq, Hash, Ord, PartialEq, PartialOrd)]
pub enum DeepSearchSource {
    Path,
    Message,
    Content,
    Change,
}

impl DeepSearchSource {
    pub const ALL: [DeepSearchSource; 4] = [
        DeepSearchSource::Path,
        DeepSearchSource::Message,
        DeepSearchSource::Content,
        DeepSearchSource::Change,
    ];

    pub fn label(self) -> &'static str {
        match self {
            DeepSearchSource::Path => "Paths",
            DeepSearchSource::Message => "Commit messages",
            DeepSearchSource::Content => "File contents",
            DeepSearchSource::Change => "Commit changes",
        }
    }

    pub fn index(self) -> usize {
        self as usize
    }
}

/// Which side of a commit's diff a changed line is on.
#[derive(Clone, Copy, Debug, Eq, Hash, PartialEq)]
pub enum DeepSearchChangeSide {
    Added,
    Removed,
}

/// The commit a message or change hit belongs to.
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct DeepSearchCommit {
    pub id: CommitId,
    pub summary: Arc<str>,
    pub author: Arc<str>,
    pub time: SystemTime,
}

/// Hits that share a pointer: one file, one commit, or one file in a commit.
/// A group never spans chunks.
#[derive(Clone, Debug)]
pub struct DeepSearchGroup {
    pub source: DeepSearchSource,
    /// The checkout the path is relative to.
    pub worktree: Arc<Path>,
    /// Repository-relative path, for path, content and change hits.
    pub path: Option<PathBuf>,
    /// For message and change hits.
    pub commit: Option<DeepSearchCommit>,
    /// This group's hits in [`DeepSearchChunk::hits`].
    pub hits: Range<u32>,
}

/// One matching line.
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct DeepSearchHit {
    /// 1-based line number; 0 for a path hit.
    pub line: u32,
    /// 1-based byte column of the first match in the line.
    pub column: u32,
    /// For change hits.
    pub side: Option<DeepSearchChangeSide>,
    /// The line's display text in [`DeepSearchChunk::text`].
    pub snippet: Range<u32>,
    /// Match ranges, relative to the snippet, in [`DeepSearchChunk::ranges`].
    pub matches: Range<u32>,
    /// Matches on the line, including any outside the snippet window.
    pub match_count: u32,
}

/// A batch of results: groups in order, their hits, and one text arena.
#[derive(Clone, Debug, Default)]
pub struct DeepSearchChunk {
    pub groups: Vec<DeepSearchGroup>,
    pub hits: Vec<DeepSearchHit>,
    pub text: String,
    pub ranges: Vec<Range<u32>>,
}

impl DeepSearchChunk {
    pub fn is_empty(&self) -> bool {
        self.groups.is_empty()
    }

    pub fn hit_count(&self) -> usize {
        self.hits.len()
    }

    pub fn snippet(&self, hit: &DeepSearchHit) -> &str {
        &self.text[hit.snippet.start as usize..hit.snippet.end as usize]
    }

    pub fn match_ranges(&self, hit: &DeepSearchHit) -> &[Range<u32>] {
        &self.ranges[hit.matches.start as usize..hit.matches.end as usize]
    }

    pub fn group_hits(&self, group: &DeepSearchGroup) -> &[DeepSearchHit] {
        &self.hits[group.hits.start as usize..group.hits.end as usize]
    }

    /// Starts a group; hits pushed until the next call belong to it.
    pub fn begin_group(
        &mut self,
        source: DeepSearchSource,
        worktree: &Arc<Path>,
        path: Option<PathBuf>,
        commit: Option<DeepSearchCommit>,
    ) {
        let start = self.hits.len() as u32;
        self.groups.push(DeepSearchGroup {
            source,
            worktree: worktree.clone(),
            path,
            commit,
            hits: start..start,
        });
    }

    /// Drops the last group if no hit was pushed to it.
    pub fn end_group(&mut self) {
        if self
            .groups
            .last()
            .is_some_and(|group| group.hits.start as usize == self.hits.len())
        {
            self.groups.pop();
        }
    }

    /// Adds a hit to the open group. `line_text` is the whole line without
    /// its line break and `matches` the match ranges within it, ascending.
    pub fn push_hit(
        &mut self,
        line: u32,
        side: Option<DeepSearchChangeSide>,
        line_text: &[u8],
        matches: &[Range<usize>],
    ) {
        let Some(first) = matches.first() else {
            return;
        };
        let column = first.start as u32 + 1;
        let (snippet, ranges) = extract::push_snippet(
            &mut self.text,
            &mut self.ranges,
            line_text,
            matches,
            SNIPPET_MAX_BYTES,
        );
        self.hits.push(DeepSearchHit {
            line,
            column,
            side,
            snippet,
            matches: ranges,
            match_count: matches.len() as u32,
        });
        if let Some(group) = self.groups.last_mut() {
            group.hits.end = self.hits.len() as u32;
        }
    }

    /// Moves `other`'s groups after this chunk's, rebasing their offsets.
    pub fn append(&mut self, mut other: DeepSearchChunk) {
        if self.groups.is_empty() {
            *self = other;
            return;
        }
        let hit_base = self.hits.len() as u32;
        let text_base = self.text.len() as u32;
        let range_base = self.ranges.len() as u32;
        for group in &mut other.groups {
            group.hits = group.hits.start + hit_base..group.hits.end + hit_base;
        }
        for hit in &mut other.hits {
            hit.snippet = hit.snippet.start + text_base..hit.snippet.end + text_base;
            hit.matches = hit.matches.start + range_base..hit.matches.end + range_base;
        }
        self.groups.append(&mut other.groups);
        self.hits.append(&mut other.hits);
        self.text.push_str(&other.text);
        self.ranges.append(&mut other.ranges);
    }
}

/// Bytes git's binary heuristic looks at: a NUL in them means binary.
const BINARY_SNIFF_BYTES: usize = 8000;

/// Whether `head`, the start of a file, looks binary the way git decides it.
pub fn looks_binary(head: &[u8]) -> bool {
    memchr::memchr(0, &head[..head.len().min(BINARY_SNIFF_BYTES)]).is_some()
}

/// The UTF-8 text of a file that starts with a UTF-16 byte-order mark, so it
/// can be searched like any other text file.
pub fn utf16_text(bytes: &[u8]) -> Option<String> {
    let encoding = match bytes {
        [0xFF, 0xFE, ..] => encoding_rs::UTF_16LE,
        [0xFE, 0xFF, ..] => encoding_rs::UTF_16BE,
        _ => return None,
    };
    let (text, _) = encoding.decode_with_bom_removal(bytes);
    Some(text.into_owned())
}

/// How far one source has got.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct DeepSearchProgress {
    pub source: DeepSearchSource,
    /// Files or commits read so far.
    pub scanned: u64,
    /// Files or commits to read, once known.
    pub total: Option<u64>,
}

/// What a running search reports.
#[derive(Clone, Debug)]
pub enum DeepSearchEvent {
    Chunk(DeepSearchChunk),
    Progress(DeepSearchProgress),
    /// A source finished.
    SourceDone(DeepSearchSource),
    /// Something was skipped but the search goes on, for example a worktree
    /// that could not be opened.
    Warning(String),
}

#[cfg(test)]
mod tests;

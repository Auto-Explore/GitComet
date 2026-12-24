//! Searching commit messages and hashes with `git log`, one repository at a
//! time. The cross-repository search merges these per-repository pages.

use crate::domain::CommitId;
use std::time::{Duration, SystemTime, UNIX_EPOCH};

/// The longest search term, in bytes.
pub const MAX_TERM_BYTES: usize = 512;
/// How many commits a hash-like term reads before matching in memory.
pub const HASH_SCAN_LIMIT: usize = 50_000;
/// The most hits one search keeps across every repository.
pub const MAX_TOTAL_HITS: usize = 2_000;
/// The most `git log` output read from one repository.
pub const MAX_OUTPUT_BYTES: usize = 12 * 1024 * 1024;
/// The longest hash prefix a term can be.
const MAX_HASH_TERM: usize = 64;

/// One repository's search.
#[derive(Clone, Debug, Eq, Hash, PartialEq)]
pub struct CommitSearchQuery {
    pub term: String,
    /// Inclusive lower bound, in seconds since the Unix epoch.
    pub since: Option<i64>,
    /// Exclusive upper bound, in seconds since the Unix epoch.
    pub until: Option<i64>,
    /// The most hits to return; one more is read to tell whether more exist.
    pub limit: usize,
}

/// Why a query cannot run.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum CommitSearchQueryError {
    Empty,
    MultipleLines,
    TooLong,
    EndBeforeStart,
}

impl CommitSearchQueryError {
    pub fn message(self) -> &'static str {
        match self {
            Self::Empty => "Type text or a commit hash to search for.",
            Self::MultipleLines => "Search for one line of text.",
            Self::TooLong => "The search text is longer than 512 bytes.",
            Self::EndBeforeStart => "The end date is before the start date.",
        }
    }
}

impl CommitSearchQuery {
    pub fn new(term: impl Into<String>) -> Self {
        Self {
            term: term.into(),
            since: None,
            until: None,
            limit: MAX_TOTAL_HITS,
        }
    }

    /// Rejects what `git log` would misread before any process starts.
    pub fn validate(&self) -> Result<(), CommitSearchQueryError> {
        if self.term.contains(['\n', '\r']) {
            return Err(CommitSearchQueryError::MultipleLines);
        }
        if self.term.trim().is_empty() {
            return Err(CommitSearchQueryError::Empty);
        }
        if self.term.len() > MAX_TERM_BYTES {
            return Err(CommitSearchQueryError::TooLong);
        }
        if let (Some(since), Some(until)) = (self.since, self.until)
            && until <= since
        {
            return Err(CommitSearchQueryError::EndBeforeStart);
        }
        Ok(())
    }

    /// The term, trimmed.
    pub fn trimmed_term(&self) -> &str {
        self.term.trim()
    }

    /// Whether the term may be a commit hash prefix: 1 to 64 hex digits.
    pub fn is_hash_like(&self) -> bool {
        let term = self.trimmed_term();
        (1..=MAX_HASH_TERM).contains(&term.len()) && term.bytes().all(|b| b.is_ascii_hexdigit())
    }
}

/// Whether `text` is 4 to 64 hex digits, the shape of a commit hash the
/// preview may pass to Git.
pub fn is_full_or_short_hash(text: &str) -> bool {
    (4..=MAX_HASH_TERM).contains(&text.len()) && text.bytes().all(|b| b.is_ascii_hexdigit())
}

/// One matching commit.
#[derive(Clone, Debug, Eq, Hash, PartialEq)]
pub struct CommitSearchHit {
    pub id: CommitId,
    /// Committer time, in seconds since the Unix epoch.
    pub time: i64,
    pub author: String,
    /// The first line of the message.
    pub summary: String,
    /// The whole message.
    pub message: String,
}

impl CommitSearchHit {
    pub fn system_time(&self) -> SystemTime {
        if self.time >= 0 {
            UNIX_EPOCH + Duration::from_secs(self.time as u64)
        } else {
            UNIX_EPOCH
        }
    }
}

/// One repository's hits, newest first.
#[derive(Clone, Debug, Default, Eq, PartialEq)]
pub struct CommitSearchPage {
    pub hits: Vec<CommitSearchHit>,
    /// More commits matched than `limit`.
    pub more: bool,
    /// The output limit cut the listing short.
    pub truncated_output: bool,
}

/// One file a commit changed, as `git show --name-status` lists it.
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct CommitSearchFile {
    /// `A`, `M`, `D`, `T` and the like.
    pub status: char,
    pub path: String,
}

/// Parses `git log -z --format=%H%x00%ct%x00%an%x00%B` output: four
/// NUL-separated fields per commit, and a NUL between commits.
pub fn parse_log_records(output: &str) -> Vec<CommitSearchHit> {
    let mut fields = output.split('\0');
    let mut hits = Vec::new();
    while let Some(hash) = fields.next() {
        // `-z` puts a newline before the next record's first field.
        let hash = hash.trim_start_matches('\n').trim();
        if hash.is_empty() {
            break;
        }
        let (Some(time), Some(author), Some(message)) =
            (fields.next(), fields.next(), fields.next())
        else {
            break;
        };
        let message = message.trim_end_matches('\n').to_string();
        let summary = message
            .lines()
            .next()
            .unwrap_or_default()
            .trim()
            .to_string();
        hits.push(CommitSearchHit {
            id: CommitId(hash.into()),
            time: time.trim().parse().unwrap_or(0),
            author: author.to_string(),
            summary,
            message,
        });
    }
    hits
}

/// Keeps the hits whose hash starts with `term` or whose message contains it,
/// ignoring case, for a hash-like term read without `--grep`.
pub fn filter_hash_like(hits: Vec<CommitSearchHit>, term: &str) -> Vec<CommitSearchHit> {
    let term = term.trim().to_ascii_lowercase();
    hits.into_iter()
        .filter(|hit| {
            hit.id.0.to_ascii_lowercase().starts_with(&term)
                || hit.message.to_lowercase().contains(&term)
        })
        .collect()
}

/// Cuts `hits` to `limit`, saying whether anything was cut.
pub fn into_page(mut hits: Vec<CommitSearchHit>, limit: usize) -> CommitSearchPage {
    let more = hits.len() > limit;
    hits.truncate(limit);
    CommitSearchPage {
        hits,
        more,
        truncated_output: false,
    }
}

/// Parses `git show --name-status -z` output: a status, then one path, or
/// two for renames and copies.
pub fn parse_name_status(output: &str) -> Vec<CommitSearchFile> {
    let mut fields = output.split('\0').filter(|field| !field.is_empty());
    let mut files = Vec::new();
    while let Some(status) = fields.next() {
        let status = status.trim();
        let Some(code) = status.chars().next() else {
            continue;
        };
        let Some(mut path) = fields.next() else {
            break;
        };
        if matches!(code, 'R' | 'C') {
            path = fields.next().unwrap_or(path);
        }
        files.push(CommitSearchFile {
            status: code,
            path: path.to_string(),
        });
    }
    files
}

#[cfg(test)]
mod tests;

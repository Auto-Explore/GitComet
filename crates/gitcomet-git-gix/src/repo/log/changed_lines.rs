//! Which commits added or removed a line a find-bar query matches.
//!
//! Lines are compared as a set, without a diff: a line that only moved within
//! its file was neither added nor removed.

use super::commit_stats::{StatsBlob, commit_stats_looks_binary, read_stats_blob};
use super::stash_untracked_source;
use crate::repo::{GixRepo, object_id_from_commit_id};
use gitcomet_core::domain::CommitId;
use gitcomet_core::error::{Error, ErrorKind};
use gitcomet_core::history_find::HistoryFindQuery;
use gitcomet_core::services::{
    CancellationToken, ChangedLineMatch, ChangedLineSearch, ParentComparison, Result,
};
use gitcomet_core::text_format::{SideKind, TextAttributes, TextEncoding, decode_bytes};
use gix::bstr::BStr;
use gix::objs::tree::EntryMode;
use rustc_hash::FxHashMap;
use std::collections::VecDeque;
use std::hash::{DefaultHasher, Hash as _, Hasher as _};
use std::sync::Arc;

/// Trees shared by neighbouring commits are inflated once.
const OBJECT_CACHE_BYTES: usize = 8 * 1024 * 1024;
/// The store is opened again after this much content, which drops the packs
/// it mapped.
const READER_MAX_BYTES: u64 = 512 * 1024 * 1024;
const MEMO_MAX_BYTES: usize = 32 * 1024 * 1024;
const MEMO_MAX_ENTRY_BYTES: usize = 1024 * 1024;
/// A memo entry's key, its place in the queue and the map's own overhead.
const MEMO_ENTRY_OVERHEAD: usize = 96;

/// The matching lines of one file version, as sorted hashes: a line that
/// occurs twice is there twice. `None` for content that is not searched.
type MatchingLines = Option<Arc<[u64]>>;

/// Kept per blob, since each version of a file is the new side of one commit
/// and the old side of the next. The oldest entry goes first.
#[derive(Default)]
struct Memo {
    lines: FxHashMap<gix::ObjectId, MatchingLines>,
    order: VecDeque<gix::ObjectId>,
    bytes: usize,
}

impl Memo {
    fn entry_bytes(lines: &MatchingLines) -> usize {
        MEMO_ENTRY_OVERHEAD + lines.as_deref().map_or(0, std::mem::size_of_val)
    }

    fn insert(&mut self, id: gix::ObjectId, lines: MatchingLines) {
        let bytes = Self::entry_bytes(&lines);
        if bytes > MEMO_MAX_ENTRY_BYTES || self.lines.contains_key(&id) {
            return;
        }
        while self.bytes + bytes > MEMO_MAX_BYTES
            && let Some(oldest) = self.order.pop_front()
        {
            if let Some(dropped) = self.lines.remove(&oldest) {
                self.bytes -= Self::entry_bytes(&dropped);
            }
        }
        self.bytes += bytes;
        self.order.push_back(id);
        self.lines.insert(id, lines);
    }
}

/// One changed path: its content before and after, `None` where it is absent
/// or no file.
struct FileChange {
    path: gix::bstr::BString,
    old: Option<gix::ObjectId>,
    new: Option<gix::ObjectId>,
}

/// A merge and the parents it is compared with, the first parent first.
struct Merge<'a, 'repo> {
    parents: Vec<&'a gix::Tree<'repo>>,
    result: &'a gix::Tree<'repo>,
    /// For each parent the files it has and the merge has not, once needed.
    gone: Vec<Option<Vec<gix::ObjectId>>>,
}

struct Search<'repo> {
    owner: &'repo GixRepo,
    query: HistoryFindQuery,
    cancellation: CancellationToken,
    reader: Option<gix::Repository>,
    read_bytes: u64,
    memo: Memo,
    tree_diff: gix::diff::tree::State,
    blob: Vec<u8>,
}

impl GixRepo {
    pub(in crate::repo) fn changed_line_search_impl(
        &self,
        query: &HistoryFindQuery,
        cancellation: &CancellationToken,
    ) -> Box<dyn ChangedLineSearch + '_> {
        Box::new(Search::new(self, query, cancellation))
    }
}

impl ChangedLineSearch for Search<'_> {
    fn matches(
        &mut self,
        commit: &CommitId,
        compare: ParentComparison,
    ) -> Result<ChangedLineMatch> {
        let _operation = self.owner.operation_lease()?;
        self.cancellation.check_cancelled()?;
        let repo = self.take_reader()?;
        let matched = self.commit_matches(&repo, commit, compare);
        self.reader = Some(repo);
        matched
    }
}

impl<'repo> Search<'repo> {
    fn new(
        owner: &'repo GixRepo,
        query: &HistoryFindQuery,
        cancellation: &CancellationToken,
    ) -> Self {
        Self {
            owner,
            query: query.clone(),
            cancellation: cancellation.clone(),
            reader: None,
            read_bytes: 0,
            memo: Memo::default(),
            tree_diff: Default::default(),
            blob: Vec::new(),
        }
    }

    fn take_reader(&mut self) -> Result<gix::Repository> {
        if self.read_bytes < READER_MAX_BYTES
            && let Some(repo) = self.reader.take()
        {
            return Ok(repo);
        }
        self.reader = None;
        self.read_bytes = 0;
        let mut repo = self.owner.reopen_repo_apart()?;
        repo.object_cache_size_if_unset(OBJECT_CACHE_BYTES);
        Ok(repo)
    }

    fn commit_matches(
        &mut self,
        repo: &gix::Repository,
        id: &CommitId,
        compare: ParentComparison,
    ) -> Result<ChangedLineMatch> {
        let id = object_id_from_commit_id(id, repo.object_hash())
            .ok_or_else(|| backend_error("read searched commit", "not a commit id"))?;
        let commit = repo
            .find_commit(id)
            .map_err(|e| read_error("read searched commit", e))?;
        let tree = commit_tree(&commit)?;
        let compared = match compare {
            ParentComparison::EveryParent => usize::MAX,
            ParentComparison::FirstParent => 1,
        };
        let mut parents = Vec::new();
        for parent in commit.parent_ids().take(compared) {
            let Some(parent) = repo
                .try_find_object(parent)
                .map_err(|e| backend_error("read searched parent", e))?
            else {
                return Ok(ChangedLineMatch::NothingToCompare);
            };
            parents.push(commit_tree(&parent.into_commit())?);
        }
        let empty = repo.empty_tree();
        let (first, others) = match parents.split_first() {
            Some((first, others)) => (first, others),
            None => (&empty, &[][..]),
        };
        let mut matched = self.tree_matches(repo, first, &tree, others)?;
        if !matched
            && compare == ParentComparison::FirstParent
            && let Some((_, untracked)) = stash_untracked_source(repo, &commit)?
        {
            matched = self.tree_matches(repo, &empty, &untracked, &[])?;
        }
        Ok(if matched {
            ChangedLineMatch::Match
        } else {
            ChangedLineMatch::NoMatch
        })
    }

    fn tree_matches(
        &mut self,
        repo: &gix::Repository,
        old: &gix::Tree<'_>,
        new: &gix::Tree<'_>,
        other_parents: &[gix::Tree<'_>],
    ) -> Result<bool> {
        let parents: Vec<_> = std::iter::once(old).chain(other_parents).collect();
        let mut merge = Merge {
            gone: vec![None; parents.len()],
            parents,
            result: new,
        };
        for change in self.changed_files(repo, old, new)? {
            self.cancellation.check_cancelled()?;
            let matched = if other_parents.is_empty() {
                let old = self.lines_of(repo, change.old)?;
                let new = self.lines_of(repo, change.new)?;
                matches!((old, new), (Some(old), Some(new)) if old != new)
            } else {
                self.merge_changes_line(repo, &mut merge, &change)?
            };
            if matched {
                return Ok(true);
            }
        }
        Ok(false)
    }

    /// Presence is compared, not the number of lines: two sides that each add
    /// a copy of the same line would make a clean merge match by its count.
    fn merge_changes_line(
        &mut self,
        repo: &gix::Repository,
        merge: &mut Merge<'_, '_>,
        change: &FileChange,
    ) -> Result<bool> {
        let mut parents = vec![change.old];
        for parent in &merge.parents[1..] {
            let entry = blob_at(parent, change.path.as_ref())?;
            // The merge took this parent's version.
            if entry == change.new {
                return Ok(false);
            }
            parents.push(entry);
        }
        let mut versions = Vec::with_capacity(parents.len());
        for parent in &parents {
            let Some(lines) = self.lines_of(repo, *parent)? else {
                return Ok(false);
            };
            versions.push(lines);
        }
        let Some(merged) = self.lines_of(repo, change.new)? else {
            return Ok(false);
        };
        let has = |lines: &[u64], line: &u64| lines.binary_search(line).is_ok();
        let lost = versions[0].iter().any(|line| {
            !has(&merged, line) && versions[1..].iter().all(|version| has(version, line))
        });
        if lost {
            return Ok(true);
        }
        let mut gained: Vec<u64> = merged.iter().copied().collect();
        gained.retain(|line| versions.iter().all(|version| !has(version, line)));
        // A parent without this path can have the file under the name it had
        // before the other side renamed it.
        for (index, _) in parents.iter().enumerate().filter(|(_, id)| id.is_none()) {
            if gained.is_empty() {
                break;
            }
            for id in self.gone_from_parent(repo, merge, index)? {
                self.cancellation.check_cancelled()?;
                if let Some(lines) = self.lines_of(repo, Some(*id))? {
                    gained.retain(|line| !has(&lines, line));
                }
            }
        }
        Ok(!gained.is_empty())
    }

    /// The files that the parent at `index` has and the merge has not.
    fn gone_from_parent<'m>(
        &mut self,
        repo: &gix::Repository,
        merge: &'m mut Merge<'_, '_>,
        index: usize,
    ) -> Result<&'m [gix::ObjectId]> {
        if merge.gone[index].is_none() {
            let changes = self.tree_changes(repo, merge.parents[index], merge.result)?;
            let gone = changes.iter().filter(|change| change.new.is_none());
            merge.gone[index] = Some(gone.filter_map(|change| change.old).collect());
        }
        Ok(merge.gone[index].as_deref().unwrap_or_default())
    }

    /// The files a commit changes, apart from those that only moved.
    fn changed_files(
        &mut self,
        repo: &gix::Repository,
        old: &gix::Tree<'_>,
        new: &gix::Tree<'_>,
    ) -> Result<Vec<FileChange>> {
        let mut changes = self.tree_changes(repo, old, new)?;
        drop_pure_renames(&mut changes);
        Ok(changes)
    }

    fn tree_changes(
        &mut self,
        repo: &gix::Repository,
        old: &gix::Tree<'_>,
        new: &gix::Tree<'_>,
    ) -> Result<Vec<FileChange>> {
        use gix::diff::tree::recorder::Change;

        let mut recorder = gix::diff::tree::Recorder::default();
        gix::diff::tree(
            gix::objs::TreeRefIter::from_bytes(&old.data, old.id.kind()),
            gix::objs::TreeRefIter::from_bytes(&new.data, new.id.kind()),
            &mut self.tree_diff,
            &repo.objects,
            &mut recorder,
        )
        .map_err(|e| read_error("compare searched commit", e))?;
        let changes = recorder
            .records
            .into_iter()
            .map(|change| match change {
                Change::Addition {
                    entry_mode,
                    oid,
                    path,
                    ..
                } => FileChange {
                    path,
                    old: None,
                    new: file(entry_mode, oid),
                },
                Change::Deletion {
                    entry_mode,
                    oid,
                    path,
                    ..
                } => FileChange {
                    path,
                    old: file(entry_mode, oid),
                    new: None,
                },
                Change::Modification {
                    previous_entry_mode,
                    previous_oid,
                    entry_mode,
                    oid,
                    path,
                } => FileChange {
                    path,
                    old: file(previous_entry_mode, previous_oid),
                    new: file(entry_mode, oid),
                },
            })
            // Trees, submodules and mode changes.
            .filter(|change| change.old != change.new);
        Ok(changes.collect())
    }

    /// The matching lines of one version; none where the file is absent.
    fn lines_of(
        &mut self,
        repo: &gix::Repository,
        id: Option<gix::ObjectId>,
    ) -> Result<MatchingLines> {
        let Some(id) = id else {
            return Ok(Some(Arc::default()));
        };
        if let Some(lines) = self.memo.lines.get(&id) {
            return Ok(lines.clone());
        }
        let lines = match read_stats_blob(repo, id, &mut self.blob)? {
            StatsBlob::Loaded => {
                self.read_bytes += self.blob.len() as u64;
                matching_lines(&self.blob, &self.query, &self.cancellation)?
            }
            StatsBlob::LeftOut => None,
            StatsBlob::Missing => {
                return Err(Error::new(ErrorKind::MissingObject));
            }
        };
        self.memo.insert(id, lines.clone());
        Ok(lines)
    }
}

fn matching_lines(
    bytes: &[u8],
    query: &HistoryFindQuery,
    cancellation: &CancellationToken,
) -> Result<MatchingLines> {
    let has_nul = commit_stats_looks_binary(bytes);
    let plain = std::str::from_utf8(bytes)
        .ok()
        .filter(|text| !has_nul && !text.starts_with('\u{feff}'));
    let (text, encoding) = if let Some(text) = plain {
        (std::borrow::Cow::Borrowed(text), None)
    } else {
        let decoded = decode_bytes(
            bytes,
            SideKind::GitInternal,
            &TextAttributes::default(),
            None,
        );
        let encoding = decoded.format.format.encoding;
        if decoded.format.binary || has_nul && encoding.is_ascii_compatible() {
            return Ok(None);
        }
        (decoded.text, Some(encoding))
    };
    // The file's own bytes: what is shown for them can be the same for two
    // different lines, and can differ when the encoding is guessed again.
    let hash = |line: &[u8]| {
        let mut hasher = DefaultHasher::new();
        line.hash(&mut hasher);
        hasher.finish()
    };
    let matcher = query.matcher();
    let mut lines = Vec::new();
    if encoding.is_none() && matcher.can_use_single_row_literal_path() {
        let mut at = 0;
        while let Some(found) = matcher.find_range_at_or_after(&text, at) {
            let start = text[..found.start].rfind('\n').map_or(0, |end| end + 1);
            let end = text[found.end..]
                .find('\n')
                .map_or(text.len(), |end| found.end + end + 1);
            lines.push(hash(&bytes[start..end]));
            at = end;
        }
    } else {
        // Line by line: a pattern could otherwise match across lines.
        let mut raw = raw_lines(bytes, encoding.unwrap_or(TextEncoding::UTF_8));
        for line in text.split_inclusive('\n') {
            let raw = raw.next().unwrap_or_default();
            cancellation.check_cancelled()?;
            let shown = line.strip_suffix('\n').unwrap_or(line);
            if matcher.is_match(shown.strip_suffix('\r').unwrap_or(shown)) {
                lines.push(hash(raw));
            }
        }
    }
    lines.sort_unstable();
    Ok(Some(lines.into()))
}

/// The lines of `bytes` before decoding, with their line endings.
fn raw_lines(bytes: &[u8], encoding: TextEncoding) -> impl Iterator<Item = &[u8]> {
    let newline: &[u8] = if encoding == TextEncoding::UTF_16LE {
        b"\n\0"
    } else if encoding == TextEncoding::UTF_16BE {
        b"\0\n"
    } else {
        b"\n"
    };
    let mut rest = bytes;
    std::iter::from_fn(move || {
        let end = rest
            .chunks(newline.len())
            .position(|unit| unit == newline)
            .map_or(rest.len(), |unit| (unit + 1) * newline.len());
        let (line, after) = rest.split_at(end);
        rest = after;
        (!line.is_empty()).then_some(line)
    })
}

/// A file that only moved is a deletion and an addition of the same content,
/// each cancelling one of the other.
fn drop_pure_renames(changes: &mut Vec<FileChange>) {
    let mut deleted: FxHashMap<gix::ObjectId, usize> = FxHashMap::default();
    for change in changes.iter() {
        if let (Some(old), None) = (change.old, change.new) {
            *deleted.entry(old).or_default() += 1;
        }
    }
    let mut moved: FxHashMap<gix::ObjectId, usize> = FxHashMap::default();
    changes.retain(|change| {
        let (None, Some(new)) = (change.old, change.new) else {
            return true;
        };
        let Some(left) = deleted.get_mut(&new).filter(|left| **left > 0) else {
            return true;
        };
        *left -= 1;
        *moved.entry(new).or_default() += 1;
        false
    });
    changes.retain(|change| {
        let (Some(old), None) = (change.old, change.new) else {
            return true;
        };
        let Some(left) = moved.get_mut(&old).filter(|left| **left > 0) else {
            return true;
        };
        *left -= 1;
        false
    });
}

fn file(mode: EntryMode, id: gix::ObjectId) -> Option<gix::ObjectId> {
    mode.is_blob_or_symlink().then_some(id)
}

/// The file `tree` has at `path`.
pub(in crate::repo) fn blob_at(tree: &gix::Tree<'_>, path: &BStr) -> Result<Option<gix::ObjectId>> {
    let entry = tree
        .lookup_entry(path.split(|&byte| byte == b'/'))
        .map_err(|e| read_error("read searched folder", e))?;
    Ok(entry.and_then(|entry| file(entry.mode(), entry.object_id())))
}

fn commit_tree<'repo>(commit: &gix::Commit<'repo>) -> Result<gix::Tree<'repo>> {
    commit
        .tree()
        .map_err(|e| read_error("read searched commit", e))
}

/// A partial clone can lack trees as well as contents.
fn read_error(action: &str, error: impl std::error::Error + Send + Sync + 'static) -> Error {
    if gix::error::classify(&error).is_not_found() {
        return Error::new(ErrorKind::MissingObject).with_source(error);
    }
    backend_error(action, error)
}

fn backend_error(action: &str, error: impl std::fmt::Display) -> Error {
    Error::new(ErrorKind::Backend(format!("{action}: {error}")))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::test_support::open_repo;
    use gitcomet_core::test_support::git_tool::run_git;
    use gitcomet_core::text_search::TextSearchOptions;

    fn id(byte: u8) -> gix::ObjectId {
        gix::ObjectId::from([byte; 20])
    }

    #[test]
    fn the_memo_drops_its_oldest_entries_at_its_limit() {
        let mut memo = Memo::default();
        let big: Arc<[u64]> = vec![0; 100_000].into();
        for byte in 0..60 {
            memo.insert(id(byte), Some(big.clone()));
        }
        assert!(memo.bytes <= MEMO_MAX_BYTES);
        assert_eq!(memo.lines.len(), memo.order.len());
        assert!(!memo.lines.contains_key(&id(0)));
        assert!(memo.lines.contains_key(&id(59)));

        let too_big: Arc<[u64]> = vec![0; MEMO_MAX_ENTRY_BYTES].into();
        memo.insert(id(200), Some(too_big));
        assert!(!memo.lines.contains_key(&id(200)));
        assert!(memo.lines.contains_key(&id(59)));
    }

    #[test]
    fn renames_cancel_out_one_for_one() {
        let change = |path: &str, old: Option<u8>, new: Option<u8>| FileChange {
            path: path.into(),
            old: old.map(id),
            new: new.map(id),
        };
        let mut changes = vec![
            change("a", Some(1), None),
            change("b", None, Some(1)),
            change("copy", None, Some(1)),
            change("edited", Some(1), Some(2)),
            change("gone", Some(3), None),
        ];
        drop_pure_renames(&mut changes);
        let left: Vec<_> = changes
            .iter()
            .map(|change| change.path.to_string())
            .collect();
        assert_eq!(left, ["copy", "edited", "gone"]);
    }

    /// A commit can change thousands of files and a file can be long, so a
    /// search does not only stop between two commits.
    #[test]
    fn a_cancelled_search_stops_within_a_commit_and_within_a_file() {
        let dir = tempfile::tempdir().unwrap();
        run_git(dir.path(), &["init", "-q", "."]);
        std::fs::write(dir.path().join("a"), "needle\n").unwrap();
        run_git(dir.path(), &["add", "a"]);
        let author = ["-c", "user.name=T", "-c", "user.email=t@example.com"];
        run_git(
            dir.path(),
            &[&author[..], &["commit", "-q", "-m", "first"]].concat(),
        );
        let owner = open_repo(dir.path());
        let token = CancellationToken::new();
        let query = |regex| {
            let options = TextSearchOptions {
                regex,
                ..TextSearchOptions::default()
            };
            HistoryFindQuery::new("needle", options).unwrap()
        };
        let mut search = Search::new(&owner, &query(false), &token);
        let repo = search.take_reader().unwrap();
        let tree = repo.head_commit().unwrap().tree().unwrap();
        let empty = repo.empty_tree();
        assert!(search.tree_matches(&repo, &empty, &tree, &[]).unwrap());

        token.cancel();
        let kind = |error: Error| error.kind().clone();
        let between_files = search.tree_matches(&repo, &empty, &tree, &[]);
        assert!(matches!(
            kind(between_files.unwrap_err()),
            ErrorKind::Cancelled
        ));
        let between_lines = matching_lines(b"needle\n", &query(true), &token);
        assert!(matches!(
            kind(between_lines.unwrap_err()),
            ErrorKind::Cancelled
        ));
    }
}

//! Search in the lines commits added or removed.
//!
//! A commit matches when the query appears in a line it added or removed
//! against its first parent, like `git log -G`. Most changed files cannot
//! match at all, and finding that out is the costly part: every changed blob
//! would have to be read and diffed. So each blob is first tested whole for a
//! match, once per search, and the answer is kept by object id. A blob is the
//! new side of one commit and the old side of the next, so that halves the
//! reads, and a pair where neither side matches is skipped without a diff.
//! Only a side with a match is read at all. Which matching lines changed is
//! then found by counting them on each side ([`changed_lines`]); a line diff
//! runs only when counting cannot tell.

use super::emit::Emitter;
use super::history::{CommitEntry, commit_record, find_commit};
use super::pool::ordered_blocks;
use super::{SearchContext, path_buf, path_text};
use crate::repo::{GixRepo, oid_to_arc_str};
use gitcomet_core::deep_search::{
    DeepSearchChangeSide, DeepSearchChunk, DeepSearchCommit, DeepSearchSource, looks_binary,
    scan_lines,
};
use gitcomet_core::domain::CommitId;
use gitcomet_core::services::Result;
use gix::objs::FindExt as _;
use rustc_hash::FxHashMap;
use std::path::Path;
use std::sync::{Arc, Mutex};

/// Commits a worker claims at a time: few, since one commit can touch
/// thousands of files.
const CHANGE_BLOCK_COMMITS: usize = 32;
const MEMO_SHARDS: usize = 64;
/// Blobs the memo remembers before it starts forgetting, about 100 MB. A
/// history the size of the Linux kernel changes several million blobs.
const MEMO_CAPACITY: usize = 4 << 20;

/// A memo key: the object id's first 20 bytes, all of a SHA-1 id and ample
/// for a SHA-256 one. Smaller than `ObjectId`, which is sized for SHA-256.
type MemoKey = [u8; 20];

/// Whether a blob contains a match, by object id, shared by every worker.
///
/// Bounded: a shard that fills up is emptied. Forgetting only costs a
/// second read of a blob, never a wrong answer.
struct BlobMemo {
    shards: Vec<Mutex<FxHashMap<MemoKey, bool>>>,
}

impl BlobMemo {
    fn new() -> Self {
        Self {
            shards: (0..MEMO_SHARDS).map(|_| Mutex::default()).collect(),
        }
    }

    fn key(id: &gix::oid) -> MemoKey {
        let mut key = [0; 20];
        let bytes = id.as_bytes();
        let len = bytes.len().min(key.len());
        key[..len].copy_from_slice(&bytes[..len]);
        key
    }

    fn shard(&self, key: &MemoKey) -> std::sync::MutexGuard<'_, FxHashMap<MemoKey, bool>> {
        self.shards[key[0] as usize % MEMO_SHARDS]
            .lock()
            .unwrap_or_else(|e| e.into_inner())
    }

    fn get(&self, id: &gix::oid) -> Option<bool> {
        let key = Self::key(id);
        self.shard(&key).get(&key).copied()
    }

    fn insert(&self, id: &gix::oid, matches: bool) {
        let key = Self::key(id);
        let mut shard = self.shard(&key);
        if shard.len() >= MEMO_CAPACITY / MEMO_SHARDS {
            shard.clear();
        }
        shard.insert(key, matches);
    }
}

/// A worker's handle and reusable buffers.
struct Worker {
    repo: gix::Repository,
    commit: Vec<u8>,
    trees: [Vec<u8>; 2],
    blobs: [Vec<u8>; 2],
    state: gix::diff::tree::State,
}

/// One changed file: its path and each side's blob, if it is a regular file.
struct ChangedFile {
    path: gix::bstr::BString,
    old: Option<gix::ObjectId>,
    new: Option<gix::ObjectId>,
}

pub(super) fn search_changes(
    context: &SearchContext<'_>,
    owner: &GixRepo,
    root: &Arc<Path>,
    commits: &[CommitEntry],
    emitter: &mut Emitter<'_>,
) -> Result<()> {
    let query = &context.request.query;
    let within = context.request.within.as_deref();
    let commits: Vec<CommitEntry> = commits
        .iter()
        .filter(|commit| query.include_merges || commit.parents <= 1)
        .filter(|commit| {
            within.is_none_or(|within| {
                within
                    .changes
                    .contains(&CommitId(oid_to_arc_str(&commit.id)))
            })
        })
        .copied()
        .collect();
    let total = commits.len() as u64;
    let memo = BlobMemo::new();
    emitter.progress(DeepSearchSource::Change, 0, Some(total));
    ordered_blocks(
        &commits,
        CHANGE_BLOCK_COMMITS,
        context.workers,
        context.cancellation,
        || Worker {
            repo: context.worker_repo(owner),
            commit: Vec::new(),
            trees: Default::default(),
            blobs: Default::default(),
            state: Default::default(),
        },
        |worker, block| {
            let mut chunk = DeepSearchChunk::default();
            for entry in block {
                context.cancellation.check_cancelled()?;
                search_commit(context, &memo, worker, root, entry, &mut chunk)?;
            }
            Ok(chunk)
        },
        |chunk, done| {
            emitter.push(chunk);
            emitter.progress(DeepSearchSource::Change, done as u64, Some(total));
        },
    )?;
    emitter.source_done(DeepSearchSource::Change);
    Ok(())
}

fn search_commit(
    context: &SearchContext<'_>,
    memo: &BlobMemo,
    worker: &mut Worker,
    root: &Arc<Path>,
    entry: &CommitEntry,
    chunk: &mut DeepSearchChunk,
) -> Result<()> {
    let Some(files) = changed_files(context, worker, entry)? else {
        return Ok(());
    };
    let mut record: Option<DeepSearchCommit> = None;
    for file in files {
        let old_matches = file
            .old
            .is_some_and(|id| blob_matches(context, memo, &worker.repo, id, &mut worker.blobs[0]));
        let new_matches = file
            .new
            .is_some_and(|id| blob_matches(context, memo, &worker.repo, id, &mut worker.blobs[1]));
        if !old_matches && !new_matches {
            continue;
        }
        // Only a side with a match is read: a side without one holds none of
        // the matching lines, so it cannot hide a change to them. The memo can
        // answer without reading, so load what is needed here.
        if (old_matches && !load_blob(&worker.repo, file.old, &mut worker.blobs[0]))
            || (new_matches && !load_blob(&worker.repo, file.new, &mut worker.blobs[1]))
        {
            continue;
        }
        let old: &[u8] = if old_matches { &worker.blobs[0] } else { &[] };
        let new: &[u8] = if new_matches { &worker.blobs[1] } else { &[] };
        let lines = changed_lines(context, old, new);
        if lines.is_empty() {
            continue;
        }
        if record.is_none() {
            let commit = find_commit(&worker.repo, &entry.id, &mut worker.commit)?;
            record = Some(commit_record(&entry.id, &commit));
        }
        chunk.begin_group(
            DeepSearchSource::Change,
            root,
            Some(path_buf(file.path.as_ref())),
            record.clone(),
        );
        for (side, line, text) in lines {
            scan_lines(&context.matcher, text, line, |scan| {
                chunk.push_hit(scan.line, Some(side), scan.text, scan.matches);
            });
        }
        chunk.end_group();
    }
    Ok(())
}

/// The regular files `entry` changed against its first parent, filtered by
/// the search's path patterns, or `None` for a commit whose parent was not
/// cloned (a shallow boundary).
fn changed_files(
    context: &SearchContext<'_>,
    worker: &mut Worker,
    entry: &CommitEntry,
) -> Result<Option<Vec<ChangedFile>>> {
    let failed = |error: &dyn std::fmt::Display| {
        crate::repo::object_store::gix_error("gix commit tree", error.to_string())
    };
    let tree = find_commit(&worker.repo, &entry.id, &mut worker.commit)?.tree();
    let parent_tree = match entry.first_parent {
        None => None,
        Some(parent) => {
            if !worker.repo.has_object(parent) {
                return Ok(None);
            }
            Some(find_commit(&worker.repo, &parent, &mut worker.commit)?.tree())
        }
    };
    let [old_buffer, new_buffer] = &mut worker.trees;
    let old = match parent_tree {
        Some(id) => worker
            .repo
            .objects
            .find_tree_iter(&id, old_buffer)
            .map_err(|e| failed(&e))?,
        None => gix::objs::TreeRefIter::from_bytes(&[], worker.repo.object_hash()),
    };
    let new = worker
        .repo
        .objects
        .find_tree_iter(&tree, new_buffer)
        .map_err(|e| failed(&e))?;
    let mut recorder = gix::diff::tree::Recorder::default();
    gix::diff::tree(
        old,
        new,
        &mut worker.state,
        &worker.repo.objects,
        &mut recorder,
    )
    .map_err(|e| failed(&e))?;

    use gix::diff::tree::recorder::Change;
    let regular = |mode: gix::objs::tree::EntryMode, id: gix::ObjectId| {
        (mode.is_blob() && !mode.is_link()).then_some(id)
    };
    let files = recorder
        .records
        .into_iter()
        .filter_map(|change| {
            let (path, old, new) = match change {
                Change::Addition {
                    entry_mode,
                    oid,
                    path,
                    ..
                } => (path, None, regular(entry_mode, oid)),
                Change::Deletion {
                    entry_mode,
                    oid,
                    path,
                    ..
                } => (path, regular(entry_mode, oid), None),
                Change::Modification {
                    previous_entry_mode,
                    previous_oid,
                    entry_mode,
                    oid,
                    path,
                } => (
                    path,
                    regular(previous_entry_mode, previous_oid),
                    regular(entry_mode, oid),
                ),
            };
            (old.is_some() || new.is_some()).then_some(ChangedFile { path, old, new })
        })
        .filter(|file| context.filter.matches(&path_text(file.path.as_ref())))
        .collect();
    Ok(Some(files))
}

/// Whether blob `id` contains a match, read into `buffer` if the memo does
/// not already know. Binary blobs never match.
fn blob_matches(
    context: &SearchContext<'_>,
    memo: &BlobMemo,
    repo: &gix::Repository,
    id: gix::ObjectId,
    buffer: &mut Vec<u8>,
) -> bool {
    if let Some(known) = memo.get(&id) {
        buffer.clear();
        return known;
    }
    let matches =
        read_blob(repo, &id, buffer) && !looks_binary(buffer) && context.matcher.is_match(buffer);
    memo.insert(&id, matches);
    matches
}

/// Makes sure `buffer` holds blob `id`, or is empty for an absent side.
/// False if the blob cannot be read or is binary.
fn load_blob(repo: &gix::Repository, id: Option<gix::ObjectId>, buffer: &mut Vec<u8>) -> bool {
    let Some(id) = id else {
        buffer.clear();
        return true;
    };
    if buffer.is_empty() && !read_blob(repo, &id, buffer) {
        return false;
    }
    !looks_binary(buffer)
}

fn read_blob(repo: &gix::Repository, id: &gix::oid, buffer: &mut Vec<u8>) -> bool {
    match repo.objects.find_blob(id, buffer) {
        Ok(_) => true,
        Err(error) if error.is_not_found() => repo.objects.clone().find_blob(id, buffer).is_ok(),
        Err(_) => false,
    }
}

/// A changed line with a match: its side, 1-based number and text.
type ChangedLine<'a> = (DeepSearchChangeSide, u32, &'a [u8]);

/// The lines with a match that `old` to `new` removed or added, removed
/// first. `old` or `new` is empty when it has no match (or no file).
///
/// Most of the time no line diff is needed: a matching line whose text the
/// other side lacks was removed or added, and a text both sides hold equally
/// often stayed, or only moved. A line diff runs only when some matching text
/// is on both sides a different number of times, to tell which copies changed.
fn changed_lines<'a>(
    context: &SearchContext<'_>,
    old: &'a [u8],
    new: &'a [u8],
) -> Vec<ChangedLine<'a>> {
    let matcher = &context.matcher;
    let mut counts: FxHashMap<&'a [u8], [u32; 2]> = FxHashMap::default();
    let mut lines: [Vec<(u32, &'a [u8])>; 2] = Default::default();
    for (side, buffer) in [old, new].into_iter().enumerate() {
        scan_lines(matcher, buffer, 1, |scan| {
            let text = rebase(buffer, scan.text);
            counts.entry(text).or_default()[side] += 1;
            lines[side].push((scan.line, text));
        });
    }
    if counts
        .values()
        .any(|&[before, after]| before > 0 && after > 0 && before != after)
    {
        return diffed_lines(context, old, new);
    }
    let [removed, added] = lines;
    let absent = |text: &[u8], other: usize| counts[text][other] == 0;
    removed
        .into_iter()
        .filter(|(_, text)| absent(text, 1))
        .map(|(line, text)| (DeepSearchChangeSide::Removed, line, text))
        .chain(
            added
                .into_iter()
                .filter(|(_, text)| absent(text, 0))
                .map(|(line, text)| (DeepSearchChangeSide::Added, line, text)),
        )
        .collect()
}

/// `part`, a slice of `buffer` lent for a shorter while, as a slice of
/// `buffer` itself.
fn rebase<'a>(buffer: &'a [u8], part: &[u8]) -> &'a [u8] {
    let start = part.as_ptr() as usize - buffer.as_ptr() as usize;
    &buffer[start..start + part.len()]
}

/// The matching lines in the hunks of a line diff between `old` and `new`.
fn diffed_lines<'a>(
    context: &SearchContext<'_>,
    old: &'a [u8],
    new: &'a [u8],
) -> Vec<ChangedLine<'a>> {
    use gix::diff::blob::InternedInput;
    fn line_text(text: &[u8]) -> &[u8] {
        let text = text.strip_suffix(b"\n").unwrap_or(text);
        text.strip_suffix(b"\r").unwrap_or(text)
    }
    let input = InternedInput::new(old, new);
    let diff = gix::diff::blob::Diff::compute(gix::diff::blob::Algorithm::Histogram, &input);
    let mut removed = Vec::new();
    let mut added = Vec::new();
    for hunk in diff.hunks() {
        for ix in hunk.before.clone() {
            let text = line_text(input.interner[input.before[ix as usize]]);
            if context.matcher.is_match(text) {
                removed.push((DeepSearchChangeSide::Removed, ix + 1, text));
            }
        }
        for ix in hunk.after.clone() {
            let text = line_text(input.interner[input.after[ix as usize]]);
            if context.matcher.is_match(text) {
                added.push((DeepSearchChangeSide::Added, ix + 1, text));
            }
        }
    }
    removed.append(&mut added);
    removed
}

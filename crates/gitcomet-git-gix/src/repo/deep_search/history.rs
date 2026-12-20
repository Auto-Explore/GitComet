//! The commits a search reads, and commit message search.

use super::SearchContext;
use super::emit::Emitter;
use super::pool::ordered_blocks;
use crate::repo::{GixRepo, bstr_to_arc_str, oid_to_arc_str};
use crate::util::unix_seconds_to_system_time_or_epoch;
use gitcomet_core::deep_search::{DeepSearchChunk, DeepSearchCommit, DeepSearchSource, scan_lines};
use gitcomet_core::domain::CommitId;
use gitcomet_core::services::Result;
use gix::bstr::ByteSlice as _;
use gix::objs::FindExt as _;
use std::path::Path;
use std::sync::Arc;

/// Commits a message worker claims at a time.
const MESSAGE_BLOCK_COMMITS: usize = 256;

/// A commit to search, newest first.
#[derive(Clone, Copy)]
pub(super) struct CommitEntry {
    pub(super) id: gix::ObjectId,
    pub(super) first_parent: Option<gix::ObjectId>,
    pub(super) parents: u32,
}

/// The commits reachable from `HEAD`, or from every reference when the
/// search covers all branches, newest first.
pub(super) fn list_commits(
    context: &SearchContext<'_>,
    repo: &gix::Repository,
) -> Result<Vec<CommitEntry>> {
    let failed = |what: &str, error: &dyn std::fmt::Display| {
        crate::repo::object_store::gix_error(what, error.to_string())
    };
    let mut tips = Vec::new();
    let refs = crate::refs::view_cancellable(repo, context.cancellation)
        .map_err(|e| failed("gix references", &e))?;
    // An unborn HEAD has no history; a branch can still have some.
    if let Ok(Some(head)) = refs.head_oid() {
        tips.push(head);
    }
    if context.request.query.searches_all_branches() {
        let all = refs
            .all()
            .map_err(|e| failed("gix references", &e))?
            .peeled();
        for reference in all.flatten() {
            let Some(id) = reference.try_id().map(gix::Id::detach) else {
                continue;
            };
            if repo
                .find_header(id)
                .is_ok_and(|header| header.kind() == gix::object::Kind::Commit)
            {
                tips.push(id);
            }
        }
    }
    tips.sort_unstable();
    tips.dedup();
    if tips.is_empty() {
        return Ok(Vec::new());
    }
    let walk = repo
        .rev_walk(tips)
        .sorting(gix::revision::walk::Sorting::ByCommitTime(
            gix::revision::walk::CommitTimeOrder::NewestFirst,
        ))
        .use_commit_graph(true)
        .all()
        .map_err(|e| failed("gix walk", &e))?;
    let mut commits = Vec::new();
    for (ix, info) in walk.enumerate() {
        if ix % 4096 == 0 {
            context.cancellation.check_cancelled()?;
        }
        let info = info.map_err(|e| failed("gix walk", &e))?;
        let mut parents = info.parent_ids();
        let first_parent = parents.next().map(|id| id.detach());
        commits.push(CommitEntry {
            id: info.id,
            first_parent,
            parents: u32::from(first_parent.is_some()) + parents.count() as u32,
        });
    }
    Ok(commits)
}

/// The display record of a decoded commit.
pub(super) fn commit_record(id: &gix::oid, commit: &gix::objs::CommitRef<'_>) -> DeepSearchCommit {
    let summary = commit.message.lines().next().unwrap_or_default();
    let author = commit
        .author()
        .map(|author| bstr_to_arc_str(author.name))
        .unwrap_or_else(|_| Arc::from("unknown"));
    let seconds = commit.committer().map(|time| time.seconds()).unwrap_or(0);
    DeepSearchCommit {
        id: CommitId(oid_to_arc_str(id)),
        summary: bstr_to_arc_str(summary),
        author,
        time: unix_seconds_to_system_time_or_epoch(seconds),
    }
}

/// Decodes the commit `id`. Parallel readers share gix's lazily loaded pack
/// indices, so a lookup can miss while another handle loads one; that miss
/// is retried once on a fresh snapshot, as the history decoders do.
pub(super) fn find_commit<'b>(
    repo: &gix::Repository,
    id: &gix::oid,
    buffer: &'b mut Vec<u8>,
) -> Result<gix::objs::CommitRef<'b>> {
    let missing = match repo.objects.find_commit(id, buffer) {
        Ok(_) => false,
        Err(error) if error.is_not_found() => true,
        Err(error) => {
            return Err(crate::repo::object_store::gix_error(
                "gix commit object",
                error,
            ));
        }
    };
    if missing {
        repo.objects
            .clone()
            .find_commit(id, buffer)
            .map_err(|e| crate::repo::object_store::gix_error("gix commit object", e))
    } else {
        gix::objs::CommitRef::from_bytes(buffer, repo.object_hash())
            .map_err(|e| crate::repo::object_store::gix_error("gix commit object", e))
    }
}

pub(super) fn search_messages(
    context: &SearchContext<'_>,
    owner: &GixRepo,
    root: &Arc<Path>,
    commits: &[CommitEntry],
    emitter: &mut Emitter<'_>,
) -> Result<()> {
    let filtered: Vec<CommitEntry>;
    let commits = match context.request.within.as_deref() {
        Some(within) => {
            filtered = commits
                .iter()
                .filter(|commit| {
                    within
                        .messages
                        .contains(&CommitId(oid_to_arc_str(&commit.id)))
                })
                .copied()
                .collect();
            filtered.as_slice()
        }
        None => commits,
    };
    let total = commits.len() as u64;
    emitter.progress(DeepSearchSource::Message, 0, Some(total));
    ordered_blocks(
        commits,
        MESSAGE_BLOCK_COMMITS,
        context.workers,
        context.cancellation,
        || (context.worker_repo(owner), Vec::new()),
        |(repo, buffer), block| {
            context.cancellation.check_cancelled()?;
            let mut chunk = DeepSearchChunk::default();
            for entry in block {
                let commit = find_commit(repo, &entry.id, buffer)?;
                let message: &[u8] = commit.message.as_ref();
                if !context.matcher.is_match(message) {
                    continue;
                }
                chunk.begin_group(
                    DeepSearchSource::Message,
                    root,
                    None,
                    Some(commit_record(&entry.id, &commit)),
                );
                scan_lines(&context.matcher, message, 1, |scan| {
                    chunk.push_hit(scan.line, None, scan.text, scan.matches);
                });
                chunk.end_group();
            }
            Ok(chunk)
        },
        |chunk, done| {
            emitter.push(chunk);
            emitter.progress(DeepSearchSource::Message, done as u64, Some(total));
        },
    )?;
    emitter.source_done(DeepSearchSource::Message);
    Ok(())
}

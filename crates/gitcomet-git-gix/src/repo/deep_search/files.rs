//! File enumeration, path search and content search.

use super::emit::Emitter;
use super::pool::ordered_blocks;
use super::{SearchContext, SearchWorktree, path_buf, path_text};
use crate::repo::status::StatusCancellation;
use gitcomet_core::deep_search::{
    DeepSearchChunk, DeepSearchSource, PathFilter, count_line_breaks, looks_binary, scan_lines,
    utf16_text,
};
use gitcomet_core::error::{Error, ErrorKind};
use gitcomet_core::services::Result;
use gix::bstr::{BStr, BString};
use std::fs::File;
use std::io::Read;
use std::path::Path;
use std::sync::Arc;

/// Files a content worker claims at a time.
const CONTENT_BLOCK_FILES: usize = 32;
/// Largest piece of a file held in memory; bigger files are scanned in
/// line-aligned blocks of this size, so file size is never capped.
#[cfg(not(test))]
const READ_BLOCK_BYTES: usize = 16 << 20;
/// Small in tests, so block boundaries are exercised without huge fixtures.
#[cfg(test)]
const READ_BLOCK_BYTES: usize = 64 << 10;
#[cfg(test)]
pub(super) const READ_BLOCK_BYTES_FOR_TESTS: usize = READ_BLOCK_BYTES;

/// The files of one checkout that the search may read, sorted by path.
pub(super) struct Listing {
    pub(super) root: Arc<Path>,
    pub(super) files: Vec<BString>,
}

pub(super) fn list_worktrees(
    context: &SearchContext<'_>,
    worktrees: &[SearchWorktree],
) -> Result<Vec<Listing>> {
    worktrees
        .iter()
        .map(|worktree| list_files(context, worktree))
        .collect()
}

fn list_files(context: &SearchContext<'_>, worktree: &SearchWorktree) -> Result<Listing> {
    let query = &context.request.query;
    let repo = worktree.repo.to_thread_local();
    let backend = |what: &str, error: &dyn std::fmt::Display| {
        Error::new(ErrorKind::Backend(format!("{what}: {error}")))
    };
    let index = repo
        .index_or_empty()
        .map_err(|e| backend("gix index", &e))?;
    let options = repo
        .dirwalk_options()
        .map_err(|e| backend("gix dirwalk options", &e))?
        .emit_tracked(true)
        .emit_untracked(gix::dir::walk::EmissionMode::Matching)
        .emit_ignored(
            query
                .include_ignored
                .then_some(gix::dir::walk::EmissionMode::Matching),
        )
        .emit_pruned(false)
        .emit_empty_directories(false)
        .recurse_repositories(false);
    let mut delegate = CollectFiles {
        filter: &context.filter,
        untracked: query.include_untracked,
        ignored: query.include_ignored,
        files: Vec::new(),
    };
    let interrupt = StatusCancellation::new(context.cancellation)?;
    repo.dirwalk(
        &index,
        Vec::<BString>::new(),
        &interrupt.interrupt,
        options,
        &mut delegate,
    )
    .map_err(|e| backend("gix dirwalk", &e))?;
    drop(interrupt);
    context.cancellation.check_cancelled()?;
    let mut files = delegate.files;
    files.sort_unstable();
    files.dedup();
    Ok(Listing {
        root: worktree.root.clone(),
        files,
    })
}

struct CollectFiles<'a> {
    filter: &'a PathFilter,
    untracked: bool,
    ignored: bool,
    files: Vec<BString>,
}

impl gix::dir::walk::Delegate for CollectFiles<'_> {
    fn emit(
        &mut self,
        entry: gix::dir::EntryRef<'_>,
        _collapsed_directory_status: Option<gix::dir::entry::Status>,
    ) -> gix::dir::walk::Action {
        use gix::dir::entry::{Kind, Status};
        // Symlinks are not followed: their target can be outside the checkout.
        if entry.disk_kind != Some(Kind::File) {
            return gix::dir::walk::Action::Continue(());
        }
        let wanted = match entry.status {
            Status::Tracked => true,
            Status::Untracked => self.untracked,
            Status::Ignored(_) => self.ignored,
            Status::Pruned => false,
        };
        if wanted
            && !gitcomet_core::path_utils::has_service_owned_git_component(&entry.rela_path)
            && self.filter.matches(&path_text(entry.rela_path.as_ref()))
        {
            self.files.push(entry.rela_path.clone().into_owned());
        }
        gix::dir::walk::Action::Continue(())
    }

    fn can_recurse(
        &mut self,
        entry: gix::dir::EntryRef<'_>,
        for_deletion: Option<gix::dir::walk::ForDeletionMode>,
        worktree_root_is_repository: bool,
    ) -> bool {
        use gix::dir::entry::Status;
        if self
            .filter
            .excludes_directory(&path_text(entry.rela_path.as_ref()))
        {
            return false;
        }
        if self.ignored
            && matches!(entry.status, Status::Ignored(_))
            && entry
                .disk_kind
                .is_some_and(|kind| kind == gix::dir::entry::Kind::Directory)
        {
            return true;
        }
        entry.status.can_recurse(
            entry.disk_kind,
            entry.pathspec_match,
            for_deletion,
            worktree_root_is_repository,
        )
    }
}

pub(super) fn search_paths(
    context: &SearchContext<'_>,
    listings: &[Listing],
    emitter: &mut Emitter<'_>,
) -> Result<()> {
    let total: usize = listings.iter().map(|listing| listing.files.len()).sum();
    let mut scanned = 0usize;
    for listing in listings {
        let mut chunk = DeepSearchChunk::default();
        for (ix, file) in listing.files.iter().enumerate() {
            if ix % 4096 == 0 {
                context.cancellation.check_cancelled()?;
            }
            let bytes: &[u8] = file.as_ref();
            scan_lines(&context.matcher, bytes, 0, |scan| {
                chunk.begin_group(
                    DeepSearchSource::Path,
                    &listing.root,
                    Some(path_buf(file.as_ref())),
                    None,
                );
                chunk.push_hit(0, None, scan.text, scan.matches);
                chunk.end_group();
            });
            if chunk.hit_count() >= gitcomet_core::deep_search::CHUNK_TARGET_HITS {
                emitter.push(std::mem::take(&mut chunk));
            }
        }
        emitter.push(chunk);
        scanned += listing.files.len();
        emitter.progress(DeepSearchSource::Path, scanned as u64, Some(total as u64));
    }
    emitter.source_done(DeepSearchSource::Path);
    Ok(())
}

pub(super) fn search_contents(
    context: &SearchContext<'_>,
    listings: &[Listing],
    emitter: &mut Emitter<'_>,
) -> Result<()> {
    let within = context.request.within.as_deref();
    let candidates: Vec<Vec<&BString>> = listings
        .iter()
        .map(|listing| {
            listing
                .files
                .iter()
                .filter(|file| {
                    within.is_none_or(|within| {
                        within
                            .files
                            .contains(&(listing.root.clone(), path_buf(file.as_ref())))
                    })
                })
                .collect()
        })
        .collect();
    let total: usize = candidates.iter().map(Vec::len).sum();
    let mut before = 0usize;
    emitter.progress(DeepSearchSource::Content, 0, Some(total as u64));
    for (listing, files) in listings.iter().zip(&candidates) {
        ordered_blocks(
            files,
            CONTENT_BLOCK_FILES,
            context.workers,
            context.cancellation,
            || Vec::with_capacity(64 << 10),
            |buffer, block| {
                let mut chunk = DeepSearchChunk::default();
                for file in block {
                    context.cancellation.check_cancelled()?;
                    // An unreadable file (removed mid-search, no permission)
                    // has nothing to report.
                    let _ = scan_file(context, &listing.root, file.as_ref(), buffer, &mut chunk);
                }
                Ok(chunk)
            },
            |chunk, done| {
                emitter.push(chunk);
                emitter.progress(
                    DeepSearchSource::Content,
                    (before + done) as u64,
                    Some(total as u64),
                );
            },
        )?;
        before += files.len();
    }
    emitter.source_done(DeepSearchSource::Content);
    Ok(())
}

/// Reads until `buffer` holds `limit` bytes or the file ends; returns
/// whether it ended.
fn fill(file: &mut File, buffer: &mut Vec<u8>, limit: usize) -> std::io::Result<bool> {
    let want = limit.saturating_sub(buffer.len()) as u64;
    let read = file.by_ref().take(want).read_to_end(buffer)?;
    Ok((read as u64) < want)
}

fn scan_file(
    context: &SearchContext<'_>,
    root: &Arc<Path>,
    relative: &BStr,
    buffer: &mut Vec<u8>,
    chunk: &mut DeepSearchChunk,
) -> std::io::Result<()> {
    let relative_path = path_buf(relative);
    let mut file = File::open(root.join(&relative_path))?;
    buffer.clear();
    let ended = fill(&mut file, buffer, READ_BLOCK_BYTES)?;

    if matches!(buffer.as_slice(), [0xFF, 0xFE, ..] | [0xFE, 0xFF, ..]) {
        if !ended {
            file.read_to_end(buffer)?;
        }
        if let Some(text) = utf16_text(buffer) {
            chunk.begin_group(DeepSearchSource::Content, root, Some(relative_path), None);
            scan_lines(&context.matcher, text.as_bytes(), 1, |scan| {
                chunk.push_hit(scan.line, None, scan.text, scan.matches);
            });
            chunk.end_group();
        }
        return Ok(());
    }
    if looks_binary(buffer) {
        return Ok(());
    }

    chunk.begin_group(DeepSearchSource::Content, root, Some(relative_path), None);
    let scanned = scan_blocks(context, &mut file, buffer, ended, chunk);
    chunk.end_group();
    scanned
}

/// Scans `buffer` and the rest of `file` in line-aligned blocks.
fn scan_blocks(
    context: &SearchContext<'_>,
    file: &mut File,
    buffer: &mut Vec<u8>,
    mut ended: bool,
    chunk: &mut DeepSearchChunk,
) -> std::io::Result<()> {
    let mut line = 1u32;
    loop {
        let cut = if ended {
            buffer.len()
        } else {
            memchr::memrchr(b'\n', buffer).map_or(buffer.len(), |at| at + 1)
        };
        let (breaks, counted_to) = scan_lines(&context.matcher, &buffer[..cut], line, |scan| {
            chunk.push_hit(scan.line, None, scan.text, scan.matches);
        });
        if ended {
            break;
        }
        line += breaks + count_line_breaks(&buffer[counted_to..cut]);
        buffer.drain(..cut);
        ended = fill(file, buffer, READ_BLOCK_BYTES)?;
        if buffer.is_empty() {
            break;
        }
    }
    Ok(())
}

//! Deep search: file paths, file contents, commit messages and the lines
//! commits changed, searched in-process with gix.
//!
//! Sources run in order of cost, so cheap results arrive first: paths,
//! commit messages, file contents, commit changes. Within a source, work is
//! split into blocks that parallel workers claim; an ordered pool hands each
//! block's results to the caller in order, so the result list never reorders
//! while it grows.

use super::GixRepo;
use gitcomet_core::deep_search::{
    ByteSearchMatcher, DeepSearchEvent, DeepSearchReach, DeepSearchRequest, PathFilter,
};
use gitcomet_core::error::{Error, ErrorKind};
use gitcomet_core::services::{CancellationToken, Result};
use std::path::{Path, PathBuf};
use std::sync::Arc;

mod changes;
mod emit;
mod files;
mod history;
mod pool;

use emit::Emitter;

/// Everything a source needs, shared by its workers.
pub(super) struct SearchContext<'a> {
    pub(super) request: &'a DeepSearchRequest,
    pub(super) matcher: ByteSearchMatcher,
    pub(super) filter: PathFilter,
    pub(super) cancellation: &'a CancellationToken,
    pub(super) workers: usize,
}

/// A checkout to search, opened for this search.
pub(super) struct SearchWorktree {
    pub(super) root: Arc<Path>,
    pub(super) repo: gix::ThreadSafeRepository,
}

impl GixRepo {
    pub(super) fn deep_search_impl(
        &self,
        request: &DeepSearchRequest,
        cancellation: &CancellationToken,
        sink: &mut dyn FnMut(DeepSearchEvent),
    ) -> Result<()> {
        cancellation.check_cancelled()?;
        let query = &request.query;
        let invalid = |message: String| Error::new(ErrorKind::Backend(message));
        let context = SearchContext {
            request,
            matcher: ByteSearchMatcher::new(&query.text, query.options).map_err(invalid)?,
            filter: PathFilter::new(&query.include, &query.exclude).map_err(invalid)?,
            cancellation,
            workers: worker_count(),
        };
        let mut emitter = Emitter::new(sink);
        let sources = query.sources;

        let worktrees = if sources.paths || sources.contents {
            self.search_worktrees(&context, &mut emitter)?
        } else {
            Vec::new()
        };
        let listings = if worktrees.is_empty() {
            Vec::new()
        } else {
            files::list_worktrees(&context, &worktrees)?
        };

        if sources.paths {
            files::search_paths(&context, &listings, &mut emitter)?;
        }
        if sources.messages || sources.changes {
            let root: Arc<Path> = Arc::from(self.spec.workdir.as_path());
            let repo = self.repo();
            let commits = history::list_commits(&context, &repo)?;
            if sources.messages {
                history::search_messages(&context, self, &root, &commits, &mut emitter)?;
            }
            if sources.contents {
                files::search_contents(&context, &listings, &mut emitter)?;
            }
            if sources.changes {
                changes::search_changes(&context, self, &root, &commits, &mut emitter)?;
            }
        } else if sources.contents {
            files::search_contents(&context, &listings, &mut emitter)?;
        }
        cancellation.check_cancelled()?;
        emitter.finish();
        Ok(())
    }

    /// This checkout, plus every other worktree of the repository when the
    /// search reaches them. A worktree that cannot be opened is reported and
    /// skipped.
    fn search_worktrees(
        &self,
        context: &SearchContext<'_>,
        emitter: &mut Emitter<'_>,
    ) -> Result<Vec<SearchWorktree>> {
        let own = self.store.read().expect("repo store").repo.clone();
        let own_root: Arc<Path> = Arc::from(self.spec.workdir.as_path());
        let mut worktrees = Vec::new();
        if own.work_dir().is_some() {
            worktrees.push(SearchWorktree {
                root: own_root.clone(),
                repo: own,
            });
        }
        if context.request.query.reach != DeepSearchReach::AllWorktrees {
            return Ok(worktrees);
        }
        let own_canonical = canonical(&self.spec.workdir);
        for worktree in self.list_worktrees_cancellable_impl(context.cancellation)? {
            context.cancellation.check_cancelled()?;
            if worktree.bare || worktree.missing || canonical(&worktree.path) == own_canonical {
                continue;
            }
            match gix::open(&worktree.path) {
                Ok(repo) => worktrees.push(SearchWorktree {
                    root: Arc::from(worktree.path.as_path()),
                    repo: repo.into_sync(),
                }),
                Err(error) => emitter.warn(format!(
                    "Skipped worktree {}: {error}",
                    worktree.path.display()
                )),
            }
        }
        Ok(worktrees)
    }
}

fn canonical(path: &Path) -> PathBuf {
    std::fs::canonicalize(path).unwrap_or_else(|_| path.to_path_buf())
}

/// Delta-base cache shared out among a search's workers. gix gives each
/// handle 96 MiB by default, which a pool of workers would multiply; on a
/// large history a share of a few MiB searches as fast as 96 MiB does.
const PACK_CACHE_BUDGET: usize = 64 * 1024 * 1024;

impl SearchContext<'_> {
    /// A handle for one of this search's workers, with its share of the
    /// delta-base cache.
    pub(super) fn worker_repo(&self, owner: &GixRepo) -> gix::Repository {
        let mut repo = owner.repo();
        let limit = PACK_CACHE_BUDGET / self.workers.max(1);
        repo.objects.set_pack_cache(move || {
            Box::new(gix::odb::pack::cache::lru::StaticLinkedList::<64>::new(
                limit,
            ))
        });
        repo
    }
}

/// All cores but one, so the UI and the store stay responsive.
fn worker_count() -> usize {
    std::thread::available_parallelism()
        .map_or(4, usize::from)
        .saturating_sub(1)
        .clamp(1, 16)
}

/// A repository-relative gix path as `/`-separated text, for filters and
/// display.
pub(super) fn path_text(path: &gix::bstr::BStr) -> std::borrow::Cow<'_, str> {
    use gix::bstr::ByteSlice;
    path.to_str_lossy()
}

pub(super) fn path_buf(path: &gix::bstr::BStr) -> PathBuf {
    gix::path::from_bstr(path)
        .map(std::borrow::Cow::into_owned)
        .unwrap_or_else(|_| PathBuf::from(path_text(path).as_ref()))
}

#[cfg(test)]
mod tests;

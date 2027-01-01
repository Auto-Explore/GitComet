use super::{
    GitlinkStatusCapabilityCacheEntry, GixRepo, RepoFileStamp, TreeIndexCacheEntry,
    conflict_stages::conflict_kind_from_stage_mask, git_ops::head_upstream_divergence,
    repo_file_stamp,
};
use crate::util::{
    git_workdir_cmd_for, path_buf_from_git_bytes, push_literal_paths, run_git_background_output,
    run_git_parsed_stdout_cancellable,
};
use gitcomet_core::domain::{
    FileConflictKind, FileStatus, FileStatusKind, RepoStatus, SubmoduleChanges, UpstreamDivergence,
};
use gitcomet_core::error::{Error, ErrorKind};
use gitcomet_core::process::{GitVersion, current_git_runtime};
use gitcomet_core::services::{CancellationToken, Result};
use gix::error::ResultExt as _;
use rustc_hash::{FxHashMap, FxHashSet};
use std::path::{Path, PathBuf};

mod cancellation;
mod scan;
mod worker_limit;

#[cfg(test)]
#[path = "status/cancellation_tests.rs"]
mod cancellation_tests;

#[cfg(all(test, unix))]
mod filter_tests;

#[cfg(test)]
#[path = "status/refresh_tests.rs"]
mod refresh_tests;

use cancellation::StatusCancellation;

/// Find a kept path that is equal to, inside or above a requested path.
/// Stash preflight owns both sets, while unstage borrows the requested paths.
pub(super) fn overlapping_index_path<'a, P>(
    requested: &FxHashSet<P>,
    kept: &'a FxHashSet<PathBuf>,
) -> Option<&'a Path>
where
    P: std::borrow::Borrow<Path> + Eq + std::hash::Hash,
{
    if requested.is_empty() || kept.is_empty() {
        return None;
    }
    requested
        .iter()
        .find_map(|path| path.borrow().ancestors().find_map(|part| kept.get(part)))
        .map(PathBuf::as_path)
        .or_else(|| {
            kept.iter()
                .map(PathBuf::as_path)
                .find(|path| path.ancestors().any(|part| requested.contains(part)))
        })
}

impl GixRepo {
    fn may_have_gitlink_status_supplement(&self, snapshot: &StatusIndex) -> bool {
        let gitmodules = repo_file_stamp(self.spec.workdir.join(".gitmodules").as_path());
        let index = snapshot.stamp.clone();
        if let Some(cached) = self
            .gitlink_status_capability
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner())
            .as_ref()
            .filter(|cached| cached.gitmodules == gitmodules && cached.index == index)
            .map(|cached| cached.may_have_gitlinks)
        {
            return cached;
        }

        let may_have_gitlinks = if gitmodules.exists {
            true
        } else {
            snapshot
                .index
                .entries()
                .iter()
                .any(|entry| entry.mode == gix::index::entry::Mode::COMMIT)
        };

        if index.uncacheable_nonce.is_some() {
            return may_have_gitlinks;
        }
        *self
            .gitlink_status_capability
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner()) =
            Some(GitlinkStatusCapabilityCacheEntry {
                gitmodules,
                index,
                may_have_gitlinks,
            });
        may_have_gitlinks
    }

    pub(super) fn status_impl(&self) -> Result<RepoStatus> {
        self.status_cancellable_impl(&CancellationToken::new())
    }

    pub(super) fn status_cancellable_impl(
        &self,
        cancellation: &CancellationToken,
    ) -> Result<RepoStatus> {
        cancellation.check_cancelled()?;
        #[cfg(feature = "benchmarks")]
        let timing = crate::status_trace::StageTimer::new("repository-config");
        let repo = self.status_repo();
        #[cfg(feature = "benchmarks")]
        drop(timing);
        // Bare repositories can display history, but have no checkout whose
        // changes we can report. Do not walk the Git directory or compare HEAD
        // against a missing index (which would report every file as deleted).
        if repo.workdir().is_none() {
            return Ok(RepoStatus::default());
        }
        #[cfg(feature = "benchmarks")]
        let timing = crate::status_trace::StageTimer::new("index-fingerprint-gitlinks");
        let snapshot = StatusIndex::read(&repo)?;
        let may_have_gitlinks = self.may_have_gitlink_status_supplement(&snapshot);
        cancellation.check_cancelled()?;
        #[cfg(feature = "benchmarks")]
        drop(timing);

        // Check whether HEAD and the index file are unchanged since the last
        // status call.  When both match, the staged (Tree→Index) result is
        // identical and we can skip the tree comparison entirely, using the
        // cheaper index-worktree-only iterator.
        #[cfg(feature = "benchmarks")]
        let timing = crate::status_trace::StageTimer::new("staged-status");
        let head_oid = super::history::gix_head_id_or_none(&repo)?;
        cancellation.check_cancelled()?;

        let cached_staged = self
            .with_cached_staged_status(head_oid, &snapshot.stamp, |cached| cached.staged.clone());
        let used_cached_staged = cached_staged.is_some();

        let mut rename_sources = FxHashMap::default();
        let staged = if let Some(cached_staged) = cached_staged {
            cached_staged
        } else {
            let tree = status_tree(&repo, head_oid)?;
            collect_staged_status_from_tree_index(
                &repo,
                &snapshot.index,
                &tree,
                &mut rename_sources,
            )?
        };
        cancellation.check_cancelled()?;
        #[cfg(feature = "benchmarks")]
        drop(timing);
        // Use the same direct worktree walk on the first scan as on cached
        // scans. The generic status iterator keeps its stat updates private
        // and can only persist them to disk; status must remain read-only.
        // This walk retains clean-file stats in memory immediately instead
        // of hashing touched-but-unchanged files again on the second scan.
        let mut unstaged = Vec::new();
        let query = gitlink_query(&repo, &snapshot.index, may_have_gitlinks, &staged);
        let (direct, gitlinks) =
            walk_beside_gitlink_query(&self.spec.workdir, query, cancellation, || {
                collect_index_worktree_status_direct(
                    &repo,
                    &snapshot,
                    current_git_runtime().version(),
                    &self.stat_refreshed_index,
                    &mut unstaged,
                    cancellation,
                )
            });
        let direct = direct?;
        cancellation.check_cancelled()?;

        #[cfg(feature = "benchmarks")]
        let _timing = crate::status_trace::StageTimer::new("finalize-and-gitlink-supplement");
        if !used_cached_staged {
            self.store_staged_status_cache(head_oid, snapshot.stamp, &staged, rename_sources);
        }

        cancellation.check_cancelled()?;
        finalize_status(
            &repo,
            &snapshot.index,
            gitlinks,
            staged,
            unstaged,
            direct.has_conflicted_unstaged,
        )
    }

    pub(super) fn worktree_status_cancellable_impl(
        &self,
        cancellation: &CancellationToken,
    ) -> Result<Vec<FileStatus>> {
        cancellation.check_cancelled()?;
        let repo = self.status_repo();
        if repo.workdir().is_none() {
            return Ok(Vec::new());
        }
        let snapshot = StatusIndex::read(&repo)?;
        let may_have_gitlinks = self.may_have_gitlink_status_supplement(&snapshot);
        let mut unstaged = Vec::new();
        let query = gitlink_query(&repo, &snapshot.index, may_have_gitlinks, &[]);
        let (direct, gitlinks) =
            walk_beside_gitlink_query(&self.spec.workdir, query, cancellation, || {
                collect_index_worktree_status_direct(
                    &repo,
                    &snapshot,
                    current_git_runtime().version(),
                    &self.stat_refreshed_index,
                    &mut unstaged,
                    cancellation,
                )
            });
        let direct = direct?;
        cancellation.check_cancelled()?;

        if should_supplement_unmerged_conflicts(
            crate::refs::operation_state(&repo)?.is_some(),
            direct.has_conflicted_unstaged,
        ) {
            apply_unmerged_conflicts(&snapshot.index, &mut unstaged)?;
            cancellation.check_cancelled()?;
        }

        apply_gitlink_outputs(gitlinks, &mut Vec::new(), &mut unstaged)?;
        cancellation.check_cancelled()?;

        sort_and_dedup_status_entries(&mut unstaged);
        Ok(unstaged)
    }

    pub(super) fn staged_status_cancellable_impl(
        &self,
        cancellation: &CancellationToken,
    ) -> Result<Vec<FileStatus>> {
        cancellation.check_cancelled()?;
        let repo = self.repo();
        if repo.workdir().is_none() {
            return Ok(Vec::new());
        }
        let head_oid = super::history::gix_head_id_or_none(&repo)?;
        let snapshot = StatusIndex::read(&repo)?;
        cancellation.check_cancelled()?;

        if let Some(cached) = self
            .with_cached_staged_status(head_oid, &snapshot.stamp, |cached| cached.staged.clone())
        {
            return Ok(cached);
        }
        // `tree_index_status()` diffs a tree against the index, so resolve HEAD to HEAD^{tree}
        // while continuing to cache by commit id.
        let head_tree_id = status_tree(&repo, head_oid)?;
        let mut rename_sources = FxHashMap::default();
        let mut staged = collect_staged_status_from_tree_index(
            &repo,
            &snapshot.index,
            &head_tree_id,
            &mut rename_sources,
        )?;
        cancellation.check_cancelled()?;
        let mut query = gitlink_query(
            &repo,
            &snapshot.index,
            self.may_have_gitlink_status_supplement(&snapshot),
            &staged,
        );
        // A checkout asked directly has nothing staged, by its selection.
        query.checkouts.clear();
        let gitlinks = run_gitlink_query(&self.spec.workdir, query, cancellation);
        apply_gitlink_outputs(gitlinks, &mut staged, &mut Vec::new())?;
        cancellation.check_cancelled()?;
        sort_and_dedup_status_entries(&mut staged);
        remove_conflicted_paths_from_staged(
            &mut staged,
            unmerged_conflicts(&snapshot.index)?
                .into_iter()
                .map(|(path, _)| path),
        );
        self.store_staged_status_cache(head_oid, snapshot.stamp, &staged, rename_sources);
        Ok(staged)
    }

    /// Every index path a staged change occupies, both sides of a staged rename
    /// included. `staged_status_impl` reports a rename as its destination alone,
    /// which is all a status list needs but not enough to reset one: the source
    /// path still carries the staged deletion, and resetting only the
    /// destination leaves half a rename in the index.
    ///
    /// Conflicted paths are excluded, as they are from `staged_status_impl`.
    pub(super) fn staged_index_paths_impl(&self) -> Result<Vec<PathBuf>> {
        let repo = self.repo();
        let Some(head_oid) = super::history::gix_head_id_or_none(&repo)? else {
            return Ok(self
                .status_impl()?
                .staged
                .iter()
                .map(|entry| entry.path.clone())
                .collect());
        };

        let head_tree_id = tree_id_for_commit(&repo, &head_oid)?;
        let mut paths = collect_staged_index_paths_from_tree_index(&repo, &head_tree_id)?;
        let conflicted: FxHashSet<PathBuf> = gix_unmerged_conflicts(&repo)?
            .into_iter()
            .map(|(path, _)| path)
            .collect();
        paths.retain(|path| !conflicted.contains(path));
        paths.sort_unstable();
        paths.dedup();
        Ok(paths)
    }

    pub(super) fn staged_rename_sources(
        &self,
        repo: &gix::Repository,
        head: gix::ObjectId,
        paths: &[&Path],
    ) -> Result<Vec<PathBuf>> {
        let mut requested: FxHashSet<_> = paths.iter().copied().collect();
        let has_rename =
            self.with_cached_staged_status(Some(head), &repo_index_stamp(repo), |cached| {
                requested
                    .iter()
                    .any(|path| cached.rename_sources.contains_key(*path))
            });
        if has_rename == Some(false) {
            return Ok(Vec::new());
        }

        let tree = tree_id_for_commit(repo, &head)?;
        let mut sources = Vec::new();
        let mut kept = FxHashSet::default();
        tree_index_changes(repo, &tree, "gix staged renames", |change| {
            let (path, source) = staged_change_paths(change).or_error()?;
            if requested.contains(path.as_path()) {
                sources.extend(source);
            } else {
                kept.insert(path);
                kept.extend(source);
            }
            Ok(std::ops::ControlFlow::Continue(()))
        })?;
        if sources.is_empty() {
            return Ok(sources);
        }

        requested.extend(sources.iter().map(PathBuf::as_path));
        if let Some(other) = overlapping_index_path(&requested, &kept) {
            return Err(Error::new(ErrorKind::Backend(format!(
                "Unstage this rename together with {}.",
                other.display()
            ))));
        }
        Ok(sources)
    }

    pub(super) fn upstream_divergence_cancellable_impl(
        &self,
        cancellation: &CancellationToken,
    ) -> Result<Option<UpstreamDivergence>> {
        cancellation.check_cancelled()?;
        // A fresh open so upstream config written since this repo was opened
        // (`branch.<name>.remote`/`merge`) is honoured; the walk itself is
        // memoized by tip pair, which is where the time went.
        let repo = self.reopen_repo()?;
        head_upstream_divergence(&repo, &self.divergence_cache, Some(cancellation))
    }

    pub(super) fn with_cached_staged_status<T>(
        &self,
        head_oid: Option<gix::ObjectId>,
        index_stamp: &RepoFileStamp,
        read: impl FnOnce(&TreeIndexCacheEntry) -> T,
    ) -> Option<T> {
        let guard = self
            .tree_index_cache
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner());
        guard
            .as_ref()
            .filter(|cached| cached.head_oid == head_oid && &cached.index_stamp == index_stamp)
            .map(read)
    }

    fn store_staged_status_cache(
        &self,
        head_oid: Option<gix::ObjectId>,
        index_stamp: RepoFileStamp,
        staged: &[FileStatus],
        rename_sources: FxHashMap<PathBuf, PathBuf>,
    ) {
        let mut cache = self
            .tree_index_cache
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner());
        if index_stamp.uncacheable_nonce.is_some() {
            *cache = None;
            return;
        }
        *cache = Some(TreeIndexCacheEntry {
            head_oid,
            index_stamp,
            staged: staged.to_vec(),
            rename_sources,
        });
    }
}

fn should_supplement_unmerged_conflicts(
    repo_has_in_progress_state: bool,
    has_conflicted_unstaged: bool,
) -> bool {
    repo_has_in_progress_state || has_conflicted_unstaged
}

fn finalize_status(
    repo: &gix::Repository,
    index: &gix::index::State,
    gitlinks: GitlinkOutputs,
    mut staged: Vec<FileStatus>,
    mut unstaged: Vec<FileStatus>,
    has_conflicted_unstaged: bool,
) -> Result<RepoStatus> {
    // Some platforms may omit certain unmerged shapes (notably stage-1-only both-deleted
    // conflicts) from gix status output. Supplement conflict entries from the index's unmerged
    // stages only when the repository is in an in-progress operation or gix already surfaced
    // conflicts.
    if should_supplement_unmerged_conflicts(
        crate::refs::operation_state(repo)?.is_some(),
        has_conflicted_unstaged,
    ) {
        apply_unmerged_conflicts(index, &mut unstaged)?;
    }

    apply_gitlink_outputs(gitlinks, &mut staged, &mut unstaged)?;

    sort_and_dedup_status_entries(&mut staged);
    sort_and_dedup_status_entries(&mut unstaged);
    remove_conflicted_paths_from_staged(
        &mut staged,
        unstaged
            .iter()
            .filter(|entry| entry.kind == FileStatusKind::Conflicted)
            .map(|entry| entry.path.clone()),
    );

    Ok(RepoStatus {
        staged: std::sync::Arc::new(staged),
        unstaged: std::sync::Arc::new(unstaged),
    })
}

fn apply_unmerged_conflicts(
    index: &gix::index::State,
    unstaged: &mut Vec<FileStatus>,
) -> Result<()> {
    merge_unmerged_conflicts(unstaged, unmerged_conflicts(index)?);
    Ok(())
}

/// Marks each conflicted path's first unstaged entry, or adds one.
fn merge_unmerged_conflicts(
    unstaged: &mut Vec<FileStatus>,
    conflicts: Vec<(PathBuf, FileConflictKind)>,
) {
    if conflicts.is_empty() {
        return;
    }
    // Conflict paths are distinct, so indexing the entries up front finds the
    // same entry a scan per conflict did.
    let targets: Vec<Option<usize>> = {
        let mut first = FxHashMap::with_capacity_and_hasher(unstaged.len(), Default::default());
        for (ix, entry) in unstaged.iter().enumerate() {
            first.entry(entry.path.as_path()).or_insert(ix);
        }
        conflicts
            .iter()
            .map(|(path, _)| first.get(path.as_path()).copied())
            .collect()
    };
    for ((path, conflict_kind), target) in conflicts.into_iter().zip(targets) {
        match target {
            Some(ix) => {
                unstaged[ix].kind = FileStatusKind::Conflicted;
                unstaged[ix].conflict = Some(conflict_kind);
            }
            None => unstaged.push(FileStatus {
                path,
                kind: FileStatusKind::Conflicted,
                conflict: Some(conflict_kind),
                submodule: None,
            }),
        }
    }
}

// Compare the very commit used as the cache key, even if HEAD moves.
fn status_tree(repo: &gix::Repository, head: Option<gix::ObjectId>) -> Result<gix::ObjectId> {
    match head {
        Some(id) => tree_id_for_commit(repo, &id),
        None => Ok(gix::ObjectId::empty_tree(repo.object_hash())),
    }
}

pub(super) fn tree_id_for_commit(
    repo: &gix::Repository,
    commit_id: &gix::ObjectId,
) -> Result<gix::ObjectId> {
    repo.find_commit(*commit_id)
        .map_err(|e| Error::new(ErrorKind::Backend(format!("gix commit lookup: {e}"))))?
        .tree_id()
        .map(|id| id.detach())
        .map_err(|e| Error::new(ErrorKind::Backend(format!("gix commit tree id: {e}"))))
}

/// Every path in the repository. With no pathspec, or one whose empty patterns
/// match the prefix, gix limits a walk to the process's working directory
/// whenever the app was started inside the worktree.
fn whole_repository_pathspec(repo: &gix::Repository) -> Result<gix::Pathspec<'_>> {
    gix::Pathspec::new(
        repo,
        false,
        std::iter::empty::<gix::bstr::BString>(),
        false,
        || -> gix::Result<gix::worktree::Stack> {
            unreachable!("empty patterns never require pathspec attributes")
        },
    )
    .map_err(|e| Error::new(ErrorKind::Backend(format!("gix pathspec: {e}"))))
}

/// Pass each change between `tree_id` and the index to `on_change`, over the
/// whole repository. A failed walk is reported as `walk`.
pub(super) fn tree_index_changes(
    repo: &gix::Repository,
    tree_id: &gix::ObjectId,
    walk: &str,
    on_change: impl FnMut(gix::diff::index::ChangeRef<'_, '_>) -> gix::Result<gix::diff::index::Action>,
) -> Result<()> {
    let index = current_index(repo)?;
    if index_is_tree(&index, tree_id) {
        return Ok(());
    }
    compare_tree_with_index(repo, tree_id, &index, walk, on_change)
}

/// Whether the index holds exactly the tree `tree_id`, by the root of the
/// trees it caches. Git drops that root when an entry is added, removed,
/// changed, conflicted or only intended to be added, and trusts it likewise.
fn index_is_tree(index: &gix::index::State, tree_id: &gix::hash::oid) -> bool {
    index.tree().is_some_and(|root| {
        root.id == tree_id
            && root
                .num_entries
                .is_some_and(|entries| entries as usize == index.entries().len())
    })
}

fn compare_tree_with_index(
    repo: &gix::Repository,
    tree_id: &gix::hash::oid,
    index: &gix::index::State,
    walk: &str,
    mut on_change: impl FnMut(
        gix::diff::index::ChangeRef<'_, '_>,
    ) -> gix::Result<gix::diff::index::Action>,
) -> Result<()> {
    // An empty index cannot have a rename destination. This also avoids
    // gix's files-only HEAD reader for an absent index.
    let renames = if index.entries().is_empty() {
        gix::status::tree_index::TrackRenames::Disabled
    } else {
        gix::status::tree_index::TrackRenames::AsConfigured
    };
    let mut pathspec = whole_repository_pathspec(repo)?;
    repo.tree_index_status(
        tree_id,
        index,
        Some(&mut pathspec),
        renames,
        |change, _, _| on_change(change),
    )
    .map_err(|e| Error::new(ErrorKind::Backend(format!("{walk}: {e}"))))?;
    Ok(())
}

fn collect_staged_status_from_tree_index(
    repo: &gix::Repository,
    index: &gix::index::State,
    head_oid: &gix::ObjectId,
    rename_sources: &mut FxHashMap<PathBuf, PathBuf>,
) -> Result<Vec<FileStatus>> {
    let mut staged = Vec::new();
    if index_is_tree(index, head_oid) {
        return Ok(staged);
    }
    compare_tree_with_index(repo, head_oid, index, "gix tree/index status", |change| {
        collect_tree_index_change(change, &mut staged, rename_sources).or_error()?;
        Ok(std::ops::ControlFlow::Continue(()))
    })?;
    Ok(staged)
}

fn collect_staged_index_paths_from_tree_index(
    repo: &gix::Repository,
    head_tree_id: &gix::ObjectId,
) -> Result<Vec<PathBuf>> {
    let mut paths = Vec::new();
    tree_index_changes(repo, head_tree_id, "gix tree/index status", |change| {
        let (path, source) = staged_change_paths(change).or_error()?;
        paths.push(path);
        paths.extend(source);
        Ok(std::ops::ControlFlow::Continue(()))
    })?;
    Ok(paths)
}

fn staged_change_paths(
    change: gix::diff::index::ChangeRef<'_, '_>,
) -> Result<(PathBuf, Option<PathBuf>)> {
    let path = path_buf_from_git_bytes(change.location().as_ref(), "gix status staged path")?;
    let source = match change {
        gix::diff::index::ChangeRef::Rewrite {
            source_location,
            copy: false,
            ..
        } => Some(path_buf_from_git_bytes(
            source_location.as_ref(),
            "gix status staged rename source",
        )?),
        _ => None,
    };
    Ok((path, source))
}

fn kind_priority(kind: FileStatusKind) -> u8 {
    match kind {
        FileStatusKind::Conflicted => 5,
        FileStatusKind::Renamed => 4,
        FileStatusKind::Deleted => 3,
        FileStatusKind::Added => 2,
        FileStatusKind::Modified => 1,
        FileStatusKind::Untracked => 0,
    }
}

fn sort_and_dedup_status_entries(entries: &mut Vec<FileStatus>) {
    entries.sort_unstable_by(|a, b| {
        a.path
            .cmp(&b.path)
            .then_with(|| kind_priority(b.kind).cmp(&kind_priority(a.kind)))
    });
    entries.dedup_by(|later, kept| {
        let same = later.path == kept.path;
        if same {
            kept.submodule = kept.submodule.or(later.submodule);
        }
        same
    });
}

fn remove_conflicted_paths_from_staged(
    staged: &mut Vec<FileStatus>,
    conflicted: impl IntoIterator<Item = PathBuf>,
) {
    let conflicted: FxHashSet<PathBuf> = conflicted.into_iter().collect();
    if !conflicted.is_empty() {
        staged.retain(|entry| !conflicted.contains(&entry.path));
    }
}

/// A missing index is stable. A present index without a usable trailer
/// must miss even when the file metadata matches an earlier snapshot.
pub(super) fn repo_index_stamp(repo: &gix::Repository) -> RepoFileStamp {
    index_stamp_for(repo.index_path().as_path(), repo.object_hash())
}

fn index_stamp_for(path: &Path, hash_kind: gix::hash::Kind) -> RepoFileStamp {
    // A genuinely-absent index is a stable state, so the all-empty default (exists=false) is a safe,
    // cacheable stamp. But if the index *exists yet is momentarily unreadable* (a permission flip, or
    // a Windows sharing / AV lock) we must NOT fall back to the length+mtime stat stamp: during that
    // window an atomic rewrite with an identical length and unchanged/coarse mtime would make two
    // such stamps compare equal and serve a stale cache hit — the exact collision this stamp exists
    // to prevent. Return an uncacheable stamp so the read is forced fresh until the index is
    // readable again.
    let mut file = match std::fs::File::open(path) {
        Ok(file) => file,
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => {
            return RepoFileStamp::default();
        }
        Err(_) => return RepoFileStamp::uncacheable(),
    };
    let Ok(metadata) = file.metadata() else {
        return RepoFileStamp::uncacheable();
    };

    let mut stamp = RepoFileStamp {
        exists: true,
        len: metadata.len(),
        modified: metadata.modified().ok(),
        content_id: read_index_trailing_hash(&mut file, metadata.len(), hash_kind),
        ..RepoFileStamp::default()
    };
    set_index_stat_discriminators(&mut stamp, &metadata);
    if stamp.content_id.is_none() {
        stamp.uncacheable_nonce = RepoFileStamp::uncacheable().uncacheable_nonce;
    }
    stamp
}

/// Reads the trailing checksum that git/gix append to `.git/index` (a hash over the
/// entire index content), from an already-open handle. Returns `None` if the file is
/// truncated, the trailer cannot be read, or it is the null hash (written by
/// `index.skipHash`, where it cannot distinguish index states).
fn read_index_trailing_hash(
    file: &mut std::fs::File,
    len: u64,
    hash_kind: gix::hash::Kind,
) -> Option<gix::ObjectId> {
    use std::io::{Read, Seek, SeekFrom};

    let hash_len = hash_kind.len_in_bytes();
    if len < hash_len as u64 {
        return None;
    }
    file.seek(SeekFrom::End(-(hash_len as i64))).ok()?;
    // Stack buffer sized for the longest supported hash (SHA-256 = 32 bytes); avoids a heap
    // allocation on this per-status-refresh path. `get_mut` also guards `hash_len <= 32`.
    let mut buf = [0u8; 32];
    let buf = buf.get_mut(..hash_len)?;
    file.read_exact(buf).ok()?;
    let oid = gix::ObjectId::try_from(&*buf).ok()?;
    (!oid.is_null()).then_some(oid)
}

/// A single snapshot for every lane of a status refresh. Only the matching
/// trailer permits reuse of gix's mtime-based shared index. In particular,
/// two null checksums are never evidence that two versions are the same.
struct StatusIndex {
    index: gix::worktree::Index,
    stamp: RepoFileStamp,
}

impl StatusIndex {
    fn read(repo: &gix::Repository) -> Result<Self> {
        Self::open(repo, repo_index_stamp(repo), None)
    }

    fn open(
        repo: &gix::Repository,
        mut stamp: RepoFileStamp,
        shared: Option<gix::worktree::Index>,
    ) -> Result<Self> {
        if !stamp.exists && stamp.uncacheable_nonce.is_none() {
            let empty = gix::index::File::from_state(
                gix::index::State::new(repo.object_hash()),
                repo.index_path(),
            );
            return Ok(Self {
                stamp,
                index: gix::worktree::Index::new(gix_fs::FileSnapshot::new(empty)),
            });
        }
        let failure = |error| Error::new(ErrorKind::Backend(format!("gix index: {error}")));
        if let Some(checksum) = stamp.content_id {
            let index = match shared {
                Some(index) => index,
                None => repo.index_or_empty().map_err(failure)?,
            };
            if index.checksum() == Some(checksum) {
                return Ok(Self { index, stamp });
            }
        }
        let fresh = repo.open_index().map_err(failure)?;
        if fresh.checksum() != stamp.content_id {
            // The file changed between probing the trailer and parsing.
            // Never publish the new rows under the previous file's stamp.
            stamp = RepoFileStamp::uncacheable();
        }
        Ok(Self {
            stamp,
            index: gix::worktree::Index::new(gix_fs::FileSnapshot::new(fresh)),
        })
    }
}

pub(super) fn current_index(repo: &gix::Repository) -> Result<gix::worktree::Index> {
    Ok(StatusIndex::read(repo)?.index)
}

pub(super) fn index_as_on_disk(
    repo: &gix::Repository,
    index: gix::worktree::Index,
) -> Result<gix::worktree::Index> {
    Ok(StatusIndex::open(repo, repo_index_stamp(repo), Some(index))?.index)
}

#[cfg(unix)]
fn set_index_stat_discriminators(stamp: &mut RepoFileStamp, metadata: &std::fs::Metadata) {
    use std::os::unix::fs::MetadataExt;
    stamp.inode = Some(metadata.ino());
    stamp.ctime_nanos =
        Some((metadata.ctime() as i128) * 1_000_000_000 + metadata.ctime_nsec() as i128);
}

#[cfg(not(unix))]
fn set_index_stat_discriminators(_stamp: &mut RepoFileStamp, _metadata: &std::fs::Metadata) {}

pub(super) fn gix_unmerged_conflicts(
    repo: &gix::Repository,
) -> Result<Vec<(PathBuf, FileConflictKind)>> {
    let index = current_index(repo)?;
    unmerged_conflicts(&index)
}

fn unmerged_conflicts(index: &gix::index::State) -> Result<Vec<(PathBuf, FileConflictKind)>> {
    let path_backing = index.path_backing();
    let mut stage_entries = Vec::new();

    for entry in index.entries() {
        let stage = entry.stage_raw() as u8;
        if !(1..=3).contains(&stage) {
            continue;
        }

        let path = path_buf_from_git_bytes(
            entry.path_in(path_backing).as_ref(),
            "gix index unmerged conflict path",
        )?;
        stage_entries.push((path, stage));
    }

    Ok(collect_unmerged_conflicts(stage_entries))
}

fn collect_unmerged_conflicts(
    stage_entries: impl IntoIterator<Item = (PathBuf, u8)>,
) -> Vec<(PathBuf, FileConflictKind)> {
    let stage_entries = stage_entries.into_iter();
    let mut stage_masks =
        FxHashMap::with_capacity_and_hasher(stage_entries.size_hint().0, Default::default());

    for (path, stage) in stage_entries {
        let Some(shift) = stage.checked_sub(1) else {
            continue;
        };
        if shift > 2 {
            continue;
        }

        let bit = 1u8 << shift;
        stage_masks
            .entry(path)
            .and_modify(|mask| *mask |= bit)
            .or_insert(bit);
    }

    let mut conflicts = stage_masks
        .into_iter()
        .filter_map(|(path, mask)| conflict_kind_from_stage_mask(mask).map(|kind| (path, kind)))
        .collect::<Vec<_>>();
    conflicts.sort_unstable_by(|a, b| a.0.cmp(&b.0));
    conflicts
}

/// The on-disk index with the stats a worktree walk found stale but
/// content-clean, as `git status` would write them back. Status never writes
/// `.git/index`, so without this
/// every refresh re-hashes each file that was touched without changing, which
/// is ~20x the walk with `text=auto` filtering.
pub(super) struct StatRefreshedIndex {
    /// gix's snapshot of `.git/index` this copy was derived from; any rewrite
    /// of the file replaces the snapshot and drops the copy.
    base: gix::worktree::Index,
    index: gix::index::File,
    // A cached size verified by a newer Git can hide a change after the
    // user switches to an older executable without reopening the repository.
    converts_resized: bool,
}

struct WorktreeIndex<'a> {
    file: &'a gix::index::File,
    converts_resized: bool,
}

/// Avoid a second large index for a few inexpensive content checks.
const STAT_REFRESH_MIN_BYTES: u64 = 256 * 1024;
const STAT_REFRESH_MIN_ENTRIES: usize = 64;
/// Small indexes are cheap to retain, even when a few small files took costly
/// external clean filters to verify. Byte count alone does not capture that cost.
const STAT_REFRESH_SMALL_INDEX_ENTRIES: usize = 128;

fn collect_index_worktree_status_direct(
    repo: &gix::Repository,
    snapshot: &StatusIndex,
    git_version: Option<GitVersion>,
    stat_refresh: &std::sync::Mutex<Option<StatRefreshedIndex>>,
    unstaged: &mut Vec<FileStatus>,
    cancellation: &CancellationToken,
) -> Result<DirectIndexWorktreeStatus> {
    #[cfg(feature = "benchmarks")]
    let timing = crate::status_trace::StageTimer::new("index-snapshot");
    let index = &snapshot.index;
    // Until the selected Git is known, keep changes visible that could block a rebase.
    let converts_resized =
        git_version.is_some_and(|version| version >= GitVersion::STATUS_CONVERTS_RESIZED);
    let refreshed = stat_refresh
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner())
        .take()
        .filter(|refreshed| {
            refreshed.converts_resized == converts_resized
                && std::sync::Arc::ptr_eq(&refreshed.base, index)
        });
    // Every stat the walk records is read after this instant. A write just
    // after it can carry a coarser mtime from the second before (the file
    // clock lags the wall clock). Keep that second within the racy window.
    let walk_started = filetime::FileTime::now();
    #[cfg(test)]
    let walk_started = tests::STAT_REFRESH_CLOCK.with(|clock| clock.get().unwrap_or(walk_started));
    let stamp = filetime::FileTime::from_unix_time(walk_started.unix_seconds() - 1, 0);
    #[cfg(feature = "benchmarks")]
    drop(timing);
    let result = collect_index_worktree_status_direct_from_index(
        repo,
        WorktreeIndex {
            file: refreshed
                .as_ref()
                .map_or(index, |refreshed| &refreshed.index),
            converts_resized,
        },
        unstaged,
        cancellation,
    )
    .and_then(|result| {
        cancellation.check_cancelled()?;
        Ok(result)
    });
    let (status, changes) = match result {
        Ok(result) => result,
        Err(error) => {
            // An interrupted walk cannot commit partial stat updates. Keep the
            // previous complete cache unless another walk has already replaced it.
            let mut cache = stat_refresh.lock().unwrap_or_else(|e| e.into_inner());
            if cache.is_none() {
                *cache = refreshed;
            }
            return Err(error);
        }
    };
    #[cfg(feature = "benchmarks")]
    let _timing = crate::status_trace::StageTimer::new("retain-index-stats");
    if snapshot.stamp.uncacheable_nonce.is_some() {
        // A fresh read cannot reuse stats by Arc identity on the next scan.
        return Ok(status);
    }
    let refreshed = apply_stat_refresh(refreshed, index, converts_resized, changes, stamp);
    *stat_refresh
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner()) = refreshed;
    Ok(status)
}

/// Applies a walk's stat updates to the in-memory copy, as git's index write
/// would: new stats for content-clean entries, size 0 for racily modified ones
/// (so they keep comparing as changed once the timestamp moves past them).
fn apply_stat_refresh(
    refreshed: Option<StatRefreshedIndex>,
    base: &gix::worktree::Index,
    converts_resized: bool,
    changes: Vec<IndexWorktreeApplyChange>,
    stamp: filetime::FileTime,
) -> Option<StatRefreshedIndex> {
    if changes.is_empty() {
        return refreshed;
    }
    let mut refreshed = match refreshed {
        Some(refreshed) => refreshed,
        None => {
            let rehashed_bytes: u64 = changes
                .iter()
                .map(|change| match change {
                    IndexWorktreeApplyChange::NewStat { stat, .. } => u64::from(stat.size),
                    IndexWorktreeApplyChange::SetSizeToZero { .. } => 0,
                })
                .sum();
            if base.entries().len() > STAT_REFRESH_SMALL_INDEX_ENTRIES
                && rehashed_bytes < STAT_REFRESH_MIN_BYTES
                && changes.len() < STAT_REFRESH_MIN_ENTRIES
            {
                return None;
            }
            StatRefreshedIndex {
                base: base.clone(),
                index: (***base).clone(),
                converts_resized,
            }
        }
    };
    // Moving the timestamp back would make previously resolved files racy
    // again, forcing a fresh filter run or comparing annex content to its
    // pointer. If the index is newer than our safety margin, retain the old
    // entry for any newly checked file still inside that margin. It already
    // caused a content check and must do so again on the next walk.
    let previous = refreshed.index.timestamp();
    let entries = refreshed.index.entries_mut();
    for change in changes {
        match change {
            IndexWorktreeApplyChange::NewStat { entry_index, stat } => {
                if previous > stamp && i64::from(stat.mtime.secs) >= stamp.unix_seconds() {
                    continue;
                }
                if let Some(entry) = entries.get_mut(entry_index) {
                    entry.stat = stat;
                }
            }
            IndexWorktreeApplyChange::SetSizeToZero { entry_index } => {
                if let Some(entry) = entries.get_mut(entry_index) {
                    entry.stat.size = 0;
                }
            }
        }
    }
    refreshed.index.set_timestamp(previous.max(stamp));
    Some(refreshed)
}

fn collect_index_worktree_status_direct_from_index(
    repo: &gix::Repository,
    index: WorktreeIndex<'_>,
    unstaged: &mut Vec<FileStatus>,
    cancellation: &CancellationToken,
) -> Result<(DirectIndexWorktreeStatus, Vec<IndexWorktreeApplyChange>)> {
    #[cfg(feature = "benchmarks")]
    let timing = crate::status_trace::StageTimer::new("walk-options");
    let dirwalk_options = repo
        .dirwalk_options()
        .map_err(|e| {
            Error::new(ErrorKind::Backend(format!(
                "gix status dirwalk options: {e}"
            )))
        })?
        .emit_untracked(gix::dir::walk::EmissionMode::Matching);
    #[cfg(feature = "benchmarks")]
    drop(timing);
    // Git supplies child status below. The previous built-in provider used
    // Ignore::All, which also always returns None but still loads .gitmodules
    // and inspects each child's repository layout before ignoring the result.
    let collection = collect_index_worktree_status_direct_with_submodule(
        repo,
        index,
        dirwalk_options,
        unstaged,
        NoopSubmoduleStatus,
        cancellation,
    )?;
    Ok((
        DirectIndexWorktreeStatus {
            has_conflicted_unstaged: collection.has_conflicted_unstaged,
            // Status stays read-only: the stat refresh lives in memory only.
        },
        collection.index_changes,
    ))
}

#[derive(Clone, Copy)]
struct NoopSubmoduleStatus;

impl gix::status::plumbing::index_as_worktree::traits::SubmoduleStatus for NoopSubmoduleStatus {
    type Output = gix::submodule::Status;

    fn status(
        &mut self,
        _entry: &gix::index::Entry,
        _rela_path: &gix::bstr::BStr,
    ) -> gix::Result<Option<Self::Output>> {
        Ok(None)
    }
}

fn filesystem_cache_enabled(repo: &gix::Repository) -> bool {
    // Match gix's normal status path. Repository opens use its lenient config
    // policy, so an absent or invalid value gets the platform default.
    repo.config_snapshot()
        .boolean(gix::config::tree::Core::FS_CACHE)
        .unwrap_or(cfg!(windows))
}

fn collect_index_worktree_status_direct_with_submodule<S>(
    repo: &gix::Repository,
    worktree_index: WorktreeIndex<'_>,
    dirwalk_options: gix::dirwalk::Options,
    unstaged: &mut Vec<FileStatus>,
    submodule: S,
    cancellation: &CancellationToken,
) -> Result<StatusEntryCollection>
where
    S: gix::status::plumbing::index_as_worktree::traits::SubmoduleStatus<
            Output = gix::submodule::Status,
        > + Send
        + Clone,
{
    #[cfg(feature = "benchmarks")]
    let timing = crate::status_trace::StageTimer::new("attributes-and-excludes");
    let index = worktree_index.file;
    let workdir = repo
        .workdir()
        .ok_or_else(|| Error::new(ErrorKind::Backend("gix status missing workdir".into())))?;
    let attrs_and_excludes = repo
        .attributes(
            index,
            gix::worktree::stack::state::attributes::Source::WorktreeThenIdMapping,
            gix::worktree::stack::state::ignore::Source::WorktreeThenIdMappingIfNotSkipped,
            None,
        )
        .map_err(|e| Error::new(ErrorKind::Backend(format!("gix status attributes: {e}"))))?;
    #[cfg(feature = "benchmarks")]
    drop(timing);
    #[cfg(feature = "benchmarks")]
    let timing = crate::status_trace::StageTimer::new("pathspec-realpath-fs-options");
    let (pathspec, _pathspec_attr_stack) = whole_repository_pathspec(repo)?.into_parts();
    let git_dir_realpath = gix::path::realpath_opts(
        repo.git_dir(),
        repo.current_dir(),
        gix::path::realpath::MAX_SYMLINKS,
    )
    .map_err(|e| {
        Error::new(ErrorKind::Backend(format!(
            "gix status git dir realpath: {e}"
        )))
    })?;
    let fs_caps = repo
        .filesystem_options()
        .map_err(|e| Error::new(ErrorKind::Backend(format!("gix status fs options: {e}"))))?;
    let fscache = filesystem_cache_enabled(repo);
    #[cfg(feature = "benchmarks")]
    drop(timing);
    #[cfg(feature = "benchmarks")]
    let timing = crate::status_trace::StageTimer::new("case-insensitive-index");
    let accelerate_lookup = fs_caps.ignore_case.then(|| index.prepare_icase_backing());
    #[cfg(feature = "benchmarks")]
    drop(timing);
    #[cfg(feature = "benchmarks")]
    let timing = crate::status_trace::StageTimer::new("resource-cache");
    let mut resource_cache = gix::diff::resource_cache(
        repo,
        gix::diff::blob::pipeline::Mode::ToGit,
        attrs_and_excludes.detach(),
        gix::diff::blob::pipeline::WorktreeRoots {
            old_root: None,
            new_root: Some(workdir.to_owned()),
        },
    )
    .map_err(|e| {
        Error::new(ErrorKind::Backend(format!(
            "gix status resource cache: {e}"
        )))
    })?;
    super::read_filters::guard(&mut resource_cache.filter.worktree_filter);
    #[cfg(feature = "benchmarks")]
    drop(timing);
    #[cfg(feature = "benchmarks")]
    let timing = crate::status_trace::StageTimer::new("cancellation-watcher");
    let mut collector = StatusEntryCollector::new(unstaged);
    let interrupt = StatusCancellation::new(cancellation)?;
    let mut progress = cancellation::progress(&interrupt.interrupt);
    #[cfg(feature = "benchmarks")]
    drop(timing);
    #[cfg(feature = "benchmarks")]
    let timing = crate::status_trace::StageTimer::new("worker-policy");
    let thread_limit = worker_limit::for_index(
        repo,
        index,
        &mut resource_cache.filter.worktree_filter,
        cancellation,
    )?;
    #[cfg(feature = "benchmarks")]
    drop(timing);
    #[cfg(feature = "benchmarks")]
    let timing = crate::status_trace::StageTimer::new("native-walk");
    let outcome = scan::index_as_worktree_with_untracked(
        repo,
        worktree_index,
        workdir,
        &mut collector,
        submodule,
        &mut progress,
        gix::status::plumbing::index_as_worktree_with_renames::Context {
            pathspec,
            resource_cache,
            should_interrupt: &interrupt.interrupt,
            dirwalk: gix::status::plumbing::index_as_worktree_with_renames::DirwalkContext {
                git_dir_realpath: git_dir_realpath.as_path(),
                current_dir: repo.current_dir(),
                ignore_case_index_lookup: accelerate_lookup.as_ref(),
            },
        },
        gix::status::plumbing::index_as_worktree::Options {
            fs: fs_caps,
            thread_limit,
            fscache,
            stat: super::large_files::worktree_stat_options(repo).map_err(|e| {
                Error::new(ErrorKind::Backend(format!("gix status stat options: {e}")))
            })?,
        },
        dirwalk_options.into(),
    )
    .map_err(|e| {
        if cancellation.is_cancelled() {
            Error::new(ErrorKind::Cancelled)
        } else {
            Error::new(ErrorKind::Backend(format!(
                "gix status index/worktree: {e}"
            )))
        }
    })?;
    #[cfg(feature = "benchmarks")]
    {
        drop(timing);
        crate::status_trace::record_walk(&outcome, fscache, thread_limit);
    }
    #[cfg(not(feature = "benchmarks"))]
    let _ = outcome;
    cancellation.check_cancelled()?;

    collector.finish()
}

struct StatusEntryCollector<'a> {
    unstaged: &'a mut Vec<FileStatus>,
    has_conflicted_unstaged: bool,
    index_changes: Vec<IndexWorktreeApplyChange>,
    error: Option<Error>,
}

impl<'a> StatusEntryCollector<'a> {
    fn new(unstaged: &'a mut Vec<FileStatus>) -> Self {
        Self {
            unstaged,
            has_conflicted_unstaged: false,
            index_changes: Vec::new(),
            error: None,
        }
    }

    fn finish(self) -> Result<StatusEntryCollection> {
        if let Some(err) = self.error {
            Err(err)
        } else {
            Ok(StatusEntryCollection {
                has_conflicted_unstaged: self.has_conflicted_unstaged,
                index_changes: self.index_changes,
            })
        }
    }
}

impl<'a, 'index> gix::status::plumbing::index_as_worktree_with_renames::VisitEntry<'index>
    for StatusEntryCollector<'a>
{
    type ContentChange = ();
    type SubmoduleStatus = gix::submodule::Status;

    fn visit_entry(
        &mut self,
        entry: gix::status::plumbing::index_as_worktree_with_renames::Entry<
            'index,
            Self::ContentChange,
            Self::SubmoduleStatus,
        >,
    ) {
        if self.error.is_some() {
            return;
        }
        if let Err(err) = collect_index_worktree_status_entry(
            entry,
            self.unstaged,
            &mut self.has_conflicted_unstaged,
            &mut self.index_changes,
        ) {
            self.error = Some(err);
        }
    }
}

fn collect_index_worktree_status_entry<U>(
    entry: gix::status::plumbing::index_as_worktree_with_renames::Entry<'_, (), U>,
    unstaged: &mut Vec<FileStatus>,
    has_conflicted_unstaged: &mut bool,
    index_changes: &mut Vec<IndexWorktreeApplyChange>,
) -> Result<()> {
    match entry {
        gix::status::plumbing::index_as_worktree_with_renames::Entry::Modification {
            entry_index,
            rela_path,
            status,
            ..
        } => {
            if let gix::status::plumbing::index_as_worktree::EntryStatus::NeedsUpdate(stat) =
                &status
            {
                index_changes.push(IndexWorktreeApplyChange::NewStat {
                    entry_index,
                    stat: *stat,
                });
                return Ok(());
            }
            if matches!(
                &status,
                gix::status::plumbing::index_as_worktree::EntryStatus::Change(
                    gix::status::plumbing::index_as_worktree::Change::Modification {
                        set_entry_stat_size_zero: true,
                        ..
                    },
                )
            ) {
                index_changes.push(IndexWorktreeApplyChange::SetSizeToZero { entry_index });
            }
            let path = path_buf_from_git_bytes(
                rela_path.as_ref(),
                "gix status index/worktree modification path",
            )?;
            let (kind, conflict) = map_entry_status(status);
            push_unstaged_status(
                unstaged,
                has_conflicted_unstaged,
                FileStatus {
                    path,
                    kind,
                    conflict,
                    submodule: None,
                },
            );
        }
        gix::status::plumbing::index_as_worktree_with_renames::Entry::DirectoryContents {
            entry,
            ..
        } => {
            // Staging areas the filesystem service leaves are never user changes.
            if gitcomet_core::path_utils::has_service_owned_git_component(entry.rela_path.as_ref())
            {
                return Ok(());
            }
            let Some(kind) = map_directory_entry_status(entry.status) else {
                return Ok(());
            };
            let path = path_buf_from_git_bytes(
                entry.rela_path.as_ref(),
                "gix status directory entry path",
            )?;
            push_unstaged_status(
                unstaged,
                has_conflicted_unstaged,
                FileStatus {
                    path,
                    kind,
                    conflict: None,
                    submodule: None,
                },
            );
        }
        gix::status::plumbing::index_as_worktree_with_renames::Entry::Rewrite {
            source,
            dirwalk_entry,
            copy,
            ..
        } => {
            if gitcomet_core::path_utils::has_service_owned_git_component(
                dirwalk_entry.rela_path.as_ref(),
            ) {
                return push_rewrite_into_service_area(
                    source.rela_path(),
                    copy,
                    unstaged,
                    has_conflicted_unstaged,
                );
            }
            let kind = if copy {
                FileStatusKind::Added
            } else {
                FileStatusKind::Renamed
            };
            let path = path_buf_from_git_bytes(
                dirwalk_entry.rela_path.as_ref(),
                "gix status rewrite path",
            )?;
            push_unstaged_status(
                unstaged,
                has_conflicted_unstaged,
                FileStatus {
                    path,
                    kind,
                    conflict: None,
                    submodule: None,
                },
            );
        }
    }
    Ok(())
}

/// A file parked in a staging area was removed from where it was tracked.
fn push_rewrite_into_service_area(
    source: &gix::bstr::BStr,
    copy: bool,
    unstaged: &mut Vec<FileStatus>,
    has_conflicted_unstaged: &mut bool,
) -> Result<()> {
    if copy {
        return Ok(());
    }
    let path = path_buf_from_git_bytes(source, "gix status rewrite source path")?;
    push_unstaged_status(
        unstaged,
        has_conflicted_unstaged,
        FileStatus {
            path,
            kind: FileStatusKind::Deleted,
            conflict: None,
            submodule: None,
        },
    );
    Ok(())
}

fn push_unstaged_status(
    unstaged: &mut Vec<FileStatus>,
    has_conflicted_unstaged: &mut bool,
    entry: FileStatus,
) {
    *has_conflicted_unstaged |= entry.kind == FileStatusKind::Conflicted;
    unstaged.push(entry);
}

struct DirectIndexWorktreeStatus {
    has_conflicted_unstaged: bool,
}

struct StatusEntryCollection {
    has_conflicted_unstaged: bool,
    index_changes: Vec<IndexWorktreeApplyChange>,
}

enum IndexWorktreeApplyChange {
    NewStat {
        entry_index: usize,
        stat: gix::index::entry::Stat,
    },
    SetSizeToZero {
        entry_index: usize,
    },
}

/// Collect a single TreeIndex change into the `staged` list.
fn collect_tree_index_change(
    change: gix::diff::index::ChangeRef<'_, '_>,
    staged: &mut Vec<FileStatus>,
    rename_sources: &mut FxHashMap<PathBuf, PathBuf>,
) -> Result<()> {
    use gix::diff::index::ChangeRef;

    let kind = match change {
        ChangeRef::Addition { .. } | ChangeRef::Rewrite { copy: true, .. } => FileStatusKind::Added,
        ChangeRef::Deletion { .. } => FileStatusKind::Deleted,
        ChangeRef::Modification { .. } => FileStatusKind::Modified,
        ChangeRef::Rewrite { copy: false, .. } => FileStatusKind::Renamed,
    };
    let (path, source) = staged_change_paths(change)?;
    if let Some(source) = source {
        rename_sources.insert(path.clone(), source);
    }

    staged.push(FileStatus {
        path,
        kind,
        conflict: None,
        submodule: None,
    });
    Ok(())
}

fn map_entry_status<T, U>(
    status: gix::status::plumbing::index_as_worktree::EntryStatus<T, U>,
) -> (FileStatusKind, Option<FileConflictKind>) {
    use gix::status::plumbing::index_as_worktree::{Change, Conflict, EntryStatus};

    match status {
        EntryStatus::Conflict { summary, .. } => (
            FileStatusKind::Conflicted,
            Some(match summary {
                Conflict::BothDeleted => FileConflictKind::BothDeleted,
                Conflict::AddedByUs => FileConflictKind::AddedByUs,
                Conflict::DeletedByThem => FileConflictKind::DeletedByThem,
                Conflict::AddedByThem => FileConflictKind::AddedByThem,
                Conflict::DeletedByUs => FileConflictKind::DeletedByUs,
                Conflict::BothAdded => FileConflictKind::BothAdded,
                Conflict::BothModified => FileConflictKind::BothModified,
            }),
        ),
        EntryStatus::IntentToAdd => (FileStatusKind::Added, None),
        EntryStatus::NeedsUpdate(_) => (FileStatusKind::Modified, None),
        EntryStatus::Change(change) => (
            match change {
                Change::Removed => FileStatusKind::Deleted,
                Change::Type { .. } => FileStatusKind::Modified,
                Change::Modification { .. } => FileStatusKind::Modified,
                Change::SubmoduleModification(_) => FileStatusKind::Modified,
            },
            None,
        ),
    }
}

fn map_directory_entry_status(status: gix::dir::entry::Status) -> Option<FileStatusKind> {
    match status {
        // Directory-walk entries represent an unstaged change only when they are
        // genuinely untracked. `Tracked` entries are traversal metadata and must
        // not become synthetic "modified" files.
        gix::dir::entry::Status::Untracked => Some(FileStatusKind::Untracked),
        gix::dir::entry::Status::Ignored(_)
        | gix::dir::entry::Status::Tracked
        | gix::dir::entry::Status::Pruned => None,
    }
}

fn map_porcelain_v2_status_char(ch: char) -> Option<FileStatusKind> {
    match ch {
        'M' | 'T' => Some(FileStatusKind::Modified),
        'A' => Some(FileStatusKind::Added),
        'D' => Some(FileStatusKind::Deleted),
        'R' => Some(FileStatusKind::Renamed),
        'U' => Some(FileStatusKind::Conflicted),
        _ => None,
    }
}

fn push_status_entry(entries: &mut Vec<FileStatus>, path: PathBuf, kind: FileStatusKind) {
    // Deduplication is handled by sort_and_dedup() after all entries are collected.
    entries.push(FileStatus {
        path,
        kind,
        conflict: None,
        submodule: None,
    });
}

fn apply_porcelain_v2_gitlink_status_record(
    record: &[u8],
    staged: &mut Vec<FileStatus>,
    unstaged: &mut Vec<FileStatus>,
) -> Result<()> {
    let mut parts = record.splitn(9, |byte| *byte == b' ');
    let Some(kind) = parts.next() else {
        return Ok(());
    };
    if kind != b"1" {
        return Ok(());
    }

    let xy = parts.next().unwrap_or_default();
    let sub = parts.next().unwrap_or_default();
    let m_head = parts.next().unwrap_or_default();
    let m_index = parts.next().unwrap_or_default();
    let m_worktree = parts.next().unwrap_or_default();
    let _h_head = parts.next();
    let _h_index = parts.next();
    let path = parts.next().unwrap_or_default();

    if path.is_empty() {
        return Ok(());
    }

    let is_gitlink = m_head == b"160000" || m_index == b"160000" || m_worktree == b"160000";
    if !is_gitlink {
        return Ok(());
    }

    let x = xy.first().copied().map(char::from).unwrap_or('.');
    let y = xy.get(1).copied().map(char::from).unwrap_or('.');
    let path = path_buf_from_git_bytes(path, "git status porcelain v2 gitlink path")?;

    if let Some(kind) = map_porcelain_v2_status_char(x) {
        push_status_entry(staged, path.clone(), kind);
    }
    if let Some(kind) = map_porcelain_v2_status_char(y) {
        unstaged.push(FileStatus {
            path,
            kind,
            conflict: None,
            submodule: submodule_changes_field(sub),
        });
    }

    Ok(())
}

/// A porcelain v2 `<sub>` field: `N...` for a file, `S<c><m><u>` for a
/// submodule.
pub(super) fn submodule_changes_field(sub: &[u8]) -> Option<SubmoduleChanges> {
    let [b'S', commit, tracked, untracked] = sub else {
        return None;
    };
    Some(SubmoduleChanges {
        commit_changed: *commit == b'C',
        tracked_changes: *tracked == b'M',
        untracked: *untracked == b'U',
    })
}

/// Queries Git runs at once for gitlink status, and the paths one must have
/// to be worth its process: each loads the whole index before it starts.
const GITLINK_QUERIES_MAX: usize = 8;
const GITLINK_QUERY_PATHS_MIN: usize = 8;

/// Deals `paths` into the queries that `workers` threads run at once. Git
/// looks into each checked-out submodule in turn, which for a few hundred of
/// them takes seconds in one query. Paths are dealt in turn so that
/// neighbours, often one vendor directory's large checkouts, are shared out.
fn gitlink_queries(paths: Vec<PathBuf>, workers: usize) -> Vec<Vec<PathBuf>> {
    let count = workers
        .min(GITLINK_QUERIES_MAX)
        .min(paths.len() / GITLINK_QUERY_PATHS_MIN)
        .max(1);
    let mut queries = vec![Vec::with_capacity(paths.len().div_ceil(count)); count];
    for (path, query) in paths.into_iter().zip((0..count).cycle()) {
        queries[query].push(path);
    }
    queries
}

/// Whose `git status` to read.
enum GitlinkAsk<'a> {
    /// This repository's, for all of it or for `paths`.
    Repository(Option<Vec<PathBuf>>),
    /// That of the submodule checked out at this path.
    Checkout(&'a Path),
}

const GITLINK_STATUS: &str = "git status --porcelain=v2";

/// The gix walk deliberately skips submodule contents. A failed Git query
/// leaves their status unknown, so it must fail the refresh too.
fn gitlink_status_output(
    workdir: &Path,
    ask: GitlinkAsk<'_>,
    cancellation: &CancellationToken,
) -> Result<Vec<u8>> {
    cancellation.check_cancelled()?;
    let command = gitlink_status_command(workdir, ask);
    let output = run_git_background_output(command, GITLINK_STATUS, cancellation)?;
    if !output.status.success() {
        return Err(crate::util::git_command_failed_error(
            GITLINK_STATUS,
            output,
        ));
    }
    Ok(output.stdout)
}

/// What changed in the submodule checked out at `path`, `None` when its
/// gitlink is unmodified, from its status read as Git prints it: a checkout
/// can hold any number of changed files, and none of them is kept.
fn checkout_changes(
    workdir: &Path,
    path: &Path,
    recorded: gix::ObjectId,
    cancellation: &CancellationToken,
) -> Result<Option<SubmoduleChanges>> {
    cancellation.check_cancelled()?;
    let command = gitlink_status_command(workdir, GitlinkAsk::Checkout(path));
    let read = move |stdout| {
        read_checkout_changes(std::io::BufReader::new(stdout), &recorded).map_err(Error::from)
    };
    match run_git_parsed_stdout_cancellable(command, GITLINK_STATUS, false, cancellation, read) {
        Err(error) if matches!(error.kind(), ErrorKind::Git(_)) => {
            Err(error.with_context("read submodule status", Some(path)))
        }
        result => result,
    }
}

fn gitlink_status_command(workdir: &Path, ask: GitlinkAsk<'_>) -> std::process::Command {
    match ask {
        GitlinkAsk::Repository(paths) => {
            let mut command = git_workdir_cmd_for(workdir);
            // Untracked files here are gix's to find, and preparing to look
            // for them costs Git as much as the rest of a query for a few
            // paths. Told not to ignore anything in submodules, Git still
            // counts the untracked files inside them.
            command
                .arg("status")
                .arg("--porcelain=v2")
                .arg("-z")
                .arg("--untracked-files=no")
                .arg("--ignore-submodules=none");
            if let Some(paths) = paths {
                push_literal_paths(&mut command, paths);
            }
            command
        }
        GitlinkAsk::Checkout(path) => {
            let checkout = workdir.join(path);
            let mut command = git_workdir_cmd_for(&checkout);
            // Git answers for this checkout or not at all, never for a
            // repository above it.
            if let Some(above) = checkout.parent() {
                command.env("GIT_CEILING_DIRECTORIES", above);
            }
            for name in REPOSITORY_ABOVE_ENV {
                command.env_remove(name);
            }
            // What Git runs in a submodule to tell whether it is dirty, and
            // the commit it has checked out.
            command
                .arg("status")
                .arg("--porcelain=2")
                .arg("--branch")
                .arg("--no-ahead-behind");
            command
        }
    }
}

/// What a submodule's own status says changed, as Git decides whether its
/// gitlink is modified: another commit is checked out than `recorded`, or
/// anything in it is changed, conflicted or untracked. An unborn HEAD
/// matches any commit. `None` when nothing changed. Reads `status` to its end
/// either way, so that Git finishes.
fn read_checkout_changes(
    status: impl std::io::BufRead,
    recorded: &gix::hash::oid,
) -> std::io::Result<Option<SubmoduleChanges>> {
    let mut changes = SubmoduleChanges::default();
    for line in status.split(b'\n') {
        let line = line?;
        match line.first() {
            Some(kind @ (b'1' | b'2' | b'u')) => {
                // As Git reads a nested submodule's record (`T XY SSSS`):
                // one holding only untracked files is untracked content.
                let sub = line.get(5..9).unwrap_or_default();
                changes.untracked |= sub.first() == Some(&b'S') && sub.get(3) == Some(&b'U');
                changes.tracked_changes |= *kind != b'1' || sub != b"S..U";
            }
            Some(b'?') => changes.untracked = true,
            Some(b'#') => {
                changes.commit_changed |= line
                    .strip_prefix(b"# branch.oid ")
                    .and_then(|head| gix::ObjectId::from_hex(head).ok())
                    .is_some_and(|head| head != recorded);
            }
            _ => {}
        }
    }
    Ok((changes != SubmoduleChanges::default()).then_some(changes))
}

/// Submodule checkouts asked at once: each answer is a short process.
const GITLINK_CHECKOUTS_AT_ONCE: usize = 8;

/// What Git clears before it looks into a submodule: the variables naming
/// the repository it runs in (`git rev-parse --local-env-vars`), which a hook
/// that started GitComet passes on. Config given with `-c` stays.
const REPOSITORY_ABOVE_ENV: [&str; 13] = [
    "GIT_ALTERNATE_OBJECT_DIRECTORIES",
    "GIT_CONFIG",
    "GIT_OBJECT_DIRECTORY",
    "GIT_DIR",
    "GIT_WORK_TREE",
    "GIT_IMPLICIT_WORK_TREE",
    "GIT_GRAFT_FILE",
    "GIT_INDEX_FILE",
    "GIT_NO_REPLACE_OBJECTS",
    "GIT_REPLACE_REF_BASE",
    "GIT_PREFIX",
    "GIT_SHALLOW_FILE",
    "GIT_COMMON_DIR",
];

/// The checkouts whose gitlink is modified, with what changed in each.
/// Git's status of this repository would run the same `git status` in each,
/// one after another, after loading this repository's whole index in every
/// query.
fn modified_checkouts(
    workdir: &Path,
    checkouts: &[(PathBuf, gix::ObjectId)],
    cancellation: &CancellationToken,
) -> Result<Vec<(PathBuf, SubmoduleChanges)>> {
    let next = std::sync::atomic::AtomicUsize::new(0);
    let check = || -> Result<Vec<(PathBuf, SubmoduleChanges)>> {
        let mut modified = Vec::new();
        while let Some((path, recorded)) =
            checkouts.get(next.fetch_add(1, std::sync::atomic::Ordering::Relaxed))
        {
            if let Some(changes) = checkout_changes(workdir, path, *recorded, cancellation)? {
                modified.push((path.clone(), changes));
            }
        }
        Ok(modified)
    };
    let workers = std::thread::available_parallelism()
        .map_or(1, usize::from)
        .min(GITLINK_CHECKOUTS_AT_ONCE)
        .min(checkouts.len());
    std::thread::scope(|scope| {
        let helpers: Vec<_> = (1..workers)
            .map(|_| scope.spawn(crate::command_trace::for_helper(&check)))
            .collect();
        let mut modified = check();
        for helper in helpers {
            let (more, commands) = helper
                .join()
                .unwrap_or_else(|panic| std::panic::resume_unwind(panic));
            commands.adopt();
            match (&mut modified, more) {
                (Ok(modified), Ok(more)) => modified.extend(more),
                (Ok(_), Err(error)) => modified = Err(error),
                (Err(_), _) => {}
            }
        }
        modified
    })
}

/// What to ask Git about gitlinks. Chosen on the thread that holds the
/// repository, so that the asking can run beside the worktree walk.
struct GitlinkQuery {
    /// Checked-out submodules to ask directly, with the commit the index
    /// records for each.
    checkouts: Vec<(PathBuf, gix::ObjectId)>,
    repository: RepositoryQuery,
}

/// What to ask this repository's own `git status`.
enum RepositoryQuery {
    Nothing,
    Everything,
    Paths(Vec<Vec<PathBuf>>),
}

impl GitlinkQuery {
    const NOTHING: Self = Self {
        checkouts: Vec::new(),
        repository: RepositoryQuery::Nothing,
    };

    fn is_nothing(&self) -> bool {
        self.checkouts.is_empty() && matches!(self.repository, RepositoryQuery::Nothing)
    }
}

/// Asks nothing unless the repository may have gitlinks: that spares the
/// common case a `git status` subprocess on every refresh.
fn gitlink_query(
    repo: &gix::Repository,
    index: &gix::index::State,
    may_have_gitlinks: bool,
    staged: &[FileStatus],
) -> GitlinkQuery {
    if !may_have_gitlinks {
        return GitlinkQuery::NOTHING;
    }
    let Some(GitlinkSelection { checkouts, paths }) = gitlink_selection_in(repo, index, staged)
    else {
        return GitlinkQuery {
            checkouts: Vec::new(),
            repository: RepositoryQuery::Everything,
        };
    };
    let repository = if paths.is_empty() {
        RepositoryQuery::Nothing
    } else {
        let workers = std::thread::available_parallelism().map_or(1, usize::from);
        RepositoryQuery::Paths(gitlink_queries(paths, workers))
    };
    GitlinkQuery {
        checkouts,
        repository,
    }
}

struct GitlinkOutputs {
    /// What each query of this repository printed.
    records: Vec<Result<Vec<u8>>>,
    /// The checkouts asked directly whose gitlink is modified.
    modified: Result<Vec<(PathBuf, SubmoduleChanges)>>,
}

impl GitlinkOutputs {
    const NOTHING: Self = Self {
        records: Vec::new(),
        modified: Ok(Vec::new()),
    };
}

fn run_gitlink_query(
    workdir: &Path,
    query: GitlinkQuery,
    cancellation: &CancellationToken,
) -> GitlinkOutputs {
    let GitlinkQuery {
        checkouts,
        repository,
    } = query;
    if matches!(repository, RepositoryQuery::Nothing) {
        return GitlinkOutputs {
            records: Vec::new(),
            modified: modified_checkouts(workdir, &checkouts, cancellation),
        };
    }
    let (modified, records) = beside(
        || run_repository_query(workdir, repository, cancellation),
        || modified_checkouts(workdir, &checkouts, cancellation),
    );
    GitlinkOutputs { records, modified }
}

fn run_repository_query(
    workdir: &Path,
    query: RepositoryQuery,
    cancellation: &CancellationToken,
) -> Vec<Result<Vec<u8>>> {
    let ask = |paths| gitlink_status_output(workdir, GitlinkAsk::Repository(paths), cancellation);
    match query {
        RepositoryQuery::Nothing => Vec::new(),
        RepositoryQuery::Everything => vec![ask(None)],
        RepositoryQuery::Paths(queries) => {
            let mut queries = queries.into_iter();
            let first = queries.next();
            std::thread::scope(|scope| {
                let others: Vec<_> = queries
                    .map(|paths| scope.spawn(crate::command_trace::for_helper(|| ask(Some(paths)))))
                    .collect();
                let mut outputs = vec![ask(first)];
                for other in others {
                    let (output, commands) = other
                        .join()
                        .unwrap_or_else(|panic| std::panic::resume_unwind(panic));
                    commands.adopt();
                    outputs.push(output);
                }
                outputs
            })
        }
    }
}

/// Runs `walk` here while Git answers `query` on another thread. Neither
/// needs anything from the other, and with many checked-out submodules each
/// takes as long as the other.
fn walk_beside_gitlink_query<W>(
    workdir: &Path,
    query: GitlinkQuery,
    cancellation: &CancellationToken,
    walk: impl FnOnce() -> W,
) -> (W, GitlinkOutputs) {
    if query.is_nothing() {
        return (walk(), GitlinkOutputs::NOTHING);
    }
    beside(|| run_gitlink_query(workdir, query, cancellation), walk)
}

/// Runs `here` on this thread while `there` runs on another.
fn beside<A: Send, W>(there: impl FnOnce() -> A + Send, here: impl FnOnce() -> W) -> (W, A) {
    std::thread::scope(|scope| {
        let there = scope.spawn(crate::command_trace::for_helper(there));
        let here = here();
        #[cfg(feature = "benchmarks")]
        let _timing = crate::status_trace::StageTimer::new("gitlink-query-wait");
        let (there, commands) = there
            .join()
            .unwrap_or_else(|panic| std::panic::resume_unwind(panic));
        commands.adopt();
        (here, there)
    })
}

fn apply_gitlink_outputs(
    outputs: GitlinkOutputs,
    staged: &mut Vec<FileStatus>,
    unstaged: &mut Vec<FileStatus>,
) -> Result<()> {
    for (path, changes) in outputs.modified? {
        unstaged.push(FileStatus {
            path,
            kind: FileStatusKind::Modified,
            conflict: None,
            submodule: Some(changes),
        });
    }
    for output in outputs.records {
        let output = output?;
        let mut records = output.split(|b| *b == 0).peekable();
        while let Some(record) = records.next() {
            if record.is_empty() {
                continue;
            }
            match record[0] {
                b'1' => {
                    let _ = apply_porcelain_v2_gitlink_status_record(record, staged, unstaged);
                }
                b'2' => {
                    // Rename/copy records carry an additional NUL-separated path.
                    let _ = records.next();
                }
                _ => {}
            }
        }
    }

    Ok(())
}

/// The gitlinks whose status has to be asked for, by who answers.
#[derive(Debug, Default, PartialEq)]
struct GitlinkSelection {
    /// Checked-out submodules with nothing staged, and the commit the index
    /// records for each. Their own `git status` settles them.
    checkouts: Vec<(PathBuf, gix::ObjectId)>,
    /// Paths only Git's status of this repository settles.
    paths: Vec<PathBuf>,
}

#[cfg(test)]
impl GitlinkSelection {
    /// Every path asked about, whoever answers.
    fn asked(self) -> Vec<PathBuf> {
        let mut asked = self.paths;
        asked.extend(self.checkouts.into_iter().map(|(path, _)| path));
        asked.sort_unstable();
        asked
    }
}

#[cfg(test)]
fn gitlink_selection(repo: &gix::Repository, staged: &[FileStatus]) -> Option<GitlinkSelection> {
    let index = current_index(repo).ok()?;
    gitlink_selection_in(repo, &index, staged)
}

// Restrict only the supplemental Git queries; gix remains responsible for
// ordinary paths. None means the selection is uncertain and requires a full
// Git query, while an empty selection proves there is nothing to supplement.
fn gitlink_selection_in(
    repo: &gix::Repository,
    index: &gix::index::State,
    staged: &[FileStatus],
) -> Option<GitlinkSelection> {
    use gix::index::entry::Flags;
    // Collapsed sparse directories can hide gitlinks. Let Git expand them for
    // the existing complete query instead of treating this as an empty list.
    if index.is_sparse() {
        return None;
    }
    let mut selection = GitlinkSelection::default();
    for entry in index.entries() {
        if entry.mode == gix::index::entry::Mode::COMMIT {
            let path = path_buf_from_git_bytes(entry.path(index), "gitlink status path").ok()?;
            // Recheck the filesystem each time: initializing the child must
            // change who is asked without an index rewrite.
            let checkout = if entry.stage_raw() == 0
                && !entry
                    .flags
                    .intersects(Flags::SKIP_WORKTREE | Flags::INTENT_TO_ADD)
                && !staged
                    .iter()
                    .any(|change| change.path.starts_with(&path) || path.starts_with(&change.path))
            {
                repo.workdir()
                    .map_or(GitlinkCheckout::Uncertain, |workdir| {
                        gitlink_checkout(workdir, &path)
                    })
            } else {
                GitlinkCheckout::Uncertain
            };
            match checkout {
                // An unchanged gitlink with an empty checkout has no child
                // status to inspect.
                GitlinkCheckout::Empty => {}
                // Git does not look into a checkout it is told to assume
                // unchanged; leave that rule to Git.
                GitlinkCheckout::Repository if !entry.flags.contains(Flags::ASSUME_VALID) => {
                    selection.checkouts.push((path, entry.id));
                }
                GitlinkCheckout::Repository | GitlinkCheckout::Uncertain => {
                    selection.paths.push(path);
                }
            }
        }
    }
    // Deleted/replaced gitlinks are absent from the index. Check only the
    // staged paths in HEAD so ordinary staged files do not broaden the query
    // or prevent the empty-selection fast path.
    if !staged.is_empty()
        && let Some(head) = super::history::gix_head_id_or_none(repo).ok()?
    {
        let tree = repo.find_object(head).ok()?.peel_to_tree().ok()?;
        for entry in staged {
            if tree
                .lookup_entry_by_path(&entry.path)
                .ok()?
                .is_some_and(|entry| entry.mode().is_commit())
            {
                selection.paths.push(entry.path.clone());
            }
        }
    }
    selection.paths.sort_unstable();
    selection.paths.dedup();
    // Leave room for the executable, workdir, options and Windows quoting in
    // CreateProcess's 32K command line. Large selections keep the full query.
    let bytes: usize = selection
        .paths
        .iter()
        .map(|path| path.as_os_str().len() * 2 + 3)
        .sum();
    (bytes < 16_000).then_some(selection)
}

/// What stands where the index has a gitlink.
enum GitlinkCheckout {
    /// An empty directory: nothing is checked out.
    Empty,
    /// A directory holding a repository of its own.
    Repository,
    /// Anything else; Git is asked through this repository.
    Uncertain,
}

fn gitlink_checkout(workdir: &Path, path: &Path) -> GitlinkCheckout {
    use GitlinkCheckout::{Empty, Repository, Uncertain};
    if path.as_os_str().is_empty() {
        return Uncertain;
    }
    let mut absolute = workdir.to_path_buf();
    let mut components = path.components().peekable();
    while let Some(component) = components.next() {
        let std::path::Component::Normal(name) = component else {
            return Uncertain;
        };
        absolute.push(name);
        // Do not follow symlinks/junctions in the checkout or its ancestors.
        // Missing paths, replacements and unreadable metadata stay with Git.
        if !is_plain_directory(&absolute) {
            return Uncertain;
        }
        if components.peek().is_some() {
            // A nested repository boundary makes this layout uncertain.
            match std::fs::symlink_metadata(absolute.join(".git")) {
                Err(error) if error.kind() == std::io::ErrorKind::NotFound => {}
                _ => return Uncertain,
            }
        }
    }
    // Even another hidden file or an enumeration error retains the query
    // through this repository. Only a positively empty directory is safe.
    match std::fs::read_dir(&absolute).map(|mut entries| entries.next().is_none()) {
        Ok(true) => return Empty,
        Ok(false) => {}
        Err(_) => return Uncertain,
    }
    // Git asked in the checkout must find its repository there, and looks
    // above it for one when `.git` is not what it takes for a repository.
    let git = absolute.join(".git");
    let is_repository = match std::fs::symlink_metadata(&git) {
        Ok(metadata) if metadata.is_file() => true,
        Ok(_) => is_plain_directory(&git) && crate::refs::is_git_directory(&git),
        Err(_) => false,
    };
    if is_repository { Repository } else { Uncertain }
}

fn is_plain_directory(path: &Path) -> bool {
    let Ok(metadata) = std::fs::symlink_metadata(path) else {
        return false;
    };
    if !metadata.is_dir() || metadata.file_type().is_symlink() {
        return false;
    }
    #[cfg(windows)]
    {
        use std::os::windows::fs::MetadataExt as _;
        // FILE_ATTRIBUTE_REPARSE_POINT also covers junctions and other
        // redirects which need not be exposed as Rust symlink types.
        if metadata.file_attributes() & 0x400 != 0 {
            return false;
        }
    }
    true
}

#[cfg(test)]
mod tests;

mod tag_push;
use crate::util::git_workdir_cmd_for as util_git_workdir_cmd_for;
use gitcomet_core::conflict_session::ConflictSession;
use gitcomet_core::domain::{
    Branch, Commit, CommitDetails, CommitId, CommitSignature, Diff, DiffArea, DiffPreviewTextFile,
    DiffPreviewTextSide, DiffTarget, ExternalDiffFiles, FileDiffImage, FileDiffText, FileEntry,
    FileStatusKind, HistoryFocusSet, HistoryMode, LogCursor, LogPage, RecentCommitMessage,
    RefMetadata, ReflogEntry, Remote, RemoteBranch, RemoteTag, RepoSpec, RepoStatus, StashEntry,
    Submodule, SubmoduleDiffSummary, Tag, Upstream, UpstreamDivergence, Worktree,
};
use gitcomet_core::error::{Error, ErrorKind};
use gitcomet_core::git_ops_trace::{self, GitOpTraceKind};
use gitcomet_core::remote_url::RemoteUrlPolicy;
use gitcomet_core::services::{
    BlameLine, CancellationToken, CheckoutRemoteBranchMode, CommandOutput, CommitOperationOutcome,
    ConflictFileStages, ConflictSide, DifftoolOutcome, ForcePushLease, GitHooks, GitRepository,
    InteractiveRebaseEntry, MergeOptions, MergetoolResult, PullFetchScope, PullMode, RemoteUrlKind,
    ResetMode, Result, RewordCommitOutcome, SafePushAfterCommitContext,
    SafePushAfterCommitDecision, SafePushAfterCommitTarget, SequencerState, SubmoduleTrustDecision,
    SubmoduleTrustTarget, WorktreeCheckout,
};
use gitcomet_core::submodule_checkout::{
    DiscardTarget, SubmoduleCheckoutPolicy, SubmoduleCheckoutReport, SubmoduleFollowReport,
    SubmodulePointerSnapshot,
};
use std::path::{Path, PathBuf};
use std::process::Command;
use std::sync::Arc;

/// Convert a gix ObjectId to an `Arc<str>` hex string without intermediate String allocation.
/// Uses a stack buffer + `hex_to_buf` → `Arc::from(&str)` (one heap allocation instead of two).
#[inline]
pub(super) fn oid_to_arc_str(oid: &gix::oid) -> Arc<str> {
    let mut buf = gix::hash::Kind::hex_buf();
    let hex: &str = oid.hex_to_buf(&mut buf);
    Arc::from(hex)
}

/// A full id in `kind`'s object format; `None` for abbreviations, names and the other format.
pub(super) fn object_id_from_commit_id(
    id: &CommitId,
    kind: gix::hash::Kind,
) -> Option<gix::ObjectId> {
    gix::ObjectId::from_hex(id.as_ref().as_bytes())
        .ok()
        .filter(|oid| oid.kind() == kind)
}

/// Convert bytes to `Arc<str>`, avoiding an intermediate String allocation when the input is
/// valid UTF-8 (the common case for git commit metadata).
#[inline]
pub(super) fn bstr_to_arc_str(bytes: &[u8]) -> Arc<str> {
    match std::str::from_utf8(bytes) {
        Ok(s) => Arc::from(s),
        Err(_) => Arc::from(String::from_utf8_lossy(bytes).as_ref()),
    }
}

pub(crate) mod agent;
mod annex;
mod apply_change;
pub(crate) mod bare;
mod bare_lifecycle;
mod blame;
mod branch_ops;
mod commit_authors;
mod comparison;
mod config;
mod conflict_stages;
mod diff;
mod difftool;
mod discard;
mod file_browser;
mod git_flow;
mod git_flow_preflight;
mod git_ops;
mod history;
mod history_rebase;
mod history_transaction;
mod hooks;
pub(crate) mod large_files;
mod lfs;
mod line_stats;
mod log;
mod maintenance;
mod mergetool;
mod mergetool_builtin;
pub(crate) mod object_store;
mod operation_guards;
mod patch;
mod patch_action;
mod porcelain;
mod pull;
mod read_filters;
mod remotes;
mod remotes_push;
mod shared;
mod shared_ranges;
mod signatures;
mod stash;
mod status;
mod submodule_sync;
mod submodules;
mod tags;
mod text_attributes;
mod text_decode;
mod worktrees;

#[derive(Clone, Debug, Default, Eq, Hash, PartialEq)]
struct RepoFileStamp {
    exists: bool,
    len: u64,
    modified: Option<std::time::SystemTime>,
    /// Content fingerprint of the file, when one is captured (currently only for
    /// `.git/index`, via its trailing hash, and repository topology inputs).
    /// `len`/`modified` are a cheap change
    /// hint, but they are not reliable: an atomic index rewrite can land with an
    /// identical length (same tracked entries) and an unchanged mtime (coarse or
    /// cached filesystem timestamps, e.g. f2fs), which would otherwise let the
    /// staged-status cache serve a stale result. The content id makes the stamp
    /// content-exact. `None` for files where no fingerprint is read, and also when
    /// the trailer is the null hash (`index.skipHash`/`feature.manyFiles` write a
    /// null trailer regardless of content, so it cannot distinguish index states —
    /// each such read gets its own uncacheable stamp).
    content_id: Option<gix::ObjectId>,
    /// Inode of `.git/index` (Unix only). Git rewrites the index atomically via a
    /// lock file + rename, so every rewrite yields a fresh inode. This detects index
    /// changes even when the content fingerprint is unavailable (`skipHash`) and the
    /// length + mtime collide. `None` for generic stamps and on non-Unix platforms.
    inode: Option<u64>,
    /// Change-time (ctime) of `.git/index` in nanoseconds (Unix only). Updated on
    /// every metadata/content change including the rename above, so it backs up the
    /// inode against reuse. `None` for generic stamps and on non-Unix platforms.
    ctime_nanos: Option<i128>,
    /// Set (to a process-unique value) only when a stamp could not be computed reliably — e.g.
    /// `.git/index` exists but is momentarily unreadable (a permission flip, or a Windows sharing
    /// / AV lock). A fresh value on every such call guarantees two of these stamps never compare
    /// equal, forcing a cache miss (a fresh read) instead of risking a stale cache hit from a weak
    /// length+mtime stamp that could collide with an atomic rewrite. Checksumless
    /// indexes also receive a nonce even if all the stat fields were available.
    uncacheable_nonce: Option<u64>,
}

impl RepoFileStamp {
    /// A stamp that never compares equal to any other (not even another uncacheable one). Used when
    /// a file's real fingerprint cannot be read, so the cache treats it as changed rather than risk
    /// serving a stale result. See [`RepoFileStamp::uncacheable_nonce`].
    fn uncacheable() -> Self {
        static NEXT: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(1);
        Self {
            uncacheable_nonce: Some(NEXT.fetch_add(1, std::sync::atomic::Ordering::Relaxed)),
            ..Self::default()
        }
    }
}

/// Cheap stat-based file stamp (existence, length, mtime). A reliable change *hint* but not
/// content-exact — `.git/index` uses the hardened `repo_index_stamp` instead. Shared by the status
/// and git-ops cache keys (do not duplicate this mapping; see `status.rs` / `git_ops.rs`).
fn repo_file_stamp(path: &Path) -> RepoFileStamp {
    match std::fs::metadata(path) {
        Ok(metadata) => RepoFileStamp {
            exists: true,
            len: metadata.len(),
            modified: metadata.modified().ok(),
            ..RepoFileStamp::default()
        },
        Err(_) => RepoFileStamp::default(),
    }
}

#[derive(Clone, Debug, Eq, PartialEq)]
struct GitlinkStatusCapabilityCacheEntry {
    gitmodules: RepoFileStamp,
    index: RepoFileStamp,
    may_have_gitlinks: bool,
}

#[derive(Clone, Debug, Eq, PartialEq)]
struct BranchTrackingConfigCacheEntry {
    local_config: RepoFileStamp,
    worktree_config: RepoFileStamp,
    has_branch_sections: bool,
}

/// Caches the Tree→Index (HEAD vs index) result so that background refresh
/// cycles can skip the tree comparison when HEAD and the index file are
/// unchanged since the last status call.
#[derive(Clone, Debug)]
struct TreeIndexCacheEntry {
    head_oid: Option<gix::ObjectId>,
    index_stamp: RepoFileStamp,
    staged: Vec<gitcomet_core::domain::FileStatus>,
    rename_sources: rustc_hash::FxHashMap<PathBuf, PathBuf>,
}

/// An exact, parsed snapshot of the repository's shallow boundary.
///
/// The shallow file is tiny and its object ids are the state that affects a
/// history walk. Keeping those ids directly avoids the same-length/same-mtime
/// collisions a stat-only stamp permits, and lets walk construction use the
/// exact same boundary that keyed its caches.
#[derive(Clone, Debug, Default, Eq, PartialEq, Hash)]
struct ShallowSnapshot(Arc<[gix::ObjectId]>);

impl ShallowSnapshot {
    fn from_commits(mut commits: Vec<gix::ObjectId>) -> Self {
        commits.sort();
        commits.dedup();
        Self(Arc::from(commits))
    }

    fn is_shallow(&self) -> bool {
        !self.0.is_empty()
    }
}

/// Decoded-object cache for handles that re-read objects; see [`with_object_cache`].
const OBJECT_CACHE_BYTES: usize = 8 * 1024 * 1024;

/// A clone of `repo` with gix's decoded-object cache enabled, for an operation
/// that reads the same objects more than once (the ahead/behind divergence
/// walks cover the same commits twice). Cloning a handle is cheap; the cache
/// allocates lazily.
pub(super) fn with_object_cache(repo: &gix::Repository) -> gix::Repository {
    let mut cached = repo.clone();
    cached.object_cache_size_if_unset(OBJECT_CACHE_BYTES);
    cached
}

#[derive(Eq, Hash, PartialEq)]
struct DivergenceKey {
    local_tip: gix::ObjectId,
    upstream_tip: gix::ObjectId,
    shallow: ShallowSnapshot,
    replacements: Box<[(gix::ObjectId, gix::ObjectId)]>,
}

/// Ahead/behind counts memoized by tips, shallow boundary and replacement refs.
/// Cleared wholesale past the limit.
struct DivergenceCache {
    counts: std::sync::Mutex<rustc_hash::FxHashMap<DivergenceKey, UpstreamDivergence>>,
    limit: usize,
}

const DIVERGENCE_CACHE_LIMIT: usize = 512;
/// One entry per unselected tab, for several windows of about a thousand tabs.
const TAB_DIVERGENCE_CACHE_LIMIT: usize = 8192;

impl Default for DivergenceCache {
    fn default() -> Self {
        Self::with_limit(DIVERGENCE_CACHE_LIMIT)
    }
}

impl DivergenceCache {
    fn with_limit(limit: usize) -> Self {
        Self {
            counts: Default::default(),
            limit,
        }
    }

    fn counts(
        &self,
    ) -> std::sync::MutexGuard<'_, rustc_hash::FxHashMap<DivergenceKey, UpstreamDivergence>> {
        self.counts
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner())
    }

    fn get(&self, key: &DivergenceKey) -> Option<UpstreamDivergence> {
        self.counts().get(key).copied()
    }

    fn insert(&self, key: DivergenceKey, divergence: UpstreamDivergence) {
        let mut counts = self.counts();
        if counts.len() >= self.limit {
            counts.clear();
        }
        counts.insert(key, divergence);
    }

    #[cfg(test)]
    fn len(&self) -> usize {
        self.counts().len()
    }
}

/// A tab read without a handle opens its repository afresh each time, so its
/// counts are kept here: an unchanged tab must not walk its history again.
static TAB_DIVERGENCE_CACHE: std::sync::LazyLock<DivergenceCache> =
    std::sync::LazyLock::new(|| DivergenceCache::with_limit(TAB_DIVERGENCE_CACHE_LIMIT));

/// The current branch's tracking for a tab that has no handle.
pub(crate) fn tab_tracking(
    repo: &gix::Repository,
    cancellation: &CancellationToken,
) -> Result<gitcomet_core::domain::HeadTracking> {
    git_ops::head_tracking(repo, &TAB_DIVERGENCE_CACHE, cancellation)
}

/// Commits on no remote branch for the tips the last branch listing asked
/// about, valid for the remote tips and shallow boundary they were counted
/// against. Replaced on every listing, so it never outgrows the branch list.
type UnpushedCache = std::sync::Mutex<Option<git_ops::UnpushedCounts>>;

/// Each branch tip's committer date. A commit never changes, so an entry stays
/// right; replaced on every listing with the tips it asked about.
type TipTimeCache = std::sync::Mutex<rustc_hash::FxHashMap<gix::ObjectId, i64>>;

/// Each tag's creation time, by the object its ref names: the tag object, or
/// a lightweight tag's commit. An object never changes, so an entry stays
/// right; replaced on every listing with the tags it listed.
type TagTimeCache = std::sync::Mutex<rustc_hash::FxHashMap<gix::ObjectId, std::time::SystemTime>>;

type RefMetadataCache =
    std::sync::Mutex<Option<(u64, Arc<rustc_hash::FxHashMap<String, RefMetadata>>)>>;

/// The All Branches walk seeds, keyed by a fingerprint of the ref namespace
/// (names + raw targets, no object lookups). Peeling every ref to its commit is
/// an object read per ref, so a page request whose fingerprint matches skips
/// that entirely.
/// Identity of a file as it sat on disk when we last read it. Inode and ctime
/// detect replacements and edits that keep
/// length and mtime, but rapid writes can share even the same ctime.
/// Verification memos must exclude
/// racy stamps before recording them. `None` where those fields are unavailable,
/// which disables the memo rather than weakening it.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
struct DiskFileStamp {
    len: u64,
    modified: Option<std::time::SystemTime>,
    device: u64,
    inode: u64,
    ctime_nanos: i128,
}

impl DiskFileStamp {
    #[cfg(unix)]
    fn from_metadata(metadata: &std::fs::Metadata) -> Option<Self> {
        use std::os::unix::fs::MetadataExt as _;
        metadata.is_file().then(|| Self {
            len: metadata.len(),
            modified: metadata.modified().ok(),
            device: metadata.dev(),
            inode: metadata.ino(),
            ctime_nanos: i128::from(metadata.ctime()) * 1_000_000_000
                + i128::from(metadata.ctime_nsec()),
        })
    }

    #[cfg(not(unix))]
    fn from_metadata(_metadata: &std::fs::Metadata) -> Option<Self> {
        // Windows timestamps and USN records can be deferred/coalesced while
        // writers remain open. Excluding writers would break editor saves.
        // Verify content instead until a nonblocking identity is available.
        None
    }

    /// Stamp of the regular file at `path`; `None` for symlinks, non-files and
    /// platforms without the fields above.
    fn read(path: &Path) -> Option<Self> {
        #[cfg(test)]
        DISK_FILE_STATS.with(|stats| stats.set(stats.get() + 1));
        let metadata = std::fs::symlink_metadata(path).ok()?;
        Self::from_metadata(&metadata)
    }

    /// A stamp is unsafe to memoize while a subsequent write could still get
    /// the same timestamps. Check ctime too: mtime can be preserved or backdated.
    fn is_racy_at(&self, now: std::time::SystemTime) -> bool {
        const RACY_WINDOW: std::time::Duration = std::time::Duration::from_secs(2);
        let mtime_is_old = self.modified.is_some_and(|modified| {
            now.duration_since(modified)
                .is_ok_and(|age| age >= RACY_WINDOW)
        });
        let ctime_is_old = now
            .duration_since(std::time::SystemTime::UNIX_EPOCH)
            .is_ok_and(|elapsed| {
                (elapsed.as_nanos() as i128).saturating_sub(self.ctime_nanos)
                    >= RACY_WINDOW.as_nanos() as i128
            });
        !mtime_is_old || !ctime_is_old
    }

    fn read_for_verification_memo(path: &Path) -> Option<Self> {
        // Capture the time first: a pause after stat must not make a snapshot
        // taken inside the racy window eligible for memoization.
        let now = racy_check_now(path);
        Self::read(path).filter(|stamp| !stamp.is_racy_at(now))
    }
}

fn racy_check_now(_path: &Path) -> std::time::SystemTime {
    let now = std::time::SystemTime::now();
    #[cfg(test)]
    let now = RACY_CLOCK.with(|clock| {
        let clock = clock.borrow();
        let now = clock.now.unwrap_or(now);
        if clock.path.as_deref().is_none_or(|path| path == _path) {
            now + clock.skew
        } else {
            now
        }
    });
    now
}

// Tests cannot backdate ctime, so they move the racy-check clock forward instead.
#[cfg(test)]
thread_local! {
    static RACY_CLOCK: std::cell::RefCell<TestRacyClock> =
        const { std::cell::RefCell::new(TestRacyClock {
            now: None,
            skew: std::time::Duration::ZERO,
            path: None,
        }) };
}

#[cfg(test)]
#[derive(Clone, Default)]
struct TestRacyClock {
    now: Option<std::time::SystemTime>,
    skew: std::time::Duration,
    path: Option<PathBuf>,
}

#[cfg(test)]
thread_local! {
    static DISK_FILE_STATS: std::cell::Cell<usize> = const { std::cell::Cell::new(0) };
}

/// Stamp stats taken on this thread.
#[cfg(test)]
pub(crate) fn disk_file_stats_for_test() -> usize {
    DISK_FILE_STATS.with(std::cell::Cell::get)
}

#[cfg(test)]
pub(crate) struct RacyClockSkew(TestRacyClock);

#[cfg(test)]
impl RacyClockSkew {
    /// Makes every stamp taken on this thread look `skew` older until dropped.
    pub(crate) fn set(skew: std::time::Duration) -> Self {
        Self::install(TestRacyClock {
            skew,
            ..Default::default()
        })
    }

    /// Freeze the clock and age only the worktree input. Files created by the
    /// read stay fresh even if the test thread is descheduled afterwards.
    #[cfg(unix)]
    pub(crate) fn set_for_path(path: PathBuf, skew: std::time::Duration) -> Self {
        Self::install(TestRacyClock {
            now: Some(std::time::SystemTime::now()),
            skew,
            path: Some(path),
        })
    }

    fn install(clock: TestRacyClock) -> Self {
        Self(RACY_CLOCK.with(|cell| cell.replace(clock)))
    }

    /// This thread's clock, to be set on the threads that work for it.
    pub(crate) fn carry() -> impl Fn() -> Self + Sync {
        let clock = RACY_CLOCK.with(|cell| cell.borrow().clone());
        move || Self::install(clock.clone())
    }
}

#[cfg(test)]
impl Drop for RacyClockSkew {
    fn drop(&mut self) {
        RACY_CLOCK.with(|cell| cell.replace(std::mem::take(&mut self.0)));
    }
}

/// A temp-dir preview blob whose bytes were hashed and found to match
/// `blob_id` outside its timestamp race window; a later open with the same stamp
/// skips re-reading and re-hashing.
#[derive(Clone, Copy, Debug)]
struct VerifiedPreviewBlob {
    file: DiskFileStamp,
    blob_id: gix::ObjectId,
}

/// The normalized-worktree cache file produced for a logical path, valid while
/// the worktree file, its resolved attributes and index blob, and the cache
/// file itself are all unchanged. Paths with an external filter driver are
/// never entered: the driver's output cannot be validated from the inputs.
#[derive(Clone, Debug)]
struct WorktreeSourceMemoEntry {
    file: DiskFileStamp,
    attributes_fingerprint: u64,
    cache_file: DiskFileStamp,
    cache_path: PathBuf,
    identity: Arc<str>,
}

const TEMP_FILE_MEMO_LIMIT: usize = 256;

/// The store every handle comes from, swapped by [`GixRepo::reopen_object_store`].
struct RepoStore {
    repo: gix::ThreadSafeRepository,
    /// Bumped on every reopen, so walks parked from an older store are dropped.
    generation: u64,
    shared: Arc<shared::SharedStore>,
}

pub(crate) struct GixRepo {
    agent: agent::Reader,
    pub(crate) identity: shared::WorktreeIdentity,
    lifecycle: Arc<bare_lifecycle::RepositoryLifecycle>,
    lifecycle_generation: u64,
    opened_topology: bare_lifecycle::OpenedTopology,
    conversion_preview: std::sync::Mutex<Option<bare::preflight::Preflight>>,
    /// Stable fallback identity when a store cannot be safely shared.
    private_store_scope: u64,
    pub(crate) options: gitcomet_core::services::RepositoryOptions,
    spec: RepoSpec,
    store: std::sync::RwLock<RepoStore>,
    config_repo: std::sync::Mutex<config::ConfigRepo>,
    gitlink_status_capability: std::sync::Mutex<Option<GitlinkStatusCapabilityCacheEntry>>,
    branch_tracking_config: std::sync::Mutex<Option<BranchTrackingConfigCacheEntry>>,
    /// The packed-refs file that the handles of [`Self::repo`] were last seen
    /// to hold. They share it, and so do those of the config repository.
    packed_refs: std::sync::Mutex<Option<config::ConfigStamp>>,
    /// Shared by row, diff and preview readers; refreshed with support metadata.
    large_file_scan: std::sync::Mutex<Option<Arc<large_files::CommittedPointerScan>>>,
    attribute_index: text_attributes::AttributeIndex,
    tree_index_cache: std::sync::Mutex<Option<TreeIndexCacheEntry>>,
    history_cache: log::cache::HistoryCache,
    divergence_cache: DivergenceCache,
    unpushed_cache: UnpushedCache,
    tip_time_cache: TipTimeCache,
    tag_time_cache: TagTimeCache,
    /// `list_ref_metadata` output keyed by the ref namespace fingerprint; the
    /// `git for-each-ref` spawn and parse only rerun when a ref moved.
    ref_metadata_cache: RefMetadataCache,
    preview_blob_verified: std::sync::Mutex<rustc_hash::FxHashMap<PathBuf, VerifiedPreviewBlob>>,
    worktree_source_memo: std::sync::Mutex<rustc_hash::FxHashMap<PathBuf, WorktreeSourceMemoEntry>>,
    side_leases: diff::text_conversion::SideLeases,
    converted_utf8_copies: text_decode::ConvertedUtf8Copies,
    /// Keyed by source identity, attributes and encoding choice.
    text_format_memo:
        std::sync::Mutex<rustc_hash::FxHashMap<u64, text_decode::TextFormatMemoEntry>>,
    line_stats_memo: std::sync::Mutex<line_stats::LineStatsMemo>,
    /// Stats the worktree walk found stale but content-clean; see
    /// [`status::StatRefreshedIndex`].
    stat_refreshed_index: std::sync::Mutex<Option<status::StatRefreshedIndex>>,
    staged_line_stats_cache: std::sync::Mutex<Option<line_stats::StagedLineStatsCache>>,
    committed_blame: std::sync::Mutex<blame::cache::Cache>,
    /// Immutable signature formats by oid. `None` means an unsigned commit.
    signature_format_cache: std::sync::Mutex<
        lru::LruCache<gix::ObjectId, Option<gitcomet_core::domain::SignatureFormat>>,
    >,
    /// Fixed at open: refs the all-branches walk leaves out.
    history_ref_filter: gitcomet_core::services::HistoryRefFilter,
}

impl GixRepo {
    pub(crate) fn new(workdir: PathBuf, repo: gix::ThreadSafeRepository) -> Result<Self> {
        Self::new_with_options(workdir, repo, Default::default())
    }

    pub(crate) fn new_with_options(
        workdir: PathBuf,
        repo: gix::ThreadSafeRepository,
        options: gitcomet_core::services::RepositoryOptions,
    ) -> Result<Self> {
        let identity = shared::WorktreeIdentity::new(&workdir, &repo.to_thread_local());
        let opened_topology =
            bare_lifecycle::OpenedTopology::read(&workdir, &repo.to_thread_local())?;
        let private_store_scope = shared::next_id();
        let common = shared::CommonRepository::get(&repo.to_thread_local(), private_store_scope);
        let lifecycle = common.lifecycle.clone();
        let lifecycle_generation = lifecycle.generation();
        let mut repo = repo;
        let shared = common.attach(&mut repo, private_store_scope);
        let config_repo = config::ConfigRepo::new(repo.to_thread_local());
        Ok(Self {
            agent: Default::default(),
            identity,
            opened_topology,
            lifecycle,
            lifecycle_generation,
            conversion_preview: Default::default(),
            private_store_scope,
            options: options.clone(),
            spec: RepoSpec { workdir },
            store: std::sync::RwLock::new(RepoStore {
                repo,
                generation: shared.mapping_id,
                shared,
            }),
            config_repo: std::sync::Mutex::new(config_repo),
            gitlink_status_capability: std::sync::Mutex::new(None),
            branch_tracking_config: std::sync::Mutex::new(None),
            packed_refs: std::sync::Mutex::new(None),
            large_file_scan: Default::default(),
            attribute_index: Default::default(),
            tree_index_cache: std::sync::Mutex::new(None),
            history_cache: Default::default(),
            divergence_cache: DivergenceCache::default(),
            unpushed_cache: UnpushedCache::default(),
            tip_time_cache: TipTimeCache::default(),
            tag_time_cache: TagTimeCache::default(),
            ref_metadata_cache: std::sync::Mutex::new(None),
            preview_blob_verified: std::sync::Mutex::default(),
            worktree_source_memo: std::sync::Mutex::default(),
            side_leases: Default::default(),
            converted_utf8_copies: Default::default(),
            text_format_memo: std::sync::Mutex::default(),
            line_stats_memo: std::sync::Mutex::default(),
            stat_refreshed_index: std::sync::Mutex::new(None),
            staged_line_stats_cache: std::sync::Mutex::new(None),
            committed_blame: Default::default(),
            signature_format_cache: std::sync::Mutex::new(lru::LruCache::new(
                std::num::NonZeroUsize::new(signatures::SIGNATURE_CACHE_LIMIT).unwrap(),
            )),
            history_ref_filter: options.history_ref_filter,
        })
    }

    /// [`crate::util::git_workdir_cmd_for`] this repository's checkout.
    pub(super) fn git_workdir_cmd(&self) -> Command {
        util_git_workdir_cmd_for(&self.spec.workdir)
    }

    /// [`crate::util::git_index_write_cmd_for`] this repository's checkout.
    pub(super) fn git_index_write_cmd(&self) -> Command {
        crate::util::git_index_write_cmd_for(&self.spec.workdir)
    }

    /// The WSL distribution Git runs in for this repository, if any.
    pub(super) fn wsl_location(&self) -> Option<gitcomet_core::wsl::WslLocation> {
        gitcomet_core::wsl::routing_location(&self.spec.workdir)
    }

    /// Git paths from WSL already use '/' as the separator. A backslash is
    /// part of the Linux filename, even when looking up the index on Windows.
    fn index_path_key<'a>(&self, path: &'a Path) -> Result<std::borrow::Cow<'a, gix::bstr::BStr>> {
        let key = gix::path::into_bstr(path).map_err(|error| {
            Error::new(ErrorKind::Backend(format!(
                "encoding path {}: {error}",
                path.display()
            )))
        })?;
        Ok(if self.wsl_location().is_some() {
            key
        } else {
            gix::path::to_unix_separators_on_windows(key)
        })
    }

    /// A thread-local handle for one operation.
    ///
    /// Deliberately without gix's decoded-object cache: that cache copies every
    /// decoded object into its LRU, which measured as a 5-23% slowdown on
    /// one-shot readers (blame, rename detection, status tree walks, peeling
    /// thousands of refs). Only an operation that re-reads objects benefits;
    /// see [`with_object_cache`].
    pub(super) fn repo(&self) -> gix::Repository {
        let repo = self
            .store
            .read()
            .expect("repo store")
            .repo
            .to_thread_local();
        self.with_current_packed_refs(repo)
    }

    /// `repo`, a handle on the refs that [`Self::repo`] reads, with the
    /// packed-refs file as it is on disk. gix alone reads the file again only
    /// when its time is newer, which it is not after two changes within one
    /// tick of a coarse file time, or after a restore.
    fn with_current_packed_refs(&self, repo: gix::Repository) -> gix::Repository {
        let mut seen = self
            .packed_refs
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner());
        config::reload_changed_packed_refs(&repo, &mut seen);
        repo
    }

    /// The shared store and its generation, for walks that outlive a handle.
    /// Cloned out rather than borrowed: holding the read guard across a walk
    /// deadlocks once a reopen queues for the write lock.
    #[cfg(test)]
    pub(super) fn thread_safe_repo(&self) -> (gix::ThreadSafeRepository, u64) {
        let store = self.store.read().expect("repo store");
        (store.repo.clone(), store.generation)
    }

    fn store_generation(&self) -> u64 {
        self.store.read().expect("repo store").generation
    }

    /// Replaces the object store with a fresh open and drops every handle this
    /// repository keeps on the old one, so its pack mappings go once in-flight
    /// readers finish. Also picks up packs a repack wrote since.
    pub(crate) fn reopen_object_store(&self) -> Result<()> {
        let shared = self.shared_store();
        let _maintenance = shared
            .common
            .maintenance
            .lock()
            .expect("common maintenance");
        shared.common.invalidate();
        crate::backend::refresh_common_stores(self, shared.common.id)
    }

    /// An I/O retry rotates physical mappings, preserving valid immutable
    /// indexes. Fresh store keys still detect actual interpretation changes.
    fn recover_object_store(&self) -> Result<()> {
        let shared = self.shared_store();
        let _maintenance = shared
            .common
            .maintenance
            .lock()
            .expect("common maintenance");
        shared.common.rotate_mappings();
        crate::backend::refresh_common_stores(self, shared.common.id)
    }

    pub(crate) fn common_identity(&self) -> u64 {
        self.shared_store().common.id
    }

    pub(crate) fn refresh_object_store(&self) -> Result<()> {
        self.fresh_history_store()?;
        Ok(())
    }

    fn shared_store(&self) -> Arc<shared::SharedStore> {
        self.store.read().expect("repo store").shared.clone()
    }

    /// Fresh refs/config belong to this worktree. Only the compatible object
    /// store is attached; never substitute another worktree's repository handle.
    fn fresh_history_store(&self) -> Result<(gix::ThreadSafeRepository, Arc<shared::SharedStore>)> {
        Ok(self.install_history_store(self.reopen_repo_apart()?.into_sync()))
    }

    /// [`Self::fresh_history_store`], reopening only when a config input, the
    /// object store's key or its mappings changed since the last fresh open.
    fn current_history_store(
        &self,
    ) -> Result<(gix::ThreadSafeRepository, Arc<shared::SharedStore>)> {
        let shared = self.shared_store();
        if let Some(repo) = self
            .history_cache
            .current_handle(&shared, self.private_store_scope)
        {
            return Ok((repo, shared));
        }
        let (fresh, shared) = self.fresh_history_store()?;
        self.history_cache.keep_handle(&fresh, &shared);
        Ok((fresh, shared))
    }

    fn install_history_store(
        &self,
        mut fresh: gix::ThreadSafeRepository,
    ) -> (gix::ThreadSafeRepository, Arc<shared::SharedStore>) {
        let common =
            shared::CommonRepository::get(&fresh.to_thread_local(), self.private_store_scope);
        let shared = common.attach(&mut fresh, self.private_store_scope);
        let changed = {
            let mut store = self.store.write().expect("repo store");
            let changed = store.generation != shared.mapping_id;
            // Keep this worktree's parsed index and refs/config handles.
            store.repo.objects = fresh.objects.clone();
            store.generation = shared.mapping_id;
            store.shared = shared.clone();
            changed
        };
        if changed {
            self.config_repo
                .lock()
                .expect("config repository")
                .share_objects(&fresh);
            self.history_cache.invalidate_store();
        }
        (fresh, shared)
    }

    /// Runs a history read, reopening the object store and retrying once when
    /// a pack failed to open in a way gix does not recover from.
    fn with_store_retry<T>(&self, mut read: impl FnMut() -> Result<T>) -> Result<T> {
        let failures = object_store::io_failures();
        let error = match read() {
            Err(error)
                if !matches!(error.kind(), gitcomet_core::error::ErrorKind::Cancelled)
                    && object_store::io_failures() != failures =>
            {
                error
            }
            result => return result,
        };
        if self.recover_object_store().is_err() {
            return Err(error);
        }
        read()
    }

    /// For index-vs-worktree status: use the refreshed filter configuration,
    /// but never start git-annex (see [`large_files::strip_annex_filter`]).
    pub(super) fn status_repo(&self) -> gix::Repository {
        let mut repo = self.large_file_read_repo();
        large_files::strip_annex_filter(&mut repo);
        repo
    }

    /// A fresh open, for operations that must see config/ref changes made after
    /// this repository was opened (e.g. upstream tracking written by the CLI).
    /// It reads only the sources the first open could, and objects through
    /// the open store where that still fits: a store of its own loads every
    /// pack index again, 41 ms for a 1 GB index.
    /// Prefer [`Self::repo`]: an open re-parses every config file.
    pub(super) fn reopen_repo(&self) -> Result<gix::Repository> {
        Ok(self.fresh_history_store()?.0.to_thread_local())
    }

    /// [`Self::reopen_repo`] with an object store of its own.
    fn reopen_repo_apart(&self) -> Result<gix::Repository> {
        gitcomet_core::history_perf::record(gitcomet_core::history_perf::Work::RepositoryReopen);
        let permissions = self.repo().open_options().permissions;
        crate::open::open_worktree_repo_with(&self.spec.workdir, permissions)
            .map_err(|e| crate::open::map_open_error(e, "gix open fresh repo", &self.spec.workdir))
    }

    pub(super) fn range_reader_repo(&self) -> Result<gix::Repository> {
        self.history_cache
            .range_reader_repo(|| self.reopen_repo_apart())
    }
}

#[cfg(any(test, feature = "test-support"))]
pub(crate) fn allow_test_repo_local_mergetool_command(workdir: &Path, tool_name: &str) {
    mergetool::allow_test_repo_local_mergetool_command(workdir, tool_name);
}

impl GitRepository for GixRepo {
    fn acquire_operation_lease(&self) -> Result<gitcomet_core::services::RepositoryOperationLease> {
        let operation = self.operation_lease()?;
        Ok(gitcomet_core::services::RepositoryOperationLease::new(
            operation,
        ))
    }

    fn repository_mode(&self) -> Result<gitcomet_core::domain::RepositoryMode> {
        let _operation = self.operation_lease()?;
        self.repository_mode_impl()
    }

    fn preview_disable_bare_mode(&self) -> Result<gitcomet_core::domain::BareConversionPreview> {
        let _operation = self.operation_lease()?;
        self.preview_disable_bare_mode_impl()
    }

    fn disable_bare_mode(
        &self,
        preview: &gitcomet_core::domain::BareConversionPreview,
    ) -> Result<gitcomet_core::domain::BareModeDisabled> {
        self.disable_bare_mode_impl(preview, &CancellationToken::new())
    }

    fn disable_bare_mode_cancellable(
        &self,
        preview: &gitcomet_core::domain::BareConversionPreview,
        cancellation: &CancellationToken,
    ) -> Result<gitcomet_core::domain::BareModeDisabled> {
        self.disable_bare_mode_impl(preview, cancellation)
    }

    fn diff_action_snapshot(
        &self,
        target: &DiffTarget,
        cancellation: &CancellationToken,
    ) -> Result<gitcomet_core::patch_action::DiffActionSnapshot> {
        let _operation = self.operation_lease()?;
        self.require_working_tree()?;
        self.diff_action_snapshot_impl(target, cancellation)
    }

    fn prepare_diff_patch(
        &self,
        target: &DiffTarget,
        operation: gitcomet_core::patch_action::PatchOperation,
        selection: &gitcomet_core::patch_action::SourceLineSelection,
        old: &str,
        new: &str,
        cancellation: &CancellationToken,
    ) -> Result<gitcomet_core::patch_action::PreparedDiffPatch> {
        let _operation = self.operation_lease()?;
        self.require_working_tree()?;
        let snapshot = self.diff_action_snapshot_impl(target, cancellation)?;
        gitcomet_core::patch_action::prepare(snapshot, operation, selection, old, new).map_err(
            |error| {
                gitcomet_core::error::Error::new(gitcomet_core::error::ErrorKind::Backend(
                    error.to_string(),
                ))
            },
        )
    }

    fn apply_prepared_diff_patch(
        &self,
        prepared: &gitcomet_core::patch_action::PreparedDiffPatch,
    ) -> Result<CommandOutput> {
        let _operation = self.operation_lease()?;
        self.require_working_tree()?;
        let current =
            self.diff_action_snapshot_impl(prepared.target(), &CancellationToken::new())?;
        prepared.validate(&current).map_err(|error| {
            gitcomet_core::error::Error::new(gitcomet_core::error::ErrorKind::Backend(
                error.to_string(),
            ))
        })?;
        match prepared.operation() {
            gitcomet_core::patch_action::PatchOperation::Stage => {
                self.apply_unified_patch_to_index_with_output_impl(prepared.patch(), false)
            }
            gitcomet_core::patch_action::PatchOperation::Unstage => {
                self.apply_unified_patch_to_index_with_output_impl(prepared.patch(), true)
            }
            gitcomet_core::patch_action::PatchOperation::Discard => {
                self.apply_unified_patch_to_worktree_with_output_impl(prepared.patch(), true)
            }
        }
    }
    fn rebase_range_with_output(
        &self,
        range: &gitcomet_core::services::RebaseRange,
    ) -> Result<CommandOutput> {
        let _operation = self.operation_lease()?;
        self.require_working_tree()?;
        self.rebase_range_impl(range)
    }
    fn update_refs_with_output(
        &self,
        updates: &[gitcomet_core::services::RefUpdate],
    ) -> Result<CommandOutput> {
        let _operation = self.operation_lease()?;
        self.update_refs_impl(updates)
    }
    fn apply_branch_updates_with_output(
        &self,
        updates: &[gitcomet_core::services::BranchUpdate],
    ) -> Result<CommandOutput> {
        let _operation = self.operation_lease()?;
        self.apply_branch_updates_impl(updates, false)
    }
    fn recover_branch_updates_with_output(
        &self,
        updates: &[gitcomet_core::services::BranchUpdate],
    ) -> Result<CommandOutput> {
        let _operation = self.operation_lease()?;
        self.apply_branch_updates_impl(updates, true)
    }
    fn push_refs_with_lease_with_output(
        &self,
        remote: &str,
        updates: &[gitcomet_core::services::RemoteRefUpdate],
        atomic: bool,
    ) -> Result<CommandOutput> {
        let _operation = self.operation_lease()?;
        self.push_refs_impl(remote, updates, atomic)
    }
    fn history_authors(
        &self,
        walk: &gitcomet_core::services::HistoryWalk,
        focus: &HistoryFocusSet,
        cancellation: &CancellationToken,
    ) -> Result<Arc<[Arc<str>]>> {
        let _operation = self.operation_lease()?;
        self.with_store_retry(|| self.history_authors_impl(walk, focus, cancellation))
    }
    fn spec(&self) -> &RepoSpec {
        &self.spec
    }

    fn release_object_store(&self) {
        let Ok(_operation) = self.operation_lease() else {
            return;
        };
        let _ = self.reopen_object_store();
    }

    fn common_dir(&self) -> Option<PathBuf> {
        Some(self.common_dir_impl())
    }

    fn is_linked_worktree(&self) -> bool {
        let store = self.store.read().expect("repo store");
        store
            .repo
            .common_dir
            .as_deref()
            .is_some_and(|common| common != store.repo.git_dir())
    }

    fn maintenance_needed(&self) -> Result<bool> {
        let _operation = self.operation_lease()?;
        self.maintenance_needed_impl()
    }

    fn run_maintenance_with_output(&self) -> Result<CommandOutput> {
        let _operation = self.operation_lease()?;
        self.run_maintenance_impl()
    }

    fn build_history_index(
        &self,
        walk: &gitcomet_core::services::HistoryWalk,
        author: Option<&str>,
        focus: &HistoryFocusSet,
        cancellation: &CancellationToken,
        on_progress: &mut dyn FnMut(gitcomet_core::history_index::HistoryIndexProgress),
    ) -> Result<Option<gitcomet_core::history_index::HistoryIndexHandle>> {
        let _operation = self.operation_lease()?;
        self.with_store_retry(|| {
            self.build_history_index_impl(walk, author, focus, cancellation, &mut *on_progress)
        })
    }

    fn read_history_range(
        &self,
        index: &gitcomet_core::history_index::HistoryIndexHandle,
        range: std::ops::Range<usize>,
        cancellation: &CancellationToken,
    ) -> Result<gitcomet_core::history_index::HistoryRange> {
        let _operation = self.operation_lease()?;
        self.with_store_retry(|| self.read_history_range_impl(index, range.clone(), cancellation))
    }

    fn read_history_range_shared(
        &self,
        index: &gitcomet_core::history_index::HistoryIndexHandle,
        range: std::ops::Range<usize>,
        cancellation: &CancellationToken,
    ) -> Result<Arc<gitcomet_core::history_index::HistoryRange>> {
        let _operation = self.operation_lease()?;
        self.with_store_retry(|| self.read_shared_history_range(index, range.clone(), cancellation))
    }

    fn read_history(
        &self,
        walk: &gitcomet_core::services::HistoryWalk,
        author: Option<&str>,
        focus: &HistoryFocusSet,
        request: &gitcomet_core::services::HistoryReadRequest,
        cancellation: &CancellationToken,
        on_chunk: &mut dyn FnMut(gitcomet_core::services::LogChunk),
    ) -> Result<gitcomet_core::services::HistoryReadResult> {
        let _operation = self.operation_lease()?;
        self.with_store_retry(|| {
            self.read_history_impl(walk, author, focus, request, cancellation, &mut *on_chunk)
        })
    }

    fn log_history_mode_page(
        &self,
        mode: HistoryMode,
        limit: usize,
        cursor: Option<&LogCursor>,
        cancellation: &CancellationToken,
    ) -> Result<std::sync::Arc<LogPage>> {
        let _operation = self.operation_lease()?;
        let _scope = git_ops_trace::scope(GitOpTraceKind::LogWalk);
        self.log_history_mode_page_cancellable_impl(mode, limit, cursor, cancellation)
    }

    fn log_history_mode_page_streaming(
        &self,
        mode: HistoryMode,
        author: Option<&str>,
        limit: usize,
        cursor: Option<&LogCursor>,
        cancellation: &CancellationToken,
        on_chunk: &mut dyn FnMut(gitcomet_core::services::LogChunk),
    ) -> Result<std::sync::Arc<LogPage>> {
        let _operation = self.operation_lease()?;
        let _scope = git_ops_trace::scope(GitOpTraceKind::LogWalk);
        self.log_history_mode_page_streaming_impl(
            mode,
            author,
            limit,
            cursor,
            cancellation,
            on_chunk,
        )
    }

    fn log_history_mode_page_filtered(
        &self,
        mode: HistoryMode,
        author: Option<&str>,
        limit: usize,
        cursor: Option<&LogCursor>,
        cancellation: &CancellationToken,
    ) -> Result<Arc<LogPage>> {
        let _operation = self.operation_lease()?;
        let _scope = git_ops_trace::scope(GitOpTraceKind::LogWalk);
        self.log_history_mode_page_filtered_cancellable_impl(
            mode,
            author,
            limit,
            cursor,
            cancellation,
        )
    }

    fn log_head_page(
        &self,
        limit: usize,
        cursor: Option<&LogCursor>,
        cancellation: &CancellationToken,
    ) -> Result<std::sync::Arc<LogPage>> {
        let _operation = self.operation_lease()?;
        let _scope = git_ops_trace::scope(GitOpTraceKind::LogWalk);
        self.log_head_page_cancellable_impl(limit, cursor, cancellation)
    }

    fn log_all_branches_page(
        &self,
        limit: usize,
        cursor: Option<&LogCursor>,
        cancellation: &CancellationToken,
    ) -> Result<std::sync::Arc<LogPage>> {
        let _operation = self.operation_lease()?;
        let _scope = git_ops_trace::scope(GitOpTraceKind::LogWalk);
        self.log_all_branches_page_cancellable_impl(limit, cursor, cancellation)
    }

    fn log_file_page(
        &self,
        path: &Path,
        limit: usize,
        cursor: Option<&LogCursor>,
    ) -> Result<std::sync::Arc<LogPage>> {
        let _operation = self.operation_lease()?;
        let _scope = git_ops_trace::scope(GitOpTraceKind::LogWalk);
        self.log_file_page_impl(path, limit, cursor, &CancellationToken::new())
    }

    fn log_file_page_cancellable(
        &self,
        path: &Path,
        limit: usize,
        cursor: Option<&LogCursor>,
        cancellation: &CancellationToken,
    ) -> Result<std::sync::Arc<LogPage>> {
        let _operation = self.operation_lease()?;
        let _scope = git_ops_trace::scope(GitOpTraceKind::LogWalk);
        self.log_file_page_impl(path, limit, cursor, cancellation)
    }

    fn commit_details(&self, id: &CommitId) -> Result<CommitDetails> {
        let _operation = self.operation_lease()?;
        self.commit_details_impl(id)
    }

    fn verify_commit_signatures(
        &self,
        ids: &[CommitId],
        formats: gitcomet_core::domain::SignatureFormats,
        cancellation: &gitcomet_core::services::CancellationToken,
    ) -> Result<Vec<(CommitId, CommitSignature)>> {
        let _operation = self.operation_lease()?;
        self.verify_commit_signatures_cancellable_impl(ids, formats, Some(cancellation))
    }

    fn resolve_commit(&self, reference: &CommitId) -> Result<Commit> {
        let _operation = self.operation_lease()?;
        self.resolve_commit_impl(reference)
    }

    fn compare_files(
        &self,
        from: &CommitId,
        to: Option<&CommitId>,
        options: &gitcomet_core::services::ComparisonOptions,
        cancellation: &CancellationToken,
    ) -> Result<gitcomet_core::services::Comparison> {
        let _operation = self.operation_lease()?;
        if to.is_none() {
            self.require_working_tree()?;
        }
        self.compare_files_impl(from, to, options, cancellation)
    }

    fn uncommitted_line_stats(
        &self,
        cancellation: &CancellationToken,
    ) -> Result<gitcomet_core::domain::UncommittedLineStats> {
        cancellation.check_cancelled()?;
        let _operation = self.working_tree_lease()?;
        let _scope = git_ops_trace::scope(GitOpTraceKind::Diff);
        if let Some(stats) = self.agent_stats(None, cancellation)? {
            return Ok(stats);
        }
        self.uncommitted_line_stats_impl(cancellation)
    }

    fn uncommitted_line_stats_for_status(
        &self,
        status: &RepoStatus,
        cancellation: &CancellationToken,
    ) -> Result<gitcomet_core::domain::UncommittedLineStats> {
        cancellation.check_cancelled()?;
        let _operation = self.working_tree_lease()?;
        let _scope = git_ops_trace::scope(GitOpTraceKind::Diff);
        if let Some(stats) = self.agent_stats(Some(status), cancellation)? {
            return Ok(stats);
        }
        self.line_stats_for_entries_impl(&status.unstaged, cancellation)
    }

    fn large_file_support(
        &self,
        cancellation: &CancellationToken,
    ) -> Result<gitcomet_core::large_files::LargeFileSupport> {
        let _operation = self.operation_lease()?;
        self.large_file_support_impl(cancellation)
    }

    fn git_flow_inputs(
        &self,
        cancellation: &CancellationToken,
    ) -> Result<gitcomet_core::git_flow::inputs::GitFlowInputs> {
        let _operation = self.operation_lease()?;
        self.git_flow_inputs_impl(cancellation)
    }

    fn acquire_git_flow_lease(&self) -> Result<gitcomet_core::services::RepositoryOperationLease> {
        let operation = self.operation_lease()?;
        self.require_working_tree()?;
        Ok(gitcomet_core::services::RepositoryOperationLease::new((
            operation,
            self.lock_git_flow()?,
        )))
    }

    fn git_flow_merge(&self, reference: &str, options: &MergeOptions) -> Result<CommandOutput> {
        let _operation = self.operation_lease()?;
        self.require_working_tree()?;
        self.merge_ref_with_output_impl(reference, options, true)
    }

    fn git_flow_pending(
        &self,
        cancellation: &CancellationToken,
    ) -> Result<gitcomet_core::git_flow::record::PendingGit> {
        let _operation = self.operation_lease()?;
        cancellation.check_cancelled()?;
        self.git_flow_pending_impl()
    }

    fn git_flow_squash_tree(&self, commit: Option<&CommitId>) -> Result<CommitId> {
        let _operation = self.operation_lease()?;
        self.require_working_tree()?;
        self.git_flow_squash_tree_impl(commit)
    }

    fn git_flow_abort_squash(&self) -> Result<CommandOutput> {
        let _operation = self.operation_lease()?;
        self.require_working_tree()?;
        let mut command = self.git_index_write_cmd();
        command.args(["reset", "--merge", "HEAD"]);
        crate::util::run_git_with_output(command, "git reset --merge HEAD")
    }

    fn git_flow_tag_object(&self, tag: &str) -> Result<Option<CommitId>> {
        let _operation = self.operation_lease()?;
        let repo = self.repo();
        Ok(
            crate::refs::find_exact(&repo, format!("refs/tags/{tag}"))?.and_then(|reference| {
                reference
                    .target()
                    .try_id()
                    .map(|id| CommitId(oid_to_arc_str(id)))
            }),
        )
    }

    fn delete_git_flow_tag(&self, tag: &str, expected: &CommitId) -> Result<bool> {
        let _operation = self.operation_lease()?;
        let repo = self.repo();
        let Some(reference) = crate::refs::find_exact(&repo, format!("refs/tags/{tag}"))? else {
            return Ok(false);
        };
        let Some(expected) = object_id_from_commit_id(expected, repo.object_hash()) else {
            return Ok(false);
        };
        if reference.target().try_id() != Some(&expected) {
            return Ok(false);
        }
        crate::refs::delete(reference)?;
        Ok(true)
    }

    fn git_flow_rebase(&self, onto: &str) -> Result<CommandOutput> {
        let _operation = self.operation_lease()?;
        self.require_working_tree()?;
        self.rebase_with_output_impl(onto, false)
    }

    fn git_flow_preflight(
        &self,
        checks: &[gitcomet_core::git_flow::preflight::FlowCheck],
        cancellation: &CancellationToken,
    ) -> Result<Vec<gitcomet_core::git_flow::preflight::FlowPrediction>> {
        let _operation = self.operation_lease()?;
        self.check_flow_plan(checks, cancellation)
    }

    fn store_git_flow_operation(&self, record: Option<&str>) -> Result<()> {
        let _operation = self.operation_lease()?;
        self.store_git_flow_operation_impl(record)
    }

    fn clear_foreign_git_flow_state(
        &self,
        files: &[gitcomet_core::git_flow::inputs::ForeignStateFile],
    ) -> Result<()> {
        let _operation = self.operation_lease()?;
        self.clear_foreign_git_flow_state_impl(files)
    }

    fn write_git_flow_shared_file(
        &self,
        entries: &[gitcomet_core::git_flow::inputs::ConfigEntry],
    ) -> Result<()> {
        let _operation = self.operation_lease()?;
        self.write_git_flow_shared_file_impl(entries)
    }

    fn read_git_flow_message_file(&self, path: &Path) -> Result<String> {
        let _operation = self.operation_lease()?;
        let path = self.spec.workdir.join(path);
        std::fs::read_to_string(&path).map_err(|error| {
            gitcomet_core::error::Error::from(error)
                .with_context("read a Git Flow message file", Some(&path))
        })
    }

    fn run_git_flow_hook(
        &self,
        request: &gitcomet_core::git_flow::hooks::FlowHookRequest,
        cancellation: &CancellationToken,
    ) -> Result<Option<CommandOutput>> {
        let _operation = self.operation_lease()?;
        self.run_git_flow_hook_impl(request, cancellation)
    }

    fn apply_git_flow_config(
        &self,
        edits: &[gitcomet_core::git_flow::settings::ConfigEdit],
    ) -> Result<()> {
        let _operation = self.operation_lease()?;
        self.apply_git_flow_config_impl(edits)
    }

    fn uncommitted_large_files_for_status(
        &self,
        status: &RepoStatus,
        cancellation: &CancellationToken,
    ) -> Result<gitcomet_core::large_files::UncommittedLargeFiles> {
        let _operation = self.operation_lease()?;
        self.require_working_tree()?;
        self.uncommitted_large_files_impl(status, cancellation)
    }

    fn run_large_file_command(
        &self,
        command: &gitcomet_core::large_files::LargeFileCommand,
    ) -> Result<CommandOutput> {
        let _operation = self.operation_lease()?;
        if command.repository_requirement().needs_working_tree() {
            self.require_working_tree()?;
        }
        self.run_large_file_command_impl(command)
    }

    fn annex_whereis(
        &self,
        key: &str,
        cancellation: &CancellationToken,
    ) -> Result<gitcomet_core::large_files::AnnexWhereis> {
        let _operation = self.operation_lease()?;
        self.annex_whereis_impl(key, cancellation)
    }

    fn annex_unused(
        &self,
        cancellation: &CancellationToken,
    ) -> Result<gitcomet_core::large_files::AnnexUnused> {
        let _operation = self.operation_lease()?;
        self.annex_unused_impl(cancellation)
    }

    fn lfs_locks(
        &self,
        cancellation: &CancellationToken,
    ) -> Result<Vec<gitcomet_core::large_files::LfsLock>> {
        let _operation = self.operation_lease()?;
        self.lfs_locks_impl(cancellation)
    }

    fn commit_messages(&self, ids: &[CommitId]) -> Result<Vec<String>> {
        let _operation = self.operation_lease()?;
        self.commit_messages_impl(ids)
    }

    fn topologically_order_commits(&self, ids: &[CommitId]) -> Result<Vec<CommitId>> {
        let _operation = self.operation_lease()?;
        self.topologically_order_commits_impl(ids)
    }

    fn recent_commit_messages(&self, limit: usize) -> Result<Vec<RecentCommitMessage>> {
        let _operation = self.operation_lease()?;
        self.recent_commit_messages_impl(limit)
    }

    fn reflog_head(&self, limit: usize) -> Result<Vec<ReflogEntry>> {
        let _operation = self.operation_lease()?;
        self.reflog_head_impl(limit)
    }

    fn current_branch(&self, cancellation: &CancellationToken) -> Result<String> {
        let _operation = self.operation_lease()?;
        cancellation.check_cancelled()?;
        let branch = self.current_branch_impl()?;
        cancellation.check_cancelled()?;
        Ok(branch)
    }

    fn head_commit_id(&self) -> Result<Option<CommitId>> {
        let _operation = self.operation_lease()?;
        self.head_commit_id_impl()
    }

    fn list_branches(&self, cancellation: &CancellationToken) -> Result<Vec<Branch>> {
        let _operation = self.operation_lease()?;
        let _scope = git_ops_trace::scope(GitOpTraceKind::RefEnumerate);
        cancellation.check_cancelled()?;
        let branches = self.list_branches_impl()?;
        cancellation.check_cancelled()?;
        Ok(branches)
    }

    fn list_tags(&self, cancellation: &CancellationToken) -> Result<Vec<Tag>> {
        let _operation = self.operation_lease()?;
        let _scope = git_ops_trace::scope(GitOpTraceKind::RefEnumerate);
        self.list_tags_cancellable_impl(cancellation)
    }

    fn list_remote_tags(&self, cancellation: &CancellationToken) -> Result<Vec<RemoteTag>> {
        let _operation = self.operation_lease()?;
        let _scope = git_ops_trace::scope(GitOpTraceKind::RefEnumerate);
        self.list_remote_tags_cancellable_impl(cancellation)
    }

    fn list_remotes(&self, cancellation: &CancellationToken) -> Result<Vec<Remote>> {
        let _operation = self.operation_lease()?;
        let _scope = git_ops_trace::scope(GitOpTraceKind::RefEnumerate);
        cancellation.check_cancelled()?;
        let remotes = self.list_remotes_impl()?;
        cancellation.check_cancelled()?;
        Ok(remotes)
    }

    fn list_remotes_with_push_destinations(
        &self,
        cancellation: &CancellationToken,
    ) -> Result<gitcomet_core::tag_push::RemoteListing> {
        let _operation = self.operation_lease()?;
        let _scope = git_ops_trace::scope(GitOpTraceKind::RefEnumerate);
        cancellation.check_cancelled()?;
        let listing = self.remote_listing_with_push_destinations()?;
        cancellation.check_cancelled()?;
        Ok(listing)
    }

    fn list_remote_branches(&self, cancellation: &CancellationToken) -> Result<Vec<RemoteBranch>> {
        let _operation = self.operation_lease()?;
        let _scope = git_ops_trace::scope(GitOpTraceKind::RefEnumerate);
        self.list_remote_branches_cancellable_impl(cancellation)
    }

    fn worktree_status(
        &self,
        cancellation: &CancellationToken,
    ) -> Result<Vec<gitcomet_core::domain::FileStatus>> {
        let _operation = self.operation_lease()?;
        let _scope = git_ops_trace::scope(GitOpTraceKind::Status);
        self.worktree_status_cancellable_impl(cancellation)
    }

    fn staged_status(
        &self,
        cancellation: &CancellationToken,
    ) -> Result<Vec<gitcomet_core::domain::FileStatus>> {
        let _operation = self.operation_lease()?;
        let _scope = git_ops_trace::scope(GitOpTraceKind::Status);
        self.staged_status_cancellable_impl(cancellation)
    }

    fn status(&self, cancellation: &CancellationToken) -> Result<RepoStatus> {
        let _operation = self.operation_lease()?;
        let _scope = git_ops_trace::scope(GitOpTraceKind::Status);
        self.status_cancellable_impl(cancellation)
    }

    fn head_path_is_gitlink(&self, path: &Path) -> Result<bool> {
        let _operation = self.operation_lease()?;
        self.head_path_is_gitlink_impl(path)
    }

    fn head_tracking(
        &self,
        cancellation: &CancellationToken,
    ) -> Result<gitcomet_core::domain::HeadTracking> {
        let _operation = self.operation_lease()?;
        cancellation.check_cancelled()?;
        let repo = self.reopen_repo()?;
        let tracking = git_ops::head_tracking(&repo, &self.divergence_cache, cancellation)?;
        cancellation.check_cancelled()?;
        Ok(tracking)
    }

    fn upstream_divergence(
        &self,
        cancellation: &CancellationToken,
    ) -> Result<Option<UpstreamDivergence>> {
        let _operation = self.operation_lease()?;
        self.upstream_divergence_cancellable_impl(cancellation)
    }

    fn pull_branch_with_output(&self, remote: &str, branch: &str) -> Result<CommandOutput> {
        let _operation = self.operation_lease()?;
        self.require_working_tree()?;
        self.pull_branch_with_output_impl(remote, branch)
    }

    fn merge_ref_with_output(
        &self,
        reference: &str,
        options: &MergeOptions,
    ) -> Result<CommandOutput> {
        let _operation = self.operation_lease()?;
        self.require_working_tree()?;
        self.merge_ref_with_output_impl(reference, options, false)
    }

    fn squash_ref_with_output(&self, reference: &str) -> Result<CommandOutput> {
        let _operation = self.operation_lease()?;
        self.require_working_tree()?;
        self.squash_ref_with_output_impl(reference)
    }

    fn prepared_squash_message(&self) -> Result<String> {
        let _operation = self.operation_lease()?;
        self.require_working_tree()?;
        self.prepared_squash_message_impl()
    }

    fn squash_message_preview(&self, oldest: &CommitId, head: &CommitId) -> Result<String> {
        let _operation = self.operation_lease()?;
        self.squash_message_preview_impl(oldest, head)
    }

    fn squash_commits_with_output(
        &self,
        oldest: &CommitId,
        expected_head: &CommitId,
        message: &str,
    ) -> Result<CommandOutput> {
        let _operation = self.operation_lease()?;
        self.require_bare_head_available()?;
        self.squash_commits_with_output_impl(oldest, expected_head, message)
    }

    fn diff_unified(&self, target: &DiffTarget) -> Result<String> {
        let _operation = self.operation_lease()?;
        let target = self.checked_diff_target(target)?;
        let _scope = git_ops_trace::scope(GitOpTraceKind::Diff);
        self.diff_unified_impl(&target)
    }

    fn unstaged_patches(
        &self,
        paths: &[&Path],
        cancellation: &CancellationToken,
    ) -> Option<Vec<Diff>> {
        let _operation = self.operation_lease().ok()?;
        self.require_working_tree().ok()?;
        let _scope = git_ops_trace::scope(GitOpTraceKind::Diff);
        self.unstaged_patches_impl(paths, cancellation)
    }

    fn diff_parsed(
        &self,
        target: &DiffTarget,
        encoding: Option<gitcomet_core::text_format::TextEncoding>,
        cancellation: &CancellationToken,
    ) -> Result<Diff> {
        let _operation = self.operation_lease()?;
        let source = self.checked_diff_target(target)?;
        let _scope = git_ops_trace::scope(GitOpTraceKind::Diff);
        let mut diff = self.diff_parsed_with_encoding_impl(&source, encoding, cancellation)?;
        if matches!(source, std::borrow::Cow::Owned(_)) {
            diff.target = target.clone();
        }
        Ok(diff)
    }

    fn diff_file_text(
        &self,
        target: &DiffTarget,
        encoding: Option<gitcomet_core::text_format::TextEncoding>,
        cancellation: &CancellationToken,
    ) -> Result<Option<FileDiffText>> {
        let _operation = self.operation_lease()?;
        let target = self.checked_diff_target(target)?;
        let result = self.diff_file_text_decoded_impl(&target, encoding, cancellation);
        cancellation.check_cancelled()?;
        result
    }

    fn text_attributes(&self, path: &Path) -> Result<gitcomet_core::text_format::TextAttributes> {
        let _operation = self.operation_lease()?;
        self.text_attributes_impl(path)
    }

    fn prefetch_file_text(
        &self,
        target: &DiffTarget,
        max_blob_bytes: u64,
        cancellation: &CancellationToken,
    ) -> Result<Option<FileDiffText>> {
        let _operation = self.operation_lease()?;
        let target = self.checked_diff_target(target)?;
        self.prefetch_file_text_impl(&target, max_blob_bytes, cancellation)
    }

    fn diff_file_image(
        &self,
        target: &DiffTarget,
        cancellation: &CancellationToken,
    ) -> Result<Option<FileDiffImage>> {
        let _operation = self.operation_lease()?;
        let target = self.checked_diff_target(target)?;
        let result = self.diff_file_image_impl_cancellable(&target, cancellation);
        cancellation.check_cancelled()?;
        result
    }

    fn write_external_diff(
        &self,
        target: &DiffTarget,
        kind: FileStatusKind,
        directory: &Path,
        cancellation: &CancellationToken,
    ) -> Result<ExternalDiffFiles> {
        let _operation = self.operation_lease()?;
        let target = self.checked_diff_target(target)?;
        let files = self.write_external_diff_impl(&target, kind, directory, cancellation)?;
        cancellation.check_cancelled()?;
        Ok(files)
    }

    fn launch_difftool(
        &self,
        target: &DiffTarget,
        kind: FileStatusKind,
        directory: &Path,
        cancellation: &CancellationToken,
    ) -> Result<DifftoolOutcome> {
        let operation = self.operation_lease()?;
        cancellation.check_cancelled()?;
        let source = self.checked_diff_target(target)?;
        let Some(tool) = difftool::resolve(&self.repo_with_current_config()?)? else {
            return Ok(DifftoolOutcome::NotConfigured);
        };
        let files = self.write_external_diff_impl(&source, kind, directory, cancellation)?;
        drop(operation);
        tool.run(self.git_workdir_cmd(), target, files, cancellation)?;
        Ok(DifftoolOutcome::Launched)
    }

    fn diff_preview_text_file(
        &self,
        target: &DiffTarget,
        side: DiffPreviewTextSide,
        cancellation: &CancellationToken,
    ) -> Result<Option<DiffPreviewTextFile>> {
        let _operation = self.operation_lease()?;
        let target = self.checked_diff_target(target)?;
        let result = self.diff_preview_text_file_impl_cancellable(&target, side, cancellation);
        cancellation.check_cancelled()?;
        result
    }

    fn conflict_file_stages(&self, path: &Path) -> Result<Option<ConflictFileStages>> {
        let _operation = self.operation_lease()?;
        self.require_working_tree()?;
        self.conflict_file_stages_impl(path)
    }

    fn conflict_session(
        &self,
        path: &Path,
        encoding: Option<gitcomet_core::text_format::TextEncoding>,
    ) -> Result<Option<ConflictSession>> {
        let _operation = self.operation_lease()?;
        self.require_working_tree()?;
        self.conflict_session_with_encoding_impl(path, encoding)
    }

    fn create_branch(&self, name: &str, target: &CommitId) -> Result<()> {
        let _operation = self.operation_lease()?;
        self.create_branch_impl(name, target)
    }

    fn rename_branch(&self, old_name: &str, new_name: &str) -> Result<()> {
        let _operation = self.operation_lease()?;
        self.rename_branch_impl(old_name, new_name)
    }

    fn rename_branch_force(&self, old_name: &str, new_name: &str) -> Result<()> {
        let _operation = self.operation_lease()?;
        self.rename_branch_force_impl(old_name, new_name)
    }

    fn branch_checked_out_in_other_worktree(&self, name: &str) -> Result<Option<PathBuf>> {
        let _operation = self.operation_lease()?;
        self.branch_checked_out_in_other_worktree_impl(name)
    }

    fn delete_branch(&self, name: &str) -> Result<()> {
        let _operation = self.operation_lease()?;
        self.delete_branch_impl(name)
    }

    fn delete_branch_force(&self, name: &str) -> Result<()> {
        let _operation = self.operation_lease()?;
        self.delete_branch_force_impl(name)
    }

    fn checkout_branch(&self, name: &str) -> Result<()> {
        let _operation = self.operation_lease()?;
        self.require_working_tree()?;
        self.checkout_branch_impl(name)
    }

    fn create_branch_force_and_checkout(&self, name: &str, target: &CommitId) -> Result<()> {
        let _operation = self.operation_lease()?;
        self.require_working_tree()?;
        self.create_branch_force_and_checkout_impl(name, target)
    }

    fn checkout_remote_branch(
        &self,
        remote: &str,
        branch: &str,
        local_branch: &str,
        mode: CheckoutRemoteBranchMode,
    ) -> Result<()> {
        let _operation = self.operation_lease()?;
        self.require_working_tree()?;
        self.checkout_remote_branch_impl(remote, branch, local_branch, mode)
    }

    fn checkout_commit(&self, id: &CommitId) -> Result<()> {
        let _operation = self.operation_lease()?;
        self.require_working_tree()?;
        self.checkout_commit_impl(id)
    }

    fn cherry_pick_with_output(
        &self,
        id: &CommitId,
        commit: bool,
        mainline: Option<usize>,
    ) -> Result<CommandOutput> {
        let _operation = self.operation_lease()?;
        self.require_working_tree()?;
        self.cherry_pick_with_output_impl(id, commit, mainline)
    }

    fn commit_message_template(&self) -> Result<Option<String>> {
        let _operation = self.operation_lease()?;
        self.commit_message_template_impl()
    }

    fn revert_with_output(
        &self,
        id: &CommitId,
        commit: bool,
        mainline: Option<usize>,
    ) -> Result<CommandOutput> {
        let _operation = self.operation_lease()?;
        self.require_working_tree()?;
        self.revert_with_output_impl(id, commit, mainline)
    }

    fn apply_file_change_with_output(
        &self,
        target: &gitcomet_core::domain::ApplyChangeTarget,
        commit: bool,
    ) -> Result<CommandOutput> {
        let _operation = self.operation_lease()?;
        self.require_working_tree()?;
        self.apply_file_change_with_output_impl(target, commit, None)
    }

    fn commit_applied_file_change_with_output(
        &self,
        retry: &gitcomet_core::domain::ApplyFileChangeRetry,
    ) -> Result<CommandOutput> {
        let _operation = self.operation_lease()?;
        self.require_working_tree()?;
        self.apply_file_change_with_output_impl(&retry.target, true, Some(retry))
    }

    fn stash_create(&self, message: &str, include_untracked: bool) -> Result<()> {
        let _operation = self.operation_lease()?;
        self.require_working_tree()?;
        self.stash_create_impl(message, include_untracked)
    }

    fn stash_snapshot(
        &self,
        cancellation: &CancellationToken,
    ) -> Result<gitcomet_core::stash::StashSnapshot> {
        let _operation = self.operation_lease()?;
        self.require_working_tree()?;
        self.stash_snapshot_impl(cancellation, None)
    }

    fn stash_create_selected(
        &self,
        request: &gitcomet_core::stash::StashRequest,
    ) -> Result<gitcomet_core::stash::StashOutcome> {
        let _operation = self.operation_lease()?;
        self.require_working_tree()?;
        self.stash_create_selected_impl(request)
    }

    fn stash_list(&self, cancellation: &CancellationToken) -> Result<Vec<StashEntry>> {
        let _operation = self.operation_lease()?;
        cancellation.check_cancelled()?;
        let stashes = self.stash_list_impl()?;
        cancellation.check_cancelled()?;
        Ok(stashes)
    }

    fn stash_apply(&self, commit: &CommitId) -> Result<()> {
        let _operation = self.operation_lease()?;
        self.require_working_tree()?;
        self.stash_apply_impl(commit)
    }

    fn stash_drop(&self, index: usize) -> Result<()> {
        let _operation = self.operation_lease()?;
        self.require_working_tree()?;
        self.stash_drop_impl(index)
    }

    fn stash_apply_on_new_branch(&self, name: &str, commit: &CommitId) -> Result<()> {
        let _operation = self.operation_lease()?;
        self.require_working_tree()?;
        self.stash_apply_on_new_branch_impl(name, commit)
    }

    fn stage(&self, paths: &[&Path]) -> Result<()> {
        let _operation = self.operation_lease()?;
        self.require_working_tree()?;
        self.stage_impl(paths)
    }

    fn unstage(&self, paths: &[&Path]) -> Result<()> {
        let _operation = self.operation_lease()?;
        self.require_working_tree()?;
        self.unstage_impl(paths)
    }

    fn commit_with_outcome(&self, message: &str) -> Result<CommitOperationOutcome> {
        let _operation = self.operation_lease()?;
        self.require_working_tree()?;
        self.commit_with_outcome_impl(message)
    }

    fn commit_amend_with_outcome(&self, message: &str) -> Result<CommitOperationOutcome> {
        let _operation = self.operation_lease()?;
        self.require_working_tree()?;
        self.commit_amend_with_outcome_impl(message)
    }

    fn commit_authors(
        &self,
        cancellation: &CancellationToken,
    ) -> Result<gitcomet_core::commit_identity::CommitAuthors> {
        let _operation = self.operation_lease()?;
        self.commit_authors_impl(cancellation)
    }

    fn commit_with_identity(
        &self,
        message: &str,
        identity: Option<&gitcomet_core::commit_identity::CommitIdentity>,
    ) -> Result<CommitOperationOutcome> {
        let _operation = self.operation_lease()?;
        self.require_working_tree()?;
        self.commit_with_identity_impl(message, identity, false, GitHooks::Run)
    }
    fn commit_with_hooks(
        &self,
        message: &str,
        identity: Option<&gitcomet_core::commit_identity::CommitIdentity>,
        hooks: GitHooks,
    ) -> Result<CommitOperationOutcome> {
        let _operation = self.operation_lease()?;
        self.require_working_tree()?;
        self.commit_with_identity_impl(message, identity, false, hooks)
    }
    fn commit_amend_with_identity(
        &self,
        message: &str,
        identity: Option<&gitcomet_core::commit_identity::CommitIdentity>,
    ) -> Result<CommitOperationOutcome> {
        let _operation = self.operation_lease()?;
        self.require_working_tree()?;
        self.commit_with_identity_impl(message, identity, true, GitHooks::Run)
    }
    fn commit_amend_with_hooks(
        &self,
        message: &str,
        identity: Option<&gitcomet_core::commit_identity::CommitIdentity>,
        hooks: GitHooks,
    ) -> Result<CommitOperationOutcome> {
        let _operation = self.operation_lease()?;
        self.require_working_tree()?;
        self.commit_with_identity_impl(message, identity, true, hooks)
    }

    fn fetch_all(&self, prune: bool) -> Result<CommandOutput> {
        let _operation = self.operation_lease()?;
        self.fetch_all_with_output_impl(prune, &[])
    }

    fn fetch_all_background(
        &self,
        prune: bool,
        cancellation: &CancellationToken,
    ) -> Result<CommandOutput> {
        let _operation = self.operation_lease()?;
        crate::util::background::with_background_git(cancellation, || {
            self.fetch_all_with_output_impl(prune, &[])
        })
    }

    fn fetch_all_background_except(
        &self,
        prune: bool,
        skipped: &[String],
        cancellation: &CancellationToken,
    ) -> Result<CommandOutput> {
        let _operation = self.operation_lease()?;
        crate::util::background::with_background_git(cancellation, || {
            self.fetch_all_with_output_impl(prune, skipped)
        })
    }

    fn fetch_remote(&self, remote: &str, prune: bool) -> Result<CommandOutput> {
        let _operation = self.operation_lease()?;
        self.fetch_remote_with_output_impl(remote, prune)
    }

    fn fetch_all_remote_names(&self) -> Result<Vec<String>> {
        let _operation = self.operation_lease()?;
        self.fetch_all_remote_names_impl()
    }

    fn tracking_stamp(&self, cancellation: &CancellationToken) -> Result<u64> {
        let _operation = self.operation_lease()?;
        self.tracking_stamp_impl(cancellation)
    }

    fn refs_fingerprint(&self, cancellation: &CancellationToken) -> Result<u64> {
        let _operation = self.operation_lease()?;
        let _scope = git_ops_trace::scope(GitOpTraceKind::RefEnumerate);
        self.refs_fingerprint_impl(cancellation)
    }

    fn fetch_config_signature(&self) -> Result<u64> {
        let _operation = self.operation_lease()?;
        self.fetch_config_signature_impl()
    }

    fn fetch_refspecs_with_output(
        &self,
        remote: &str,
        refspecs: &[String],
    ) -> Result<CommandOutput> {
        let _operation = self.operation_lease()?;
        self.fetch_refspecs_with_output_impl(remote, refspecs)
    }

    fn pull(&self, mode: PullMode, scope: PullFetchScope) -> Result<CommandOutput> {
        let _operation = self.operation_lease()?;
        self.require_working_tree()?;
        self.pull_with_output_impl(mode, scope)
    }

    fn push_with_tags(
        &self,
        request: &gitcomet_core::tag_push::TagPushRequest,
    ) -> Result<CommandOutput> {
        let _operation = self.operation_lease()?;
        self.push_with_tags_impl(request)
    }

    fn preview_tag_push(
        &self,
        request: &gitcomet_core::tag_push::TagPushRequest,
        cancellation: &CancellationToken,
    ) -> Result<gitcomet_core::tag_push::TagPushPreview> {
        let _operation = self.operation_lease()?;
        self.preview_tag_push_impl(request, cancellation)
    }

    fn push_with_output(&self) -> Result<CommandOutput> {
        let _operation = self.operation_lease()?;
        self.push_with_output_impl()
    }

    fn push_force_with_output(&self) -> Result<CommandOutput> {
        let _operation = self.operation_lease()?;
        self.push_force_with_output_impl()
    }

    fn safe_push_after_commit(
        &self,
        context: &SafePushAfterCommitContext,
    ) -> Result<SafePushAfterCommitDecision> {
        let _operation = self.operation_lease()?;
        self.safe_push_after_commit_impl(context)
    }

    fn push_after_commit_with_output(
        &self,
        target: &SafePushAfterCommitTarget,
    ) -> Result<CommandOutput> {
        let _operation = self.operation_lease()?;
        self.push_after_commit_with_output_impl(target)
    }

    fn push_after_commit_set_upstream_with_output(
        &self,
        target: &SafePushAfterCommitTarget,
    ) -> Result<CommandOutput> {
        let _operation = self.operation_lease()?;
        self.push_after_commit_set_upstream_with_output_impl(target)
    }

    fn push_after_commit_with_hooks(
        &self,
        target: &SafePushAfterCommitTarget,
        set_upstream: bool,
        hooks: GitHooks,
    ) -> Result<CommandOutput> {
        let _operation = self.operation_lease()?;
        self.push_after_commit_with_hooks_impl(target, set_upstream, hooks)
    }

    fn push_force_with_lease_with_output(&self, lease: &ForcePushLease) -> Result<CommandOutput> {
        let _operation = self.operation_lease()?;
        self.push_force_with_lease_with_output_impl(lease)
    }

    fn reset_with_output(&self, target: &str, mode: ResetMode) -> Result<CommandOutput> {
        let _operation = self.operation_lease()?;
        match mode {
            ResetMode::Soft => self.require_bare_head_available()?,
            ResetMode::Mixed | ResetMode::Hard => self.require_working_tree()?,
        }
        self.reset_with_output_impl(target, mode)
    }

    fn rebase_with_output(&self, onto: &str) -> Result<CommandOutput> {
        let _operation = self.operation_lease()?;
        self.require_working_tree()?;
        self.rebase_with_output_impl(onto, true)
    }

    fn rebase_continue_with_output(&self) -> Result<CommandOutput> {
        let _operation = self.operation_lease()?;
        self.require_working_tree()?;
        self.rebase_continue_with_output_impl()
    }

    fn rebase_abort_with_output(&self) -> Result<CommandOutput> {
        let _operation = self.operation_lease()?;
        self.require_working_tree()?;
        self.rebase_abort_with_output_impl()
    }

    fn list_commits_for_interactive_rebase(
        &self,
        base: &str,
    ) -> Result<Vec<InteractiveRebaseEntry>> {
        let _operation = self.operation_lease()?;
        self.list_commits_for_interactive_rebase_impl(base)
    }

    fn interactive_rebase_with_output(
        &self,
        base: &str,
        entries: &[InteractiveRebaseEntry],
    ) -> Result<CommandOutput> {
        let _operation = self.operation_lease()?;
        self.require_working_tree()?;
        self.interactive_rebase_with_output_impl(base, entries)
    }

    fn reword_commit_with_output(
        &self,
        commit_id: &CommitId,
        message: &str,
    ) -> Result<RewordCommitOutcome> {
        let _operation = self.operation_lease()?;
        self.require_working_tree()?;
        self.reword_commit_with_output_impl(commit_id, message)
    }

    fn continue_reword_commit_with_output(
        &self,
        commit_id: &CommitId,
        message: &str,
    ) -> Result<RewordCommitOutcome> {
        let _operation = self.operation_lease()?;
        self.require_working_tree()?;
        self.continue_reword_commit_with_output_impl(commit_id, message)
    }

    fn reword_commit_in_progress(&self, commit_id: &CommitId, message: &str) -> Result<bool> {
        let _operation = self.operation_lease()?;
        self.reword_commit_in_progress_impl(commit_id, message)
    }

    fn interactive_cherry_pick_with_output(
        &self,
        entries: &[InteractiveRebaseEntry],
        commit: bool,
    ) -> Result<CommandOutput> {
        let _operation = self.operation_lease()?;
        self.require_working_tree()?;
        self.interactive_cherry_pick_with_output_impl(entries, commit)
    }

    fn merge_abort_with_output(&self) -> Result<CommandOutput> {
        let _operation = self.operation_lease()?;
        self.require_working_tree()?;
        self.merge_abort_with_output_impl()
    }

    fn rebase_in_progress(&self, cancellation: &CancellationToken) -> Result<bool> {
        let _operation = self.operation_lease()?;
        cancellation.check_cancelled()?;
        let in_progress = self.rebase_in_progress_impl()?;
        cancellation.check_cancelled()?;
        Ok(in_progress)
    }

    fn sequencer_state(&self, cancellation: &CancellationToken) -> Result<SequencerState> {
        let _operation = self.operation_lease()?;
        cancellation.check_cancelled()?;
        let state = self.sequencer_state_impl()?;
        cancellation.check_cancelled()?;
        Ok(state)
    }

    fn merge_commit_message(&self, cancellation: &CancellationToken) -> Result<Option<String>> {
        let _operation = self.operation_lease()?;
        cancellation.check_cancelled()?;
        let message = self.merge_commit_message_impl()?;
        cancellation.check_cancelled()?;
        Ok(message)
    }

    fn commit_is_ancestor(&self, ancestor: &CommitId, descendant: &CommitId) -> Result<bool> {
        let _operation = self.operation_lease()?;
        self.commit_is_ancestor_impl(ancestor, descendant)
    }

    fn ref_divergence(
        &self,
        left: &CommitId,
        right: &CommitId,
        cancellation: &CancellationToken,
    ) -> Result<UpstreamDivergence> {
        let _operation = self.operation_lease()?;
        self.ref_divergence_impl(left, right, cancellation)
    }

    fn create_tag_with_output(
        &self,
        name: &str,
        target: &str,
        kind: &gitcomet_core::services::TagKind,
    ) -> Result<CommandOutput> {
        let _operation = self.operation_lease()?;
        self.create_tag_with_output_impl(name, target, kind)
    }

    fn delete_tag_with_output(&self, name: &str) -> Result<CommandOutput> {
        let _operation = self.operation_lease()?;
        self.delete_tag_with_output_impl(name)
    }

    fn prune_merged_branches_with_output(&self) -> Result<CommandOutput> {
        let _operation = self.operation_lease()?;
        self.prune_merged_branches_with_output_impl()
    }

    fn prune_local_tags_with_output(&self) -> Result<CommandOutput> {
        let _operation = self.operation_lease()?;
        self.prune_local_tags_with_output_impl()
    }

    fn prepare_branch_fast_forward<'a>(
        &'a self,
        request: &'a gitcomet_core::branch_ops::FastForwardBranch,
    ) -> Result<gitcomet_core::services::PreparedFastForward<'a>> {
        let _operation = self.operation_lease()?;
        self.prepare_branch_fast_forward_impl(request)
    }

    fn fast_forward_branch_with_output(
        &self,
        request: &gitcomet_core::branch_ops::FastForwardBranch,
    ) -> Result<CommandOutput> {
        let _operation = self.operation_lease()?;
        let update = self.prepare_branch_fast_forward_impl(request)?;
        update()
    }

    fn push_branch_to_with_output(
        &self,
        request: &gitcomet_core::branch_ops::PushBranchTo,
    ) -> Result<CommandOutput> {
        let _operation = self.operation_lease()?;
        self.push_branch_to_impl(request)
    }

    fn push_tag_with_output(&self, remote: &str, name: &str) -> Result<CommandOutput> {
        let _operation = self.operation_lease()?;
        self.push_tag_with_output_impl(remote, name)
    }

    fn delete_remote_tag_with_output(&self, remote: &str, name: &str) -> Result<CommandOutput> {
        let _operation = self.operation_lease()?;
        self.delete_remote_tag_with_output_impl(remote, name)
    }

    fn add_remote_with_output(
        &self,
        name: &str,
        url: &str,
        remote_url_policy: RemoteUrlPolicy,
    ) -> Result<CommandOutput> {
        let _operation = self.operation_lease()?;
        self.add_remote_with_output_impl(name, url, remote_url_policy)
    }

    fn remove_remote_with_output(&self, name: &str) -> Result<CommandOutput> {
        let _operation = self.operation_lease()?;
        self.remove_remote_with_output_impl(name)
    }

    fn set_remote_url_with_output(
        &self,
        name: &str,
        url: &str,
        kind: RemoteUrlKind,
        remote_url_policy: RemoteUrlPolicy,
    ) -> Result<CommandOutput> {
        let _operation = self.operation_lease()?;
        self.set_remote_url_with_output_impl(name, url, kind, remote_url_policy)
    }

    fn push_set_upstream_with_output(&self, remote: &str, branch: &str) -> Result<CommandOutput> {
        let _operation = self.operation_lease()?;
        self.push_set_upstream_with_output_impl(remote, branch)
    }

    fn set_upstream_branch_with_output(
        &self,
        branch: &str,
        upstream: &Upstream,
    ) -> Result<CommandOutput> {
        let _operation = self.operation_lease()?;
        self.set_upstream_branch_with_output_impl(branch, upstream)
    }

    fn unset_upstream_branch_with_output(&self, branch: &str) -> Result<CommandOutput> {
        let _operation = self.operation_lease()?;
        self.unset_upstream_branch_with_output_impl(branch)
    }

    fn delete_remote_branch_with_output(
        &self,
        remote: &str,
        branch: &str,
    ) -> Result<CommandOutput> {
        let _operation = self.operation_lease()?;
        self.delete_remote_branch_with_output_impl(remote, branch)
    }

    fn delete_remote_branches_with_output(
        &self,
        remote: &str,
        branches: &[String],
    ) -> Result<CommandOutput> {
        let _operation = self.operation_lease()?;
        self.delete_remote_branches_with_output_impl(remote, branches)
    }

    fn blame_file(&self, path: &Path, rev: Option<&str>) -> Result<Vec<BlameLine>> {
        let source = gitcomet_core::domain::BlameSource::Revision(rev.map(str::to_owned));
        self.blame_cancellable(path, &source, &CancellationToken::new())
    }

    fn blame_worktree_file(&self, path: &Path, area: DiffArea) -> Result<Vec<BlameLine>> {
        let source = gitcomet_core::domain::BlameSource::WorkingTree(area);
        self.blame_cancellable(path, &source, &CancellationToken::new())
    }

    fn blame_cancellable(
        &self,
        path: &Path,
        source: &gitcomet_core::domain::BlameSource,
        cancellation: &CancellationToken,
    ) -> Result<Vec<BlameLine>> {
        use gitcomet_core::domain::BlameSource;
        let combined;
        let cancel = if let Some(op) = gitcomet_core::git_operation::current() {
            combined = op.cancellation().clone().with_parent(cancellation.clone());
            &combined
        } else {
            cancellation
        };
        cancel.check_cancelled()?;
        let _operation = match source {
            BlameSource::Revision(_) => self.operation_lease()?,
            BlameSource::WorkingTree(_) => self.working_tree_lease()?,
        };
        let _scope = git_ops_trace::scope(GitOpTraceKind::Blame);
        if let Some(lines) = self.agent_blame(path, source, cancel)? {
            return Ok(lines);
        }
        let result = match source {
            BlameSource::Revision(rev) => self.blame_file_impl(path, rev.as_deref()),
            BlameSource::WorkingTree(area) => self.blame_worktree_file_impl(path, *area),
        };
        cancel.check_cancelled()?;
        result
    }

    fn resolve_file_path_at_commit(
        &self,
        path: &Path,
        commit: &CommitId,
    ) -> Result<Option<PathBuf>> {
        let _operation = self.operation_lease()?;
        self.resolve_file_path_at_commit_impl(path, commit)
    }

    fn rename_source_at_commit(&self, path: &Path, commit: &CommitId) -> Result<Option<PathBuf>> {
        let _operation = self.operation_lease()?;
        self.rename_source_at_commit_impl(path, commit)
    }

    fn checkout_conflict_side(&self, path: &Path, side: ConflictSide) -> Result<CommandOutput> {
        let _operation = self.operation_lease()?;
        self.require_working_tree()?;
        self.checkout_conflict_side_impl(path, side)
    }

    fn accept_conflict_deletion(&self, path: &Path) -> Result<CommandOutput> {
        let _operation = self.operation_lease()?;
        self.require_working_tree()?;
        self.accept_conflict_deletion_impl(path)
    }

    fn checkout_conflict_base(&self, path: &Path) -> Result<CommandOutput> {
        let _operation = self.operation_lease()?;
        self.require_working_tree()?;
        self.checkout_conflict_base_impl(path)
    }

    fn launch_mergetool(&self, path: &Path) -> Result<MergetoolResult> {
        let _operation = self.operation_lease()?;
        self.require_working_tree()?;
        self.launch_mergetool_impl(path, None)
    }

    fn launch_mergetool_with_command(
        &self,
        path: &Path,
        command: &gitcomet_core::external_tool::MergetoolCommand,
    ) -> Result<MergetoolResult> {
        let _operation = self.operation_lease()?;
        self.require_working_tree()?;
        self.launch_mergetool_impl(path, Some(command))
    }

    fn export_patch_with_output(&self, commit_id: &CommitId, dest: &Path) -> Result<CommandOutput> {
        let _operation = self.operation_lease()?;
        self.export_patch_with_output_impl(std::slice::from_ref(commit_id), dest)
    }

    fn export_patch_series_with_output(
        &self,
        commit_ids: &[CommitId],
        dest: &Path,
    ) -> Result<CommandOutput> {
        let _operation = self.operation_lease()?;
        self.export_patch_with_output_impl(commit_ids, dest)
    }

    fn apply_patch_with_output(&self, patch: &Path) -> Result<CommandOutput> {
        let _operation = self.operation_lease()?;
        self.require_working_tree()?;
        self.apply_patch_with_output_impl(patch)
    }

    fn apply_unified_patch_to_index_with_output(
        &self,
        patch: &[u8],
        reverse: bool,
    ) -> Result<CommandOutput> {
        let _operation = self.operation_lease()?;
        self.require_working_tree()?;
        self.apply_unified_patch_to_index_with_output_impl(patch, reverse)
    }

    fn apply_unified_patch_to_worktree_with_output(
        &self,
        patch: &[u8],
        reverse: bool,
    ) -> Result<CommandOutput> {
        let _operation = self.operation_lease()?;
        self.require_working_tree()?;
        self.apply_unified_patch_to_worktree_with_output_impl(patch, reverse)
    }

    fn list_worktrees(&self, cancellation: &CancellationToken) -> Result<Vec<Worktree>> {
        let _operation = self.operation_lease()?;
        cancellation.check_cancelled()?;
        let worktrees = self.list_worktrees_cancellable_impl(cancellation)?;
        cancellation.check_cancelled()?;
        Ok(worktrees)
    }

    fn list_ref_metadata(
        &self,
        cancellation: &CancellationToken,
    ) -> Result<Arc<rustc_hash::FxHashMap<String, RefMetadata>>> {
        let _operation = self.operation_lease()?;
        cancellation.check_cancelled()?;
        let metadata = self.list_ref_metadata_impl()?;
        cancellation.check_cancelled()?;
        Ok(metadata)
    }

    fn add_worktree_with_output(
        &self,
        path: &Path,
        checkout: &WorktreeCheckout,
    ) -> Result<CommandOutput> {
        let _operation = self.operation_lease()?;
        self.add_worktree_with_output_impl(path, checkout)
    }

    fn remove_worktree_with_output(&self, path: &Path) -> Result<CommandOutput> {
        let _operation = self.operation_lease()?;
        self.remove_worktree_with_output_impl(path)
    }

    fn unregister_missing_worktree(&self, path: &Path) -> Result<CommandOutput> {
        let _operation = self.operation_lease()?;
        self.unregister_missing_worktree_impl(path)
    }

    fn force_remove_worktree_with_output(&self, path: &Path) -> Result<CommandOutput> {
        let _operation = self.operation_lease()?;
        self.force_remove_worktree_with_output_impl(path)
    }

    fn worktree_path_available(&self, path: &Path) -> Result<bool> {
        let _operation = self.operation_lease()?;
        worktrees::worktree_path_available(path)
    }

    fn detach_worktree_head(&self, path: &Path) -> Result<CommandOutput> {
        let _operation = self.operation_lease()?;
        self.detach_worktree_head_impl(path)
    }

    fn open_worktree(&self, path: &Path) -> Result<Arc<dyn GitRepository>> {
        let _operation = self.operation_lease()?;
        self.open_worktree_impl(path)
    }

    fn list_submodules(&self, cancellation: &CancellationToken) -> Result<Vec<Submodule>> {
        let _operation = self.operation_lease()?;
        cancellation.check_cancelled()?;
        if self.repository_mode_impl()? == gitcomet_core::domain::RepositoryMode::Bare {
            return Ok(Vec::new());
        }
        self.list_submodules_cancellable_impl(cancellation)
    }

    fn list_worktree_files(&self) -> Result<Vec<FileEntry>> {
        let _operation = self.operation_lease()?;
        self.require_working_tree()?;
        self.list_worktree_files_impl()
    }

    fn sample_tracked_file_paths(&self, limit: std::num::NonZeroUsize) -> Result<Vec<PathBuf>> {
        let _operation = self.operation_lease()?;
        self.sample_tracked_file_paths_impl(limit)
    }

    fn list_tree_files_at_commit(&self, commit_id: &CommitId) -> Result<Vec<FileEntry>> {
        let _operation = self.operation_lease()?;
        self.list_tree_files_at_commit_impl(commit_id)
    }

    fn submodule_diff_summary(
        &self,
        target: &DiffTarget,
        cancellation: &CancellationToken,
    ) -> Result<SubmoduleDiffSummary> {
        let _operation = self.operation_lease()?;
        let target = self.checked_diff_target(target)?;
        self.submodule_diff_summary_cancellable_impl(&target, cancellation)
    }

    fn check_submodule_add_trust(
        &self,
        url: &str,
        path: &Path,
        remote_url_policy: RemoteUrlPolicy,
    ) -> Result<SubmoduleTrustDecision> {
        let _operation = self.operation_lease()?;
        self.require_working_tree()?;
        self.check_submodule_add_trust_impl(url, path, remote_url_policy)
    }

    fn check_submodule_update_trust(
        &self,
        remote_url_policy: RemoteUrlPolicy,
    ) -> Result<SubmoduleTrustDecision> {
        let _operation = self.operation_lease()?;
        self.require_working_tree()?;
        self.check_submodule_update_trust_impl(remote_url_policy)
    }

    fn check_submodule_load_trust(
        &self,
        path: &Path,
        remote_url_policy: RemoteUrlPolicy,
    ) -> Result<SubmoduleTrustDecision> {
        let _operation = self.operation_lease()?;
        self.require_working_tree()?;
        self.check_submodule_load_trust_impl(path, remote_url_policy)
    }

    fn add_submodule_with_output(
        &self,
        url: &str,
        path: &Path,
        branch: Option<&str>,
        name: Option<&str>,
        force: bool,
        approved_sources: &[SubmoduleTrustTarget],
        remote_url_policy: RemoteUrlPolicy,
    ) -> Result<CommandOutput> {
        let _operation = self.operation_lease()?;
        self.require_working_tree()?;
        self.add_submodule_with_output_impl(
            url,
            path,
            branch,
            name,
            force,
            approved_sources,
            remote_url_policy,
        )
    }

    fn update_submodules_with_output(
        &self,
        approved_sources: &[SubmoduleTrustTarget],
        remote_url_policy: RemoteUrlPolicy,
    ) -> Result<CommandOutput> {
        let _operation = self.operation_lease()?;
        self.require_working_tree()?;
        self.update_submodules_with_output_impl(approved_sources, remote_url_policy)
    }

    fn load_submodule_with_output(
        &self,
        path: &Path,
        approved_sources: &[SubmoduleTrustTarget],
        remote_url_policy: RemoteUrlPolicy,
    ) -> Result<CommandOutput> {
        let _operation = self.operation_lease()?;
        self.require_working_tree()?;
        self.load_submodule_with_output_impl(path, approved_sources, remote_url_policy)
    }

    fn change_submodule_pointer_with_output(
        &self,
        path: &Path,
        reference: &str,
    ) -> Result<CommandOutput> {
        let _operation = self.operation_lease()?;
        self.require_working_tree()?;
        self.change_submodule_pointer_with_output_impl(path, reference)
    }

    fn remove_submodule_with_output(&self, path: &Path) -> Result<CommandOutput> {
        let _operation = self.operation_lease()?;
        self.require_working_tree()?;
        self.remove_submodule_with_output_impl(path)
    }

    fn unpushed_submodule_pointers(
        &self,
        tips: &[CommitId],
    ) -> Result<Vec<gitcomet_core::domain::SubmodulePointer>> {
        let _operation = self.operation_lease()?;
        if self.repository_mode_impl()? == gitcomet_core::domain::RepositoryMode::Bare {
            return Ok(Vec::new());
        }
        self.unpushed_submodule_pointers_impl(tips)
    }

    fn push_submodule_commit_with_output(
        &self,
        pointer: &gitcomet_core::domain::SubmodulePointer,
    ) -> Result<CommandOutput> {
        let _operation = self.operation_lease()?;
        self.require_working_tree()?;
        self.push_submodule_commit_with_output_impl(pointer)
    }

    fn record_submodule_commit(
        &self,
        path: &Path,
        message: &str,
        identity: Option<&gitcomet_core::commit_identity::CommitIdentity>,
        hooks: GitHooks,
    ) -> Result<CommitOperationOutcome> {
        let _operation = self.operation_lease()?;
        self.require_working_tree()?;
        self.record_submodule_commit_impl(path, message, identity, hooks)
    }

    fn amend_submodule_record(
        &self,
        path: &Path,
        expected_head: &CommitId,
        identity: Option<&gitcomet_core::commit_identity::CommitIdentity>,
        hooks: GitHooks,
    ) -> Result<CommitOperationOutcome> {
        let _operation = self.operation_lease()?;
        self.require_working_tree()?;
        self.amend_submodule_record_impl(path, expected_head, identity, hooks)
    }

    fn discard_worktree_changes_with_submodules(
        &self,
        paths: &[&Path],
        policy: SubmoduleCheckoutPolicy,
        target: DiscardTarget,
    ) -> Result<SubmoduleCheckoutReport> {
        let _operation = self.operation_lease()?;
        self.require_working_tree()?;
        self.discard_worktree_changes_with_submodules_impl(paths, policy, target)
    }

    fn discard_worktree_changes(&self, paths: &[&Path]) -> Result<()> {
        let _operation = self.operation_lease()?;
        self.require_working_tree()?;
        self.discard_worktree_changes_with_submodules_impl(
            paths,
            SubmoduleCheckoutPolicy::Guarded,
            DiscardTarget::Index,
        )
        .and_then(|report| report.failure().map_or(Ok(()), Err))
    }

    fn update_submodule_to_recorded(
        &self,
        path: &Path,
        policy: SubmoduleCheckoutPolicy,
    ) -> Result<SubmoduleCheckoutReport> {
        let _operation = self.operation_lease()?;
        self.require_working_tree()?;
        self.update_submodule_to_recorded_impl(path, policy)
    }

    fn submodule_pointer_snapshot(&self) -> Result<Option<SubmodulePointerSnapshot>> {
        let _operation = self.operation_lease()?;
        if self.repository_mode_impl()? == gitcomet_core::domain::RepositoryMode::Bare {
            return Ok(None);
        }
        self.submodule_pointer_snapshot_impl()
    }

    fn follow_submodule_pointers(
        &self,
        snapshot: &SubmodulePointerSnapshot,
    ) -> Result<SubmoduleFollowReport> {
        let _operation = self.operation_lease()?;
        self.require_working_tree()?;
        self.follow_submodule_pointers_impl(snapshot)
    }
}

pub(crate) fn shared_history_memory() -> (usize, usize, usize) {
    shared_ranges::memory()
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A repository whose only tag, `v1`, is packed.
    fn repo_with_packed_refs() -> (tempfile::TempDir, GixRepo) {
        use crate::test_support::{git_success, init_test_repo, open_repo};
        let tmp = tempfile::tempdir().unwrap();
        init_test_repo(tmp.path());
        git_success(tmp.path(), &["commit", "-q", "--allow-empty", "-m", "root"]);
        git_success(tmp.path(), &["tag", "v1"]);
        git_success(tmp.path(), &["pack-refs", "--all"]);
        let repo = open_repo(tmp.path());
        (tmp, repo)
    }

    /// Makes a ref with `git` and packs it. The rewritten packed-refs file
    /// keeps the time it had, as on a file system with coarse times; a restore
    /// can even leave an older one.
    fn pack_without_a_newer_time(root: &Path, make_ref: &[&str]) {
        use crate::test_support::git_success;
        let packed_refs = root.join(".git/packed-refs");
        let time = std::fs::metadata(&packed_refs).unwrap().modified().unwrap();
        git_success(root, make_ref);
        git_success(root, &["pack-refs", "--all"]);
        let rewritten = std::fs::File::options().write(true).open(&packed_refs);
        rewritten.unwrap().set_modified(time).unwrap();
    }

    #[test]
    fn every_handle_reads_a_packed_refs_file_rewritten_without_a_newer_time() {
        type Handle = fn(&GixRepo) -> gix::Repository;
        let handles: [(&str, Handle); 2] = [
            ("repo", |repo| repo.repo()),
            ("with current config", |repo| {
                repo.repo_with_current_config().unwrap()
            }),
        ];
        for (name, handle) in handles {
            let (tmp, repo) = repo_with_packed_refs();
            let tags = || {
                let handle = handle(&repo);
                let refs = crate::refs::view(&handle).unwrap();
                let tags = refs.tags().unwrap().map(|tag| tag.unwrap());
                tags.map(|tag| tag.name().shorten().to_string())
                    .collect::<Vec<_>>()
            };
            assert_eq!(tags(), ["v1"], "{name}");

            pack_without_a_newer_time(tmp.path(), &["tag", "v2"]);

            assert_eq!(tags(), ["v1", "v2"], "{name}");
        }
    }

    /// A config refresh reopens the repository; a test's open that reads only
    /// the repository's own config must stay that way.
    #[test]
    fn a_reopen_reads_only_the_sources_the_first_open_could() {
        let tmp = tempfile::tempdir().unwrap();
        crate::test_support::init_test_repo(tmp.path());
        let repo = crate::test_support::open_repo(tmp.path());

        let reopened = repo.reopen_repo().unwrap();

        assert_eq!(
            reopened.open_options().permissions,
            gix::open::Permissions::isolated()
        );
    }

    #[test]
    fn a_reopen_reads_objects_through_the_open_store() {
        let tmp = tempfile::tempdir().unwrap();
        crate::test_support::init_test_repo(tmp.path());
        let repo = crate::test_support::open_repo(tmp.path());
        let store = |repo: &gix::Repository| std::ptr::from_ref(repo.objects.store_ref());

        let reopened = repo.reopen_repo().unwrap();
        assert_eq!(store(&reopened), store(&repo.repo()));

        // A store this one no longer reads as is replaced for both.
        let other = tempfile::tempdir().unwrap();
        crate::test_support::init_test_repo(other.path());
        crate::test_support::write_file(
            tmp.path(),
            ".git/objects/info/alternates",
            &format!("{}\n", other.path().join(".git/objects").display()),
        );
        let apart = repo.reopen_repo().unwrap();
        assert_ne!(store(&apart), store(&reopened));
        assert_eq!(store(&apart), store(&repo.repo()));
    }

    #[test]
    fn disk_file_stamp_requires_both_timestamps_outside_the_racy_window() {
        use std::time::{Duration, SystemTime};

        let now = SystemTime::UNIX_EPOCH + Duration::from_secs(100);
        let stamp = DiskFileStamp {
            len: 15,
            modified: Some(now - Duration::from_secs(2)),
            device: 1,
            inode: 1,
            ctime_nanos: 98_000_000_000,
        };
        assert!(!stamp.is_racy_at(now), "an aged stamp permits memoization");
        for (description, candidate) in [
            (
                "recent mtime",
                DiskFileStamp {
                    // Windows SystemTime uses 100 ns ticks; adding 1 ns would
                    // truncate back onto the two-second boundary.
                    modified: Some(now - Duration::from_secs(2) + Duration::from_millis(1)),
                    ..stamp
                },
            ),
            (
                "recent ctime even with backdated mtime",
                DiskFileStamp {
                    ctime_nanos: stamp.ctime_nanos + 1,
                    ..stamp
                },
            ),
            (
                "future mtime",
                DiskFileStamp {
                    modified: Some(now + Duration::from_secs(1)),
                    ..stamp
                },
            ),
            (
                "future ctime",
                DiskFileStamp {
                    ctime_nanos: 101_000_000_000,
                    ..stamp
                },
            ),
            (
                "missing mtime",
                DiskFileStamp {
                    modified: None,
                    ..stamp
                },
            ),
        ] {
            assert!(
                candidate.is_racy_at(now),
                "{description} must bypass the memo"
            );
        }
    }

    #[test]
    fn oid_to_arc_str_round_trips_hex_object_id() {
        let expected = "0123456789abcdef0123456789abcdef01234567";
        let oid = gix::ObjectId::from_hex(expected.as_bytes()).expect("valid object id");

        assert_eq!(oid_to_arc_str(oid.as_ref()).as_ref(), expected);
    }

    #[test]
    fn bstr_to_arc_str_preserves_utf8_bytes() {
        assert_eq!(
            bstr_to_arc_str("hello git".as_bytes()).as_ref(),
            "hello git"
        );
    }

    #[test]
    fn bstr_to_arc_str_uses_lossy_conversion_for_invalid_utf8() {
        assert_eq!(bstr_to_arc_str(b"foo\x80bar").as_ref(), "foo\u{fffd}bar");
    }
}

use super::branch_sidebar::{
    BranchSidebarSourceFingerprint, BranchSidebarSourceFingerprintParts,
    branch_sidebar_source_matches_cached,
};
use super::*;
use gitcomet_core::domain::{
    Branch, BranchPublication, LogPage, LogScope, RemoteBranch, StashEntry, Tag,
};
use gitcomet_state::model::HiddenFromHistory;
use rustc_hash::FxHasher;
use smallvec::SmallVec;
use std::cell::{Cell, RefCell};
use std::cmp::Ordering;
use std::hash::{Hash, Hasher};
use std::ops::Range;
use std::rc::Rc;
use std::time::SystemTime;

#[derive(Clone, Debug)]
pub(super) struct HistoryCache {
    /// Immutable source used by both the rows and their graph/decoration caches.
    pub(super) page: Arc<LogPage>,
    pub(super) base: HistoryBaseCache,
    pub(super) decorations: HistoryDecorationCache,
}

#[derive(Clone, Debug)]
pub(super) struct HistoryBaseCache {
    pub(super) request: HistoryBaseCacheRequest,
    pub(super) visible_indices: HistoryVisibleIndices,
    /// Visible index of the first row carrying each commit id.
    ///
    /// Built here, with the rest of the cache, because this is the one place the
    /// work happens off the render path. Its readers -- the worktree row anchors
    /// and the selected lane's colour -- each need a handful of lookups but are
    /// called during layout, where a scan of a 50k-commit page is a scan too many.
    pub(super) visible_ix_by_commit: Arc<FxHashMap<CommitId, usize>>,
    pub(super) graph_rows: Arc<[history_graph::GraphRow]>,
    pub(super) commit_lanes: Arc<lane_colors::CommitLanes>,
    pub(super) graph_routes: Arc<history_graph::MergeRoutes>,
    pub(super) row_vms: Vec<HistoryBaseRowVm>,
}

#[derive(Clone, Debug)]
pub(super) struct HistoryDecorationCache {
    pub(super) request: HistoryDecorationCacheRequest,
    /// The displayed owner of the run above HEAD, even mid-checkout.
    pub(super) reserved_head: Option<String>,
    pub(super) row_vms: Arc<[HistoryDecorationRowVm]>,
    /// Branch names referenced by [`HistoryDecorationRowVm::lane_branch`].
    pub(super) branch_names: Arc<[SharedString]>,
}

#[derive(Debug, Default, Eq, PartialEq)]
pub(in crate::view) struct HistoryGraphStyle {
    pub(in crate::view) remote_tips: FxHashSet<CommitId>,
    pub(in crate::view) tip_colors: lane_colors::TipColors,
}

impl HistoryGraphStyle {
    pub(in crate::view) fn for_repo(
        repo: &RepoState,
        colors: &lane_colors::BranchLaneColors,
    ) -> Self {
        let remotes = repo
            .remote_branches
            .ready()
            .map_or(&[][..], |remotes| remotes.as_slice());
        let mut tips = colors.tip_colors(
            repo.history_branches_iter(),
            repo.history_remote_branches_iter(),
        );
        tips.worktree = colors.current_worktree(repo);
        Self::new(remotes, tips)
    }

    #[cfg(any(test, feature = "benchmarks"))]
    pub(in crate::view) fn for_branches(branches: &[Branch], remotes: &[RemoteBranch]) -> Self {
        let colors = lane_colors::BranchLaneColors::new(branches, remotes);
        Self::new(remotes, colors.tip_colors(branches, remotes))
    }

    fn new(remotes: &[RemoteBranch], tip_colors: lane_colors::TipColors) -> Self {
        // Hidden remotes still tell us which commits are published.
        Self {
            remote_tips: remotes.iter().map(|remote| remote.target.clone()).collect(),
            tip_colors,
        }
    }

    pub(in crate::view) fn dotted_page(
        &self,
        commits: &[Commit],
        visible_indices: &HistoryVisibleIndices,
    ) -> Vec<bool> {
        if self.remote_tips.is_empty() {
            return vec![true; visible_indices.len()];
        }
        let rows: FxHashMap<_, _> = commits
            .iter()
            .enumerate()
            .map(|(row, commit)| (commit.id.as_ref(), row))
            .collect();
        let mut dotted = vec![true; commits.len()];
        let mut pending: Vec<_> = self.remote_tips.iter().map(AsRef::as_ref).collect();
        while let Some(id) = pending.pop() {
            if let Some(&row) = rows.get(id)
                && std::mem::replace(&mut dotted[row], false)
            {
                pending.extend(commits[row].parent_ids.iter().map(AsRef::as_ref));
            }
        }
        visible_indices.iter().map(|row| dotted[row]).collect()
    }
}

#[derive(Clone, Debug, Eq, PartialEq)]
pub(super) struct HistoryBaseCacheRequest {
    pub(super) repo_id: RepoId,
    pub(super) history_scope: LogScope,
    pub(super) log_source: usize,
    pub(super) history_author_filter: Option<String>,
    pub(super) history_focus: gitcomet_core::domain::HistoryFocusSet,
    pub(super) head_branch_rev: u64,
    pub(super) detached_head_commit: Option<CommitId>,
    pub(super) head_branch_target: Option<CommitId>,
    pub(super) branches: HistoryBranchesKey,
    pub(super) stashes_rev: u64,
    pub(super) graph_style: Arc<HistoryGraphStyle>,
}

/// The branches the graph names: both loaded lists, and what decides which of
/// their hidden branches it still shows.
#[derive(Clone, Debug, Default, Eq, Hash, PartialEq)]
pub(super) struct HistoryBranchesKey {
    pub(super) local_rev: u64,
    pub(super) remote_rev: u64,
    pub(super) hidden: HiddenFromHistory,
    pub(super) head_branch: Option<String>,
    pub(super) focus: gitcomet_core::domain::HistoryFocusSet,
}

impl HistoryBranchesKey {
    pub(super) fn of(repo: &RepoState) -> Self {
        Self {
            local_rev: repo.branches_rev,
            remote_rev: repo.remote_branches_rev,
            hidden: repo.hidden_from_history().clone(),
            head_branch: repo.head_branch.ready().cloned(),
            focus: repo.history_state.history_focus.clone(),
        }
    }

    /// `*self == Self::of(repo)`, without the copies.
    pub(super) fn is_of(&self, repo: &RepoState) -> bool {
        let Self {
            local_rev,
            remote_rev,
            hidden,
            head_branch,
            focus,
        } = self;
        *local_rev == repo.branches_rev
            && *remote_rev == repo.remote_branches_rev
            && hidden == repo.hidden_from_history()
            && head_branch.as_ref() == repo.head_branch.ready()
            && *focus == repo.history_state.history_focus
    }
}

#[derive(Clone, Debug, Eq, PartialEq)]
pub(super) struct HistoryDecorationCacheRequest {
    pub(super) branch_colors: Arc<lane_colors::BranchLaneColors>,
    pub(super) base_request: HistoryBaseCacheRequest,
    pub(super) head_branch_rev: u64,
    pub(super) detached_head_commit: Option<CommitId>,
    pub(super) branches: HistoryBranchesKey,
    pub(super) tags_rev: u64,
}

#[derive(Clone, Debug, Eq, PartialEq)]
pub(super) struct HistoryCacheBuildRequest {
    pub(super) base_request: HistoryBaseCacheRequest,
    pub(super) decoration_request: HistoryDecorationCacheRequest,
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub(in crate::view) struct HistoryDisplayKey {
    pub(in crate::view) date_time_format: DateTimeFormat,
    pub(in crate::view) timezone: Timezone,
    pub(in crate::view) show_timezone: bool,
    /// History-table-only "3 days ago" display; independent of the general
    /// date format setting.
    relative_dates: bool,
    /// Minutes since the Unix epoch when `relative_dates` is set, zero
    /// otherwise. Bumping once a minute invalidates cached relative strings
    /// so "2 mins ago" doesn't freeze; absolute formats keep a stable key.
    relative_now_bucket: u64,
}

impl HistoryDisplayKey {
    pub(in crate::view) fn new(
        date_time_format: DateTimeFormat,
        timezone: Timezone,
        show_timezone: bool,
        relative_dates: bool,
    ) -> Self {
        let relative_now_bucket = if relative_dates {
            SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .map(|d| d.as_secs() / 60)
                .unwrap_or(0)
        } else {
            0
        };
        Self {
            date_time_format,
            timezone,
            show_timezone,
            relative_dates,
            relative_now_bucket,
        }
    }
}

#[derive(Clone, Debug)]
pub(in crate::view) enum HistoryVisibleIndices {
    All { len: usize },
    Filtered(Arc<[usize]>),
}

pub(in crate::view) enum HistoryVisibleIndicesIter<'a> {
    All(Range<usize>),
    Filtered(std::iter::Copied<std::slice::Iter<'a, usize>>),
}

impl Iterator for HistoryVisibleIndicesIter<'_> {
    type Item = usize;

    fn next(&mut self) -> Option<Self::Item> {
        match self {
            Self::All(range) => range.next(),
            Self::Filtered(iter) => iter.next(),
        }
    }

    fn size_hint(&self) -> (usize, Option<usize>) {
        match self {
            Self::All(range) => range.size_hint(),
            Self::Filtered(iter) => iter.size_hint(),
        }
    }
}

impl ExactSizeIterator for HistoryVisibleIndicesIter<'_> {
    fn len(&self) -> usize {
        match self {
            Self::All(range) => range.len(),
            Self::Filtered(iter) => iter.len(),
        }
    }
}

impl HistoryVisibleIndices {
    pub(in crate::view) const fn all(len: usize) -> Self {
        Self::All { len }
    }

    pub(in crate::view) fn len(&self) -> usize {
        match self {
            Self::All { len } => *len,
            Self::Filtered(indices) => indices.len(),
        }
    }

    pub(in crate::view) fn get(&self, visible_ix: usize) -> Option<usize> {
        match self {
            Self::All { len } => (visible_ix < *len).then_some(visible_ix),
            Self::Filtered(indices) => indices.get(visible_ix).copied(),
        }
    }

    /// The row showing the page's commit `commit_ix`, if it is shown.
    pub(in crate::view) fn visible_ix(&self, commit_ix: usize) -> Option<usize> {
        match self {
            Self::All { len } => (commit_ix < *len).then_some(commit_ix),
            Self::Filtered(indices) => indices.binary_search(&commit_ix).ok(),
        }
    }

    pub(in crate::view) fn iter(&self) -> HistoryVisibleIndicesIter<'_> {
        match self {
            Self::All { len } => HistoryVisibleIndicesIter::All(0..*len),
            Self::Filtered(indices) => HistoryVisibleIndicesIter::Filtered(indices.iter().copied()),
        }
    }
}

/// Where a worktree's "Uncommitted changes" row sits: immediately above the
/// commit at `visible_ix`, which is that worktree's HEAD.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub(in crate::view) struct HistoryWorktreeRowAnchor {
    pub(in crate::view) visible_ix: usize,
    /// Index into the repo's `worktree_dirty` list.
    pub(in crate::view) worktree_ix: usize,
}

/// What the list shows at a given `list_ix`.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub(in crate::view) enum HistoryListRow {
    WorkingTreeSummary,
    WorktreeUncommitted {
        visible_ix: usize,
        worktree_ix: usize,
    },
    Commit {
        visible_ix: usize,
    },
}

/// Maps between the virtualized list's indices and the commit indices behind
/// them, once synthetic rows are interleaved.
///
/// The list used to be "commits, optionally shifted by one", so every call site
/// could do `list_ix = visible_ix + offset`. Worktree rows sit *inside* the run
/// of commits, so the shift is no longer constant. Anchors are kept sorted by
/// `visible_ix` and both directions binary-search them, which keeps this O(log n)
/// per lookup and costs no per-row allocation.
#[derive(Clone, Debug, Default)]
pub(in crate::view) struct HistoryListPlan {
    show_working_tree_summary_row: bool,
    /// Sorted by `visible_ix`, ascending.
    anchors: Arc<[HistoryWorktreeRowAnchor]>,
}

impl HistoryListPlan {
    pub(in crate::view) fn new(
        show_working_tree_summary_row: bool,
        mut anchors: Vec<HistoryWorktreeRowAnchor>,
    ) -> Self {
        anchors.sort_by_key(|anchor| anchor.visible_ix);
        Self {
            show_working_tree_summary_row,
            anchors: anchors.into(),
        }
    }

    pub(in crate::view) fn show_working_tree_summary_row(&self) -> bool {
        self.show_working_tree_summary_row
    }

    pub(in crate::view) fn commit_row_from(
        &self,
        list_ix: usize,
        direction: i8,
        len: usize,
    ) -> Option<usize> {
        let mut ix = list_ix;
        while ix < len {
            if matches!(self.row_at(ix), Some(HistoryListRow::Commit { .. })) {
                return Some(ix);
            }
            ix = if direction.is_negative() {
                ix.checked_sub(1)?
            } else {
                ix + 1
            };
        }
        None
    }

    /// Identity of the interleaving, for caches that store a `list_ix`.
    /// Two plans that place the same rows at the same indices hash equal.
    pub(in crate::view) fn fingerprint(&self) -> u64 {
        use std::hash::{Hash, Hasher};
        let mut hasher = FxHasher::default();
        self.show_working_tree_summary_row.hash(&mut hasher);
        self.anchors.len().hash(&mut hasher);
        for anchor in self.anchors.iter() {
            anchor.visible_ix.hash(&mut hasher);
            anchor.worktree_ix.hash(&mut hasher);
        }
        hasher.finish()
    }

    #[cfg(test)]
    pub(in crate::view) fn worktree_row_count(&self) -> usize {
        self.anchors.len()
    }

    fn base_offset(&self) -> usize {
        usize::from(self.show_working_tree_summary_row)
    }

    /// The row a key enters the list at when the selection has no row: the
    /// first one below "Uncommitted changes".
    pub(in crate::view) fn entry_row(&self) -> usize {
        self.base_offset()
    }

    /// Total rows for `visible_len` commits.
    pub(in crate::view) fn list_len(&self, visible_len: usize) -> usize {
        self.base_offset() + visible_len + self.anchors.len()
    }

    /// The `list_ix` the commit at `visible_ix` renders at.
    pub(in crate::view) fn list_ix_for_visible(&self, visible_ix: usize) -> usize {
        // Anchors at exactly `visible_ix` render immediately above this commit,
        // so they count towards its offset.
        let before = self
            .anchors
            .partition_point(|anchor| anchor.visible_ix <= visible_ix);
        self.base_offset() + visible_ix + before
    }

    /// The `list_ix` of the row for `worktree_ix`, if that worktree still has
    /// one. `None` once it goes clean or its HEAD leaves the visible log.
    pub(in crate::view) fn list_ix_for_worktree(&self, worktree_ix: usize) -> Option<usize> {
        self.anchors
            .iter()
            .enumerate()
            .find(|(_, anchor)| anchor.worktree_ix == worktree_ix)
            .map(|(k, anchor)| self.base_offset() + anchor.visible_ix + k)
    }

    pub(in crate::view) fn row_at(&self, list_ix: usize) -> Option<HistoryListRow> {
        let base = self.base_offset();
        if self.show_working_tree_summary_row && list_ix == 0 {
            return Some(HistoryListRow::WorkingTreeSummary);
        }
        let offset_ix = list_ix.checked_sub(base)?;

        // An anchor's own position is `visible_ix + <number of earlier anchors>`,
        // which is strictly increasing, so it can be binary-searched directly.
        let anchor_pos = |k: usize| self.anchors[k].visible_ix + k;
        let mut lo = 0usize;
        let mut hi = self.anchors.len();
        while lo < hi {
            let mid = (lo + hi) / 2;
            match anchor_pos(mid).cmp(&offset_ix) {
                std::cmp::Ordering::Equal => {
                    let anchor = self.anchors[mid];
                    return Some(HistoryListRow::WorktreeUncommitted {
                        visible_ix: anchor.visible_ix,
                        worktree_ix: anchor.worktree_ix,
                    });
                }
                std::cmp::Ordering::Less => lo = mid + 1,
                std::cmp::Ordering::Greater => hi = mid,
            }
        }
        // `lo` is now the number of anchors sitting above this row.
        Some(HistoryListRow::Commit {
            visible_ix: offset_ix.checked_sub(lo)?,
        })
    }
}

pub(in crate::view) struct HistoryStashAnalysis<'a> {
    pub(in crate::view) stash_tips: Vec<HistoryStashTip<'a>>,
    pub(in crate::view) stash_helper_ids: FxHashSet<&'a str>,
}

#[derive(Clone, Copy, Debug)]
pub(in crate::view) struct HistoryStashTip<'a> {
    pub(in crate::view) commit_ix: usize,
    pub(in crate::view) message: Option<&'a Arc<str>>,
}

#[derive(Clone, Debug, Default, Eq, PartialEq)]
pub(in crate::view) struct HistoryTextVm {
    text: SharedString,
    hash: u64,
}

impl HistoryTextVm {
    pub(in crate::view) fn new(text: SharedString) -> Self {
        Self {
            hash: history_text_hash(text.as_ref()),
            text,
        }
    }

    pub(in crate::view) fn shared(&self) -> &SharedString {
        &self.text
    }

    pub(in crate::view) const fn text_hash(&self) -> u64 {
        self.hash
    }

    pub(in crate::view) fn is_empty(&self) -> bool {
        self.text.is_empty()
    }
}

impl AsRef<str> for HistoryTextVm {
    fn as_ref(&self) -> &str {
        self.text.as_ref()
    }
}

#[inline]
pub(in crate::view) fn history_text_hash(text: &str) -> u64 {
    let mut hasher = FxHasher::default();
    text.hash(&mut hasher);
    hasher.finish()
}

/// Cached once with row presentation, including Unicode case expansion.
#[derive(Clone, Debug, Default, Eq, PartialEq)]
pub(in crate::view) struct HistoryAuthorVm {
    name: HistoryTextVm,
    pub(in crate::view) initials: SharedString,
}

impl HistoryAuthorVm {
    pub(in crate::view) fn new(name: SharedString) -> Self {
        let initials = components::author_initials(name.as_ref()).into();
        Self {
            name: HistoryTextVm::new(name),
            initials,
        }
    }
}

impl std::ops::Deref for HistoryAuthorVm {
    type Target = HistoryTextVm;
    fn deref(&self) -> &Self::Target {
        &self.name
    }
}

impl AsRef<str> for HistoryAuthorVm {
    fn as_ref(&self) -> &str {
        self.name.as_ref()
    }
}

#[derive(Clone, Debug)]
pub(in crate::view) struct HistoryWhenVm {
    time: SystemTime,
    formatted: RefCell<Option<(HistoryDisplayKey, HistoryTextVm)>>,
}

impl HistoryWhenVm {
    pub(in crate::view) fn deferred(time: SystemTime) -> Self {
        Self {
            time,
            formatted: RefCell::new(None),
        }
    }

    pub(in crate::view) fn resolve(&self, display_key: HistoryDisplayKey) -> HistoryTextVm {
        if let Some((cached_key, formatted)) = self.formatted.borrow().as_ref()
            && *cached_key == display_key
        {
            return formatted.clone();
        }

        let formatted = if display_key.relative_dates {
            let unix_secs = match self.time.duration_since(std::time::UNIX_EPOCH) {
                Ok(d) => d.as_secs() as i64,
                Err(e) => -(e.duration().as_secs() as i64),
            };
            crate::view::date_time::format_relative_time(unix_secs, SystemTime::now())
        } else {
            let mut formatted = String::with_capacity(32);
            format_datetime_into(
                &mut formatted,
                self.time,
                display_key.date_time_format,
                display_key.timezone,
                display_key.show_timezone,
            );
            formatted
        };
        let formatted = HistoryTextVm::new(formatted.into());
        *self.formatted.borrow_mut() = Some((display_key, formatted.clone()));
        formatted
    }
}

/// Characters of a commit id the history list shows.
pub(in crate::view) const HISTORY_SHORT_SHA_LEN: usize = 8;

/// A commit id cut to the length the history list shows.
pub(in crate::view) fn short_commit_sha(sha: &str) -> &str {
    sha.get(..HISTORY_SHORT_SHA_LEN).unwrap_or(sha)
}

#[derive(Clone, Debug)]
pub(in crate::view) struct HistoryShortShaVm {
    bytes: [u8; HISTORY_SHORT_SHA_LEN],
    len: u8,
    hash: u64,
    formatted: RefCell<Option<HistoryTextVm>>,
}

impl HistoryShortShaVm {
    pub(in crate::view) fn new(id: &str) -> Self {
        let id = id.as_bytes();
        let len = id.len().min(HISTORY_SHORT_SHA_LEN);
        let mut bytes = [0; HISTORY_SHORT_SHA_LEN];
        bytes[..len].copy_from_slice(&id[..len]);
        Self {
            bytes,
            len: u8::try_from(len).expect("short sha length fits into u8"),
            hash: history_text_hash(std::str::from_utf8(&id[..len]).expect("short sha is utf-8")),
            formatted: RefCell::new(None),
        }
    }

    pub(in crate::view) fn as_str(&self) -> &str {
        std::str::from_utf8(&self.bytes[..usize::from(self.len)])
            .expect("commit id prefixes must stay valid utf-8")
    }

    pub(in crate::view) fn resolve(&self) -> HistoryTextVm {
        if let Some(formatted) = self.formatted.borrow().as_ref() {
            return formatted.clone();
        }

        let formatted = HistoryTextVm {
            text: SharedString::new(self.as_str()),
            hash: self.hash,
        };
        *self.formatted.borrow_mut() = Some(formatted.clone());
        formatted
    }
}

#[derive(Clone, Debug)]
pub(super) struct HistoryBaseRowVm {
    pub(super) author: HistoryAuthorVm,
    /// Only the interior of a known, uninterrupted same-author lane run collapses.
    pub(super) author_run_interior: bool,
    pub(super) summary: HistoryTextVm,
    pub(super) when: HistoryWhenVm,
    pub(super) short_sha: HistoryShortShaVm,
    pub(super) is_head: bool,
    pub(super) is_stash: bool,
}

/// Same-lane links farther apart than this never join a run. An indexed window
/// carries this many rows of context on each side, so its block-aligned bounds
/// cannot decide a row differently from the full history.
pub(in crate::view) const HISTORY_AUTHOR_RUN_MAX_LINK_ROWS: usize =
    gitcomet_core::history_index::HISTORY_BLOCK_SIZE;

pub(in crate::view) struct HistoryAuthorRunRow<'a> {
    pub(in crate::view) commit: &'a Commit,
    pub(in crate::view) lane: Option<history_graph::AuthorLane>,
    pub(in crate::view) is_stash: bool,
}

/// Follow commit edges rather than adjacent list rows: other lanes can interleave.
/// Missing/filtered/unloaded neighbours conservatively keep their initials.
pub(in crate::view) fn history_author_run_interiors(
    rows: &[HistoryAuthorRunRow<'_>],
    row_of: impl Fn(&CommitId) -> Option<usize>,
) -> Vec<bool> {
    let mut neighbours = vec![0u8; rows.len()];
    for (ix, row) in rows.iter().enumerate() {
        let commit = row.commit;
        if row.is_stash
            || row.lane.is_none()
            || commit.author.trim().is_empty()
            || commit.parent_ids.len() != 1
        {
            continue;
        }
        let Some(parent_ix) = row_of(&commit.parent_ids[0]) else {
            continue;
        };
        if parent_ix <= ix || parent_ix - ix > HISTORY_AUTHOR_RUN_MAX_LINK_ROWS {
            continue;
        }
        let parent = &rows[parent_ix];
        if !parent.is_stash && row.lane == parent.lane && commit.author == parent.commit.author {
            neighbours[ix] |= 1;
            neighbours[parent_ix] |= 2;
        }
    }
    neighbours.into_iter().map(|links| links == 3).collect()
}

/// Resolve run boundaries once with the cached page, never during paint.
pub(in crate::view) fn mark_history_author_runs(base: &mut HistoryBaseCache, page: &LogPage) {
    let rows = base
        .visible_indices
        .iter()
        .enumerate()
        .map(|(ix, commit_ix)| HistoryAuthorRunRow {
            commit: &page.commits[commit_ix],
            lane: base.graph_rows[ix].author_lane(),
            is_stash: base.row_vms[ix].is_stash,
        })
        .collect::<Vec<_>>();
    let interiors =
        history_author_run_interiors(&rows, |id| base.visible_ix_by_commit.get(id).copied());
    for (row, interior) in base.row_vms.iter_mut().zip(interiors) {
        row.author_run_interior = interior;
    }
}

#[derive(Clone, Debug)]
pub(super) struct HistoryDecorationRowVm {
    /// Joined display text of all branch refs on the row. Rendering paints
    /// grouped chips from `branch_chips`; this stays as the canonical flat form
    /// that decoration-cache tests and benchmarks assert against.
    #[cfg_attr(not(test), allow(dead_code))]
    pub(super) branches_text: HistoryTextVm,
    pub(super) tag_names: Arc<[HistoryTextVm]>,
    /// Compact branch decorations painted in the history table. Unlike
    /// `ref_items`, these group same-named local and remote refs that share a
    /// target while retaining every exact identity for context-menu routing.
    pub(super) branch_chips: Arc<[HistoryBranchChipVm]>,
    pub(super) ref_items: Arc<[HistoryRefListItem]>,
    /// Branch this commit belongs to, as an index into
    /// [`HistoryDecorationCache::branch_names`]. Inherited down the lane from
    /// the branch head that started it, so unlabelled commits can still say
    /// which branch they are on.
    pub(super) lane_branch: Option<u16>,
}

#[derive(Clone, Debug, Eq, PartialEq)]
pub(in crate::view) struct HistoryBranchChipVm {
    pub(in crate::view) text: HistoryTextVm,
    pub(in crate::view) kind: HistoryBranchChipKind,
}

#[derive(Clone, Debug, Eq, PartialEq)]
pub(in crate::view) enum HistoryBranchChipKind {
    Branch {
        is_head: bool,
        targets: Arc<[BranchMenuTarget]>,
        sync: HistoryBranchSync,
    },
    DetachedHead,
}

/// What a local branch's pill says about its remote.
#[derive(Clone, Copy, Debug, Default, Eq, PartialEq)]
pub(in crate::view) enum HistoryBranchSync {
    /// Nothing to push or pull: the pill shows where the branch lives.
    #[default]
    Settled,
    /// Against its upstream; at least one count is non-zero.
    Tracking { ahead: usize, behind: usize },
    /// No upstream, and this many commits, never zero, are on no remote.
    Unpushed { commits: usize },
    /// Its upstream's remote branch is gone.
    UpstreamGone,
}

impl HistoryBranchSync {
    pub(in crate::view) fn of(branch: &Branch) -> Self {
        if branch.upstream.is_some() {
            return match branch.divergence {
                Some(divergence) if divergence.ahead > 0 || divergence.behind > 0 => {
                    Self::Tracking {
                        ahead: divergence.ahead,
                        behind: divergence.behind,
                    }
                }
                _ => Self::Settled,
            };
        }
        match branch.publication {
            BranchPublication::Unpushed { commits } if commits > 0 => Self::Unpushed { commits },
            BranchPublication::UpstreamGone(_) => Self::UpstreamGone,
            BranchPublication::Unpushed { .. } | BranchPublication::NotMeasured => Self::Settled,
        }
    }
}

type HistoryBranchChips = Arc<[HistoryBranchChipVm]>;
type HistoryBranchChipsByTarget<'a> = FxHashMap<&'a str, HistoryBranchChips>;

#[derive(Clone, Debug, Eq, PartialEq)]
pub(in crate::view) struct HistoryRefListItem {
    pub(in crate::view) text: HistoryTextVm,
    pub(in crate::view) kind: HistoryRefListItemKind,
    /// A local branch's push and pull state in words.
    pub(in crate::view) status: Option<SharedString>,
}

#[derive(Clone, Debug, Eq, PartialEq)]
pub(in crate::view) enum HistoryRefListItemKind {
    Tag {
        name: String,
    },
    LocalBranch {
        name: String,
    },
    RemoteBranch {
        name: String,
        remote: String,
        branch: String,
    },
    AttachedHead {
        branch: String,
    },
    DetachedHead,
}

type HistoryRefItems = Arc<[HistoryRefListItem]>;
type HistoryRefItemsByTarget<'a> = FxHashMap<&'a str, HistoryRefItems>;

#[inline]
pub(in crate::view) fn history_commit_is_probable_stash_tip(commit: &Commit) -> bool {
    gitcomet_core::history_find::is_probable_stash_summary(commit.parent_ids.len(), &commit.summary)
}

pub(in crate::view) fn analyze_history_stashes<'a>(
    commits: &'a [Commit],
    stashes: &'a [StashEntry],
) -> HistoryStashAnalysis<'a> {
    if stashes.is_empty() {
        let mut stash_tips: Vec<HistoryStashTip<'_>> = Vec::new();
        let mut stash_helper_ids: FxHashSet<&str> = FxHashSet::default();
        for (commit_ix, commit) in commits.iter().enumerate() {
            if !history_commit_is_probable_stash_tip(commit) {
                continue;
            }
            if stash_tips.is_empty() {
                stash_tips.reserve(4);
                stash_helper_ids.reserve(4);
            }
            stash_tips.push(HistoryStashTip {
                commit_ix,
                message: None,
            });
            for parent_id in commit.parent_ids.iter().skip(1).map(|p| p.as_ref()) {
                stash_helper_ids.insert(parent_id);
            }
        }

        return HistoryStashAnalysis {
            stash_tips,
            stash_helper_ids,
        };
    }

    let mut listed_stash_messages_by_id: FxHashMap<&str, Option<&Arc<str>>> =
        FxHashMap::with_capacity_and_hasher(stashes.len(), Default::default());
    for stash in stashes.iter() {
        listed_stash_messages_by_id.insert(
            stash.id.as_ref(),
            (!stash.message.trim().is_empty()).then_some(&stash.message),
        );
    }

    let mut stash_tips: Vec<HistoryStashTip<'_>> = Vec::with_capacity(stashes.len());
    let mut stash_helper_ids: FxHashSet<&str> =
        FxHashSet::with_capacity_and_hasher(stashes.len().max(4), Default::default());
    for (commit_ix, commit) in commits.iter().enumerate() {
        let commit_id = commit.id.as_ref();
        let is_probable_stash = history_commit_is_probable_stash_tip(commit);
        let listed_stash_message = listed_stash_messages_by_id.get(commit_id).copied();
        let listed_stash_tip = listed_stash_message.is_some();
        if listed_stash_tip || is_probable_stash {
            stash_tips.push(HistoryStashTip {
                commit_ix,
                message: listed_stash_message.flatten(),
            });
        }

        if listed_stash_tip {
            for parent_id in commit.parent_ids.iter().skip(1).map(|p| p.as_ref()) {
                stash_helper_ids.insert(parent_id);
            }
        }
    }

    HistoryStashAnalysis {
        stash_tips,
        stash_helper_ids,
    }
}

pub(in crate::view) fn build_history_visible_indices(
    commits: &[Commit],
    stash_helper_ids: &FxHashSet<&str>,
) -> HistoryVisibleIndices {
    if stash_helper_ids.is_empty() {
        return HistoryVisibleIndices::all(commits.len());
    }

    let mut visible_indices =
        Vec::with_capacity(commits.len().saturating_sub(stash_helper_ids.len()));
    for (ix, commit) in commits.iter().enumerate() {
        if stash_helper_ids.contains(commit.id.as_ref()) {
            continue;
        }
        visible_indices.push(ix);
    }
    HistoryVisibleIndices::Filtered(visible_indices.into())
}

#[inline]
pub(in crate::view) fn next_history_stash_tip_for_commit_ix<'a>(
    stash_tips: &[HistoryStashTip<'a>],
    next_stash_tip_ix: &mut usize,
    commit_ix: usize,
) -> Option<HistoryStashTip<'a>> {
    let stash_tip = stash_tips.get(*next_stash_tip_ix).copied()?;
    if stash_tip.commit_ix != commit_ix {
        return None;
    }
    *next_stash_tip_ix += 1;
    Some(stash_tip)
}

type HistoryBranchNameBucket<'a> = SmallVec<[HistoryBranchNameRef<'a>; 2]>;
type HistoryTagNameBucket<'a> = SmallVec<[&'a str; 1]>;

#[derive(Clone, Copy, Debug)]
enum HistoryBranchNameRef<'a> {
    Plain(&'a str),
    Remote { remote: &'a str, name: &'a str },
}

#[derive(Clone, Copy)]
struct HistoryBranchDisplaySegments<'a> {
    parts: [&'a str; 3],
    len: usize,
}

impl<'a> HistoryBranchNameRef<'a> {
    fn display_segments(self) -> HistoryBranchDisplaySegments<'a> {
        match self {
            Self::Plain(name) => HistoryBranchDisplaySegments {
                parts: [name, "", ""],
                len: 1,
            },
            Self::Remote { remote, name } => HistoryBranchDisplaySegments {
                parts: [remote, "/", name],
                len: 3,
            },
        }
    }

    fn display_len(self) -> usize {
        match self {
            Self::Plain(name) => name.len(),
            Self::Remote { remote, name } => remote.len() + 1 + name.len(),
        }
    }

    fn write_display_to(self, output: &mut String) {
        match self {
            Self::Plain(name) => output.push_str(name),
            Self::Remote { remote, name } => {
                output.push_str(remote);
                output.push('/');
                output.push_str(name);
            }
        }
    }

    fn to_shared_string(self) -> SharedString {
        match self {
            Self::Plain(name) => SharedString::new(name),
            Self::Remote { remote, name } => {
                let mut text = String::with_capacity(remote.len() + 1 + name.len());
                text.push_str(remote);
                text.push('/');
                text.push_str(name);
                SharedString::from(text)
            }
        }
    }
}

fn cmp_history_branch_display(
    left: HistoryBranchNameRef<'_>,
    right: HistoryBranchNameRef<'_>,
) -> Ordering {
    let left = left.display_segments();
    let right = right.display_segments();
    let mut left_part_ix = 0usize;
    let mut left_byte_ix = 0usize;
    let mut right_part_ix = 0usize;
    let mut right_byte_ix = 0usize;

    loop {
        while left_part_ix < left.len && left_byte_ix == left.parts[left_part_ix].len() {
            left_part_ix += 1;
            left_byte_ix = 0;
        }
        while right_part_ix < right.len && right_byte_ix == right.parts[right_part_ix].len() {
            right_part_ix += 1;
            right_byte_ix = 0;
        }

        match (left_part_ix == left.len, right_part_ix == right.len) {
            (true, true) => return Ordering::Equal,
            (true, false) => return Ordering::Less,
            (false, true) => return Ordering::Greater,
            (false, false) => {}
        }

        let left_bytes = left.parts[left_part_ix].as_bytes();
        let right_bytes = right.parts[right_part_ix].as_bytes();
        let ord = left_bytes[left_byte_ix].cmp(&right_bytes[right_byte_ix]);
        if ord != Ordering::Equal {
            return ord;
        }

        left_byte_ix += 1;
        right_byte_ix += 1;
    }
}

fn sort_and_dedup_history_branch_names(names: &mut HistoryBranchNameBucket<'_>) {
    if names.len() < 2 {
        return;
    }
    names.sort_unstable_by(|left, right| cmp_history_branch_display(*left, *right));
    names.dedup_by(|left, right| cmp_history_branch_display(*left, *right) == Ordering::Equal);
}

fn cmp_history_branch_ref_item(
    left: HistoryBranchNameRef<'_>,
    right: HistoryBranchNameRef<'_>,
) -> Ordering {
    cmp_history_branch_display(left, right).then_with(|| match (left, right) {
        (HistoryBranchNameRef::Plain(left), HistoryBranchNameRef::Plain(right)) => left.cmp(right),
        (HistoryBranchNameRef::Plain(_), HistoryBranchNameRef::Remote { .. }) => Ordering::Less,
        (HistoryBranchNameRef::Remote { .. }, HistoryBranchNameRef::Plain(_)) => Ordering::Greater,
        (
            HistoryBranchNameRef::Remote {
                remote: left_remote,
                name: left_name,
            },
            HistoryBranchNameRef::Remote {
                remote: right_remote,
                name: right_name,
            },
        ) => left_remote
            .cmp(right_remote)
            .then(left_name.cmp(right_name)),
    })
}

fn sort_and_dedup_history_branch_ref_names(names: &mut HistoryBranchNameBucket<'_>) {
    if names.len() < 2 {
        return;
    }
    names.sort_unstable_by(|left, right| cmp_history_branch_ref_item(*left, *right));
    names.dedup_by(|left, right| cmp_history_branch_ref_item(*left, *right) == Ordering::Equal);
}

fn build_history_branch_names_by_target<'a>(
    branches: &'a [Branch],
    remote_branches: &'a [RemoteBranch],
    head_branch: Option<&str>,
    head_target: Option<&str>,
) -> FxHashMap<&'a str, HistoryBranchNameBucket<'a>> {
    build_history_branch_names_by_target_with_dedup(
        branches,
        remote_branches,
        head_branch,
        head_target,
        sort_and_dedup_history_branch_names,
    )
}

fn build_history_branch_ref_names_by_target<'a>(
    branches: &'a [Branch],
    remote_branches: &'a [RemoteBranch],
    head_branch: Option<&str>,
    head_target: Option<&str>,
) -> FxHashMap<&'a str, HistoryBranchNameBucket<'a>> {
    build_history_branch_names_by_target_with_dedup(
        branches,
        remote_branches,
        head_branch,
        head_target,
        sort_and_dedup_history_branch_ref_names,
    )
}

fn build_history_branch_names_by_target_with_dedup<'a>(
    branches: &'a [Branch],
    remote_branches: &'a [RemoteBranch],
    head_branch: Option<&str>,
    head_target: Option<&str>,
    dedup: fn(&mut HistoryBranchNameBucket<'a>),
) -> FxHashMap<&'a str, HistoryBranchNameBucket<'a>> {
    let mut branch_names_by_target: FxHashMap<&str, HistoryBranchNameBucket<'_>> =
        FxHashMap::with_capacity_and_hasher(
            branches.len() + remote_branches.len(),
            Default::default(),
        );

    for branch in branches.iter() {
        let should_skip = head_branch.is_some_and(|head| head != "HEAD" && branch.name == head)
            && head_target == Some(branch.target.as_ref());
        if should_skip {
            continue;
        }
        branch_names_by_target
            .entry(branch.target.as_ref())
            .or_default()
            .push(HistoryBranchNameRef::Plain(branch.name.as_str()));
    }

    for branch in remote_branches.iter() {
        branch_names_by_target
            .entry(branch.target.as_ref())
            .or_default()
            .push(HistoryBranchNameRef::Remote {
                remote: branch.remote.as_str(),
                name: branch.name.as_str(),
            });
    }

    for names in branch_names_by_target.values_mut() {
        dedup(names);
    }

    branch_names_by_target
}

fn shared_history_branch_text(names: &[HistoryBranchNameRef<'_>]) -> SharedString {
    match names {
        [] => return SharedString::default(),
        [name] => return name.to_shared_string(),
        _ => {}
    }

    let total_len = names
        .iter()
        .copied()
        .map(HistoryBranchNameRef::display_len)
        .sum::<usize>()
        + 2 * names.len().saturating_sub(1);
    let mut text = String::with_capacity(total_len);
    for (ix, name) in names.iter().copied().enumerate() {
        if ix > 0 {
            text.push_str(", ");
        }
        name.write_display_to(&mut text);
    }
    SharedString::from(text)
}

fn shared_history_branch_text_with_extra_plain(
    names: &[HistoryBranchNameRef<'_>],
    extra_plain: &str,
) -> SharedString {
    if names.is_empty() {
        return SharedString::new(extra_plain);
    }

    let extra = HistoryBranchNameRef::Plain(extra_plain);
    let include_extra = names
        .iter()
        .copied()
        .all(|name| cmp_history_branch_display(name, extra) != Ordering::Equal);
    let total_len = names
        .iter()
        .copied()
        .map(HistoryBranchNameRef::display_len)
        .sum::<usize>()
        + usize::from(include_extra) * extra.display_len()
        + 2 * (names.len() + usize::from(include_extra)).saturating_sub(1);
    let mut text = String::with_capacity(total_len);
    let mut wrote_any = false;
    let mut extra_pending = include_extra;

    for name in names.iter().copied() {
        if extra_pending && cmp_history_branch_display(extra, name) == Ordering::Less {
            if wrote_any {
                text.push_str(", ");
            }
            extra.write_display_to(&mut text);
            wrote_any = true;
            extra_pending = false;
        }
        if wrote_any {
            text.push_str(", ");
        }
        name.write_display_to(&mut text);
        wrote_any = true;
    }

    if extra_pending {
        if wrote_any {
            text.push_str(", ");
        }
        extra.write_display_to(&mut text);
    }

    SharedString::from(text)
}

pub(in crate::view) fn build_history_branch_text_by_target<'a>(
    branches: &'a [Branch],
    remote_branches: &'a [RemoteBranch],
    head_branch: Option<&str>,
    head_target: Option<&str>,
) -> (FxHashMap<&'a str, HistoryTextVm>, Option<HistoryTextVm>) {
    let branch_names_by_target =
        build_history_branch_names_by_target(branches, remote_branches, head_branch, head_target);

    let head_branches_text = history_head_branch_label(head_branch).map(|head_label| {
        let names = head_target
            .and_then(|target| branch_names_by_target.get(target))
            .cloned()
            .unwrap_or_default();
        shared_history_branch_text_with_extra_plain(&names, head_label.as_str())
    });

    let mut branch_text_by_target: FxHashMap<&str, HistoryTextVm> =
        FxHashMap::with_capacity_and_hasher(branch_names_by_target.len(), Default::default());
    for (target, names) in branch_names_by_target {
        if names.is_empty() {
            continue;
        }
        branch_text_by_target.insert(
            target,
            HistoryTextVm::new(shared_history_branch_text(&names)),
        );
    }

    (
        branch_text_by_target,
        head_branches_text.map(HistoryTextVm::new),
    )
}

#[derive(Clone, Default)]
struct HistoryBranchChipGroup {
    has_local: bool,
    local_sync: HistoryBranchSync,
    remote_targets: SmallVec<[BranchMenuTarget; 2]>,
}

type HistoryBranchChipGroups = FxHashMap<String, HistoryBranchChipGroup>;

fn history_branch_chips_from_groups(
    mut groups: HistoryBranchChipGroups,
    head_branch: Option<&str>,
    detached_head: bool,
) -> Arc<[HistoryBranchChipVm]> {
    if let Some(head_branch) = head_branch {
        groups.entry(head_branch.to_string()).or_default().has_local = true;
    }

    let mut groups = groups.into_iter().collect::<Vec<_>>();
    groups.sort_unstable_by(|(left_name, _), (right_name, _)| {
        let left_is_head = head_branch == Some(left_name.as_str());
        let right_is_head = head_branch == Some(right_name.as_str());
        right_is_head
            .cmp(&left_is_head)
            .then_with(|| left_name.cmp(right_name))
    });

    let mut chips = Vec::with_capacity(groups.len() + usize::from(detached_head));
    if detached_head {
        chips.push(HistoryBranchChipVm {
            text: HistoryTextVm::new("HEAD".into()),
            kind: HistoryBranchChipKind::DetachedHead,
        });
    }

    for (name, mut group) in groups {
        group.remote_targets.sort_unstable();
        group.remote_targets.dedup();

        let mut targets = Vec::with_capacity(
            usize::from(group.has_local).saturating_add(group.remote_targets.len()),
        );
        if group.has_local {
            targets.push(BranchMenuTarget::local(name.clone()));
        }
        // A remote branch of the same name on this commit already shows the
        // local one in sync with it.
        let sync = if group.remote_targets.is_empty() {
            group.local_sync
        } else {
            HistoryBranchSync::Settled
        };
        targets.extend(group.remote_targets);
        chips.push(HistoryBranchChipVm {
            text: HistoryTextVm::new(SharedString::from(name.clone())),
            kind: HistoryBranchChipKind::Branch {
                is_head: head_branch == Some(name.as_str()),
                targets: targets.into(),
                sync,
            },
        });
    }

    chips.into()
}

pub(in crate::view) fn build_history_branch_chips_by_target<'a>(
    branches: &'a [Branch],
    remote_branches: &'a [RemoteBranch],
    head_branch: Option<&str>,
    head_target: Option<&str>,
) -> (HistoryBranchChipsByTarget<'a>, Option<HistoryBranchChips>) {
    let mut groups_by_target: FxHashMap<&str, HistoryBranchChipGroups> =
        FxHashMap::with_capacity_and_hasher(
            branches.len() + remote_branches.len(),
            Default::default(),
        );

    for branch in branches {
        let group = groups_by_target
            .entry(branch.target.as_ref())
            .or_default()
            .entry(branch.name.clone())
            .or_default();
        group.has_local = true;
        group.local_sync = HistoryBranchSync::of(branch);
    }

    for branch in remote_branches {
        groups_by_target
            .entry(branch.target.as_ref())
            .or_default()
            .entry(branch.name.clone())
            .or_default()
            .remote_targets
            .push(BranchMenuTarget::remote(&branch.remote, &branch.name));
    }

    let head_branch_chips = head_branch.map(|head| {
        let groups = head_target
            .and_then(|target| groups_by_target.get(target))
            .cloned()
            .unwrap_or_default();
        if head == "HEAD" {
            history_branch_chips_from_groups(groups, None, true)
        } else {
            history_branch_chips_from_groups(groups, Some(head), false)
        }
    });

    let mut chips_by_target =
        FxHashMap::with_capacity_and_hasher(groups_by_target.len(), Default::default());
    for (target, groups) in groups_by_target {
        chips_by_target.insert(
            target,
            history_branch_chips_from_groups(groups, None, false),
        );
    }

    (chips_by_target, head_branch_chips)
}

type LocalBranchesByName<'a> = FxHashMap<&'a str, &'a Branch>;

fn commits_phrase(count: usize) -> String {
    if count == 1 {
        "1 commit".to_owned()
    } else {
        format!("{count} commits")
    }
}

/// The pill's sync state in words, for the refs hover and the sidebar's
/// branch tooltip.
pub(in crate::view) fn history_branch_sync_status(branch: &Branch) -> Option<SharedString> {
    let upstream = || {
        branch
            .upstream
            .as_ref()
            .map(|upstream| format!("{}/{}", upstream.remote, upstream.branch))
            .unwrap_or_default()
    };
    let status = match HistoryBranchSync::of(branch) {
        HistoryBranchSync::Settled => return None,
        HistoryBranchSync::Tracking { ahead, behind: 0 } => {
            format!("{} not pushed to {}", commits_phrase(ahead), upstream())
        }
        HistoryBranchSync::Tracking { ahead: 0, behind } => {
            format!("{} to pull from {}", commits_phrase(behind), upstream())
        }
        HistoryBranchSync::Tracking { ahead, behind } => format!(
            "{} not pushed and {behind} to pull from {}",
            commits_phrase(ahead),
            upstream()
        ),
        HistoryBranchSync::Unpushed { commits: 1 } => {
            "Never pushed. 1 commit exists only on this computer.".to_owned()
        }
        HistoryBranchSync::Unpushed { commits } => {
            format!("Never pushed. {commits} commits exist only on this computer.")
        }
        HistoryBranchSync::UpstreamGone => "Its remote branch was deleted.".to_owned(),
    };
    Some(status.into())
}

fn local_branch_status(local: &LocalBranchesByName<'_>, name: &str) -> Option<SharedString> {
    local
        .get(name)
        .and_then(|branch| history_branch_sync_status(branch))
}

fn history_branch_ref_item(
    local: &LocalBranchesByName<'_>,
    name: HistoryBranchNameRef<'_>,
) -> HistoryRefListItem {
    let text = name.to_shared_string();
    let status = match name {
        HistoryBranchNameRef::Plain(name) => local_branch_status(local, name),
        HistoryBranchNameRef::Remote { .. } => None,
    };
    let kind = match name {
        HistoryBranchNameRef::Plain(name) => HistoryRefListItemKind::LocalBranch {
            name: name.to_string(),
        },
        HistoryBranchNameRef::Remote { remote, name } => HistoryRefListItemKind::RemoteBranch {
            name: format!("{remote}/{name}"),
            remote: remote.to_string(),
            branch: name.to_string(),
        },
    };

    HistoryRefListItem {
        text: HistoryTextVm::new(text),
        kind,
        status,
    }
}

fn history_head_ref_item(local: &LocalBranchesByName<'_>, head_branch: &str) -> HistoryRefListItem {
    let text = head_branch.to_string();
    let kind = if head_branch == "HEAD" {
        HistoryRefListItemKind::DetachedHead
    } else {
        HistoryRefListItemKind::AttachedHead {
            branch: head_branch.to_string(),
        }
    };

    HistoryRefListItem {
        status: local_branch_status(local, head_branch),
        text: HistoryTextVm::new(SharedString::from(text)),
        kind,
    }
}

fn history_branch_ref_items(
    local: &LocalBranchesByName<'_>,
    names: &[HistoryBranchNameRef<'_>],
) -> Arc<[HistoryRefListItem]> {
    names
        .iter()
        .map(|name| history_branch_ref_item(local, *name))
        .collect::<Vec<_>>()
        .into()
}

fn history_branch_ref_items_with_extra_head(
    local: &LocalBranchesByName<'_>,
    names: &[HistoryBranchNameRef<'_>],
    head_branch: &str,
) -> Arc<[HistoryRefListItem]> {
    if names.is_empty() {
        return vec![history_head_ref_item(local, head_branch)].into();
    }

    let head_label = history_head_branch_label(Some(head_branch)).unwrap_or_default();
    let extra = HistoryBranchNameRef::Plain(head_label.as_str());
    let include_extra = names
        .iter()
        .copied()
        .all(|name| cmp_history_branch_display(name, extra) != Ordering::Equal);
    let mut out = Vec::with_capacity(names.len() + usize::from(include_extra));
    let mut extra_pending = include_extra;

    for name in names.iter().copied() {
        if extra_pending && cmp_history_branch_display(extra, name) == Ordering::Less {
            out.push(history_head_ref_item(local, head_branch));
            extra_pending = false;
        }
        out.push(history_branch_ref_item(local, name));
    }

    if extra_pending {
        out.push(history_head_ref_item(local, head_branch));
    }

    out.into()
}

pub(in crate::view) fn build_history_branch_ref_items_by_target<'a>(
    branches: &'a [Branch],
    remote_branches: &'a [RemoteBranch],
    head_branch: Option<&str>,
    head_target: Option<&str>,
) -> (HistoryRefItemsByTarget<'a>, Option<HistoryRefItems>) {
    let branch_names_by_target = build_history_branch_ref_names_by_target(
        branches,
        remote_branches,
        head_branch,
        head_target,
    );
    let local: LocalBranchesByName<'_> = branches
        .iter()
        .map(|branch| (branch.name.as_str(), branch))
        .collect();

    let head_branch_ref_items = history_head_branch_label(head_branch).map(|_| {
        let names = head_target
            .and_then(|target| branch_names_by_target.get(target))
            .map(|names| names.as_slice())
            .unwrap_or(&[]);
        history_branch_ref_items_with_extra_head(&local, names, head_branch.unwrap_or_default())
    });

    let mut ref_items_by_target: HistoryRefItemsByTarget<'_> =
        FxHashMap::with_capacity_and_hasher(branch_names_by_target.len(), Default::default());
    for (target, names) in branch_names_by_target {
        if names.is_empty() {
            continue;
        }
        ref_items_by_target.insert(target, history_branch_ref_items(&local, &names));
    }

    (ref_items_by_target, head_branch_ref_items)
}

pub(in crate::view) fn build_history_tag_names_by_target(
    tags: &[Tag],
) -> FxHashMap<&str, Arc<[HistoryTextVm]>> {
    let mut tag_names_by_target: FxHashMap<&str, HistoryTagNameBucket<'_>> =
        FxHashMap::with_capacity_and_hasher(tags.len(), Default::default());
    for tag in tags.iter() {
        tag_names_by_target
            .entry(tag.target.as_ref())
            .or_default()
            .push(tag.name.as_str());
    }

    let mut tag_text_by_target: FxHashMap<&str, Arc<[HistoryTextVm]>> =
        FxHashMap::with_capacity_and_hasher(tag_names_by_target.len(), Default::default());
    for (target, mut names) in tag_names_by_target {
        if names.is_empty() {
            continue;
        }
        if names.len() == 1 {
            let tag_names: Vec<HistoryTextVm> =
                vec![HistoryTextVm::new(SharedString::new(names[0]))];
            tag_text_by_target.insert(target, tag_names.into());
            continue;
        }
        names.sort_unstable();
        names.dedup();
        let tag_names: Vec<HistoryTextVm> = names
            .into_iter()
            .map(SharedString::new)
            .map(HistoryTextVm::new)
            .collect();
        tag_text_by_target.insert(target, tag_names.into());
    }

    tag_text_by_target
}

pub(in crate::view) fn history_ref_items_from_displayed_refs(
    tag_names: &Arc<[HistoryTextVm]>,
    branch_items: Arc<[HistoryRefListItem]>,
) -> Arc<[HistoryRefListItem]> {
    if tag_names.is_empty() {
        return branch_items;
    }

    let mut items = Vec::with_capacity(tag_names.len() + branch_items.len());
    items.extend(tag_names.iter().map(|tag| HistoryRefListItem {
        text: tag.clone(),
        kind: HistoryRefListItemKind::Tag {
            name: tag.as_ref().to_string(),
        },
        status: None,
    }));
    items.extend(branch_items.iter().cloned());
    items.into()
}

fn history_head_branch_label(head_branch: Option<&str>) -> Option<String> {
    match head_branch {
        Some("HEAD") => Some("HEAD".to_string()),
        Some(head) => Some(format!("HEAD → {head}")),
        None => None,
    }
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub(super) struct BranchSidebarFingerprint {
    cache_rev: u64,
}

impl BranchSidebarFingerprint {
    #[inline]
    pub(super) fn from_repo(repo: &RepoState) -> Self {
        Self {
            cache_rev: repo.branch_sidebar_cache_rev(),
        }
    }
}

#[derive(Clone, Debug)]
pub(super) struct BranchSidebarCache {
    pub(super) repo_id: RepoId,
    pub(super) fingerprint: BranchSidebarFingerprint,
    pub(super) source_fingerprint: BranchSidebarSourceFingerprint,
    pub(super) source_parts: BranchSidebarSourceFingerprintParts,
    pub(super) rows: Rc<[BranchSidebarRow]>,
}

pub(super) fn branch_sidebar_cache_lookup(
    cache: &mut Option<BranchSidebarCache>,
    repo_id: RepoId,
    fingerprint: BranchSidebarFingerprint,
) -> Option<Rc<[BranchSidebarRow]>> {
    if let Some(cached) = cache.as_mut()
        && cached.repo_id == repo_id
        && cached.fingerprint == fingerprint
    {
        return Some(Rc::clone(&cached.rows));
    }

    None
}

pub(super) fn branch_sidebar_cache_lookup_by_source(
    cache: &mut Option<BranchSidebarCache>,
    repo_id: RepoId,
    fingerprint: BranchSidebarFingerprint,
    source_fingerprint: BranchSidebarSourceFingerprint,
    source_parts: &BranchSidebarSourceFingerprintParts,
) -> Option<Rc<[BranchSidebarRow]>> {
    if let Some(cached) = cache.as_mut()
        && cached.repo_id == repo_id
        && cached.source_fingerprint == source_fingerprint
    {
        cached.fingerprint = fingerprint;
        cached.source_fingerprint = source_fingerprint;
        cached.source_parts = source_parts.clone();
        return Some(Rc::clone(&cached.rows));
    }

    None
}

#[inline]
pub(super) fn branch_sidebar_cache_lookup_by_cached_source(
    cache: &mut Option<BranchSidebarCache>,
    repo: &RepoState,
    fingerprint: BranchSidebarFingerprint,
) -> Option<Rc<[BranchSidebarRow]>> {
    if let Some(cached) = cache.as_mut()
        && cached.repo_id == repo.id
        && branch_sidebar_source_matches_cached(repo, &cached.source_parts)
    {
        cached.fingerprint = fingerprint;
        return Some(Rc::clone(&cached.rows));
    }

    None
}

pub(super) fn branch_sidebar_cache_store(
    cache: &mut Option<BranchSidebarCache>,
    repo_id: RepoId,
    fingerprint: BranchSidebarFingerprint,
    source_fingerprint: BranchSidebarSourceFingerprint,
    source_parts: BranchSidebarSourceFingerprintParts,
    rows: Rc<[BranchSidebarRow]>,
) {
    *cache = Some(BranchSidebarCache {
        repo_id,
        fingerprint,
        source_fingerprint,
        source_parts,
        rows,
    });
}

/// Whether `commit_ix` is set in a commit bitset. Used by the branch-containment
/// bitsets that attribute a row to an integration branch.
#[inline]
pub(super) fn related_commit_contains(bits: &[u64], commit_ix: usize) -> bool {
    bits.get(commit_ix / 64)
        .is_some_and(|word| word & (1u64 << (commit_ix % 64)) != 0)
}

/// Marks the anchor's whole chain: the commit itself, every commit it descends
/// from, and every commit that descends from it.
///
/// Relies on the log-order invariant the graph also relies on: a commit's
/// parents sit at *higher* indices than it does. Ancestors are therefore a
/// single sweep downward through the list and descendants a single sweep upward
/// -- no queue, no revisiting -- and the first parent can be taken as the next
/// row without a lookup, which is the common case. The id map is built lazily,
/// so a linear history never pays for it.
///
/// The two directions are accumulated separately and combined at the end. Sharing
/// one bitset would let the descendant sweep mistake an *ancestor* of the anchor
/// for one of its descendants: a sibling branch forking off that ancestor has a
/// marked parent without descending from the anchor at all.
/// Bitset of `anchor_ix` and everything it descends from.
///
/// Split out because branch attribution needs containment ("is this commit in
/// `dev`?") without the descendant half.
fn ancestor_bits<'a>(
    commits: &'a [Commit],
    anchor_ix: usize,
    id_to_index: &mut Option<FxHashMap<&'a str, usize>>,
) -> Vec<u64> {
    let mut bits = vec![0u64; commits.len().div_ceil(64)];
    bits[anchor_ix / 64] |= 1u64 << (anchor_ix % 64);

    for (ix, commit) in commits.iter().enumerate().skip(anchor_ix) {
        if bits[ix / 64] & (1u64 << (ix % 64)) == 0 {
            continue;
        }
        for (parent_pos, parent) in commit.parent_ids.iter().enumerate() {
            let parent_id = parent.as_ref();
            let resolved = if parent_pos == 0
                && commits
                    .get(ix + 1)
                    .is_some_and(|next| next.id.as_ref() == parent_id)
            {
                Some(ix + 1)
            } else {
                index_of(id_to_index, commits, parent_id)
            };
            // Only ever downwards, so a parent resolving above cannot loop.
            if let Some(parent_ix) = resolved.filter(|&parent_ix| parent_ix > ix) {
                bits[parent_ix / 64] |= 1u64 << (parent_ix % 64);
            }
        }
    }
    bits
}

/// Commits contained in each branch whose tip is listed, in the order given: the
/// tip itself and everything it descends from. An empty bitset stands in for a
/// tip that is not in the page.
///
/// Takes every tip at once so the one id -> index map `ancestor_bits` builds
/// lazily is shared across them. That map holds an entry per commit in the page,
/// so building one per tip would hash every commit id again for each branch.
pub(super) fn build_history_branch_containment_bits<'t>(
    commits: &[Commit],
    tips: impl IntoIterator<Item = &'t CommitId>,
) -> Vec<Arc<[u64]>> {
    let mut id_to_index: Option<FxHashMap<&str, usize>> = None;
    tips.into_iter()
        .map(|tip| {
            let tip_id = tip.as_ref();
            let Some(tip_ix) = commits
                .iter()
                .position(|commit| commit.id.as_ref() == tip_id)
            else {
                return Arc::from(Vec::new());
            };
            Arc::from(ancestor_bits(commits, tip_ix, &mut id_to_index))
        })
        .collect()
}

/// Shared by the ancestor pass and the relation builder; a free fn because the
/// map borrows from `commits` and a closure cannot name that lifetime.
fn index_of<'a>(
    map: &mut Option<FxHashMap<&'a str, usize>>,
    commits: &'a [Commit],
    id: &str,
) -> Option<usize> {
    map.get_or_insert_with(|| {
        let mut built: FxHashMap<&'a str, usize> =
            FxHashMap::with_capacity_and_hasher(commits.len(), Default::default());
        for (ix, commit) in commits.iter().enumerate() {
            // First occurrence wins, matching the row the history shows.
            built.entry(commit.id.as_ref()).or_insert(ix);
        }
        built
    })
    .get(id)
    .copied()
}

/// Caches the interleaving of synthetic rows into the commit list. Rebuilt
/// whenever the base cache, the dirty-worktree scan, or the working-tree row's
/// visibility changes.
///
/// The key is the base cache's whole request, not just its `log_source`:
/// the anchors are `visible_ix_by_commit` lookups, and that map is rebuilt for
/// every field of the request. Filtering stash helper commits out renumbers the
/// page without touching the fingerprint, so a fingerprint-only key hands back
/// anchors pointing at the pre-filter indices -- worktree rows above the wrong
/// commit, and blank gaps wherever the stale index ran off the end of
/// `graph_rows`.
#[derive(Clone, Debug)]
pub(super) struct HistoryListPlanCache {
    pub(super) base_request: HistoryBaseCacheRequest,
    pub(super) worktrees_rev: u64,
    pub(super) worktree_dirty_rev: u64,
    pub(super) show_working_tree_summary_row: bool,
    pub(super) plan: HistoryListPlan,
}

#[derive(Clone, Copy, Debug)]
struct WorktreeSummary {
    repo_id: RepoId,
    status_rev: u64,
    counts: (usize, usize, usize),
}

#[derive(Default)]
pub(super) struct WorktreeSummaryCache(Cell<Option<WorktreeSummary>>);

impl WorktreeSummaryCache {
    pub(super) fn counts(&self, repo: &RepoState) -> Option<(usize, usize, usize)> {
        let worktree = repo.worktree_status_entries();
        let staged = repo.staged_status_entries();
        if worktree.is_none() && staged.is_none() {
            self.0.set(None);
            return None;
        }

        let status_rev = repo.status_cache_rev();
        if let Some(summary) = self.0.get()
            && summary.repo_id == repo.id
            && summary.status_rev == status_rev
        {
            return Some(summary.counts);
        }

        let count = gitcomet_core::domain::count_file_statuses;
        let (added, modified, deleted) = worktree.map_or((0, 0, 0), count);
        let (a, m, d) = staged.map_or((0, 0, 0), count);
        let counts = (added + a, modified + m, deleted + d);
        self.0.set(Some(WorktreeSummary {
            repo_id: repo.id,
            status_rev,
            counts,
        }));
        Some(counts)
    }
}

#[derive(Clone, Debug)]
pub(super) struct HistoryStashIdsCache {
    pub(super) repo_id: RepoId,
    pub(super) stashes_rev: u64,
    pub(super) ids: Arc<FxHashSet<CommitId>>,
}

/// Another worktree, marked on the commit it has checked out.
#[derive(Clone, Debug, Eq, PartialEq)]
pub(in crate::view) struct HistoryWorktreeChip {
    pub(in crate::view) path: std::path::PathBuf,
    pub(in crate::view) branch: Option<String>,
    pub(in crate::view) label: SharedString,
}

impl HistoryWorktreeChip {
    pub(in crate::view) fn new(
        path: &std::path::Path,
        branch: Option<&str>,
        detached: bool,
    ) -> Self {
        Self {
            path: path.to_owned(),
            branch: branch.map(str::to_owned),
            label: super::rows::sidebar::worktree_origin_label(branch, detached, path),
        }
    }
}

pub(in crate::view) type HistoryWorktreeChipsByHead =
    FxHashMap<CommitId, SmallVec<[HistoryWorktreeChip; 1]>>;

/// Every other worktree with a HEAD, grouped by that commit in list order.
pub(in crate::view) fn history_worktree_chips_by_head(
    worktrees: &[gitcomet_core::domain::Worktree],
    own_workdir: &std::path::Path,
) -> HistoryWorktreeChipsByHead {
    let mut chips = HistoryWorktreeChipsByHead::default();
    for worktree in worktrees {
        if worktree.path == own_workdir {
            continue;
        }
        let Some(head) = &worktree.head else {
            continue;
        };
        chips
            .entry(head.clone())
            .or_default()
            .push(HistoryWorktreeChip::new(
                &worktree.path,
                worktree.branch.as_deref(),
                worktree.detached,
            ));
    }
    chips
}

/// The chips a commit's row shows. Dirty worktrees are left out: their chips
/// sit on their changes rows.
pub(in crate::view) fn history_commit_worktree_chips(
    chips: &HistoryWorktreeChipsByHead,
    commit_id: &CommitId,
    dirty: &[gitcomet_core::domain::WorktreeDirtySummary],
) -> SmallVec<[HistoryWorktreeChip; 1]> {
    chips
        .get(commit_id)
        .into_iter()
        .flatten()
        .filter(|chip| !dirty.iter().any(|summary| summary.path == chip.path))
        .cloned()
        .collect()
}

#[derive(Clone, Debug)]
pub(in crate::view) struct HistoryNodeWorktree {
    pub(in crate::view) branch: Option<SharedString>,
    pub(in crate::view) path: SharedString,
}

impl std::fmt::Display for HistoryNodeWorktree {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        let name = self.branch.as_deref().unwrap_or("detached HEAD");
        write!(f, "Worktree {name} ({})", self.path)
    }
}

pub(in crate::view) type HistoryNodeWorktreesByHead =
    FxHashMap<CommitId, SmallVec<[HistoryNodeWorktree; 1]>>;

pub(super) fn history_node_worktrees_by_head(
    worktrees: &[gitcomet_core::domain::Worktree],
) -> HistoryNodeWorktreesByHead {
    let mut by_head = HistoryNodeWorktreesByHead::default();
    let Some((main, linked)) = worktrees.split_first() else {
        return by_head;
    };
    for worktree in linked {
        if let Some(head) = &worktree.head {
            let path = worktree
                .path
                .strip_prefix(&main.path)
                .unwrap_or(&worktree.path);
            by_head
                .entry(head.clone())
                .or_default()
                .push(HistoryNodeWorktree {
                    branch: worktree.branch.as_deref().map(SharedString::new),
                    path: path.display().to_string().into(),
                });
        }
    }
    by_head
}

#[derive(Clone, Debug)]
pub(super) struct HistoryWorktreeChipsCache {
    pub(super) repo_id: RepoId,
    pub(super) worktrees_rev: u64,
    pub(super) chips: Arc<HistoryWorktreeChipsByHead>,
    pub(super) nodes: Arc<HistoryNodeWorktreesByHead>,
}

impl GitCometView {
    #[cfg(any(test, feature = "benchmarks"))]
    pub(super) fn branch_sidebar_rows(repo: &RepoState) -> Vec<BranchSidebarRow> {
        branch_sidebar::branch_sidebar_rows(
            repo,
            &std::collections::BTreeSet::new(),
            &std::collections::BTreeSet::new(),
            "",
        )
    }

    #[cfg(test)]
    pub(super) fn branch_sidebar_rows_with_collapsed(
        repo: &RepoState,
        collapsed_items: &[&str],
    ) -> Vec<BranchSidebarRow> {
        let collapsed_items: std::collections::BTreeSet<String> = collapsed_items
            .iter()
            .map(|item| (*item).to_string())
            .collect();
        branch_sidebar::branch_sidebar_rows(
            repo,
            &collapsed_items,
            &std::collections::BTreeSet::new(),
            "",
        )
    }
}

#[cfg(test)]
mod author_initials_tests;
#[cfg(test)]
mod history_list_plan_tests;
#[cfg(test)]
mod tests;

//! Commit history state and the `RepoState` methods that maintain it.

use super::{CommitSignatureMap, Loadable, RepoState, Shared};
use gitcomet_core::domain::*;
use gitcomet_core::services::{CancellationToken, HistoryRefFilter, HistoryWalk};
use rustc_hash::FxHashSet;
use std::collections::{BTreeSet, VecDeque};
use std::path::PathBuf;
use std::sync::Arc;

#[derive(Clone, Copy, Debug, Default, Eq, PartialEq)]
pub struct FileHistoryRequestId(pub(crate) u64);

/// The most commits a folder's history lists. A folder near the root can hold
/// most of the repository's commits, and the tab builds every row in one frame:
/// 3 to 6 microseconds each.
pub const FOLDER_HISTORY_LIMIT: usize = 5_000;

/// What a file or folder history has beyond the commits it lists.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum OlderFileHistory {
    None,
    Loading,
    /// A folder's list ended at [`FOLDER_HISTORY_LIMIT`].
    LeftOut,
}

impl HistoryState {
    /// Where the reveal of `request` stands. Request ids grow with each
    /// reveal, so a later acknowledgment means this one was replaced.
    pub fn reveal_progress(&self, request: u64) -> RevealProgress<'_> {
        match self.reveal_ack {
            Some(ack) if ack.id == request => match (self.revealed_commit(), &self.reveal_target) {
                (Some(commit_id), _) => RevealProgress::Resolved(commit_id),
                (None, Some(_)) => RevealProgress::Resolving,
                (None, None) => RevealProgress::Ended,
            },
            Some(ack) if ack.id > request => RevealProgress::Ended,
            _ => RevealProgress::Unseen,
        }
    }

    /// The commit the pending reveal resolved to, while History looks for
    /// its row.
    pub(crate) fn revealed_commit(&self) -> Option<&CommitId> {
        self.reveal_target
            .as_ref()
            .filter(|_| self.reveal_ack.is_some_and(|ack| ack.resolved))
    }

    pub fn head_first_page(&self, scope: LogScope) -> Option<&LogPage> {
        if self.history_author_filter.is_some() || !self.history_focus.head_is_first(scope) {
            return None;
        }
        self.log.ready().map(AsRef::as_ref)
    }

    /// The change list on screen for a commit or comparison target, while it
    /// is that target's: the commit's details, or the comparison's files.
    pub fn listed_files(&self, target: &DiffTarget) -> Option<&[CommitFileChange]> {
        match target {
            DiffTarget::Commit { commit_id, .. } => {
                let Loadable::Ready(details) = &self.commit_details else {
                    return None;
                };
                (&details.id == commit_id).then_some(details.files.as_slice())
            }
            DiffTarget::CommitRange {
                from_commit_id,
                to_commit_id,
                ..
            } => {
                let range = self.range_selection.as_ref()?;
                if range.diff_from() != from_commit_id || &range.to != to_commit_id {
                    return None;
                }
                let Loadable::Ready(files) = &self.range_files else {
                    return None;
                };
                Some(files.as_slice())
            }
            DiffTarget::WorkingTree { .. } => None,
        }
    }

    /// The listed change a single-file commit or comparison target shows.
    pub fn committed_file_change(&self, target: &DiffTarget) -> Option<&CommitFileChange> {
        let path = match target {
            DiffTarget::Commit { path, .. }
            | DiffTarget::CommitRange {
                path: Some(path), ..
            } => path,
            DiffTarget::CommitRange { path: None, .. } | DiffTarget::WorkingTree { .. } => {
                return None;
            }
        };
        self.listed_files(target)?
            .iter()
            .find(|file| &file.path == path)
    }

    pub(crate) fn cancel_pending_reads(&self) {
        self.commit_signatures_cancellation.cancel();
        self.authors.cancellation.cancel();
        self.file_history_cancellation.cancel();
    }

    /// A ready first page with a cursor is still loading. Its cancelled
    /// continuation cannot complete after the repository load epoch changes.
    pub(crate) fn clear_incomplete_file_history(&mut self) {
        if self.file_history.is_loading() || self.older_file_history() == OlderFileHistory::Loading
        {
            self.file_history = Loadable::NotLoaded;
        }
    }

    pub fn older_file_history(&self) -> OlderFileHistory {
        match self.file_history.ready() {
            Some(page) if page.next_cursor.is_some() => {
                if self.file_history_room() == 0 {
                    OlderFileHistory::LeftOut
                } else {
                    OlderFileHistory::Loading
                }
            }
            _ => OlderFileHistory::None,
        }
    }

    /// How many more commits the list may take.
    pub(crate) fn file_history_room(&self) -> usize {
        let listed = self
            .file_history
            .ready()
            .map_or(0, |page| page.commits.len());
        match self.file_history_subject {
            Some(HistorySubject::Folder(_)) => FOLDER_HISTORY_LIMIT.saturating_sub(listed),
            // Its follow walk has to be read whole anyway, and is searchable.
            Some(HistorySubject::File(_)) | None => usize::MAX,
        }
    }

    pub(crate) fn clear_file_history(&mut self) {
        self.file_history_cancellation.cancel();
        self.file_history_subject = None;
        self.file_history = Loadable::NotLoaded;
    }

    pub(crate) fn begin_file_history(
        &mut self,
        subject: HistorySubject,
        opening: CancellationToken,
    ) -> FileHistoryRequestId {
        // Reactivating a parked tab starts a new read for the same opening.
        if !self.file_history_cancellation.same_request(&opening) {
            self.file_history_cancellation.cancel();
            self.file_history_cancellation = opening;
        }
        self.file_history_request =
            FileHistoryRequestId(self.file_history_request.0.wrapping_add(1));
        self.file_history_subject = Some(subject);
        self.file_history = Loadable::Loading;
        self.file_history_request
    }

    /// Two successive openings of the same subject can have different pages
    /// in flight. A subscriber must not display an older opening's snapshot.
    pub fn matches_file_history_opening(
        &self,
        subject: &HistorySubject,
        opening: &CancellationToken,
    ) -> bool {
        !opening.is_cancelled()
            && self.file_history_cancellation.same_request(opening)
            && self.file_history_subject.as_ref() == Some(subject)
    }

    #[cfg(any(test, feature = "test-support"))]
    #[doc(hidden)]
    pub fn set_file_history_for_test(
        &mut self,
        subject: HistorySubject,
        opening: CancellationToken,
        page: LogPage,
    ) {
        self.begin_file_history(subject, opening);
        self.file_history = Loadable::Ready(Shared::new(page));
    }

    pub(crate) fn accepts_file_history(
        &self,
        request: FileHistoryRequestId,
        subject: &HistorySubject,
        cursor: Option<&LogCursor>,
    ) -> bool {
        !self.file_history_cancellation.is_cancelled()
            && self.file_history_request == request
            && self.file_history_subject.as_ref() == Some(subject)
            && match (cursor, &self.file_history) {
                (None, Loadable::Loading) => true,
                (Some(cursor), Loadable::Ready(page)) => page.next_cursor.as_ref() == Some(cursor),
                _ => false,
            }
    }
}

#[derive(Clone, Debug, Eq, Hash, PartialEq)]
pub struct PendingDiffFollow {
    pub commit_id: CommitId,
    pub diff_target_rev: u64,
    pub stage: DiffFollowStage,
    pub target: DiffFollowTarget,
}

/// Which file of the selected commit a follow opens.
#[derive(Clone, Debug, Eq, Hash, PartialEq)]
pub enum DiffFollowTarget {
    /// The one shown before, or else the commit's first.
    SameFile,
    /// The first one inside `folder`.
    InFolder {
        folder: PathBuf,
        /// The pick itself left the view as it was, so opening the file is
        /// what Back has to undo.
        owes_step: bool,
    },
}

#[derive(Clone, Copy, Debug, Eq, Hash, PartialEq)]
pub enum DiffFollowStage {
    AwaitingDetails,
    AwaitingFirstRow,
}

#[derive(Clone, Debug, Eq, PartialEq)]
pub struct DiffFollowRow {
    pub path: PathBuf,
    pub old_path: Option<PathBuf>,
}

/// How far the store is with the reveal one `Msg::RevealCommit` started.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum RevealProgress<'a> {
    /// The store has not processed the request yet.
    Unseen,
    /// The reference is still being resolved.
    Resolving,
    /// The reference names this commit, now selected, and History has yet to
    /// finish looking for its row.
    Resolved(&'a CommitId),
    /// The lookup failed, or another selection or reveal took its place.
    Ended,
}

/// The last `Msg::RevealCommit` the store processed, and whether its
/// reference has resolved to a commit.
#[derive(Clone, Copy, Debug, Eq, PartialEq, Hash)]
pub struct RevealRequest {
    id: u64,
    resolved: bool,
}

#[derive(Clone, Debug)]
pub struct HistoryState {
    pub indexed: crate::indexed_history::IndexedHistoryState,
    pub authors: crate::history_authors::HistoryAuthorsState,
    pub find: crate::history_find::HistoryFindState,
    pub history_scope: LogScope,
    /// Case-insensitive author filter for the history, or `None` for all
    /// authors. Matches the author name shown in the UI.
    pub history_author_filter: Option<String>,
    /// The refs the history walk starts from, empty for the normal walk.
    pub history_focus: HistoryFocusSet,
    /// Ref namespaces the all-branches walk leaves out: the app-wide setting,
    /// copied into every repository so its walk carries it.
    pub hidden_refs: HistoryRefFilter,
    pub log: Loadable<Shared<LogPage>>,
    pub retained_log_while_loading: Option<Shared<LogPage>>,
    pub log_loading_more: bool,
    /// Identity of the exact Git inputs behind the loaded page.
    pub log_snapshot: Option<gitcomet_core::services::HistorySnapshot>,
    /// Commits visited by the streaming initial walk, retained for diagnostics.
    /// `None` once the page is complete. Updating this does not rebuild rows.
    pub log_scan_progress: Option<u64>,
    pub log_rev: u64,
    pub file_history_subject: Option<HistorySubject>,
    pub file_history: Loadable<Shared<LogPage>>,
    file_history_request: FileHistoryRequestId,
    pub(crate) file_history_cancellation: CancellationToken,
    pub selected_commit: Option<CommitId>,
    pub selected_commit_rev: u64,
    pub(crate) selected_commit_id_rev: u64,
    /// Last processed UI selection request, even when it did not change focus.
    /// Automatic store reconciliation leaves this acknowledgment unchanged.
    pub selection_ack: Option<u64>,
    /// The requested reference until lookup succeeds, then the selected commit
    /// until History finishes looking for its row.
    pub reveal_target: Option<CommitId>,
    pub reveal_ack: Option<RevealRequest>,
    pub commit_details: Loadable<Shared<CommitDetails>>,
    pub commit_details_rev: u64,
    pub pending_diff_follow: Option<PendingDiffFollow>,
    /// Signature verdicts by commit, shared by the details pane and the
    /// history rows. Only badge-worthy commits appear: absent means no badge.
    /// Behind `Arc` because `AppState` is deep-copied on every dispatch.
    pub commit_signatures: Shared<CommitSignatureMap>,
    pub commit_signatures_rev: u64,
    /// Invalidates batches started before a refresh or preference change.
    pub commit_signatures_epoch: u64,
    /// Bounded memo of started attempts, including completed no-badge results.
    pub(crate) commit_signatures_requested: Shared<FxHashSet<CommitId>>,
    pub(crate) commit_signatures_attempt_order: Shared<VecDeque<CommitId>>,
    pub(crate) commit_signatures_visible: Shared<[CommitId]>,
    pub(crate) commit_signatures_queue: VecDeque<Shared<[CommitId]>>,
    pub(crate) commit_signatures_in_flight: bool,
    pub(crate) commit_signatures_batch: u64,
    pub(crate) commit_signatures_cancellation: gitcomet_core::services::CancellationToken,
    pub multi_selection: CommitMultiSelection,
    selected_ids: Arc<FxHashSet<CommitId>>,
    squash_cache: Option<Arc<HistorySquashCache>>,
    reword_position_cache: Option<Arc<CommitRewordPositionCache>>,
    /// Active "compare two points" selection: when two commits are selected (or
    /// a mark/compare pair is chosen), this holds the ordered `from`/`to` pair
    /// and the changed-file list between them. `None` when no comparison is
    /// active. The per-file and whole-range diffs render through the normal
    /// `DiffState` pipeline via a `DiffTarget::CommitRange`.
    pub range_selection: Option<RangeSelection>,
    /// Path of the linked worktree whose uncommitted changes the history row
    /// selection is on, if any. A third kind of selection alongside a commit and
    /// a range; the details pane branches on it.
    pub worktree_selection: Option<PathBuf>,
    pub worktree_selection_rev: u64,
    pub range_files: Loadable<Shared<Vec<CommitFileChange>>>,
    pub range_files_rev: u64,
    /// Monotonic id of the newest issued range-file load. A reply carrying an
    /// older id is dropped, so out-of-order completions cannot overwrite a
    /// newer list. The `(from, to)` pair alone cannot decide this: a
    /// commit↔working-tree comparison keeps the same pair across every
    /// refresh, so every reply would look current.
    pub range_files_request: u64,
    /// A range-file load is outstanding. Refreshes raised while it runs are
    /// folded into `range_files_refresh_queued` rather than each spawning
    /// their own pair of full-tree `git diff` calls.
    pub range_files_in_flight: bool,
    /// The worktree moved again while a load was in flight; re-run once it
    /// lands, so the list still ends up describing the final state.
    pub range_files_refresh_queued: bool,
    /// Stops the outstanding range-file load once a newer one or leaving the
    /// comparison makes its reply unread.
    pub(crate) range_files_cancellation: gitcomet_core::services::CancellationToken,
    pub squash_preview: Loadable<SquashPreview>,
    pub squash_preview_rev: u64,
    /// The `(oldest, head)` range whose message preview is currently being
    /// loaded. Lets a returning preview result be accepted even if the squash
    /// plan is transiently invalid (e.g. HEAD momentarily unresolved during a
    /// concurrent reload), as long as the range still matches what was asked.
    pub squash_preview_pending: Option<(CommitId, CommitId)>,
    /// The Reveal Commit dialog's current reference lookup. Preview only: it
    /// never selects anything, so typing in the dialog cannot move the main
    /// view the way `reveal_target` does.
    ///
    /// Carries no `_rev` counterpart because no pane fingerprints it: the
    /// dialog is its own entity and repaints itself when this changes.
    pub commit_lookup: CommitLookup,
    /// Parents for the open cherry-pick/revert confirmation; see
    /// [`CommitLookupPurpose`].
    pub mainline_lookup: CommitLookup,
}

/// Which dialog a commit lookup answers. They resolve different references at
/// the same time, so each owns its slot.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum CommitLookupPurpose {
    /// The Reveal Commit dialog's preview row.
    RevealDialog,
    /// The parent list the cherry-pick/revert confirmations pick a mainline from.
    MainlineParents,
}

/// A resolved-or-failed answer to "what commit does this reference name?".
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct CommitLookup {
    /// Monotonic id of the newest issued lookup. A reply carrying an older id
    /// is dropped, so an out-of-order completion cannot overwrite a newer
    /// answer — the same guard `range_files_request` uses.
    pub request: u64,
    /// The reference `result` answers, so a caller can tell whether the answer
    /// is about what the user has typed *now*.
    pub reference: Option<CommitId>,
    pub result: Loadable<Commit>,
}

impl Default for CommitLookup {
    fn default() -> Self {
        Self {
            request: 0,
            reference: None,
            result: Loadable::NotLoaded,
        }
    }
}

#[derive(Clone, Debug)]
struct HistorySquashCache {
    key: (usize, u64, u64, u64, Option<CommitId>, usize),
    // Pin identities used by the cache key across asynchronous snapshots.
    _selection: Arc<Vec<CommitId>>,
    _index: Option<gitcomet_core::history_index::HistoryIndexHandle>,
    plan: Option<gitcomet_core::squash::SquashPlan>,
}

#[derive(Clone, Debug, Eq, PartialEq)]
struct CommitRewordPositionKey {
    target: CommitId,
    head: Option<CommitId>,
    log_rev: u64,
    snapshot: Option<gitcomet_core::services::HistorySnapshot>,
    page: usize,
    index: usize,
}

#[derive(Clone, Debug)]
struct CommitRewordPositionCache {
    key: CommitRewordPositionKey,
    // Pin identities used by the key while older snapshots are still visible.
    _page: Option<Shared<LogPage>>,
    _index: Option<gitcomet_core::history_index::HistoryIndexHandle>,
    position: gitcomet_core::squash::FirstParentPosition,
}

impl HistoryState {
    #[cfg(any(test, feature = "test-support"))]
    #[doc(hidden)]
    pub fn signature_targets_for_test(&self) -> &Shared<[CommitId]> {
        &self.commit_signatures_visible
    }

    pub fn selection_contains(&self, id: &CommitId) -> bool {
        if self.selected_ids.len() == self.multi_selection.commits.len() {
            self.selected_ids.contains(id)
        } else {
            self.multi_selection.contains(id)
        }
    }
}

impl Default for HistoryState {
    fn default() -> Self {
        Self {
            indexed: Default::default(),
            authors: Default::default(),
            find: Default::default(),
            history_scope: LogScope::default(),
            history_author_filter: None,
            history_focus: HistoryFocusSet::default(),
            hidden_refs: HistoryRefFilter::default(),
            log: Loadable::NotLoaded,
            retained_log_while_loading: None,
            log_loading_more: false,
            log_scan_progress: None,
            log_snapshot: None,
            log_rev: 0,
            file_history_subject: None,
            file_history: Loadable::NotLoaded,
            file_history_request: FileHistoryRequestId::default(),
            file_history_cancellation: CancellationToken::new(),
            selected_commit: None,
            selected_commit_rev: 0,
            selected_commit_id_rev: 0,
            selection_ack: None,
            reveal_target: None,
            reveal_ack: None,
            commit_details: Loadable::NotLoaded,
            commit_details_rev: 0,
            pending_diff_follow: None,
            commit_signatures: Shared::default(),
            commit_signatures_rev: 0,
            commit_signatures_epoch: 0,
            commit_signatures_requested: Shared::default(),
            commit_signatures_attempt_order: Shared::default(),
            commit_signatures_visible: Shared::default(),
            commit_signatures_queue: VecDeque::new(),
            commit_signatures_in_flight: false,
            commit_signatures_batch: 0,
            commit_signatures_cancellation: Default::default(),
            multi_selection: CommitMultiSelection::default(),
            selected_ids: Arc::new(FxHashSet::default()),
            squash_cache: None,
            reword_position_cache: None,
            range_selection: None,
            worktree_selection: None,
            worktree_selection_rev: 0,
            range_files: Loadable::NotLoaded,
            range_files_rev: 0,
            range_files_request: 0,
            range_files_in_flight: false,
            range_files_refresh_queued: false,
            range_files_cancellation: Default::default(),
            squash_preview: Loadable::NotLoaded,
            squash_preview_rev: 0,
            squash_preview_pending: None,
            commit_lookup: CommitLookup::default(),
            mainline_lookup: CommitLookup::default(),
        }
    }
}

/// Multi-selected commits in the history view. `commits` always mirrors the
/// selection (a plain single-select stores one id here); only `len() > 1`
/// switches the UI into multi-selection presentation. The anchor is the
/// origin for shift-click ranges; `anchor_index`/`anchor_log_rev` are a
/// resolution hint trusted only while the log revision is unchanged.
#[derive(Clone, Debug, Default, Eq, PartialEq)]
pub struct CommitMultiSelection {
    pub commits: Arc<Vec<CommitId>>,
    pub working_tree: Option<SelectedWorkingTree>,
    pub anchor: Option<CommitId>,
    pub anchor_index: Option<usize>,
    pub anchor_log_rev: Option<u64>,
}

#[derive(Clone, Debug, Eq, Hash, PartialEq)]
pub enum SelectedWorkingTree {
    Own,
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct DefaultRowState {
    pub other_row_selected: bool,
    pub uncommitted_row_listed: bool,
}

impl CommitMultiSelection {
    pub fn is_multi(&self) -> bool {
        self.commits.len() > 1
    }

    pub fn row_count(&self) -> usize {
        self.commits.len() + usize::from(self.working_tree.is_some())
    }

    pub fn shown_working_tree(&self, rows: DefaultRowState) -> Option<SelectedWorkingTree> {
        if let Some(tree) = &self.working_tree {
            return Some(tree.clone());
        }
        (!rows.other_row_selected && rows.uncommitted_row_listed)
            .then_some(SelectedWorkingTree::Own)
    }

    pub fn seeded(self, shown: Option<SelectedWorkingTree>) -> Self {
        Self {
            working_tree: shown,
            ..self
        }
    }

    pub fn toggle_working_tree(&self, tree: SelectedWorkingTree) -> Self {
        if self.commits.is_empty() {
            return Self::default();
        }
        let working_tree = match &self.working_tree {
            Some(selected) if *selected == tree => None,
            Some(_) | None => Some(tree),
        };
        Self {
            working_tree,
            ..self.clone()
        }
    }

    pub fn contains(&self, id: &CommitId) -> bool {
        self.commits.iter().any(|c| c == id)
    }

    /// Predicts focus and membership for a history input without scheduling loads.
    /// Shared by the reducer and the UI while selection replies are in flight.
    pub fn select(
        &self,
        commit_id: CommitId,
        mode: crate::msg::CommitSelectMode,
        clicked_index: Option<usize>,
        mut visible_order: Option<Vec<CommitId>>,
        log_rev: u64,
    ) -> (Self, Option<CommitId>) {
        let mut sel = self.clone();
        let focus = match mode {
            crate::msg::CommitSelectMode::Single => {
                collapse_multi_selection_to(&mut sel, commit_id.clone(), clicked_index, log_rev);
                commit_id
            }
            crate::msg::CommitSelectMode::Toggle => {
                if let Some(ix) = sel.commits.iter().position(|c| *c == commit_id) {
                    Arc::make_mut(&mut sel.commits).remove(ix);
                    let Some(focus) = sel.commits.last().cloned() else {
                        // Toggled the last commit away: clear the selection
                        // entirely (also dissolves the multi-selection).
                        return (Self::default(), None);
                    };
                    focus
                } else {
                    Arc::make_mut(&mut sel.commits).push(commit_id.clone());
                    sel.anchor = Some(commit_id.clone());
                    sel.anchor_index = clicked_index;
                    sel.anchor_log_rev = Some(log_rev);
                    commit_id
                }
            }
            crate::msg::CommitSelectMode::Range => {
                let entries = visible_order.as_deref().unwrap_or(&[]);
                let clicked_ix = commit_selection_entry_index(entries, &commit_id, clicked_index);
                match clicked_ix {
                    None => {
                        collapse_multi_selection_to(
                            &mut sel,
                            commit_id.clone(),
                            clicked_index,
                            log_rev,
                        );
                    }
                    Some(clicked_ix) => {
                        let anchor_ix = sel
                            .anchor
                            .as_ref()
                            .and_then(|anchor| {
                                let trusted_hint = sel
                                    .anchor_index
                                    .filter(|_| sel.anchor_log_rev == Some(log_rev));
                                commit_selection_entry_index(entries, anchor, trusted_hint)
                            })
                            .unwrap_or(clicked_ix);
                        let (a, b) = if anchor_ix <= clicked_ix {
                            (anchor_ix, clicked_ix)
                        } else {
                            (clicked_ix, anchor_ix)
                        };
                        sel.commits = Arc::new(if a == 0 && b + 1 == entries.len() {
                            visible_order.take().unwrap()
                        } else {
                            entries[a..=b].to_vec()
                        });
                        sel.working_tree = None;
                        if sel.anchor.is_none() {
                            sel.anchor = Some(commit_id.clone());
                        }
                        sel.anchor_index = Some(anchor_ix);
                        sel.anchor_log_rev = Some(log_rev);
                    }
                }
                commit_id
            }
            crate::msg::CommitSelectMode::PreserveIfSelected => {
                // Keep an existing multi-selection intact when the clicked commit
                // is already part of it — only the focus moves. Otherwise collapse
                // to the clicked commit like a plain click.
                if !sel.commits.contains(&commit_id) {
                    collapse_multi_selection_to(
                        &mut sel,
                        commit_id.clone(),
                        clicked_index,
                        log_rev,
                    );
                }
                commit_id
            }
        };

        (sel, Some(focus))
    }
}

fn collapse_multi_selection_to(
    sel: &mut CommitMultiSelection,
    commit_id: CommitId,
    clicked_index: Option<usize>,
    log_rev: u64,
) {
    sel.commits = Arc::new(vec![commit_id.clone()]);
    sel.working_tree = None;
    sel.anchor = Some(commit_id);
    sel.anchor_index = clicked_index;
    sel.anchor_log_rev = Some(log_rev);
}

/// Resolves `target`'s index in `entries`, preferring the index hint when it
/// still points at the target.
fn commit_selection_entry_index(
    entries: &[CommitId],
    target: &CommitId,
    index_hint: Option<usize>,
) -> Option<usize> {
    index_hint
        .filter(|&ix| entries.get(ix) == Some(target))
        .or_else(|| entries.iter().position(|id| id == target))
}

/// A claimed range-file load: the id its reply carries, and what stops it.
#[derive(Clone, Debug)]
pub struct RangeFilesLoad {
    pub request: u64,
    pub cancellation: gitcomet_core::services::CancellationToken,
}

/// A "compare two points" selection. `from` is the base/older side and `to`
/// the newer side, so `git diff from to` reads as "what `to` adds". A `to` of
/// `None` compares `from` against the live working tree. The labels are what the
/// UI shows (short shas for commits, ref names for branches/tags, and for the
/// worktree tip "Uncommitted changes" in a selection, "Working tree" in an
/// explicit compare).
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct RangeSelection {
    pub from: CommitId,
    pub to: Option<CommitId>,
    pub from_label: String,
    pub to_label: String,
    /// How the comparison measures; direct unless asked otherwise.
    pub options: gitcomet_core::services::ComparisonOptions,
    /// The commit the loaded list was measured from: the merge base of a
    /// merge-base comparison. `None` until the list loads.
    pub base: Option<CommitId>,
    pub source: ComparisonSource,
}

/// What started a comparison, which decides whether the history multi-selection
/// describes it and how the UI names it.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum ComparisonSource {
    /// Consecutive selected rows, the working tree after HEAD: `from` is the
    /// oldest commit's parent, so the diff is their combined changes.
    MergedSelection,
    /// Exactly two selected rows that are not consecutive: the direct diff
    /// between them, older (lower in the log) to newer.
    SelectedPair,
    /// Mark/compare, a branch, a tag, or the working tree. Any multi-selection
    /// left over from earlier clicks describes something else and is dropped.
    Explicit,
}

impl RangeSelection {
    /// The requested comparison, independent of its asynchronously loaded base.
    pub fn same_comparison(&self, other: &Self) -> bool {
        self.from == other.from
            && self.to == other.to
            && self.from_label == other.from_label
            && self.to_label == other.to_label
            && self.options == other.options
    }

    pub fn new(from: CommitId, to: Option<CommitId>, from_label: String, to_label: String) -> Self {
        Self {
            from,
            to,
            from_label,
            to_label,
            options: Default::default(),
            base: None,
            source: ComparisonSource::Explicit,
        }
    }

    /// [`Self::same_comparison`] over optional comparisons: both absent, or the
    /// same request. What started one and its loaded base do not count.
    pub fn same_optional(a: Option<&Self>, b: Option<&Self>) -> bool {
        match (a, b) {
            (Some(a), Some(b)) => a.same_comparison(b),
            (None, None) => true,
            (Some(_), None) | (None, Some(_)) => false,
        }
    }

    /// Where a file's diff in this comparison starts: the resolved base once
    /// known, else `from`.
    pub fn diff_from(&self) -> &CommitId {
        self.base.as_ref().unwrap_or(&self.from)
    }
}

/// Backend-built default message for the squash confirmation prompt.
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct SquashPreview {
    pub oldest: CommitId,
    pub head: CommitId,
    /// Single-line subject, split from the combined message by core.
    pub subject: String,
    /// Message body (everything after the subject line), possibly empty.
    pub body: String,
}

impl RepoState {
    #[inline]
    pub(crate) fn bump_log_rev(&mut self) {
        self.history_state.log_rev = self.history_state.log_rev.wrapping_add(1);
    }

    pub(crate) fn set_log(&mut self, log: Loadable<Shared<LogPage>>) {
        if self.history_state.log == log {
            return;
        }
        if !matches!(log, Loadable::Loading) {
            self.history_state.retained_log_while_loading = None;
        }
        // A caller accepting a backend result installs its snapshot after this
        // write. Reload and filter transitions must never reuse the old token.
        self.history_state.log_snapshot = None;
        self.history_state.log = log;
        self.bump_log_rev();
    }

    pub(crate) fn retain_log_while_loading(&mut self) {
        if self.history_state.retained_log_while_loading.is_some() {
            return;
        }

        if let Loadable::Ready(page) = &self.history_state.log {
            self.history_state.retained_log_while_loading = Some(Arc::clone(page));
        }
    }

    /// Shows a partially built page while the walk building it keeps running,
    /// in place of whatever [`Self::retain_log_while_loading`] was holding —
    /// which, when a filter has just changed, is the rows the user is trying to
    /// get away from.
    ///
    /// Deliberately not `set_log(Ready)`: the page is not finished, and a
    /// `Ready` page whose `next_cursor` is `None` is indistinguishable from a
    /// complete history with nothing more to load. Only meaningful while the log
    /// is `Loading`; `set_log` drops the retained page once the walk finishes.
    pub(crate) fn set_partial_log_while_loading(&mut self, page: Shared<LogPage>) {
        if !matches!(self.history_state.log, Loadable::Loading) {
            return;
        }
        self.history_state.retained_log_while_loading = Some(page);
        self.bump_log_rev();
    }

    /// Hold on to the currently loaded annotations so the blame column keeps
    /// painting them while the same target reloads, instead of blanking out.
    /// Only valid while `blame_path`/`blame_source` still describe them —
    /// callers that re-target blame must call [`Self::clear_retained_blame`].
    pub(crate) fn retain_blame_while_loading(&mut self) {
        if self.diff_state.retained_blame_while_loading.is_some() {
            return;
        }

        if let Loadable::Ready(lines) = &self.diff_state.blame {
            self.diff_state.retained_blame_while_loading = Some(Arc::clone(lines));
        }
    }

    pub(crate) fn clear_retained_blame(&mut self) {
        self.diff_state.retained_blame_while_loading = None;
    }

    pub(crate) fn set_log_loading_more(&mut self, v: bool) {
        if self.history_state.log_loading_more == v {
            return;
        }
        self.history_state.log_loading_more = v;
        self.bump_log_rev();
    }

    /// Records how far a running walk has scanned, or clears it when the page
    /// is complete. Deliberately does not bump `log_rev`: the log itself has not
    /// changed, and the rows must not be rebuilt just to move a counter.
    pub(crate) fn set_log_scan_progress(&mut self, scanned: Option<u64>) {
        self.history_state.log_scan_progress = scanned;
    }

    /// Remotes the history graph leaves out, from the shared repository
    /// preferences.
    pub fn history_hidden_remotes(&self) -> &BTreeSet<String> {
        static NONE: BTreeSet<String> = BTreeSet::new();
        self.shared_preferences.as_ref().map_or(&NONE, |snapshot| {
            &snapshot.preferences.history_hidden_remotes
        })
    }

    /// The remote branches the history graph shows: the loaded ones, without
    /// the hidden remotes'.
    pub fn history_remote_branches_iter(&self) -> impl Iterator<Item = &RemoteBranch> {
        let hidden = self.history_hidden_remotes();
        self.remote_branches
            .ready()
            .into_iter()
            .flat_map(|branches| branches.iter())
            .filter(move |branch| !hidden.contains(&branch.remote))
    }

    /// [`Self::history_remote_branches_iter`] as an owned list, shared with the
    /// loaded one while nothing is hidden.
    pub fn history_remote_branches(&self) -> Shared<Vec<RemoteBranch>> {
        match &self.remote_branches {
            Loadable::Ready(branches) if self.history_hidden_remotes().is_empty() => {
                Shared::clone(branches)
            }
            _ => Shared::new(self.history_remote_branches_iter().cloned().collect()),
        }
    }

    /// What the history pane walks: its mode, without the hidden remotes and
    /// ref namespaces.
    pub fn history_walk(&self) -> HistoryWalk {
        HistoryWalk::new(
            self.history_state.history_scope,
            self.history_hidden_remotes().iter().map(String::as_str),
        )
        .with_hidden_refs(self.history_state.hidden_refs.clone())
    }

    pub(crate) fn set_log_scope(&mut self, scope: LogScope) {
        if self.history_state.history_scope == scope {
            return;
        }
        self.history_state.history_scope = scope;
        self.reset_history_readers();
    }

    /// The walk changed: drop the index query and authors read for the old one.
    pub(crate) fn reset_history_readers(&mut self) {
        self.history_state.indexed.reset_query();
        self.history_state.authors.cancellation.cancel();
        self.bump_log_rev();
    }

    pub(crate) fn set_history_author_filter(&mut self, author: Option<String>) {
        if self.history_state.history_author_filter == author {
            return;
        }
        self.history_state.indexed.reset_query();
        self.history_state.history_author_filter = author;
        self.bump_log_rev();
    }

    pub(crate) fn set_history_focus(&mut self, focus: HistoryFocusSet) {
        if self.history_state.history_focus == focus {
            return;
        }
        self.history_state.indexed.reset_query();
        self.history_state.history_focus = focus;
        self.history_state.authors.cancellation.cancel();
        self.bump_log_rev();
    }

    pub(crate) fn clear_reveal_target(&mut self) {
        self.history_state.reveal_target = None;
    }

    /// Start the reveal of `reference` that the UI numbered `request`.
    pub(crate) fn begin_reveal(&mut self, reference: CommitId, request: u64) {
        self.history_state.reveal_target = Some(reference);
        self.history_state.reveal_ack = Some(RevealRequest {
            id: request,
            resolved: false,
        });
    }

    /// The pending reveal's reference names `commit_id`.
    pub(crate) fn resolve_reveal(&mut self, commit_id: CommitId) {
        self.history_state.reveal_target = Some(commit_id);
        if let Some(request) = &mut self.history_state.reveal_ack {
            request.resolved = true;
        }
    }

    /// Start a new Reveal Commit lookup, returning the request id the reply has
    /// to carry to be accepted.
    pub(crate) fn commit_lookup_mut(&mut self, purpose: CommitLookupPurpose) -> &mut CommitLookup {
        match purpose {
            CommitLookupPurpose::RevealDialog => &mut self.history_state.commit_lookup,
            CommitLookupPurpose::MainlineParents => &mut self.history_state.mainline_lookup,
        }
    }

    pub(crate) fn begin_commit_lookup(
        &mut self,
        purpose: CommitLookupPurpose,
        reference: CommitId,
    ) -> u64 {
        let lookup = self.commit_lookup_mut(purpose);
        lookup.request = lookup.request.wrapping_add(1);
        lookup.reference = Some(reference);
        lookup.result = Loadable::Loading;
        lookup.request
    }

    /// Record a lookup reply, ignoring one that a newer lookup has overtaken.
    pub(crate) fn finish_commit_lookup(
        &mut self,
        purpose: CommitLookupPurpose,
        request: u64,
        result: Loadable<Commit>,
    ) {
        let lookup = self.commit_lookup_mut(purpose);
        if lookup.request != request {
            return;
        }
        lookup.result = result;
    }

    /// Selecting a worktree row takes the details pane over, so the commit
    /// selection lets go first. Passing `None` simply clears it, which is what
    /// selecting a commit or the working-tree row ends up doing.
    pub(crate) fn set_worktree_selection(&mut self, path: Option<PathBuf>) {
        if self.history_state.worktree_selection == path {
            return;
        }
        if path.is_some() {
            // Clears `worktree_selection` as a side effect, hence the assignment
            // afterwards rather than before.
            self.set_selected_commit(None);
        }
        self.history_state.worktree_selection = path;
        self.history_state.worktree_selection_rev =
            self.history_state.worktree_selection_rev.wrapping_add(1);
    }

    pub(crate) fn set_selected_commit(&mut self, v: Option<CommitId>) {
        // Moving the commit selection at all -- including clearing it for the
        // working-tree row -- means the worktree row is no longer what is shown.
        if self.history_state.worktree_selection.take().is_some() {
            self.history_state.worktree_selection_rev =
                self.history_state.worktree_selection_rev.wrapping_add(1);
        }
        // Selecting anything other than the commit a reveal is walking toward
        // means the user moved on, and the reveal's exemption from page
        // reconciliation retires with it.
        if self.history_state.reveal_target != v {
            self.clear_reveal_target();
        }
        // A diff follow waits for one selection's details and ends with it.
        if self
            .history_state
            .pending_diff_follow
            .as_ref()
            .is_some_and(|pending| Some(&pending.commit_id) != v.as_ref())
        {
            self.history_state.pending_diff_follow = None;
        }
        if v.is_none() {
            // Clearing the selection always dissolves any multi-selection too;
            // every clear site (scope change, repo switch, diff selection)
            // relies on this. A range comparison is likewise a form of
            // selection, so it must dissolve here as well.
            self.history_state.multi_selection = CommitMultiSelection::default();
            self.history_state.selected_ids = Arc::new(FxHashSet::default());
            self.clear_range_comparison();
        }
        if self.history_state.selected_commit != v {
            self.history_state.selected_commit_id_rev =
                self.history_state.selected_commit_id_rev.wrapping_add(1);
            self.history_state.selected_commit = v;
        }
        self.history_state.selected_commit_rev =
            self.history_state.selected_commit_rev.wrapping_add(1);
    }

    /// Leave comparison mode: drop the endpoints and the file list, close a file
    /// diff opened from it, and retire any load still in flight so its reply
    /// cannot repopulate the list of a comparison the user has already left.
    /// Returns whether there was anything to leave — a plain commit click runs
    /// through here on every selection, and bumping the revs for a comparison
    /// that was never active would invalidate the range-file row cache for
    /// nothing.
    pub(crate) fn clear_range_comparison(&mut self) -> bool {
        if self.history_state.range_selection.is_none() && !self.history_state.range_files_in_flight
        {
            return false;
        }
        self.set_range_selection(None);
        self.release_range_files();
        // Only a comparison opens range diffs, so one open is this comparison's,
        // as is an editor's way back to one.
        let is_range = |target: &gitcomet_core::domain::DiffTarget| {
            matches!(
                target,
                gitcomet_core::domain::DiffTarget::CommitRange { .. }
            )
        };
        if self.diff_state.diff_target.as_ref().is_some_and(is_range) {
            self.close_diff();
        }
        if self
            .diff_state
            .edit_return_view
            .as_ref()
            .is_some_and(|view| is_range(&view.target))
        {
            self.diff_state.edit_return_view = None;
        }
        true
    }

    /// Drop the comparison's file list and retire any load still in flight,
    /// keeping its endpoints so the list can be loaded again.
    pub(crate) fn release_range_files(&mut self) {
        self.set_range_files(Loadable::NotLoaded);
        self.history_state.range_files_request =
            self.history_state.range_files_request.wrapping_add(1);
        self.history_state.range_files_in_flight = false;
        self.history_state.range_files_refresh_queued = false;
        self.history_state.range_files_cancellation.cancel();
    }

    /// Claim the next range-file load. Returns the request id to carry through
    /// the effect and back on the reply; anything older is stale by definition.
    pub(crate) fn begin_range_files_load(&mut self) -> RangeFilesLoad {
        self.history_state.range_files_request =
            self.history_state.range_files_request.wrapping_add(1);
        self.history_state.range_files_in_flight = true;
        self.history_state.range_files_refresh_queued = false;
        self.history_state.range_files_cancellation.cancel();
        self.history_state.range_files_cancellation =
            gitcomet_core::services::CancellationToken::new();
        RangeFilesLoad {
            request: self.history_state.range_files_request,
            cancellation: self.history_state.range_files_cancellation.clone(),
        }
    }

    /// Raise a refresh of the current comparison's file list. `Some(request)`
    /// claims the load and must be issued; `None` means one is already running
    /// and this was folded into it, to be re-issued when that reply lands.
    ///
    /// Claiming and issuing are one call on purpose: a caller that decided to
    /// refresh but forgot to claim would leave `range_files_in_flight` false
    /// forever, and every later change would start its own pair of full-tree
    /// `git diff` calls.
    pub(crate) fn request_range_files_refresh(&mut self) -> Option<RangeFilesLoad> {
        if self.history_state.range_files_in_flight {
            self.history_state.range_files_refresh_queued = true;
            return None;
        }
        Some(self.begin_range_files_load())
    }

    pub(crate) fn set_range_selection(&mut self, v: Option<RangeSelection>) {
        if self.history_state.range_selection == v {
            return;
        }
        self.history_state.range_selection = v;
        // The details pane keys its comparison-vs-single/multi decision off the
        // commit-selection revision, so bump it when the comparison changes.
        self.history_state.selected_commit_rev =
            self.history_state.selected_commit_rev.wrapping_add(1);
    }

    pub(crate) fn set_range_files(&mut self, v: Loadable<Shared<Vec<CommitFileChange>>>) {
        self.history_state.range_files = v;
        self.history_state.range_files_rev = self.history_state.range_files_rev.wrapping_add(1);
    }

    fn history_squash_key(&self) -> (usize, u64, u64, u64, Option<CommitId>, usize) {
        (
            Arc::as_ptr(&self.history_state.multi_selection.commits) as usize,
            self.history_state.log_rev,
            self.head_branch_rev,
            self.branches_rev,
            self.detached_head_commit.clone(),
            self.history_state
                .indexed
                .index
                .as_ref()
                .filter(|index| Some(&index.snapshot) == self.history_state.log_snapshot.as_ref())
                .map_or(0, |index| Arc::as_ptr(index) as usize),
        )
    }

    /// Called on the store worker before publication, once per selection/topology.
    pub(crate) fn prepare_history_squash_plan(&mut self) {
        if !self.history_state.multi_selection.is_multi() {
            self.history_state.squash_cache = None;
            return;
        }
        let key = self.history_squash_key();
        if self
            .history_state
            .squash_cache
            .as_ref()
            .is_some_and(|cache| cache.key == key)
        {
            return;
        }
        let plan = self.compute_history_squash_plan();
        self.history_state.squash_cache = Some(Arc::new(HistorySquashCache {
            key,
            _selection: self.history_state.multi_selection.commits.clone(),
            _index: self.history_state.indexed.index.clone(),
            plan,
        }));
    }

    pub fn history_squash_plan(&self) -> Option<gitcomet_core::squash::SquashPlan> {
        if let Some(cache) = &self.history_state.squash_cache
            && cache.key == self.history_squash_key()
        {
            return cache.plan.clone();
        }
        self.compute_history_squash_plan()
    }

    fn compute_history_squash_plan(&self) -> Option<gitcomet_core::squash::SquashPlan> {
        let head = self.head_commit_id()?;
        if let Some(index) = self
            .history_state
            .indexed
            .index
            .as_ref()
            .filter(|index| Some(&index.snapshot) == self.history_state.log_snapshot.as_ref())
        {
            return gitcomet_core::squash::squash_eligibility_indexed(
                index,
                &self.history_state.multi_selection.commits,
                &head,
            );
        }
        let Loadable::Ready(page) = &self.history_state.log else {
            return None;
        };
        gitcomet_core::squash::squash_eligibility(
            &page.commits,
            &self.history_state.multi_selection.commits,
            &head,
        )
    }

    fn commit_reword_position_key(&self) -> Option<CommitRewordPositionKey> {
        Some(CommitRewordPositionKey {
            target: self.history_state.selected_commit.clone()?,
            head: self.head_commit_id(),
            log_rev: self.history_state.log_rev,
            snapshot: self.history_state.log_snapshot.clone(),
            page: match &self.history_state.log {
                Loadable::Ready(page) => Arc::as_ptr(page) as usize,
                _ => 0,
            },
            index: self
                .history_state
                .indexed
                .index
                .as_ref()
                .filter(|index| Some(&index.snapshot) == self.history_state.log_snapshot.as_ref())
                .map_or(0, |index| Arc::as_ptr(index) as usize),
        })
    }

    /// Walk the selected commit's topology on the store worker, once per
    /// target, HEAD or topology change, before publishing the snapshot.
    pub(crate) fn prepare_commit_reword_position(&mut self) {
        let Some(key) = self.commit_reword_position_key() else {
            self.history_state.reword_position_cache = None;
            return;
        };
        if self
            .history_state
            .reword_position_cache
            .as_ref()
            .is_some_and(|cache| cache.key == key)
        {
            return;
        }
        let position = self.compute_commit_reword_position(&key.target, key.head.as_ref());
        self.history_state.reword_position_cache = Some(Arc::new(CommitRewordPositionCache {
            key,
            _page: match &self.history_state.log {
                Loadable::Ready(page) => Some(page.clone()),
                _ => None,
            },
            _index: self.history_state.indexed.index.clone(),
            position,
        }));
    }

    #[cfg(any(test, feature = "test-support"))]
    #[doc(hidden)]
    pub fn prepare_commit_reword_position_for_test(&mut self) {
        self.prepare_commit_reword_position();
    }

    /// The selected commit's prepared first-parent position. Rendering never
    /// walks history: an absent or stale cache conservatively returns
    /// `NotFound`, except that HEAD itself needs no topology lookup.
    pub fn first_parent_position_from_head(
        &self,
        commit_id: &CommitId,
    ) -> gitcomet_core::squash::FirstParentPosition {
        use gitcomet_core::squash::FirstParentPosition;
        if self.head_commit_id().as_ref() == Some(commit_id) {
            return FirstParentPosition::Linear { distance: 0 };
        }
        if let Some(cache) = &self.history_state.reword_position_cache
            && &cache.key.target == commit_id
            && self.commit_reword_position_key().as_ref() == Some(&cache.key)
        {
            return cache.position;
        }
        FirstParentPosition::NotFound
    }

    fn compute_commit_reword_position(
        &self,
        commit_id: &CommitId,
        head: Option<&CommitId>,
    ) -> gitcomet_core::squash::FirstParentPosition {
        use gitcomet_core::squash::FirstParentPosition;
        let Some(head) = head else {
            return FirstParentPosition::NotFound;
        };
        if head == commit_id {
            return FirstParentPosition::Linear { distance: 0 };
        }
        if let Some(index) = self
            .history_state
            .indexed
            .index
            .as_ref()
            .filter(|index| Some(&index.snapshot) == self.history_state.log_snapshot.as_ref())
        {
            return gitcomet_core::squash::first_parent_position_indexed(index, head, commit_id);
        }
        let Loadable::Ready(page) = &self.history_state.log else {
            return FirstParentPosition::NotFound;
        };
        gitcomet_core::squash::first_parent_position(&page.commits, head, commit_id)
    }

    pub(crate) fn set_commit_multi_selection(&mut self, v: CommitMultiSelection) {
        if self.history_state.multi_selection == v {
            return;
        }
        if !Arc::ptr_eq(&self.history_state.multi_selection.commits, &v.commits) {
            self.history_state.selected_ids = Arc::new(v.commits.iter().cloned().collect());
        }
        self.history_state.multi_selection = v;
        self.history_state.selected_commit_rev =
            self.history_state.selected_commit_rev.wrapping_add(1);
    }

    pub(crate) fn set_squash_preview(&mut self, v: Loadable<SquashPreview>) {
        self.history_state.squash_preview = v;
        self.history_state.squash_preview_rev =
            self.history_state.squash_preview_rev.wrapping_add(1);
    }

    pub(crate) fn set_commit_details(&mut self, v: Loadable<Shared<CommitDetails>>) {
        self.history_state.commit_details = v;
        self.history_state.commit_details_rev =
            self.history_state.commit_details_rev.wrapping_add(1);
    }

    /// Invalidates both verdicts and in-flight batches. Trust inputs can change
    /// independently of commit objects, so refreshes must recheck signed commits.
    pub(crate) fn clear_commit_signatures(&mut self) {
        self.history_state.commit_signatures_cancellation.cancel();
        self.history_state.commit_signatures_cancellation = Default::default();
        self.history_state.commit_signatures_requested = Shared::default();
        self.history_state.commit_signatures_attempt_order = Shared::default();
        self.history_state.commit_signatures_visible = Shared::default();
        self.history_state.commit_signatures_queue.clear();
        self.history_state.commit_signatures_in_flight = false;
        self.history_state.commit_signatures_epoch =
            self.history_state.commit_signatures_epoch.wrapping_add(1);
        self.history_state.commit_signatures = Shared::default();
        self.history_state.commit_signatures_rev =
            self.history_state.commit_signatures_rev.wrapping_add(1);
    }

    /// Merges batches from the current verification epoch without dropping
    /// verdicts for other pages or selected commits.
    pub(crate) fn merge_commit_signatures(&mut self, verified: Vec<(CommitId, CommitSignature)>) {
        let updates: Vec<_> = verified
            .into_iter()
            .filter(|(id, signature)| {
                self.history_state.commit_signatures_requested.contains(id)
                    && self.history_state.commit_signatures.get(id) != Some(signature)
            })
            .collect();
        if updates.is_empty() {
            return;
        }
        let map = Arc::make_mut(&mut self.history_state.commit_signatures);
        for (id, signature) in updates {
            map.insert(id, signature);
        }
        self.history_state.commit_signatures_rev =
            self.history_state.commit_signatures_rev.wrapping_add(1);
    }
}

#[cfg(test)]
mod reword_tests;

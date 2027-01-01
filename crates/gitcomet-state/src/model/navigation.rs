//! File browsing and back/forward navigation history.

use super::{Loadable, RangeSelection, RepoId, RepoState};
use gitcomet_core::domain::*;
use gitcomet_core::filesystem::JournalMove;
use rustc_hash::FxHashSet;
use std::path::{Path, PathBuf};
use std::sync::Arc;

// ── File browser ────────────────────────────────────────────────

/// The file preview that was open when the browse point moved, to re-target
/// once the new listing says whether the file exists there.
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct PendingFileBrowserReopen {
    pub path: PathBuf,
    /// `diff_target_rev` at capture time; a later change means the user moved
    /// on and the re-open is dropped.
    pub diff_target_rev: u64,
}

#[derive(Clone, Debug)]
pub struct FileBrowserState {
    pub selection: crate::explorer::Selection,
    pub show_hidden: bool,
    pub show_ignored: bool,
    pub revealed_paths: FxHashSet<PathBuf>,
    /// Entered by "Start file browsing" and left by "Exit file browsing".
    /// Selecting the working-tree row changes the source without exiting.
    pub active: bool,
    pub source: FileSource,
    pub entries: Loadable<Arc<Vec<FileEntry>>>,
    pub expanded_dirs: FxHashSet<Arc<PathBuf>>,
    /// Subtrees to expand after their ignored descendants have been loaded.
    pub pending_recursive_expansions: FxHashSet<PathBuf>,
    pub search_query: String,
    pub file_browser_rev: u64,
    /// The rows on screen are not the current truth: the worktree moved under
    /// a listing nobody is looking at, or the browse point moved and the new
    /// listing is still on its way. Either way the rows stay up rather than
    /// flashing back to "Loading files...".
    pub stale: bool,
    /// `selected_commit_rev` the browse point was last synced to. `None` forces
    /// a sync on the next chance.
    pub followed_selection_rev: Option<u64>,
    pub pending_reopen: Option<PendingFileBrowserReopen>,
}

impl Default for FileBrowserState {
    fn default() -> Self {
        Self {
            selection: crate::explorer::Selection::default(),
            show_hidden: true,
            show_ignored: false,
            revealed_paths: FxHashSet::default(),
            active: false,
            source: FileSource::default(),
            entries: Loadable::NotLoaded,
            expanded_dirs: FxHashSet::default(),
            pending_recursive_expansions: FxHashSet::default(),
            search_query: String::new(),
            file_browser_rev: 0,
            stale: false,
            followed_selection_rev: None,
            pending_reopen: None,
        }
    }
}

impl FileBrowserState {
    pub(crate) fn cancel_pending_expansions(&mut self, path: &std::path::Path) {
        self.pending_recursive_expansions
            .retain(|root| !root.starts_with(path) && !path.starts_with(root));
    }

    pub(crate) fn set_active(&mut self, active: bool) {
        if self.active != active {
            self.active = active;
            self.bump_rev();
        }
    }

    pub fn bump_rev(&mut self) {
        self.file_browser_rev = self.file_browser_rev.wrapping_add(1);
    }

    pub fn needs_load(&self) -> bool {
        self.stale || matches!(self.entries, Loadable::NotLoaded | Loadable::Error(_))
    }
}

// ── Navigation history ──────────────────────────────────────────

/// Maximum number of entries remembered per back/forward navigation stack.
pub const NAV_HISTORY_CAP: usize = 64;

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum ViewNavDir {
    Back,
    Forward,
}

/// One opened file-content view, enough to replay it: the source revision,
/// the path, and where the commit renamed or copied it from, so the replayed
/// diff pairs the two sides again. (Working-tree previews use
/// [`FileSource::WorkingDirectory`].)
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct ViewHistoryEntry {
    pub source: FileSource,
    pub path: PathBuf,
    pub old_path: Option<PathBuf>,
}

/// A snapshot of the main content view for the broad, global navigation history
/// (the mouse back/forward stack). Captures everything that decides what the
/// main pane shows: the diff/file target (`None` = history log view), whether it
/// is a full-content preview, the selected commit, and any active two-point
/// comparison. Replaying a snapshot only restores view/selection state; it never
/// re-runs operations like a checkout.
#[derive(Clone, Debug, Default)]
pub struct MainViewSnapshot {
    pub diff_target: Option<DiffTarget>,
    /// Retained when the status listing goes away: an unstaged deletion names the
    /// index path, while an untracked diff reads the file at its working-tree path.
    pub unstaged_kind: Option<FileStatusKind>,
    pub content_preview: bool,
    /// Whether the file was open in the editor rather than the read-only
    /// content view. Recorded so back/forward can step *into* and *out of* edit
    /// mode: without it, opening the editor on the file already on screen
    /// produced a snapshot identical to the read-only one and deduped away, so
    /// neither direction could cross that boundary.
    pub edit_mode: bool,
    pub selected_commit: Option<CommitId>,
    /// The comparison the details pane is showing, if any. Without this a
    /// back/forward step could neither reproduce a comparison nor leave one:
    /// the comparison view takes precedence over the commit-detail views, so a
    /// snapshot that omitted it would restore a target and selection that the
    /// pane never gets around to showing.
    pub range_selection: Option<RangeSelection>,
    /// The linked-worktree row whose uncommitted changes the details pane is
    /// showing, if any. A third kind of history selection alongside a commit and
    /// a comparison, and mutually exclusive with both -- each setter clears the
    /// others. Without it, selecting a worktree row reads as "selection cleared"
    /// and back/forward can neither leave the row nor return to it.
    pub worktree_selection: Option<PathBuf>,
}

impl PartialEq for MainViewSnapshot {
    fn eq(&self, other: &Self) -> bool {
        let Self {
            diff_target,
            unstaged_kind,
            content_preview,
            edit_mode,
            selected_commit,
            range_selection,
            worktree_selection,
        } = self;
        *diff_target == other.diff_target
            && *unstaged_kind == other.unstaged_kind
            && *content_preview == other.content_preview
            && *edit_mode == other.edit_mode
            && *selected_commit == other.selected_commit
            && RangeSelection::same_optional(
                range_selection.as_ref(),
                other.range_selection.as_ref(),
            )
            && *worktree_selection == other.worktree_selection
    }
}

impl MainViewSnapshot {
    pub(crate) fn live_content_path(&self) -> Option<&Path> {
        match &self.diff_target {
            Some(DiffTarget::WorkingTree {
                path,
                area: DiffArea::Unstaged,
                worktree: None,
                ..
            }) if self.content_preview
                || self.edit_mode
                || matches!(
                    self.unstaged_kind,
                    Some(FileStatusKind::Untracked | FileStatusKind::Added)
                ) =>
            {
                Some(path)
            }
            _ => None,
        }
    }
}

/// Issued in rising order within its stack.
#[derive(Clone, Copy, Debug, Eq, Hash, Ord, PartialEq, PartialOrd)]
pub struct NavEntryId(u64);

/// What became of the entry an id named, as one snapshot of its stack knows it.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum EntryFate {
    /// Still in the stack, retired or not.
    Held,
    /// Rewritten in place: the held entry that continues it.
    Replaced(NavEntryId),
    /// Evicted, truncated after Back, or cleared.
    Dropped,
    /// Newer than this snapshot.
    Unissued,
}

/// A window issues navigation requests in rising order.
#[derive(Clone, Copy, Debug, Eq, Ord, PartialEq, PartialOrd)]
pub struct NavRequestId(pub u64);

/// A window-local place recorded at its position in the store's FIFO.
#[derive(Clone, Copy, Debug, Eq, Hash, Ord, PartialEq, PartialOrd)]
pub struct NavInputId(pub u64);

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum NavigationTarget {
    HistoryRoot,
    HistoryEntry(NavEntryId),
    KeepHistory,
}

impl NavigationTarget {
    /// The target as `repo`'s History holds it now: an entry rewritten in place
    /// since it was named resolves to the rewrite.
    pub(crate) fn followed_in(self, repo: &RepoState) -> Self {
        match self {
            Self::HistoryEntry(id) => match repo.navigation.main_history.fate(id) {
                EntryFate::Replaced(to) => Self::HistoryEntry(to),
                EntryFate::Held | EntryFate::Dropped | EntryFate::Unissued => self,
            },
            Self::HistoryRoot | Self::KeepHistory => self,
        }
    }

    /// Whether this repository's current History can show the exact target.
    pub fn available_in(self, repo: &RepoState) -> bool {
        match self {
            Self::HistoryEntry(id) => repo.navigation.main_history.get(id).is_some_and(|entry| {
                // Linked-file diffs belong to hosted sessions. History owns the repository's
                // own working tree, and can separately select a linked-worktree summary row.
                if entry
                    .diff_target
                    .as_ref()
                    .is_some_and(|diff| diff.worktree().is_some())
                {
                    return false;
                }
                let needs_worktree = matches!(
                    entry.diff_target,
                    Some(
                        DiffTarget::WorkingTree { .. }
                            | DiffTarget::CommitRange {
                                to_commit_id: None,
                                ..
                            }
                    )
                ) || entry
                    .range_selection
                    .as_ref()
                    .is_some_and(|range| range.to.is_none());
                !needs_worktree || repo.worktree_unavailable_reason().is_none()
            }),
            Self::HistoryRoot | Self::KeepHistory => true,
        }
    }
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum NavigationOutcome {
    Applied,
    Declined,
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct NavigationResult {
    pub request: NavRequestId,
    pub outcome: NavigationOutcome,
    pub through_visit: u64,
}

#[derive(Clone, Debug, Eq, PartialEq)]
pub enum NavigationVisitKind {
    History,
    /// The reference requested by the user, including an abbreviated commit ID.
    CommitRevealed(CommitId),
    RepositoryActivated,
    WindowInput(NavInputId),
}

#[derive(Clone, Debug, Eq, PartialEq)]
pub struct NavigationVisit {
    pub seq: u64,
    pub repo_id: RepoId,
    pub lifetime: u64,
    pub entry: Option<NavEntryId>,
    pub kind: NavigationVisitKind,
}

/// Browser-style back/forward stack. `cursor` indexes the currently shown
/// entry.
#[derive(Clone, Debug)]
pub struct NavStack<T> {
    /// Shared with the snapshots cloned from this stack until a navigation
    /// writes it, since every dispatch clones the state.
    entries: Arc<Vec<NavEntry<T>>>,
    pub cursor: usize,
    next_id: u64,
    initial_id: NavEntryId,
    unrecorded_tail: Option<Box<T>>,
}

#[derive(Clone, Debug)]
struct NavEntry<T> {
    id: NavEntryId,
    value: T,
    retired: Option<Retirement>,
    /// The ids this entry continues after rewrites in place, oldest first and at
    /// most [`NAV_HISTORY_CAP`]. Shared, since every dispatch clones the state.
    replaced: Option<Arc<[NavEntryId]>>,
}

impl<T> NavEntry<T> {
    fn replaces(&self, id: NavEntryId) -> bool {
        self.replaced
            .as_deref()
            .is_some_and(|ids| ids.contains(&id))
    }

    /// Hands what this entry continues, and the entry itself, to the one replacing it.
    fn pass_to(self, successor: &mut Option<Arc<[NavEntryId]>>) {
        let ids: Vec<_> = successor
            .as_deref()
            .into_iter()
            .chain(self.replaced.as_deref())
            .flatten()
            .copied()
            .chain([self.id])
            .collect();
        *successor = Some(ids[ids.len().saturating_sub(NAV_HISTORY_CAP)..].into());
    }
}

/// A retired entry comes back only when `restored_by` returns its own file to its path.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
struct Retirement {
    restored_by: Option<JournalMove>,
}

impl<T> Default for NavStack<T> {
    fn default() -> Self {
        Self {
            entries: Arc::default(),
            cursor: 0,
            next_id: 0,
            initial_id: NavEntryId(0),
            unrecorded_tail: None,
        }
    }
}

impl<T: Clone> NavStack<T> {
    pub fn len(&self) -> usize {
        self.entries.len()
    }

    pub fn is_empty(&self) -> bool {
        self.entries.is_empty()
    }

    /// The entries, oldest first.
    pub fn entries(&self) -> impl DoubleEndedIterator<Item = &T> + ExactSizeIterator {
        self.entries.iter().map(|entry| &entry.value)
    }

    #[cfg(test)]
    pub(crate) fn shares_entries_with(&self, other: &Self) -> bool {
        Arc::ptr_eq(&self.entries, &other.entries)
    }

    /// A known move preserves an identity. A removed target stays unavailable when another
    /// file takes its path; only `restored_by`, the inverse of its removal, brings it back.
    pub(crate) fn update_live_entries(
        &mut self,
        restored_by: Option<JournalMove>,
        mut update: impl FnMut(&mut T) -> bool,
    ) {
        for entry in Arc::make_mut(&mut self.entries) {
            if entry.retired.is_none() && !update(&mut entry.value) {
                entry.retired = Some(Retirement { restored_by });
            }
        }
    }

    pub(crate) fn revive(&mut self, restored_by: JournalMove, restored: impl Fn(&T) -> bool) {
        let retirement = Some(Retirement {
            restored_by: Some(restored_by),
        });
        for entry in Arc::make_mut(&mut self.entries) {
            if entry.retired == retirement && restored(&entry.value) {
                entry.retired = None;
            }
        }
    }

    pub(crate) fn current_is_retired(&self) -> bool {
        self.entries
            .get(self.cursor)
            .is_some_and(|entry| entry.retired.is_some())
    }

    /// The entry at the cursor; `None` while the stack is empty.
    pub fn current(&self) -> Option<&T> {
        self.at(self.cursor)
    }

    /// The id of the entry at the cursor, if this position was recorded.
    pub fn current_id(&self) -> Option<NavEntryId> {
        self.entries.get(self.cursor).map(|entry| entry.id)
    }

    fn at(&self, index: usize) -> Option<&T> {
        if index == self.entries.len() {
            self.unrecorded_tail.as_deref()
        } else {
            self.entries.get(index).map(|entry| &entry.value)
        }
    }

    fn index_of(&self, id: NavEntryId) -> Option<usize> {
        self.entries
            .iter()
            .position(|entry| entry.id == id && entry.retired.is_none())
    }

    /// The entry `id` names, while the stack still holds it.
    pub fn get(&self, id: NavEntryId) -> Option<&T> {
        self.at(self.index_of(id)?)
    }

    /// What became of the entry `id` named.
    pub fn fate(&self, id: NavEntryId) -> EntryFate {
        if id.0 >= self.next_id {
            EntryFate::Unissued
        } else if self.entries.iter().any(|entry| entry.id == id) {
            EntryFate::Held
        } else if let Some(entry) = self.entries.iter().find(|entry| entry.replaces(id)) {
            EntryFate::Replaced(entry.id)
        } else {
            EntryFate::Dropped
        }
    }

    fn push(&mut self, entry: T) {
        self.push_replacing(entry, None);
    }

    fn push_replacing(&mut self, entry: T, replaced: Option<Arc<[NavEntryId]>>) {
        Arc::make_mut(&mut self.entries).push(NavEntry {
            id: NavEntryId(self.next_id),
            value: entry,
            retired: None,
            replaced,
        });
        self.next_id += 1;
    }

    /// Drops the forward history, appends `entry`, caps the length and parks
    /// the cursor on it.
    fn branch(&mut self, entry: T) {
        if let Some(tail) = self.unrecorded_tail.take()
            && self.cursor == self.entries.len()
        {
            self.push(*tail);
        }
        Arc::make_mut(&mut self.entries).truncate(self.cursor.saturating_add(1));
        self.push(entry);
        self.bound_tail();
    }

    fn bound_tail(&mut self) {
        if self.entries.len() > NAV_HISTORY_CAP {
            let overflow = self.entries.len() - NAV_HISTORY_CAP;
            Arc::make_mut(&mut self.entries).drain(0..overflow);
        }
        self.cursor = self.entries.len() - 1;
    }

    /// Reset to an empty stack. Used when the repo's history becomes invalid
    /// (full reload / reopen): saved snapshots may reference commits or file
    /// revisions that no longer resolve, so back/forward must start fresh.
    pub fn clear(&mut self) {
        self.entries = Arc::default();
        self.initial_id = NavEntryId(self.next_id);
        self.unrecorded_tail = None;
        self.cursor = 0;
    }

    fn step_index(&self, dir: ViewNavDir) -> Option<usize> {
        let end = self.entries.len() + usize::from(self.unrecorded_tail.is_some());
        let live = |i: &usize| {
            self.entries
                .get(*i)
                .is_none_or(|entry| entry.retired.is_none())
        };
        match dir {
            ViewNavDir::Back => (0..self.cursor.min(end)).rev().find(live),
            ViewNavDir::Forward => (self.cursor.saturating_add(1)..end).find(live),
        }
    }

    pub(crate) fn peek_step(&self, dir: ViewNavDir) -> Option<&T> {
        self.at(self.step_index(dir)?)
    }

    pub fn can_back(&self) -> bool {
        self.step_index(ViewNavDir::Back).is_some()
    }

    pub fn can_forward(&self) -> bool {
        self.step_index(ViewNavDir::Forward).is_some()
    }
}

impl<T: Clone + PartialEq> NavStack<T> {
    /// Record a freshly visited entry. Drops any forward history, dedupes a
    /// repeat of the current entry, and caps the total length. `true` when
    /// the entry is a new step.
    pub fn record(&mut self, entry: T) -> bool {
        if self.current() == Some(&entry) && !self.current_is_retired() {
            return false;
        }
        self.branch(entry);
        true
    }

    /// Keep the stack in sync with the currently displayed `cur` view.
    ///
    /// This is called after every reduce so the cursor never goes stale: when
    /// the view changed since the last entry, a `push` navigation appends it as
    /// a new destination (truncating any forward history), while a non-`push`
    /// (background) change rewrites the *live tail* entry in place — keeping
    /// back/forward consistent without recording a spurious step.
    ///
    /// When the cursor is parked on a historical entry (the user has navigated
    /// Back/Forward and is sitting mid-stack), a non-`push` change must not
    /// touch the saved stack at all: rewriting or truncating it there would
    /// silently drop forward history or corrupt a snapshot the user navigated
    /// to. The next user navigation branches cleanly from the current cursor.
    ///
    /// `true` when a `push` navigation appended a step.
    pub fn reconcile(&mut self, cur: T, push: bool) -> bool {
        if self.current() == Some(&cur) && !(push && self.current_is_retired()) {
            return false;
        }
        if self.entries.is_empty() && self.unrecorded_tail.is_none() {
            self.push(cur);
            self.cursor = 0;
            return push;
        }
        if push {
            self.branch(cur);
            return true;
        }
        // Non-`push` (background) change. Only fold it into the live tail; when
        // parked mid-stack leave saved history untouched.
        if self.at(self.cursor + 1).is_some() {
            return false;
        }
        self.replace_tail(cur);
        false
    }

    /// Rewrites the live tail entry in place; a rewrite that matches the entry
    /// before it removes the tail instead of leaving a duplicate. Either way the
    /// entry that continues the tail records the ids it replaced.
    fn replace_tail(&mut self, entry: T) {
        let entries = Arc::make_mut(&mut self.entries);
        let replaced = match self.unrecorded_tail.take() {
            Some(_) => None,
            None => entries.pop(),
        };
        if self.cursor > 0
            && let Some(previous) = entries.get_mut(self.cursor - 1)
            && previous.retired.is_none()
            && previous.value == entry
        {
            self.cursor -= 1;
            if let Some(replaced) = replaced {
                replaced.pass_to(&mut previous.replaced);
            }
        } else {
            let mut successor = None;
            if let Some(replaced) = replaced {
                replaced.pass_to(&mut successor);
            }
            self.push_replacing(entry, successor);
            self.bound_tail();
        }
    }

    /// Move the cursor one step in `dir` and return the entry to replay, or
    /// `None` if already at the corresponding end.
    pub fn step(&mut self, dir: ViewNavDir) -> Option<T> {
        self.cursor = self.step_index(dir)?;
        self.current().cloned()
    }

    /// Move the cursor onto the entry `id` names and return it to replay, or
    /// `None` when the stack no longer holds it.
    pub fn seek(&mut self, id: NavEntryId) -> Option<T> {
        self.cursor = self.index_of(id)?;
        self.current().cloned()
    }

    /// Align the cursor with an entry restored by a *different* navigation
    /// stack. If `entry` is already present, move the cursor onto it without
    /// mutating the stack; otherwise record it as a fresh entry. Used so the
    /// in-viewer file-version history follows along when the global (mouse)
    /// back/forward navigation lands on a file-content view.
    pub fn seek_or_record(&mut self, entry: T) {
        let found = self
            .entries
            .iter()
            .position(|stored| stored.retired.is_none() && stored.value == entry);
        match found {
            Some(idx) => self.cursor = idx,
            None => {
                self.record(entry);
            }
        }
    }
}

impl NavStack<MainViewSnapshot> {
    pub(crate) fn reconcile_view(
        &mut self,
        view: MainViewSnapshot,
        push: bool,
        reopened_file: bool,
    ) -> bool {
        let kept = self
            .entries
            .get(self.cursor)
            .and_then(|entry| entry.retired)
            .filter(|_| {
                !reopened_file
                    && view.live_content_path().is_some_and(|path| {
                        self.current().and_then(MainViewSnapshot::live_content_path) == Some(path)
                    })
            });
        if kept.is_some() && self.current() == Some(&view) {
            return false;
        }
        let added = self.reconcile(view, push);
        if kept.is_some()
            && let Some(entry) = Arc::make_mut(&mut self.entries).get_mut(self.cursor)
        {
            entry.retired = kept;
        }
        added
    }

    pub(crate) fn reset_on_open(&mut self, first_open: bool) {
        if first_open && self.initial_root().is_some() {
            let entries = Arc::make_mut(&mut self.entries);
            entries.truncate(1);
            entries[0].replaced = None;
            self.unrecorded_tail = None;
            self.cursor = 0;
        } else {
            self.clear();
        }
    }

    fn initial_root(&self) -> Option<NavEntryId> {
        let initial = self.entries.first()?;
        (initial.id == self.initial_id && initial.value == MainViewSnapshot::default())
            .then_some(initial.id)
    }

    pub(crate) fn seek_root(&mut self) -> MainViewSnapshot {
        let root = MainViewSnapshot::default();
        if self.initial_root().is_some() {
            self.cursor = 0;
        } else {
            self.cursor = self.entries.len();
            self.unrecorded_tail = Some(Box::new(root.clone()));
        }
        root
    }
}

impl RepoNavigationState {
    pub fn awaiting_diff_stream(&self) -> bool {
        self.restoring_stream.is_some() && self.restoring_stream == self.history_entry()
    }

    pub fn history_entry(&self) -> Option<NavEntryId> {
        self.main_history.current_id()
    }

    /// Once the initial unrecorded History root has been saved, its exact identity.
    pub fn initial_history_entry(&self) -> Option<NavEntryId> {
        self.main_history.initial_root()
    }
}

/// The navigation state owned by one repository.
#[derive(Clone, Debug, Default)]
pub struct RepoNavigationState {
    /// The displayed editor can outlive its working file; it then has no disk preview to return to.
    pub(crate) removed_live_editor: bool,
    /// An exact restore can select commits beyond the loaded log page. Reloads keep that
    /// selection until the loaded history lists all of it.
    pub(crate) restored_selection_rev: Option<u64>,
    /// The restored diff waits for its own status, commit or comparison list.
    pub(crate) restoring_stream: Option<NavEntryId>,
    /// Commits browsed through the file browser during this session.
    pub browse_history: Vec<CommitId>,
    /// Back/forward history within the file viewer.
    pub view_history: NavStack<ViewHistoryEntry>,
    /// Back/forward history across the entire main content view.
    pub main_history: NavStack<MainViewSnapshot>,
    /// A commit, branch, or tag waiting to be compared with another target.
    pub comparison_mark: Option<ComparisonMark>,
    /// Bumped each time the user asks for the repository's canvas, for the
    /// view already shown too; background changes leave it.
    pub canvas_requests: u64,
}

/// A point marked for comparison via the "Mark for comparison" context-menu
/// action. `commit_id` is the resolved commit (branch/tag tips resolve to their
/// target); `label` is what the menu shows (short sha, branch, or tag name).
#[derive(Clone, Debug, Eq, Hash, PartialEq)]
pub struct ComparisonMark {
    pub commit_id: CommitId,
    pub label: String,
}

impl RepoState {
    pub(crate) fn selected_unstaged_kind(&self) -> Option<FileStatusKind> {
        if self.diff_state.content_preview || self.diff_state.edit_mode {
            return None;
        }
        let target = self.diff_state.diff_target.as_ref()?;
        let DiffTarget::WorkingTree {
            path,
            area: DiffArea::Unstaged,
            worktree: None,
            ..
        } = target
        else {
            return None;
        };
        self.status_entry_for_path(DiffArea::Unstaged, path)
            .map(|file| file.kind)
            .or_else(|| {
                self.navigation
                    .main_history
                    .current()
                    .filter(|entry| entry.diff_target.as_ref() == Some(target))
                    .and_then(|entry| entry.unstaged_kind)
            })
    }

    /// Snapshot the state that decides what the main content pane shows, for the
    /// global back/forward history.
    pub(crate) fn main_view_snapshot(&self) -> MainViewSnapshot {
        MainViewSnapshot {
            diff_target: self.diff_state.diff_target.clone(),
            unstaged_kind: self.selected_unstaged_kind(),
            content_preview: self.diff_state.content_preview,
            edit_mode: self.diff_state.edit_mode,
            selected_commit: self.history_state.selected_commit.clone(),
            range_selection: self.history_state.range_selection.clone(),
            worktree_selection: self.history_state.worktree_selection.clone(),
        }
    }

    /// Whether the current main view equals `other`, compared by borrow so the
    /// nav-history reconcile can skip cloning a `MainViewSnapshot` (which owns a
    /// `PathBuf`) on the common path where the view did not move.
    pub(crate) fn main_view_snapshot_matches(&self, other: &MainViewSnapshot) -> bool {
        let MainViewSnapshot {
            diff_target,
            unstaged_kind: _,
            content_preview,
            edit_mode,
            selected_commit,
            range_selection,
            worktree_selection,
        } = other;
        self.diff_state.diff_target == *diff_target
            && self.diff_state.content_preview == *content_preview
            && self.diff_state.edit_mode == *edit_mode
            && self.history_state.selected_commit == *selected_commit
            && RangeSelection::same_optional(
                self.history_state.range_selection.as_ref(),
                range_selection.as_ref(),
            )
            && self.history_state.worktree_selection == *worktree_selection
    }
}

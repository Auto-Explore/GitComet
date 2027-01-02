//! Memoises the row model every picker builds.
//!
//! `PopoverHost` is an uncached overlay view, so anything that notifies it —
//! most often a hover moving from one row to the next — re-renders the whole
//! popover. Rebuilding every branch label, remote label and metadata line on
//! each of those frames is what made the workspace and branch badge pickers feel
//! sluggish. The rows only change when the data behind them changes, so they are
//! built once per change and reused until then.
//!
//! Going through here also gives a picker one list rather than two: the rows the
//! panel renders and the list the arrow keys walk come out of the same build, so
//! Enter cannot land on a different row than the highlighted one.
//!
//! The cache lives in a `RefCell` because the row builders read the repository
//! out of the host while the cache slot is written, and the pickers reach here
//! from both `&PopoverHost` and `&mut PopoverHost` call sites.
//!
//! **The signature must name every input the rows read.** A missing one shows
//! stale rows with no visible error — the same trap [`super::fingerprint`]
//! documents. Each picker computes its own signature next to the code that reads
//! those inputs, so the two stay in each other's sight.

use super::*;
use rustc_hash::FxHasher;
use std::cell::RefCell;
use std::collections::BTreeSet;
use std::rc::Rc;
use std::time::SystemTime;

/// Relative dates ("3 mins ago") on the branch rows' detail line would make
/// every clock reading a distinct key, so the reading is bucketed: rows rebuild
/// at most once a minute for the sake of their timestamps.
const DATE_BUCKET_SECS: u64 = 60;

/// Which picker a cache slot belongs to. Slots are per-picker already; this only
/// guards against a key being compared across pickers if they ever share one.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub(in crate::view) enum RowsCacheOwner {
    BranchCheckout,
    BranchRefs,
    RemoteBranch,
    Workspace,
    RepoPicker,
    Stash,
    FileHistoryFilePicker,
    FileHistory,
    Submodule,
    Worktree,
    AuthorFilter,
    MergeConflicts,
}

#[derive(Clone, Debug, Eq, PartialEq)]
pub(in crate::view) struct RowsCacheKey {
    owner: RowsCacheOwner,
    /// Digest of every input the picker's rows are built from, computed by the
    /// picker itself with [`signature`]. A `u64` rather than the values because
    /// the inputs are lists — holding them by value would mean cloning every
    /// path, ref name or commit id on every render, which costs more than the
    /// rebuild it is here to save.
    signature: u64,
    query: String,
    order: components::PickerPromptOrder,
    /// Sections folded away while these rows were laid out. Part of the key
    /// because [`get_or_build`] resolves the layout, and a folded section drops
    /// its rows from it.
    collapsed: BTreeSet<gpui::SharedString>,
}

impl RowsCacheKey {
    pub(in crate::view) fn new(owner: RowsCacheOwner, signature: u64, query: &str) -> Self {
        Self {
            owner,
            signature,
            query: query.to_string(),
            order: components::PickerPromptOrder::Relevance,
            collapsed: BTreeSet::new(),
        }
    }

    /// For the one picker that folds sections away. Everything else lays its rows
    /// out with nothing folded.
    pub(in crate::view) fn with_collapsed(
        mut self,
        collapsed: &BTreeSet<gpui::SharedString>,
    ) -> Self {
        self.collapsed = collapsed.clone();
        self
    }

    /// Creation rows depend on the query as well as the repository data.
    pub(in crate::view) fn with_query_dependent_model(mut self) -> Self {
        use std::hash::Hash;
        self.signature = signature(|hasher| {
            self.signature.hash(hasher);
            self.query.hash(hasher);
        });
        self
    }

    pub(in crate::view) fn with_order(mut self, order: components::PickerPromptOrder) -> Self {
        self.order = order;
        self
    }

    fn query(&self) -> &str {
        &self.query
    }

    fn collapsed(&self) -> &BTreeSet<gpui::SharedString> {
        &self.collapsed
    }
}

/// Digests the inputs a picker's rows are built from into one `u64`.
///
/// Every input the build closure reads has to be hashed in here — a missing one
/// leaves the picker showing rows built from data that has since changed, with
/// nothing on screen to say so.
pub(in crate::view) fn signature(inputs: impl FnOnce(&mut FxHasher)) -> u64 {
    use std::hash::Hasher;

    let mut hasher = FxHasher::default();
    inputs(&mut hasher);
    hasher.finish()
}

/// Which arm of a `Loadable` is in hand, for signatures whose rows change shape
/// between "loading" and "ready" (most builders return early on the others).
pub(in crate::view) fn loadable_kind<T>(loadable: &Loadable<T>) -> u8 {
    match loadable {
        Loadable::NotLoaded => 0,
        Loadable::Loading => 1,
        Loadable::Ready(_) => 2,
        Loadable::Error(_) => 3,
    }
}

/// Coarsens a clock reading for signatures whose rows show relative dates, so
/// they rebuild at most once a bucket rather than on every frame.
fn date_bucket(now: SystemTime) -> u64 {
    now.duration_since(SystemTime::UNIX_EPOCH)
        .map(|since| since.as_secs() / DATE_BUCKET_SECS)
        .unwrap_or(0)
}

/// The bucket of the current clock reading.
pub(in crate::view) fn current_date_bucket() -> u64 {
    #[cfg(test)]
    if let Some(held) = HELD_DATE_BUCKET.get() {
        return held;
    }
    date_bucket(SystemTime::now())
}

#[cfg(test)]
thread_local! {
    static HELD_DATE_BUCKET: std::cell::Cell<Option<u64>> = const { std::cell::Cell::new(None) };
}

/// Keeps this thread's bucket still until dropped, so that a test's cached rows
/// do not rebuild when the minute turns.
#[cfg(test)]
pub(in crate::view) struct HeldDateBucket(());

#[cfg(test)]
impl HeldDateBucket {
    pub(in crate::view) fn hold() -> Self {
        HELD_DATE_BUCKET.set(Some(date_bucket(SystemTime::now())));
        Self(())
    }
}

#[cfg(test)]
impl Drop for HeldDateBucket {
    fn drop(&mut self) {
        HELD_DATE_BUCKET.set(None);
    }
}

/// A built row model plus the layout that filtering produced for it.
pub(in crate::view) struct CachedRows<T> {
    /// Rows in pre-filter order, which is the index space `PickerPrompt` reports
    /// back to `on_select` and the one `marked_index` lives in.
    pub(in crate::view) items: Rc<[components::PickerPromptItem]>,
    pub(in crate::view) payloads: Rc<[T]>,
    pub(in crate::view) layout: Rc<components::PickerPromptLayout>,
    pub(in crate::view) marked_index: Option<usize>,
    geometry: RefCell<Option<Rc<components::PickerPromptGeometry>>>,
}

impl<T> CachedRows<T> {
    pub(in crate::view) fn geometry(
        &self,
        ui_scale: crate::ui_scale::UiScale,
    ) -> Rc<components::PickerPromptGeometry> {
        let mut slot = self.geometry.borrow_mut();
        if let Some(geometry) = slot
            .as_ref()
            .filter(|geometry| geometry.ui_scale() == ui_scale)
        {
            return Rc::clone(geometry);
        }
        let geometry = Rc::new(components::PickerPromptGeometry::new(
            &self.items,
            &self.layout,
            ui_scale,
        ));
        *slot = Some(Rc::clone(&geometry));
        geometry
    }

    pub(in crate::view) fn filtered_len(&self) -> usize {
        self.layout.row_count()
    }

    pub(in crate::view) fn filtered_payload(&self, index: usize) -> Option<&T> {
        self.payloads.get(self.layout.original_index(index)?)
    }

    pub(in crate::view) fn position(&self, target: &T) -> Option<usize>
    where
        T: Eq,
    {
        (0..self.filtered_len()).find(|&ix| self.filtered_payload(ix) == Some(target))
    }

    /// Used when there is no repository to build rows from.
    pub(in crate::view) fn empty() -> Rc<Self> {
        Rc::new(Self {
            items: Rc::from(Vec::new()),
            payloads: Rc::from(Vec::new()),
            layout: Rc::new(components::PickerPromptLayout::default()),
            marked_index: None,
            geometry: RefCell::new(None),
        })
    }

    #[cfg(test)]
    pub(in crate::view) fn filtered_payloads(&self) -> Vec<T>
    where
        T: Clone,
    {
        self.layout
            .item_indices
            .iter()
            .filter_map(|ix| self.payloads.get(*ix).cloned())
            .collect()
    }
}

pub(in crate::view) struct RowsCache<T> {
    slot: RefCell<Option<(RowsCacheKey, Rc<CachedRows<T>>)>>,
}

impl<T> Default for RowsCache<T> {
    fn default() -> Self {
        Self {
            slot: RefCell::new(None),
        }
    }
}

impl<T> RowsCache<T> {
    /// Reconcile a keyboard cursor with a refresh of the same search.
    /// Use the payload the user saw, even when filtering had clamped the
    /// cursor. A new row at the old index must never inherit Enter.
    pub(super) fn refreshed_selection(
        &self,
        query: &str,
        index: usize,
        current: impl FnOnce() -> Rc<CachedRows<T>>,
    ) -> Option<usize>
    where
        T: Eq,
    {
        let previous = self
            .slot
            .borrow()
            .as_ref()
            .filter(|(key, _)| key.query == query)
            .map(|(_, rows)| Rc::clone(rows))?;
        let rows = current();
        if Rc::ptr_eq(&previous, &rows) {
            return Some(index);
        }
        let old_index = index.min(previous.filtered_len().saturating_sub(1));
        let target = previous.filtered_payload(old_index)?;
        if rows.filtered_payload(old_index) == Some(target) {
            return Some(old_index);
        }
        rows.position(target)
    }

    /// Observe completed filtering without doing the work being measured.
    pub(in crate::view) fn filtered_len_for_query(&self, query: &str) -> Option<usize> {
        self.slot
            .borrow()
            .as_ref()
            .filter(|(key, _)| key.query == query)
            .map(|(_, rows)| rows.filtered_len())
    }

    /// Drops the cached rows. Called when a picker opens so a stale list cannot
    /// flash before the first rebuild.
    pub(in crate::view) fn clear(&self) {
        self.slot.borrow_mut().take();
    }
}

/// Returns the cached rows for `key`, building them with `build` on a miss.
///
/// `build` receives the clock reading `key` was bucketed from, so the rows and
/// the key agree on what "now" was.
pub(in crate::view) fn get_or_build<T, F>(
    cache: &RowsCache<T>,
    key: RowsCacheKey,
    build: F,
) -> Rc<CachedRows<T>>
where
    F: FnOnce(SystemTime) -> (Vec<components::PickerPromptItem>, Vec<T>, Option<usize>),
{
    if let Some((cached_key, cached)) = cache.slot.borrow().as_ref()
        && *cached_key == key
    {
        return Rc::clone(cached);
    }

    // A query changes only the layout. Retain the immutable row model while
    // the owner and its data signature are unchanged.
    let previous = cache
        .slot
        .borrow()
        .as_ref()
        .filter(|(old, _)| old.owner == key.owner && old.signature == key.signature)
        .map(|(_, rows)| Rc::clone(rows));
    let (items, payloads, marked_index) = if let Some(rows) = previous {
        (
            Rc::clone(&rows.items),
            Rc::clone(&rows.payloads),
            rows.marked_index,
        )
    } else {
        gitcomet_core::history_perf::record(gitcomet_core::history_perf::Work::PickerModelBuild);
        let (items, payloads, marked_index) = build(SystemTime::now());
        (Rc::from(items), Rc::from(payloads), marked_index)
    };
    let layout =
        components::picker_prompt_layout_ordered(&items, key.query(), key.collapsed(), key.order);
    let built = Rc::new(CachedRows {
        items,
        payloads,
        layout: Rc::new(layout),
        marked_index,
        geometry: RefCell::new(None),
    });
    *cache.slot.borrow_mut() = Some((key, Rc::clone(&built)));
    built
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A named revision bump, and the label the assertion reports it under.
    type RevisionBump = (&'static str, fn(&mut RepoState));

    fn repo() -> RepoState {
        let mut repo = RepoState::new_opening(
            RepoId(1),
            gitcomet_core::domain::RepoSpec {
                workdir: std::path::PathBuf::from("/tmp/rows_cache"),
            },
        );
        repo.open = Loadable::Ready(());
        repo.repository_mode = Some(gitcomet_core::domain::RepositoryMode::WorkingTree);
        repo.head_branch = Loadable::Ready("main".to_string());
        repo
    }

    /// Counts builds so the tests can tell a reuse from a rebuild.
    fn build_once(cache: &RowsCache<u8>, key: RowsCacheKey, builds: &std::cell::Cell<usize>) {
        get_or_build(cache, key, |_now| {
            builds.set(builds.get() + 1);
            (
                vec![components::PickerPromptItem::plain("main")],
                vec![0u8],
                None,
            )
        });
    }

    fn worktree_badge_key(repo: &RepoState, query: &str) -> RowsCacheKey {
        RowsCacheKey::new(
            RowsCacheOwner::Workspace,
            worktree_badge_picker::rows_signature(repo),
            query,
        )
    }

    #[test]
    fn an_unchanged_repo_reuses_the_built_rows() {
        let repo = repo();
        let cache = RowsCache::default();
        let builds = std::cell::Cell::new(0);

        build_once(&cache, worktree_badge_key(&repo, ""), &builds);
        build_once(&cache, worktree_badge_key(&repo, ""), &builds);

        assert_eq!(builds.get(), 1, "the second frame must reuse the rows");
        assert_eq!(cache.filtered_len_for_query(""), Some(1));
        assert_eq!(
            cache.filtered_len_for_query("main"),
            None,
            "a witness must not filter a new query"
        );
        cache.clear();
        assert_eq!(cache.filtered_len_for_query(""), None);
    }

    /// An input missing from a signature shows stale rows with no visible error,
    /// so each picker's is checked against the fields its builder reads rather
    /// than trusted. The signatures live beside those builders; these assert they
    /// stayed in step.
    #[test]
    fn every_input_the_branch_rows_read_invalidates_them() {
        let bumps: Vec<RevisionBump> = vec![
            ("head_branch_rev", |repo| {
                repo.head_branch_rev = repo.head_branch_rev.wrapping_add(1)
            }),
            ("branches_rev", |repo| {
                repo.branches_rev = repo.branches_rev.wrapping_add(1)
            }),
            ("remote_branches_rev", |repo| {
                repo.remote_branches_rev = repo.remote_branches_rev.wrapping_add(1)
            }),
            ("ref_metadata_rev", |repo| {
                repo.ref_metadata_rev = repo.ref_metadata_rev.wrapping_add(1)
            }),
        ];

        for (label, bump) in bumps {
            let mut repo = repo();
            let before = branch_picker::rows_signature(&repo);
            bump(&mut repo);
            assert_ne!(
                before,
                branch_picker::rows_signature(&repo),
                "{label} must invalidate the branch rows"
            );
        }
    }

    #[test]
    fn the_worktree_signature_tracks_worktrees_head_and_the_active_workdir() {
        let checks: Vec<RevisionBump> = vec![
            ("worktrees_rev", |repo| {
                repo.worktrees_rev = repo.worktrees_rev.wrapping_add(1)
            }),
            ("head_branch_rev", |repo| {
                repo.head_branch_rev = repo.head_branch_rev.wrapping_add(1)
            }),
            ("workdir", |repo| {
                repo.spec.workdir = std::path::PathBuf::from("/tmp/rows_cache_other")
            }),
            ("open", |repo| repo.open = Loadable::Loading),
        ];

        for (label, bump) in checks {
            let mut repo = repo();
            let before = worktree_badge_picker::rows_signature(&repo);
            bump(&mut repo);
            assert_ne!(
                before,
                worktree_badge_picker::rows_signature(&repo),
                "{label} must invalidate the workspace rows"
            );
        }
    }

    #[test]
    fn typing_relayouts_without_rebuilding_the_rows() {
        let repo = repo();
        let cache = RowsCache::default();
        let builds = std::cell::Cell::new(0);

        build_once(&cache, worktree_badge_key(&repo, ""), &builds);
        build_once(&cache, worktree_badge_key(&repo, "fea"), &builds);

        assert_eq!(builds.get(), 1);
    }

    #[test]
    fn the_branch_signature_buckets_the_clock_so_relative_dates_refresh() {
        // Aligned to a bucket boundary: the split points are fixed, so an
        // arbitrary reading can sit anywhere inside its bucket.
        let now =
            SystemTime::UNIX_EPOCH + std::time::Duration::from_secs(1_000_000 * DATE_BUCKET_SECS);

        assert_eq!(
            date_bucket(now),
            date_bucket(now + std::time::Duration::from_secs(DATE_BUCKET_SECS - 1)),
            "readings inside one bucket must share a key"
        );
        assert_ne!(
            date_bucket(now),
            date_bucket(now + std::time::Duration::from_secs(DATE_BUCKET_SECS)),
            "a new bucket must rebuild the rows so the dates advance"
        );
    }

    #[test]
    fn filtered_payloads_follow_the_layout_order() {
        use super::super::picker_nav::PickerNavRows as _;

        let items = vec![
            components::PickerPromptItem::plain("zulu-a"),
            components::PickerPromptItem::plain("alpha"),
        ];
        let layout = components::picker_prompt_layout(&items, "a");
        let cached = CachedRows {
            items: Rc::from(items),
            payloads: Rc::from(vec![10u8, 20u8]),
            layout: Rc::new(layout),
            marked_index: None,
            geometry: RefCell::new(None),
        };

        // "alpha" matches at index 0 and sorts ahead of "zulu-a"'s later hit, so
        // the payloads come back in render order, not declaration order.
        assert_eq!(Rc::new(cached).to_vec(), vec![20u8, 10u8]);
    }
    #[test]
    fn large_picker_clones_only_the_enter_target() {
        use super::super::picker_nav::{
            PickerNavKeys, PickerNavOutcome, PickerNavRows, handle_picker_nav,
        };
        use std::{cell::Cell, path::PathBuf};
        struct CountedPath(PathBuf, Rc<Cell<usize>>);
        impl Clone for CountedPath {
            fn clone(&self) -> Self {
                self.1.set(self.1.get() + 1);
                Self(self.0.clone(), self.1.clone())
            }
        }
        let clones = Rc::new(Cell::new(0));
        let cache = RowsCache::default();
        let key = RowsCacheKey::new(RowsCacheOwner::FileHistory, 1, "");
        let rows = get_or_build(&cache, key, |_| {
            let (items, paths) = (0..50_000)
                .map(|i| {
                    let name = format!("src/file-{i:05}.rs");
                    let path = CountedPath(PathBuf::from(&name), clones.clone());
                    (components::PickerPromptItem::plain(name), path)
                })
                .unzip();
            (items, paths, None)
        });
        let mut selected = None;
        let down = PickerNavKeys {
            arrow_down: true,
            ..Default::default()
        };
        for _ in 0..100 {
            let list = rows.clone();
            assert!(matches!(
                handle_picker_nav(&down, &mut selected, list.len(), 10),
                PickerNavOutcome::Navigated
            ));
        }
        assert_eq!(selected, Some(99));
        assert_eq!(clones.get(), 0);
        let enter = PickerNavKeys {
            enter: true,
            ..Default::default()
        };
        assert!(matches!(
            handle_picker_nav(&enter, &mut selected, rows.len(), 10),
            PickerNavOutcome::Enter
        ));
        assert_eq!(
            rows.selected(selected).unwrap().0,
            PathBuf::from("src/file-00099.rs")
        );
        assert_eq!(clones.get(), 1);
        assert!(rows.get(rows.len()).is_none());
    }

    #[test]
    fn filtering_shares_models_but_invalidates_geometry_and_data_changes_rebuild() {
        let cache = RowsCache::default();
        let build = |_| {
            (
                vec![
                    components::PickerPromptItem::plain("alpha"),
                    components::PickerPromptItem::plain("beta"),
                ],
                vec![1, 2],
                None,
            )
        };
        let key = |revision, query| RowsCacheKey::new(RowsCacheOwner::FileHistory, revision, query);
        let first = get_or_build(&cache, key(1, ""), build);
        let geometry = first.geometry(100u32.into());
        assert!(Rc::ptr_eq(&geometry, &first.geometry(100u32.into())));
        let filtered = get_or_build(&cache, key(1, "bet"), |_| {
            panic!("typing must reuse the model")
        });
        assert!(Rc::ptr_eq(&first.items, &filtered.items));
        assert!(Rc::ptr_eq(&first.payloads, &filtered.payloads));
        assert!(!Rc::ptr_eq(&first.layout, &filtered.layout));
        assert_eq!(filtered.filtered_payload(0), Some(&2));
        assert!(!Rc::ptr_eq(&geometry, &filtered.geometry(100u32.into())));
        assert!(!Rc::ptr_eq(&geometry, &first.geometry(125u32.into())));
        let changed = get_or_build(&cache, key(2, "bet"), build);
        assert!(!Rc::ptr_eq(&filtered.items, &changed.items));
    }

    #[test]
    fn query_dependent_creation_rows_rebuild() {
        let cache = RowsCache::default();
        let builds = std::cell::Cell::new(0);
        for query in ["new-a", "new-b"] {
            let key = RowsCacheKey::new(RowsCacheOwner::BranchCheckout, 1, query)
                .with_query_dependent_model();
            build_once(&cache, key, &builds);
        }
        assert_eq!(builds.get(), 2);
    }
}

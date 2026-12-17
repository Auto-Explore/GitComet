use super::branch_sidebar::{self, BranchSidebarRow};
use super::caches::{
    BranchSidebarCache, BranchSidebarFingerprint, branch_sidebar_cache_lookup,
    branch_sidebar_cache_lookup_by_cached_source, branch_sidebar_cache_lookup_by_source,
    branch_sidebar_cache_store,
};
use super::sidebar_details::{DetailLine, DetailsInput, WorktreeFacts, item_details};
use super::sidebar_search::SidebarSearch;
use super::worktree_checkouts::WorktreeCheckouts;
use super::*;
use gitcomet_core::text_search::TextSearchOptions;
use gitcomet_extension_api::{
    BranchRowKey, BranchRowOverride, BuiltinRowKey, BuiltinSection, SidebarOverrides,
    SidebarPlacement, SidebarRow, SidebarRowOverride, SidebarSectionRows,
};
use gitcomet_state::model::SidebarDataRequest;
use rustc_hash::{FxHashMap, FxHasher};
use std::collections::{BTreeMap, BTreeSet};
use std::hash::{Hash, Hasher};
use std::path::PathBuf;
use std::rc::Rc;
use std::sync::Arc;

#[derive(Clone, Debug, Default, Eq, PartialEq)]
pub(in crate::view) struct WorktreeBadgeIndex {
    checkouts: Arc<WorktreeCheckouts>,
    sync_by_branch: Arc<FxHashMap<String, branch_sidebar::SidebarSyncMarks>>,
    active_fingerprint: (usize, u64),
}

impl WorktreeBadgeIndex {
    fn for_state(repo: &RepoState, open_repos: &[RepoState]) -> Self {
        let checkouts = WorktreeCheckouts::new(repo, open_repos);
        let active_paths = &checkouts.active;
        let mut badges = active_paths.iter().collect::<Vec<_>>();
        badges.sort_unstable();
        let mut hasher = FxHasher::default();
        badges.len().hash(&mut hasher);
        for (branch, path) in &badges {
            branch.hash(&mut hasher);
            path.hash(&mut hasher);
        }
        let active_fingerprint = (badges.len(), hasher.finish());
        let listed_paths = &checkouts.elsewhere;
        let mut sync_by_branch = FxHashMap::default();
        if (!listed_paths.is_empty() || !active_paths.is_empty())
            && let Some(branches) = repo.branches.ready()
        {
            for branch in branches.iter() {
                if listed_paths.contains_key(&branch.name)
                    || active_paths.contains_key(&branch.name)
                {
                    sync_by_branch.insert(
                        branch.name.clone(),
                        branch_sidebar::branch_sidebar_sync_marks(branch),
                    );
                }
            }
        }
        Self {
            checkouts: Arc::new(checkouts),
            sync_by_branch: Arc::new(sync_by_branch),
            active_fingerprint,
        }
    }

    pub(in crate::view) fn sync_marks(
        &self,
        branch: &str,
    ) -> Option<branch_sidebar::SidebarSyncMarks> {
        self.sync_by_branch.get(branch).copied()
    }

    pub(in crate::view) fn listed_path(&self, branch: &str) -> Option<&PathBuf> {
        self.checkouts.elsewhere.get(branch)
    }

    pub(in crate::view) fn active_path(&self, branch: &str) -> Option<&PathBuf> {
        self.checkouts.active.get(branch)
    }
}

#[derive(Clone)]
pub(in crate::view) struct SidebarPresentation {
    /// The flattened list already has a vector buffer. Share it directly
    /// so opening an item never copies the entire buffer into a boxed slice.
    pub(in crate::view) rows: Rc<Vec<BranchSidebarRow>>,
    pub(in crate::view) worktree_badges: WorktreeBadgeIndex,
    pub(in crate::view) sync_column: SyncColumn,
    pub(in crate::view) pins: Rc<[BranchSidebarRow]>,
    pub(in crate::view) structure: Rc<super::sidebar_sticky::SidebarStructure>,
    pub(in crate::view) search: Rc<SidebarSearch>,
    pub(in crate::view) match_count: usize,
    pub(in crate::view) row_keys: Rc<[SharedString]>,
    pub(in crate::view) heights: Rc<[branch_sidebar::RowHeight]>,
}

#[derive(Default)]
pub(in crate::view) struct SidebarPresentationCache {
    branch_rows: Option<BranchSidebarCache>,
    tag_rows: branch_sidebar::SortedTagRows,
    worktree_badges: Option<WorktreeBadgeCache>,
    search: Option<Rc<SidebarSearch>>,
    search_folds: BTreeSet<String>,
    // Pin/collapse mutations explicitly invalidate this view-owned cache.
    // Comparing entire pin sets here would make every scroll frame O(pins).
    projection: Option<SidebarProjection>,
    contributed: Option<ContributedSplice>,
    /// Whether `branch_rows` was built for the rail's flyout, which ignores
    /// section folds.
    flyout_tree: bool,
    /// The hidden sections `branch_rows` was built without.
    hidden_sections: Arc<BTreeSet<String>>,
    /// `projection`'s rows with the open details put in.
    detailed: Option<DetailedRows>,
}

/// A presentation with item details inserted, and what it was built from.
struct DetailedRows {
    base_rows: Rc<Vec<BranchSidebarRow>>,
    /// The open set's revision.
    revision: u64,
    status_revs: (u64, u64),
    worktrees: Vec<(usize, WorktreeFacts)>,
    presentation: SidebarPresentation,
}

impl DetailedRows {
    fn worktrees_match(
        &self,
        checkouts: &WorktreeCheckouts,
        status_revs: (u64, u64),
        facts: impl Fn(usize) -> Option<WorktreeFacts>,
    ) -> bool {
        let previous = self.presentation.worktree_badges.checkouts.as_ref();
        if std::ptr::eq(previous, checkouts) && self.status_revs == status_revs {
            return true;
        }
        // Branch actions depend on checkouts elsewhere. Worktree details
        // also depend on activity and dirty state, but only for open rows.
        previous.elsewhere == checkouts.elsewhere
            && self
                .worktrees
                .iter()
                .all(|(ix, previous)| facts(*ix).as_ref() == Some(previous))
    }
}

/// Extension sections and changes for the active repository. `revision`
/// changes with every rebuild of either, so a spliced tree is reused until
/// then.
#[derive(Clone, Copy)]
pub(in crate::view) struct ContributedSections<'a> {
    pub(in crate::view) revision: u64,
    pub(in crate::view) sections: &'a [SidebarSectionRows],
    /// Sections drawn in a built-in section's place, by index into `sections`.
    pub(in crate::view) replacing: &'a [(BuiltinSection, usize)],
    pub(in crate::view) overrides: &'a SidebarOverrides,
}

impl ContributedSections<'_> {
    fn is_empty(&self) -> bool {
        self.sections.is_empty() && self.overrides.is_empty()
    }

    fn hides(&self, row: &BranchSidebarRow) -> bool {
        match row {
            BranchSidebarRow::Branch { target, .. } => matches!(
                self.overrides.branches.get(&branch_row_key(target)),
                Some(BranchRowOverride::Hide)
            ),
            _ => builtin_row_key(row).is_some_and(|key| {
                matches!(
                    self.overrides.rows.get(&key),
                    Some(SidebarRowOverride::Hide)
                )
            }),
        }
    }
}

struct ContributedSplice {
    tree: Rc<[BranchSidebarRow]>,
    pins: Rc<[BranchSidebarRow]>,
    revision: u64,
    searching: bool,
    rows: Rc<[BranchSidebarRow]>,
    shown_pins: Rc<[BranchSidebarRow]>,
}

/// The key extensions change a built-in row by; `None` for headers,
/// placeholders, branches and contributed rows.
pub(in crate::view) fn builtin_row_key(row: &BranchSidebarRow) -> Option<BuiltinRowKey> {
    Some(match row {
        BranchSidebarRow::WorktreeItem { path, .. } => BuiltinRowKey::Worktree(path.clone()),
        BranchSidebarRow::StashItem { stash, .. } => BuiltinRowKey::Stash(stash.key.id.clone()),
        BranchSidebarRow::TagItem { name, .. } => BuiltinRowKey::Tag(name.to_string()),
        BranchSidebarRow::SubmoduleItem { path, .. } => BuiltinRowKey::Submodule(path.clone()),
        BranchSidebarRow::AnnexRepositoryItem { uuid, .. } => {
            BuiltinRowKey::Annex(uuid.to_string())
        }
        _ => return None,
    })
}

pub(in crate::view) fn branch_row_key(target: &branch_sidebar::BranchMenuTarget) -> BranchRowKey {
    match target {
        branch_sidebar::BranchMenuTarget::Local { name } => BranchRowKey::Local(name.to_string()),
        branch_sidebar::BranchMenuTarget::Remote { remote, branch } => BranchRowKey::Remote {
            remote: remote.to_string(),
            branch: branch.to_string(),
        },
    }
}

pub(super) fn row_replacement(
    overrides: &SidebarOverrides,
    row: &BranchSidebarRow,
) -> Option<SidebarRow> {
    match row {
        BranchSidebarRow::Branch { target, .. } => {
            match overrides.branches.get(&branch_row_key(target))? {
                BranchRowOverride::Replace(line) => Some(SidebarRow::from((**line).clone())),
                _ => None,
            }
        }
        _ => match overrides.rows.get(&builtin_row_key(row)?)? {
            SidebarRowOverride::Replace(replacement) => Some((**replacement).clone()),
            _ => None,
        },
    }
}

struct SidebarProjection {
    tree: Rc<[BranchSidebarRow]>,
    pins: Rc<[BranchSidebarRow]>,
    scope: Option<String>,
    presentation: SidebarPresentation,
}

impl SidebarPresentationCache {
    pub(in crate::view) fn invalidate_tree(&mut self) {
        self.branch_rows = None;
        self.projection = None;
        self.contributed = None;
        self.detailed = None;
    }

    pub(in crate::view) fn change_search_folds(
        &mut self,
        change: impl FnOnce(&mut BTreeSet<String>),
    ) {
        change(&mut self.search_folds);
        self.projection = None;
    }

    pub(in crate::view) fn clear_search_folds(&mut self) {
        if !self.search_folds.is_empty() {
            self.change_search_folds(BTreeSet::clear);
        }
    }

    pub(in crate::view) fn active_worktree_badges_fingerprint(
        &mut self,
        repo: Option<&RepoState>,
        repos: &[RepoState],
    ) -> (usize, u64) {
        let Some(repo) = repo else {
            return (0, 0);
        };
        worktree_badges_cached(&mut self.worktree_badges, repo, repos).active_fingerprint
    }
}

struct OpenWorktreeSource {
    path: PathBuf,
    parked: bool,
    repository_mode: Option<gitcomet_core::domain::RepositoryMode>,
    head: Loadable<String>,
    detached: Option<CommitId>,
}

struct WorktreeBadgeCache {
    repo_id: RepoId,
    branches_rev: u64,
    worktrees: Option<Arc<Vec<gitcomet_core::domain::Worktree>>>,
    open_repos: Vec<OpenWorktreeSource>,
    index: WorktreeBadgeIndex,
}

impl WorktreeBadgeCache {
    fn matches(&self, repo: &RepoState, open_repos: &[RepoState]) -> bool {
        let same_worktrees = match (&self.worktrees, &repo.worktrees) {
            (Some(cached), Loadable::Ready(current)) => Arc::ptr_eq(cached, current),
            (None, Loadable::NotLoaded | Loadable::Loading | Loadable::Error(_)) => true,
            _ => false,
        };
        self.repo_id == repo.id
            && self.branches_rev == repo.branches_rev
            && same_worktrees
            && self.open_repos.len() == open_repos.len()
            && self
                .open_repos
                .iter()
                .zip(open_repos)
                .all(|(cached, current)| {
                    cached.path == current.spec.workdir
                        && cached.parked == current.is_backend_parked()
                        && cached.repository_mode == current.repository_mode
                        && cached.head == current.head_branch
                        && cached.detached == current.detached_head_commit
                })
    }
}

fn worktree_badges_cached(
    cache: &mut Option<WorktreeBadgeCache>,
    repo: &RepoState,
    open_repos: &[RepoState],
) -> WorktreeBadgeIndex {
    if let Some(cached) = cache
        .as_ref()
        .filter(|cached| cached.matches(repo, open_repos))
    {
        return cached.index.clone();
    }
    let index = WorktreeBadgeIndex::for_state(repo, open_repos);
    *cache = Some(WorktreeBadgeCache {
        repo_id: repo.id,
        branches_rev: repo.branches_rev,
        worktrees: match &repo.worktrees {
            Loadable::Ready(worktrees) => Some(Arc::clone(worktrees)),
            _ => None,
        },
        open_repos: open_repos
            .iter()
            .map(|repo| OpenWorktreeSource {
                parked: repo.is_backend_parked(),
                path: repo.spec.workdir.clone(),
                repository_mode: repo.repository_mode,
                head: repo.head_branch.clone(),
                detached: repo.detached_head_commit.clone(),
            })
            .collect(),
        index: index.clone(),
    });
    index
}

/// The folds the list honours under `query`: none while a search is live,
/// which looks inside every folder and section without changing what is saved.
pub(in crate::view) fn effective_folds<'a>(
    collapsed_items: &'a BTreeSet<String>,
    query: &str,
) -> &'a BTreeSet<String> {
    static NONE: BTreeSet<String> = BTreeSet::new();
    if query.trim().is_empty() {
        collapsed_items
    } else {
        &NONE
    }
}

#[derive(Clone, Copy, Debug, Default, Eq, PartialEq)]
pub(in crate::view) struct SidebarRequestFingerprint {
    active_repo_id: Option<RepoId>,
    request: Option<SidebarDataRequest>,
}

pub(in crate::view) fn active_sidebar_data_request(
    state: &AppState,
    collapsed_items_by_repo: &BTreeMap<PathBuf, BTreeSet<String>>,
    hidden_sections: &BTreeSet<String>,
    expanded_visible: bool,
    branch_filter: &str,
) -> Option<(RepoId, SidebarDataRequest)> {
    let repo_id = state.active_repo?;
    let repo = state.repos.iter().find(|repo| repo.id == repo_id)?;
    let empty = BTreeSet::new();
    let collapsed_items = collapsed_items_by_repo
        .get(&repo.spec.workdir)
        .unwrap_or(&empty);
    // The expanded sidebar shows a section unless it is folded, and a search
    // shows them all; the rail goes by its own keys. A hidden section is in
    // neither, so nothing loads for it.
    let shown = |section_key: &str| {
        if hidden_sections.contains(section_key) {
            false
        } else if expanded_visible {
            !branch_sidebar::is_section_folded(
                effective_folds(collapsed_items, branch_filter),
                section_key,
            )
        } else {
            !branch_sidebar::is_collapsed(collapsed_items, section_key)
        }
    };
    Some((
        repo_id,
        SidebarDataRequest {
            // Branch rows badge their worktrees whether or not the section shows.
            worktrees: true,
            submodules: shown(branch_sidebar::submodules_section_storage_key()),
            stashes: shown(branch_sidebar::stash_section_storage_key()),
            tags: shown(branch_sidebar::tags_section_storage_key()),
        },
    ))
}

pub(in crate::view) fn sidebar_request_fingerprint(
    state: &AppState,
    collapsed_items_by_repo: &BTreeMap<PathBuf, BTreeSet<String>>,
    hidden_sections: &BTreeSet<String>,
    expanded_visible: bool,
    branch_filter: &str,
) -> SidebarRequestFingerprint {
    let (active_repo_id, request) = active_sidebar_data_request(
        state,
        collapsed_items_by_repo,
        hidden_sections,
        expanded_visible,
        branch_filter,
    )
    .map_or((state.active_repo, None), |(repo_id, request)| {
        (Some(repo_id), Some(request))
    });
    SidebarRequestFingerprint {
        active_repo_id,
        request,
    }
}

#[cfg(test)]
pub(in crate::view) fn build_sidebar_presentation(
    cache: &mut SidebarPresentationCache,
    state: &AppState,
    collapsed_items_by_repo: &BTreeMap<PathBuf, BTreeSet<String>>,
    pinned_branches_by_repo: &BTreeMap<PathBuf, BTreeSet<String>>,
    branch_filter: &str,
) -> Option<SidebarPresentation> {
    build_sidebar_presentation_scoped(
        cache,
        state,
        collapsed_items_by_repo,
        pinned_branches_by_repo,
        &Arc::default(),
        branch_filter,
        TextSearchOptions::default(),
        None,
        None,
    )
}

/// The list without item details.
#[cfg(test)]
pub(in crate::view) fn build_sidebar_presentation_scoped(
    cache: &mut SidebarPresentationCache,
    state: &AppState,
    collapsed_items_by_repo: &BTreeMap<PathBuf, BTreeSet<String>>,
    pinned_branches_by_repo: &BTreeMap<PathBuf, BTreeSet<String>>,
    hidden_sections: &Arc<BTreeSet<String>>,
    branch_filter: &str,
    options: TextSearchOptions,
    scope: Option<&str>,
    contributed: Option<ContributedSections<'_>>,
) -> Option<SidebarPresentation> {
    build_sidebar_presentation_with_details(
        cache,
        state,
        collapsed_items_by_repo,
        pinned_branches_by_repo,
        hidden_sections,
        branch_filter,
        options,
        scope,
        contributed,
        None,
    )
}

/// The list, with `details` inserted under their open items.
#[allow(clippy::too_many_arguments)]
pub(in crate::view) fn build_sidebar_presentation_with_details(
    cache: &mut SidebarPresentationCache,
    state: &AppState,
    collapsed_items_by_repo: &BTreeMap<PathBuf, BTreeSet<String>>,
    pinned_branches_by_repo: &BTreeMap<PathBuf, BTreeSet<String>>,
    hidden_sections: &Arc<BTreeSet<String>>,
    branch_filter: &str,
    options: TextSearchOptions,
    scope: Option<&str>,
    contributed: Option<ContributedSections<'_>>,
    details: Option<DetailsInput<'_>>,
) -> Option<SidebarPresentation> {
    // Every cached list below was built without the sections hidden then.
    if cache.hidden_sections != *hidden_sections {
        cache.branch_rows = None;
        cache.hidden_sections = Arc::clone(hidden_sections);
    }
    if !cache.search.as_ref().is_some_and(|search| {
        search.query == branch_filter.trim() && search.matcher.options() == options
    }) {
        cache.clear_search_folds();
        let search = Rc::new(SidebarSearch::new(branch_filter, options));
        if cache
            .search
            .as_ref()
            .is_none_or(|old| old.matcher.is_empty() != search.matcher.is_empty())
        {
            cache.branch_rows = None;
        }
        cache.search = Some(search);
    }
    let search = Rc::clone(cache.search.as_ref().unwrap());
    let repo_id = state.active_repo?;
    let repo = state.repos.iter().find(|repo| repo.id == repo_id)?;
    let empty = BTreeSet::new();
    let collapsed_items = collapsed_items_by_repo
        .get(&repo.spec.workdir)
        .unwrap_or(&empty);
    let pinned_branches = pinned_branches_by_repo
        .get(&repo.spec.workdir)
        .unwrap_or(&empty);

    let collapsed_items = effective_folds(collapsed_items, &search.query);
    // The flyout shows a section's rows even when the sidebar has it folded.
    // With nothing folded both trees are the same, and one cached tree serves.
    let flyout = scope.is_some() && branch_sidebar::any_section_folded(collapsed_items);
    if cache.flyout_tree != flyout {
        cache.flyout_tree = flyout;
        cache.branch_rows = None;
    }
    let tree = branch_sidebar_rows_cached(
        &mut cache.branch_rows,
        &mut cache.tag_rows,
        repo,
        collapsed_items,
        hidden_sections,
        flyout,
    );
    let contributed = contributed.filter(|contributed| !contributed.is_empty());
    // The base tree already tracks content, including identical repo refreshes.
    // Its identity also tells us whether the unfiltered pinned rows can be reused.
    let raw_pins = cache
        .contributed
        .as_ref()
        .filter(|cached| Rc::ptr_eq(&cached.tree, &tree))
        .map(|cached| Rc::clone(&cached.pins))
        .or_else(|| {
            cache
                .projection
                .as_ref()
                .filter(|cached| Rc::ptr_eq(&cached.tree, &tree))
                .map(|cached| Rc::clone(&cached.pins))
        })
        .unwrap_or_else(|| {
            branch_sidebar::expanded_pinned_rows(repo, pinned_branches, collapsed_items).into()
        });
    let (tree, raw_pins) = match contributed {
        Some(contributed) => spliced_tree_cached(
            &mut cache.contributed,
            tree,
            raw_pins,
            contributed,
            collapsed_items,
            hidden_sections,
            !search.matcher.is_empty(),
            flyout,
        ),
        None => (tree, raw_pins),
    };
    let badges = worktree_badges_cached(&mut cache.worktree_badges, repo, state.repos.as_slice());
    let base = match &mut cache.projection {
        Some(cached)
            if Rc::ptr_eq(&tree, &cached.tree)
                && Rc::ptr_eq(&raw_pins, &cached.pins)
                && Rc::ptr_eq(&search, &cached.presentation.search)
                && cached.scope.as_deref() == scope
                && search.same_worktree_matches(
                    &cached.presentation.worktree_badges.checkouts,
                    &badges.checkouts,
                ) =>
        {
            if !Arc::ptr_eq(
                &cached.presentation.worktree_badges.checkouts,
                &badges.checkouts,
            ) {
                cached.presentation.worktree_badges = badges;
            }
            cached.presentation.clone()
        }
        _ => {
            let presentation = project_rows(
                &tree,
                &raw_pins,
                search,
                &cache.search_folds,
                scope,
                hidden_sections,
                badges,
            );
            cache.projection = Some(SidebarProjection {
                tree,
                pins: raw_pins,
                scope: scope.map(str::to_owned),
                presentation: presentation.clone(),
            });
            presentation
        }
    };
    if scope.is_some() {
        return Some(base);
    }
    let Some(open) = details else {
        cache.detailed = None;
        return Some(base);
    };
    Some(with_open_details(
        &mut cache.detailed,
        base,
        repo,
        open,
        contributed.map(|sections| sections.overrides),
    ))
}

fn with_open_details(
    cache: &mut Option<DetailedRows>,
    base: SidebarPresentation,
    repo: &RepoState,
    open: DetailsInput<'_>,
    overrides: Option<&SidebarOverrides>,
) -> SidebarPresentation {
    let status_revs = (repo.status_cache_rev(), repo.worktree_dirty_rev);
    let checkouts = &base.worktree_badges.checkouts;
    let facts = |ix| WorktreeFacts::for_row(repo, checkouts, &base.rows[ix]);
    if let Some(cached) = cache
        && cached.revision == open.revision
        && Rc::ptr_eq(&cached.base_rows, &base.rows)
        && cached.worktrees_match(checkouts, status_revs, facts)
    {
        cached.status_revs = status_revs;
        cached.presentation.worktree_badges = base.worktree_badges;
        return cached.presentation.clone();
    }

    let mut worktrees = Vec::new();
    let opened = base
        .row_keys
        .iter()
        .enumerate()
        .filter(|(_, key)| open.rows.contains_key(*key))
        .filter_map(|(ix, _)| {
            let item = &base.rows[ix];
            if overrides.is_some_and(|overrides| row_replacement(overrides, item).is_some()) {
                return None;
            }
            let worktree = facts(ix);
            let lines = item_details(repo, item, worktree.as_ref(), checkouts)?;
            if let Some(worktree) = worktree {
                worktrees.push((ix, worktree));
            }
            Some((ix, lines))
        })
        .collect();
    let presentation = insert_details(&base, opened);
    *cache = Some(DetailedRows {
        base_rows: Rc::clone(&base.rows),
        revision: open.revision,
        status_revs,
        worktrees,
        presentation: presentation.clone(),
    });
    presentation
}

fn insert_details(
    base: &SidebarPresentation,
    opened: Vec<(usize, Rc<[DetailLine]>)>,
) -> SidebarPresentation {
    if opened.is_empty() {
        return base.clone();
    }
    let len = base.rows.len() + opened.len();
    let mut rows = Vec::with_capacity(len);
    let mut row_keys = Vec::with_capacity(len);
    let mut heights = Vec::with_capacity(len);
    let mut pin_count = base.pins.len();
    let mut start = 0;
    for (ix, lines) in opened {
        rows.extend_from_slice(&base.rows[start..=ix]);
        row_keys.extend_from_slice(&base.row_keys[start..=ix]);
        heights.extend_from_slice(&base.heights[start..=ix]);
        let row = BranchSidebarRow::ItemDetails { lines };
        heights.push(row.height());
        rows.push(row);
        row_keys.push(format!("details:{}", base.row_keys[ix]).into());
        if ix < base.pins.len() {
            pin_count += 1;
        }
        start = ix + 1;
    }
    rows.extend_from_slice(&base.rows[start..]);
    row_keys.extend_from_slice(&base.row_keys[start..]);
    heights.extend_from_slice(&base.heights[start..]);
    let rows = Rc::new(rows);
    SidebarPresentation {
        pins: if pin_count == base.pins.len() {
            Rc::clone(&base.pins)
        } else {
            rows[..pin_count].into()
        },
        structure: Rc::new(super::sidebar_sticky::SidebarStructure::with_pins(
            &rows, pin_count,
        )),
        rows,
        row_keys: row_keys.into(),
        heights: heights.into(),
        ..base.clone()
    }
}

#[derive(Clone, Copy, Default)]
pub(in crate::view) struct SyncColumn {
    pub(in crate::view) single_digits: u32,
    pub(in crate::view) paired_digits: u32,
    pub(in crate::view) has_icon: bool,
}

impl SyncColumn {
    fn include(&mut self, marks: branch_sidebar::SidebarSyncMarks) {
        use branch_sidebar::SidebarUpstream;
        match marks {
            (Some(ahead), Some(behind), _) => {
                let digits = ahead.ilog10() + behind.ilog10() + 2;
                self.paired_digits = self.paired_digits.max(digits);
            }
            (Some(count), None, _) | (None, Some(count), _) => {
                self.single_digits = self.single_digits.max(count.ilog10() + 1);
            }
            (None, None, SidebarUpstream::Gone | SidebarUpstream::Unlinked) => self.has_icon = true,
            _ => {}
        }
    }
}

/// The searched tree and pins as the list's rows: pins first, a gap before
/// each section, a key and a height for every row.
fn project_rows(
    tree: &Rc<[BranchSidebarRow]>,
    raw_pins: &Rc<[BranchSidebarRow]>,
    search: Rc<SidebarSearch>,
    search_folds: &BTreeSet<String>,
    scope: Option<&str>,
    hidden_sections: &BTreeSet<String>,
    badges: WorktreeBadgeIndex,
) -> SidebarPresentation {
    let mut pins = search.project(raw_pins);
    let mut rows = search.project_tree(tree, &badges.checkouts);
    if let Some(scope) = scope {
        pins.retain(|row| match row {
            BranchSidebarRow::Branch { section, .. }
            | BranchSidebarRow::GroupHeader { section, .. } => match section {
                branch_sidebar::BranchSection::Local => {
                    scope == branch_sidebar::local_section_storage_key()
                }
                branch_sidebar::BranchSection::Remote => {
                    scope == branch_sidebar::remote_section_storage_key()
                }
            },
            _ => false,
        });
        rows = rows
            .iter()
            .position(|row| super::sidebar_sticky::header_key(row).is_some_and(|key| key == scope))
            .map(|start| {
                let end = rows[start + 1..]
                    .iter()
                    .position(|row| {
                        super::sidebar_sticky::header_key(row)
                            .is_some_and(|key| branch_sidebar::is_top_level_collapse_key(key))
                    })
                    .map_or(rows.len(), |end| start + 1 + end);
                rows[start + 1..end].to_vec()
            })
            .unwrap_or_default();
    }
    let match_count = pins
        .iter()
        .chain(&rows)
        .filter(|row| row.searchable())
        .count();
    if !search_folds.is_empty() {
        SidebarSearch::fold_results(&mut pins, search_folds);
        SidebarSearch::fold_results(&mut rows, search_folds);
    }
    let pins: Rc<[BranchSidebarRow]> = pins.into();
    let is_section = |row: &BranchSidebarRow| {
        super::sidebar_sticky::header_key(row)
            .is_some_and(|key| branch_sidebar::is_top_level_collapse_key(key))
    };
    let spacers = rows.iter().filter(|row| is_section(row)).count();
    let mut combined = Vec::with_capacity(pins.len() + rows.len() + spacers);
    combined.extend_from_slice(&pins);
    for row in rows {
        if scope.is_none()
            && is_section(&row)
            && combined.last().is_some_and(|last| !is_section(last))
        {
            combined.push(BranchSidebarRow::SectionSpacer);
        }
        combined.push(row);
    }
    // With every section hidden the list says so and offers the way back.
    if scope.is_none() && !hidden_sections.is_empty() && !tree.iter().any(is_section) {
        combined.push(BranchSidebarRow::EmptyCard {
            section: branch_sidebar::EmptySection::AllHidden,
        });
    }
    let rows = Rc::new(combined);
    let structure = Rc::new(super::sidebar_sticky::SidebarStructure::with_pins(
        &rows,
        pins.len(),
    ));
    let mut pin_root = String::new();
    let mut row_keys = Vec::<SharedString>::with_capacity(rows.len());
    let mut sync_column = SyncColumn::default();
    for (ix, row) in rows.iter().enumerate() {
        match row {
            BranchSidebarRow::Branch {
                divergence_ahead,
                divergence_behind,
                upstream,
                ..
            } => {
                sync_column.include((*divergence_ahead, *divergence_behind, *upstream));
            }
            BranchSidebarRow::WorktreeItem {
                branch: Some(name),
                detached: false,
                ..
            } => {
                if let Some(marks) = badges.sync_marks(name) {
                    sync_column.include(marks);
                }
            }
            _ => {}
        }
        let key = match row {
            BranchSidebarRow::SectionSpacer => {
                let next = rows.get(ix + 1).map(super::sidebar_sticky::row_key);
                format!("gap:{}", next.unwrap_or_default()).into()
            }
            _ => {
                let key = super::sidebar_sticky::row_key(row);
                if ix < pins.len() {
                    if matches!(
                        row,
                        BranchSidebarRow::Branch { depth: 0, .. }
                            | BranchSidebarRow::GroupHeader { depth: 0, .. }
                    ) {
                        pin_root = key.to_string();
                    }
                    format!("pin:{}:{pin_root}:{key}", pin_root.len()).into()
                } else {
                    format!("tree:{key}").into()
                }
            }
        };
        row_keys.push(key);
    }
    let row_keys: Rc<[SharedString]> = row_keys.into();
    // Extensions' rows and decorations stay one line, so no override
    // changes a height.
    let heights = rows.iter().map(BranchSidebarRow::height).collect();
    SidebarPresentation {
        rows,
        pins,
        structure,
        row_keys,
        search,
        match_count,
        worktree_badges: badges,
        sync_column,
        heights,
    }
}

/// The tree and pins with extension sections placed and hidden rows gone.
fn spliced_tree_cached(
    cache: &mut Option<ContributedSplice>,
    tree: Rc<[BranchSidebarRow]>,
    pins: Rc<[BranchSidebarRow]>,
    contributed: ContributedSections<'_>,
    collapsed_items: &BTreeSet<String>,
    hidden_sections: &BTreeSet<String>,
    searching: bool,
    flyout: bool,
) -> (Rc<[BranchSidebarRow]>, Rc<[BranchSidebarRow]>) {
    if let Some(cached) = cache
        && Rc::ptr_eq(&cached.tree, &tree)
        && Rc::ptr_eq(&cached.pins, &pins)
        && cached.revision == contributed.revision
        && cached.searching == searching
    {
        return (Rc::clone(&cached.rows), Rc::clone(&cached.shown_pins));
    }
    let rows: Rc<[BranchSidebarRow]> = splice_contributed(
        &tree,
        contributed,
        collapsed_items,
        hidden_sections,
        searching,
        flyout,
    )
    .into();
    let shown_pins: Rc<[BranchSidebarRow]> = if contributed.overrides.is_empty() {
        Rc::clone(&pins)
    } else {
        shown_pins(&pins, contributed).into()
    };
    *cache = Some(ContributedSplice {
        tree,
        pins,
        revision: contributed.revision,
        searching,
        rows: Rc::clone(&rows),
        shown_pins: Rc::clone(&shown_pins),
    });
    (rows, shown_pins)
}

/// Whether the sidebar draws a contributed section at all: one with rows or
/// groups, or with a caption to show for having neither.
fn section_shows(data: &SidebarSectionRows) -> bool {
    !data.rows.is_empty() || !data.groups.is_empty() || data.empty_caption.is_some()
}

/// One section of the branch list, as the collapsed rail lists them.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub(super) enum RailSection {
    Builtin(BuiltinSection),
    /// A contributed section, by its index in [`ContributedSections::sections`].
    Contributed(usize),
}

/// The sections the branch list shows, in its order: `builtins`, the ones
/// this repository has, less those an extension hid or replaced, and each
/// contributed section where [`splice_contributed`] puts its rows.
pub(super) fn rail_sections(
    builtins: &[BuiltinSection],
    contributed: ContributedSections<'_>,
) -> Vec<RailSection> {
    let sections = contributed.sections;
    let slot_of = |wanted: BuiltinSection| builtins.iter().position(|builtin| *builtin == wanted);
    // `inserts[ix]` goes before `builtins[ix]`; the last entry is the end.
    let mut inserts: Vec<Vec<usize>> = vec![Vec::new(); builtins.len() + 1];
    for (section, data) in sections.iter().enumerate() {
        let replaces = contributed.replacing.iter().any(|(_, ix)| *ix == section);
        if !section_shows(data) || replaces {
            continue;
        }
        let at = match data.placement {
            SidebarPlacement::Before(builtin) => slot_of(builtin),
            SidebarPlacement::After(builtin) => slot_of(builtin).map(|at| at + 1),
            _ => None,
        }
        .unwrap_or(builtins.len());
        inserts[at].push(section);
    }
    let mut listed = Vec::with_capacity(builtins.len() + sections.len());
    for (builtin, before) in builtins.iter().zip(&inserts) {
        listed.extend(before.iter().copied().map(RailSection::Contributed));
        if let Some((_, replacement)) = contributed
            .replacing
            .iter()
            .find(|(replaced, _)| replaced == builtin)
            && section_shows(&sections[*replacement])
        {
            listed.push(RailSection::Contributed(*replacement));
        }
        if !contributed.overrides.sections.contains_key(builtin) {
            listed.push(RailSection::Builtin(*builtin));
        }
    }
    listed.extend(
        inserts[builtins.len()]
            .iter()
            .copied()
            .map(RailSection::Contributed),
    );
    listed
}

/// Places each contributed section among the built-in ones, so search, the
/// rail, spacers, keys and sticky headers treat its rows like their own.
fn splice_contributed(
    tree: &[BranchSidebarRow],
    contributed: ContributedSections<'_>,
    collapsed_items: &BTreeSet<String>,
    hidden_sections: &BTreeSet<String>,
    searching: bool,
    flyout: bool,
) -> Vec<BranchSidebarRow> {
    let sections = contributed.sections;
    let is_section_header = |row: &BranchSidebarRow| {
        super::sidebar_sticky::header_key(row)
            .is_some_and(|key| branch_sidebar::is_top_level_collapse_key(key))
    };
    let header_of = |wanted: BuiltinSection| {
        tree.iter()
            .position(|row| builtin_section(row) == Some(wanted))
    };
    let items = |section: usize, group: Option<usize>, prefix: &str, rows: &[SidebarRow]| {
        rows.iter()
            .enumerate()
            .map(|(row, item)| BranchSidebarRow::ContributionItem {
                section,
                group,
                row,
                label: item.line.label.clone(),
                search_text: contributed_search_text(item),
                key: format!("{prefix}/{}", item.line.id).into(),
            })
            .collect::<Vec<_>>()
    };
    let section_rows = |section: usize, data: &SidebarSectionRows| {
        // Folds like a built-in section; the flyout shows it all. A search
        // already cleared `collapsed_items`.
        let collapsed = !flyout && branch_sidebar::is_section_folded(collapsed_items, &data.id);
        let count = data.rows.len() + data.groups.iter().map(|g| g.rows.len()).sum::<usize>();
        let mut rows = vec![BranchSidebarRow::ContributionHeader {
            section,
            title: data.title.clone(),
            collapsed,
            collapse_key: data.id.clone(),
            count: Some(count),
        }];
        if collapsed {
            return rows;
        }
        rows.extend(items(section, None, &data.id, &data.rows));
        for (group, data_group) in data.groups.iter().enumerate() {
            // Not a section key, so a group never stacks as a section does.
            let collapse_key: SharedString =
                format!("group:extension:{}/{}", data.id, data_group.id).into();
            // A stored key flips the group from its default; search shows all.
            let collapsed = !searching
                && collapsed_items.contains(collapse_key.as_ref())
                    != data_group.collapsed_by_default;
            rows.push(BranchSidebarRow::ContributionGroup {
                section,
                group,
                label: data_group.label.clone(),
                collapsed,
                collapse_key: collapse_key.clone(),
            });
            if !collapsed {
                rows.extend(items(section, Some(group), &collapse_key, &data_group.rows));
            }
        }
        if data.rows.is_empty()
            && data.groups.is_empty()
            && let Some(text) = &data.empty_caption
        {
            rows.push(BranchSidebarRow::ContributionCaption {
                section,
                text: text.clone(),
            });
        }
        rows
    };
    // A section the user hid is not drawn, like one with nothing to show.
    let shows = |data: &SidebarSectionRows| {
        section_shows(data) && !hidden_sections.contains(data.id.as_ref())
    };
    // `inserts[ix]` goes before `tree[ix]`; the last entry is the end.
    let mut inserts: Vec<Vec<BranchSidebarRow>> = vec![Vec::new(); tree.len() + 1];
    for (section, data) in sections.iter().enumerate() {
        let replaces = contributed.replacing.iter().any(|(_, ix)| *ix == section);
        if !shows(data) || replaces {
            continue;
        }
        let at = match data.placement {
            SidebarPlacement::Before(builtin) => header_of(builtin),
            SidebarPlacement::After(builtin) => header_of(builtin).map(|header| {
                tree[header + 1..]
                    .iter()
                    .position(is_section_header)
                    .map_or(tree.len(), |next| header + 1 + next)
            }),
            _ => None,
        }
        .unwrap_or(tree.len());
        inserts[at].extend(section_rows(section, data));
    }
    // A built-in section an extension hid or replaced goes from its header
    // to the next section's; hidden rows go wherever they are.
    let mut keep = Vec::with_capacity(tree.len());
    let mut skipping = false;
    for row in tree {
        if is_section_header(row) {
            skipping = builtin_section(row)
                .is_some_and(|builtin| contributed.overrides.sections.contains_key(&builtin));
        }
        keep.push(!skipping && !contributed.hides(row));
    }
    drop_emptied_groups(tree, &mut keep);
    // A header cannot count what is hidden in a folded section, so a section
    // an extension hides rows in shows no count.
    let hiding = sections_hiding_rows(contributed.overrides);
    let mut spliced = Vec::with_capacity(tree.len() + inserts.iter().map(Vec::len).sum::<usize>());
    for ((row, before), keep) in tree.iter().zip(&mut inserts).zip(keep) {
        spliced.append(before);
        // A replacement with no rows reads as hiding the section.
        if let Some((_, replacement)) = contributed
            .replacing
            .iter()
            .find(|(replaced, _)| is_section_header(row) && Some(*replaced) == builtin_section(row))
            && shows(&sections[*replacement])
        {
            spliced.extend(section_rows(*replacement, &sections[*replacement]));
        }
        if keep {
            let uncounted = builtin_section(row).is_some_and(|section| hiding.contains(&section));
            spliced.push(if uncounted {
                row.clone().without_count()
            } else {
                row.clone()
            });
        }
    }
    spliced.append(inserts.last_mut().expect("one more insert slot than rows"));
    spliced
}

/// The built-in sections some override hides a row of. One pass over the
/// overrides, made when the splice is rebuilt.
fn sections_hiding_rows(overrides: &SidebarOverrides) -> Vec<BuiltinSection> {
    let rows = overrides.rows.iter().filter_map(|(key, change)| {
        if !matches!(change, SidebarRowOverride::Hide) {
            return None;
        }
        Some(match key {
            BuiltinRowKey::Worktree(_) => BuiltinSection::Worktrees,
            BuiltinRowKey::Stash(_) => BuiltinSection::Stashes,
            BuiltinRowKey::Tag(_) => BuiltinSection::Tags,
            BuiltinRowKey::Submodule(_) => BuiltinSection::Submodules,
            BuiltinRowKey::Annex(_) => BuiltinSection::Annex,
            _ => return None,
        })
    });
    let branches = overrides.branches.iter().filter_map(|(key, change)| {
        if !matches!(change, BranchRowOverride::Hide) {
            return None;
        }
        Some(match key {
            BranchRowKey::Local(_) => BuiltinSection::LocalBranches,
            BranchRowKey::Remote { .. } => BuiltinSection::RemoteBranches,
            _ => return None,
        })
    });
    let mut hiding = Vec::new();
    for section in rows.chain(branches) {
        if !hiding.contains(&section) {
            hiding.push(section);
        }
    }
    hiding
}

/// The pins once hidden branches, and branches of a hidden or replaced
/// branch section, are gone.
fn shown_pins(
    pins: &[BranchSidebarRow],
    contributed: ContributedSections<'_>,
) -> Vec<BranchSidebarRow> {
    let section_gone = |section: &branch_sidebar::BranchSection| {
        let builtin = match section {
            branch_sidebar::BranchSection::Local => BuiltinSection::LocalBranches,
            branch_sidebar::BranchSection::Remote => BuiltinSection::RemoteBranches,
        };
        contributed.overrides.sections.contains_key(&builtin)
    };
    let mut keep: Vec<bool> = pins
        .iter()
        .map(|row| match row {
            BranchSidebarRow::Branch { section, .. }
            | BranchSidebarRow::GroupHeader { section, .. } => {
                !section_gone(section) && !contributed.hides(row)
            }
            _ => !contributed.hides(row),
        })
        .collect();
    drop_emptied_groups(pins, &mut keep);
    pins.iter()
        .zip(keep)
        .filter(|(_, keep)| *keep)
        .map(|(row, _)| row.clone())
        .collect()
}

/// A folder or remote whose every row an extension hid goes too. A
/// collapsed one shows no rows to begin with, so it stays.
fn drop_emptied_groups(rows: &[BranchSidebarRow], keep: &mut [bool]) {
    fn level(row: &BranchSidebarRow) -> Option<usize> {
        match row {
            BranchSidebarRow::RemoteHeader { .. } => Some(1),
            BranchSidebarRow::GroupHeader { depth, .. }
            | BranchSidebarRow::Branch { depth, .. } => Some(usize::from(*depth) + 2),
            _ => None,
        }
    }
    // Inner folders first, so an outer one sees them gone.
    for ix in (0..rows.len()).rev() {
        let header_level = match &rows[ix] {
            BranchSidebarRow::RemoteHeader { .. } | BranchSidebarRow::GroupHeader { .. } => {
                level(&rows[ix])
            }
            _ => None,
        };
        let Some(header_level) = header_level else {
            continue;
        };
        let children = rows[ix + 1..]
            .iter()
            .take_while(|row| level(row).is_some_and(|level| level > header_level))
            .count();
        if children > 0 && !keep[ix + 1..=ix + children].iter().any(|kept| *kept) {
            keep[ix] = false;
        }
    }
}

/// What search matches on a contributed row: its label and the text of its
/// trailing spans and detail, e.g. a session's agent and place.
fn contributed_search_text(row: &SidebarRow) -> SharedString {
    let spans = row
        .line
        .trailing
        .iter()
        .chain(row.detail.iter().flat_map(|detail| &detail.spans));
    let mut text = row.line.label.to_string();
    for span in spans {
        if let gitcomet_extension_api::SidebarSpan::Text { text: part, .. } = span {
            text.push(' ');
            text.push_str(part);
        }
    }
    text.into()
}

fn builtin_section(row: &BranchSidebarRow) -> Option<BuiltinSection> {
    Some(match row {
        BranchSidebarRow::SectionHeader { section, .. } => match section {
            branch_sidebar::BranchSection::Local => BuiltinSection::LocalBranches,
            branch_sidebar::BranchSection::Remote => BuiltinSection::RemoteBranches,
        },
        BranchSidebarRow::WorktreesHeader { .. } => BuiltinSection::Worktrees,
        BranchSidebarRow::SubmodulesHeader { .. } => BuiltinSection::Submodules,
        BranchSidebarRow::AnnexHeader { .. } => BuiltinSection::Annex,
        BranchSidebarRow::StashHeader { .. } => BuiltinSection::Stashes,
        BranchSidebarRow::TagsHeader { .. } => BuiltinSection::Tags,
        _ => return None,
    })
}

fn branch_sidebar_rows_cached(
    cache: &mut Option<BranchSidebarCache>,
    tag_rows: &mut branch_sidebar::SortedTagRows,
    repo: &RepoState,
    collapsed_items: &BTreeSet<String>,
    hidden_sections: &BTreeSet<String>,
    flyout: bool,
) -> Rc<[BranchSidebarRow]> {
    let fingerprint = BranchSidebarFingerprint::from_repo(repo);
    if let Some(rows) = branch_sidebar_cache_lookup(cache, repo.id, fingerprint) {
        return rows;
    }

    if let Some(rows) = branch_sidebar_cache_lookup_by_cached_source(cache, repo, fingerprint) {
        return rows;
    }

    let (source_fingerprint, source_parts) = {
        let cached_source_parts = cache
            .as_ref()
            .filter(|cached| cached.repo_id == repo.id)
            .map(|cached| &cached.source_parts);
        branch_sidebar::branch_sidebar_source_fingerprint(repo, cached_source_parts)
    };

    if let Some(rows) = branch_sidebar_cache_lookup_by_source(
        cache,
        repo.id,
        fingerprint,
        source_fingerprint,
        &source_parts,
    ) {
        return rows;
    }

    let rows: Rc<[BranchSidebarRow]> = if flyout {
        branch_sidebar::flyout_sidebar_rows(repo, collapsed_items, hidden_sections, tag_rows)
    } else {
        branch_sidebar::expanded_sidebar_rows(repo, collapsed_items, hidden_sections, "", tag_rows)
    }
    .into();

    branch_sidebar_cache_store(
        cache,
        repo.id,
        fingerprint,
        source_fingerprint,
        source_parts,
        Rc::clone(&rows),
    );
    rows
}

#[cfg(test)]
mod tests;

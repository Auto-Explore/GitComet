//! Lane colours for the git log and everything that matches it: which colour a
//! branch owns, how a lane fades beside a selection, and a chip's colours.

use super::history_graph::LaneColorIx;
use crate::theme::AppTheme;
use gitcomet_core::domain::{Branch, CommitId, RemoteBranch, Worktree, WorktreeDirtySummary};
use gitcomet_state::model::{RepoId, RepoState};
use gitcomet_ui_kit::theme::GRAPH_LANE_PALETTE_SIZE;
use gpui::Rgba;
use rustc_hash::{FxHashMap, FxHashSet};
use std::collections::BTreeSet;
use std::hash::Hasher as _;
use std::sync::Arc;

mod commits;
pub(in crate::view) use commits::{CommitLanes, CommitSelection, NodeRuns};

pub(in crate::view) const INTEGRATION_BRANCH_NAMES: [&str; 5] =
    ["main", "master", "dev", "develop", "trunk"];

/// An all-branches log can start at any tip. Git's worktree list also records
/// the checked-out commit when the log didn't supply a detached HEAD.
pub(in crate::view) fn detached_head(repo: &RepoState) -> Option<&CommitId> {
    if let Some(head) = repo.detached_head_commit.as_ref() {
        return Some(head);
    }
    if repo.head_branch.ready()? != "HEAD" {
        return None;
    }
    repo.worktrees
        .ready()
        .and_then(|trees| {
            trees
                .iter()
                .find(|tree| tree.detached && tree.path == repo.spec.workdir)?
                .head
                .as_ref()
        })
        .or_else(|| {
            let history = &repo.history_state;
            history
                .head_first_page(history.history_scope)?
                .commits
                .first()
                .map(|commit| &commit.id)
        })
}

/// FNV-1a on the name or raw Git object ID gives every worktree the same
/// starting slot. Fold the high bits in before indexing a short palette.
pub(in crate::view) fn preferred_color(key: &[u8]) -> LaneColorIx {
    let mut hash = fnv::FnvHasher::default();
    hash.write(key);
    let bits = hash.finish();
    ((bits ^ (bits >> 32)) % GRAPH_LANE_PALETTE_SIZE as u64) as LaneColorIx
}

pub(in crate::view) fn commit_color(id: &str) -> LaneColorIx {
    match id.len() {
        40 => gitcomet_core::hex::decode_array::<20>(id).map(|bytes| preferred_color(&bytes)),
        64 => gitcomet_core::hex::decode_array::<32>(id).map(|bytes| preferred_color(&bytes)),
        _ => None,
    }
    .unwrap_or_else(|| preferred_color(id.as_bytes()))
}

#[derive(Clone, Debug, Default, Eq, PartialEq)]
pub(in crate::view) struct TipColors {
    pub(in crate::view) by_commit: FxHashMap<Arc<str>, LaneColorIx>,
    pub(in crate::view) priority: LanePriority,
    /// Only the uncommitted changes connector above the first edge into HEAD.
    pub(in crate::view) worktree: Option<LaneColorIx>,
    /// An alias or detached checkout can need a new badge colour even if
    /// the named tips and geometry are unchanged.
    checkouts: Arc<BTreeSet<Checkout>>,
}

impl TipColors {
    #[cfg(test)]
    pub(in crate::view) fn for_test(tips: &[(&str, LaneColorIx)]) -> Self {
        Self {
            by_commit: tips.iter().map(|&(id, color)| (id.into(), color)).collect(),
            ..Self::default()
        }
    }

    pub(in crate::view) fn seed(&self, id: &str) -> LaneSeed {
        self.by_commit
            .get(id)
            .copied()
            .map_or_else(|| LaneSeed::Commit(commit_color(id)), LaneSeed::Branch)
    }

    pub(in crate::view) fn first_lane(&self, row: usize, id: &str) -> (usize, LaneColorIx) {
        let color = self
            .worktree
            .filter(|_| row > 0)
            .unwrap_or_else(|| self.priority.assign(self.seed(id), |_| true));
        (row, color)
    }
}

pub(in crate::view) enum LaneSeed {
    Branch(LaneColorIx),
    Commit(LaneColorIx),
}

/// At a join, prefer an integration branch, then another named lane, then an
/// unnamed one. The palette index breaks ties independently of column order.
#[derive(Clone, Debug, Eq, PartialEq)]
pub(in crate::view) struct LanePriority([u8; GRAPH_LANE_PALETTE_SIZE]);

impl Default for LanePriority {
    fn default() -> Self {
        Self([u8::MAX; GRAPH_LANE_PALETTE_SIZE])
    }
}

impl LanePriority {
    pub(in crate::view) fn rank(&self, color: LaneColorIx) -> (u8, LaneColorIx) {
        (self.0[usize::from(color)], color)
    }

    pub(in crate::view) fn assign(
        &self,
        seed: LaneSeed,
        free: impl Fn(LaneColorIx) -> bool,
    ) -> LaneColorIx {
        let preferred = match seed {
            LaneSeed::Branch(color) => return color,
            LaneSeed::Commit(preferred) => preferred,
        };
        let mut fallback = None;
        for offset in 0..GRAPH_LANE_PALETTE_SIZE {
            let color =
                ((usize::from(preferred) + offset) % GRAPH_LANE_PALETTE_SIZE) as LaneColorIx;
            if free(color) {
                if self.0[usize::from(color)] == u8::MAX {
                    return color;
                }
                fallback.get_or_insert(color);
            }
        }
        fallback.unwrap_or(preferred)
    }
}

/// How far a lane off the selection mixes toward the muted text colour, so it
/// recedes with the unrelated rows' text.
const WASHED_LANE_MIX: f32 = 0.75;
/// A chip border's share of its lane colour at rest.
const CHIP_BORDER_ALPHA: f32 = 0.65;

/// The worktree and branch lists determine the colours even before the log
/// loads. Checkouts choose first, then locals, then remote-only branches.
#[derive(Clone, Debug, Default, Eq, PartialEq)]
pub(in crate::view) struct BranchLaneColors {
    by_name: FxHashMap<String, LaneColorIx>,
    detached: FxHashMap<Arc<str>, LaneColorIx>,
    checkouts: Arc<BTreeSet<Checkout>>,
}

#[derive(Clone, Debug, Eq, Ord, PartialEq, PartialOrd)]
enum Checkout {
    Detached(Arc<str>),
    Branch(String),
}

impl Checkout {
    fn from_head(branch: Option<&str>, head: Option<&CommitId>) -> Option<Self> {
        match branch {
            Some(name) if name != "HEAD" => Some(Self::Branch(name.to_owned())),
            _ => head.map(|id| Self::Detached(id.0.clone())),
        }
    }
}

/// The same worktree list can arrive in a different order with new activity
/// times. Only the set of checked out refs affects colour assignment.
fn checkouts(repo: &RepoState) -> BTreeSet<Checkout> {
    repo.worktrees
        .ready()
        .into_iter()
        .flat_map(|trees| trees.iter())
        .filter(|tree| !tree.bare && !tree.missing)
        .filter_map(|tree| {
            Checkout::from_head(
                tree.branch.as_deref().filter(|_| !tree.detached),
                tree.head.as_ref(),
            )
        })
        .collect()
}

/// The same commit can carry several labels. The sidebar must choose
/// the branch that supplied the commit's colour in the graph.
pub(in crate::view) fn tip_owner_rank(remote: bool, name: &str) -> (bool, usize, &str) {
    let integration = INTEGRATION_BRANCH_NAMES.iter().position(|&n| n == name);
    (
        remote,
        integration.unwrap_or(INTEGRATION_BRANCH_NAMES.len()),
        name,
    )
}

impl BranchLaneColors {
    #[cfg(any(test, feature = "benchmarks"))]
    pub(in crate::view) fn new(branches: &[Branch], remotes: &[RemoteBranch]) -> Self {
        Self::from_refs(branches, remotes, BTreeSet::new())
    }

    fn from_refs(
        branches: &[Branch],
        remotes: &[RemoteBranch],
        checkouts: BTreeSet<Checkout>,
    ) -> Self {
        let mut colors = Self {
            checkouts: Arc::new(checkouts),
            ..Self::default()
        };
        colors.by_name.reserve(branches.len() + remotes.len());
        let mut taken = [false; GRAPH_LANE_PALETTE_SIZE];
        colors.reserve_worktrees(&mut taken);
        let mut locals: Vec<&str> = branches.iter().map(|branch| branch.name.as_str()).collect();
        locals.sort_unstable();
        let mut remote_names: Vec<&str> =
            remotes.iter().map(|remote| remote.name.as_str()).collect();
        remote_names.sort_unstable();
        remote_names.dedup();
        for name in locals.into_iter().chain(remote_names) {
            if colors.by_name.contains_key(name) {
                continue;
            }
            let slot = colors.claim(preferred_color(name.as_bytes()), &mut taken);
            colors.by_name.insert(name.to_owned(), slot);
        }
        colors
    }

    fn reserve_worktrees(&mut self, taken: &mut [bool; GRAPH_LANE_PALETTE_SIZE]) {
        // Eight consecutive slots span a hue wheel in the default themes
        // and stay distinct in the short bundled palettes. Start at the
        // first checkout's hash, then bisect the gaps before reusing hues.
        const OFFSETS: [u8; 8] = [0, 4, 2, 6, 1, 5, 3, 7];
        let mut first = None;
        for (ix, checkout) in self.checkouts.iter().enumerate() {
            let preferred = match checkout {
                Checkout::Detached(id) => commit_color(id),
                Checkout::Branch(name) => preferred_color(name.as_bytes()),
            };
            let anchor = *first.get_or_insert(preferred);
            let slot = OFFSETS.get(ix).map_or(preferred, |offset| anchor ^ offset);
            let color = self.claim(slot, taken);
            match checkout {
                Checkout::Detached(id) => {
                    self.detached.insert(id.clone(), color);
                }
                Checkout::Branch(name) => {
                    self.by_name.insert(name.to_owned(), color);
                }
            }
        }
    }

    /// The hashed colour, or the next free one after it. With every colour
    /// taken the hash stands and two branches share.
    fn claim(
        &self,
        preferred: LaneColorIx,
        taken: &mut [bool; GRAPH_LANE_PALETTE_SIZE],
    ) -> LaneColorIx {
        // Each earlier assignment took one free slot until the palette filled.
        if self.by_name.len() + self.detached.len() >= GRAPH_LANE_PALETTE_SIZE {
            return preferred;
        }
        let preferred = usize::from(preferred);
        let color = (0..GRAPH_LANE_PALETTE_SIZE)
            .map(|offset| (preferred + offset) % GRAPH_LANE_PALETTE_SIZE)
            .find(|color| !taken[*color])
            .unwrap_or(preferred);
        taken[color] = true;
        color as LaneColorIx
    }

    /// A local branch's colour, by its name.
    pub(in crate::view) fn local(&self, name: &str) -> Option<LaneColorIx> {
        self.by_name.get(name).copied()
    }

    /// A remote branch's colour: its local branch's, by the name after the remote.
    pub(in crate::view) fn remote(&self, branch: &str) -> Option<LaneColorIx> {
        self.by_name.get(branch).copied()
    }

    pub(in crate::view) fn branch(&self, branch: &str) -> LaneColorIx {
        self.local(branch)
            .unwrap_or_else(|| preferred_color(branch.as_bytes()))
    }

    pub(in crate::view) fn detached(&self, head: &CommitId) -> LaneColorIx {
        self.detached
            .get(&head.0)
            .copied()
            .unwrap_or_else(|| commit_color(head.as_ref()))
    }

    pub(in crate::view) fn worktree(
        &self,
        branch: Option<&str>,
        head: Option<&CommitId>,
    ) -> Option<LaneColorIx> {
        branch
            .filter(|name| *name != "HEAD")
            .map(|name| self.branch(name))
            .or_else(|| head.map(|id| self.detached(id)))
    }

    pub(in crate::view) fn current_worktree(&self, repo: &RepoState) -> Option<LaneColorIx> {
        self.worktree(
            repo.head_branch.ready().map(String::as_str),
            detached_head(repo),
        )
    }

    pub(in crate::view) fn linked_worktree(
        &self,
        summary: &WorktreeDirtySummary,
    ) -> Option<LaneColorIx> {
        self.worktree(
            summary.branch.as_deref().filter(|_| !summary.detached),
            summary.head.as_ref(),
        )
    }

    pub(in crate::view) fn listed_worktree(
        &self,
        listed: Option<&Worktree>,
        open: Option<&RepoState>,
    ) -> Option<LaneColorIx> {
        open.and_then(|repo| self.current_worktree(repo))
            .or_else(|| {
                let tree = listed?;
                self.worktree(
                    tree.branch.as_deref().filter(|_| !tree.detached),
                    tree.head.as_ref(),
                )
            })
    }

    pub(in crate::view) fn for_open_worktrees<'a>(
        tabs: impl Iterator<Item = (Option<gpui::SharedString>, Option<&'a CommitId>)>,
    ) -> Self {
        let checkouts =
            tabs.filter_map(|(branch, head)| Checkout::from_head(branch.as_deref(), head));
        Self::from_refs(&[], &[], checkouts.collect())
    }

    pub(in crate::view) fn for_repo(repo: &RepoState) -> Self {
        Self::from_refs(
            repo.branches.ready().map_or(&[], |rows| rows.as_slice()),
            repo.remote_branches
                .ready()
                .map_or(&[], |rows| rows.as_slice()),
            checkouts(repo),
        )
    }

    pub(in crate::view) fn tip_colors<'a>(
        &self,
        branches: impl IntoIterator<Item = &'a Branch>,
        remotes: impl IntoIterator<Item = &'a RemoteBranch>,
    ) -> TipColors {
        let mut owners = FxHashMap::default();
        let mut offer = |target: &'a Arc<str>, remote: bool, name: &'a str| {
            let rank = tip_owner_rank(remote, name);
            let owner = owners.entry(target).or_insert(rank);
            *owner = (*owner).min(rank);
        };
        for branch in branches {
            offer(&branch.target.0, false, &branch.name);
        }
        for remote in remotes {
            offer(&remote.target.0, true, &remote.name);
        }
        let mut tips = TipColors {
            checkouts: self.checkouts.clone(),
            ..Default::default()
        };
        tips.by_commit.reserve(owners.len());
        for (target, (_, rank, name)) in owners {
            let color = self.branch(name);
            let priority = &mut tips.priority.0[usize::from(color)];
            *priority = (*priority).min(rank as u8);
            tips.by_commit.insert(target.clone(), color);
        }
        tips
    }
}

#[derive(Debug)]
struct CachedColors {
    lifetime: u64,
    branches_rev: u64,
    remote_branches_rev: u64,
    worktrees_rev: u64,
    colors: Arc<BranchLaneColors>,
}

/// Share the sorted branch assignment between the tabs, toolbar, sidebar
/// and graph in one window. Each consumer can also retain its snapshot.
#[derive(Clone, Debug, Default)]
pub(in crate::view) struct BranchLaneColorsCache(
    std::rc::Rc<std::cell::RefCell<FxHashMap<RepoId, CachedColors>>>,
);

impl BranchLaneColorsCache {
    pub(in crate::view) fn retain_open(&self, open: &FxHashSet<RepoId>) {
        self.0.borrow_mut().retain(|id, _| open.contains(id));
    }

    pub(in crate::view) fn get(&self, repo: &RepoState) -> Arc<BranchLaneColors> {
        let mut by_repo = self.0.borrow_mut();
        if let Some(entry) = by_repo.get_mut(&repo.id)
            && entry.lifetime == repo.lifetime()
            && entry.branches_rev == repo.branches_rev
            && entry.remote_branches_rev == repo.remote_branches_rev
            && (entry.worktrees_rev == repo.worktrees_rev
                || *entry.colors.checkouts == checkouts(repo))
        {
            entry.worktrees_rev = repo.worktrees_rev;
            return entry.colors.clone();
        }
        let colors = Arc::new(BranchLaneColors::for_repo(repo));
        by_repo.insert(
            repo.id,
            CachedColors {
                lifetime: repo.lifetime(),
                branches_rev: repo.branches_rev,
                remote_branches_rev: repo.remote_branches_rev,
                worktrees_rev: repo.worktrees_rev,
                colors: colors.clone(),
            },
        );
        colors
    }
}

/// Which lane a repository's log highlights.
#[derive(Clone, Copy, Debug, Default, Eq, PartialEq)]
pub(in crate::view) enum LaneFocus {
    /// No lane: every lane keeps its full colour.
    #[default]
    Nothing,
    /// This lane keeps its colour and the rest wash out.
    Lane(LaneColorIx),
    /// The log has not said yet. Every lane washes until it does, so the lane
    /// it picks brightens instead of all the others dimming.
    Unknown,
}

#[derive(Clone, Debug, Default, Eq, PartialEq)]
pub(in crate::view) struct LaneSelection {
    /// The displayed graph and its selected run, published with its lane.
    pub(in crate::view) commits: CommitSelection,
    pub(in crate::view) focus: LaneFocus,
    /// Two unrelated branches can hold the same palette slot.
    pub(in crate::view) branch: Option<gpui::SharedString>,
    pub(in crate::view) worktree: Option<LaneTone>,
    /// Linked worktrees that share the selected colour but sit on a different lane.
    pub(in crate::view) washed_worktrees: Vec<std::path::PathBuf>,
}

impl LaneSelection {
    /// Keep the badges on the palette the log is still painting during a rebuild.
    pub(in crate::view) fn colors(
        &self,
        cache: &BranchLaneColorsCache,
        repo: &RepoState,
    ) -> Arc<BranchLaneColors> {
        self.commits.colors().unwrap_or_else(|| cache.get(repo))
    }

    pub(in crate::view) fn branch_tone(&self, name: &str, index: LaneColorIx) -> LaneTone {
        if self.branch.as_deref().is_some_and(|owner| owner != name) {
            LaneTone::Washed
        } else {
            LaneTone::beside(index, self.focus)
        }
    }

    pub(in crate::view) fn worktree_tone(&self, index: LaneColorIx) -> LaneTone {
        self.worktree
            .unwrap_or_else(|| LaneTone::beside(index, self.focus))
    }

    pub(in crate::view) fn branch_icon_color(
        &self,
        theme: AppTheme,
        colors: &BranchLaneColors,
        branch: &str,
        tip: Option<&CommitId>,
    ) -> Rgba {
        // The selected tip can be shared or hidden from the graph's labels.
        let index = tip
            .and_then(|id| self.commits.node_color(id))
            .unwrap_or_else(|| colors.branch(branch));
        lane_rgba(theme, index, LaneTone::Full)
    }

    pub(in crate::view) fn worktree_color(&self, theme: AppTheme, index: LaneColorIx) -> Rgba {
        lane_rgba(theme, index, self.worktree_tone(index))
    }
}

impl From<Option<LaneColorIx>> for LaneFocus {
    fn from(lane: Option<LaneColorIx>) -> Self {
        lane.map_or(Self::Nothing, Self::Lane)
    }
}

/// How strongly a lane's colour shows.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub(in crate::view) enum LaneTone {
    /// Nothing is selected, or this is the selected lane.
    Full,
    /// Another lane is selected, so this one recedes.
    Washed,
}

impl LaneTone {
    /// The tone of a lane coloured `color` beside the log's `focus`.
    pub(in crate::view) fn beside(color: LaneColorIx, focus: LaneFocus) -> Self {
        match focus {
            LaneFocus::Nothing => Self::Full,
            LaneFocus::Lane(selected) if selected == color => Self::Full,
            LaneFocus::Lane(_) | LaneFocus::Unknown => Self::Washed,
        }
    }
}

/// A lane's colour in the theme's palette at `tone`.
pub(in crate::view) fn lane_rgba(theme: AppTheme, color: LaneColorIx, tone: LaneTone) -> Rgba {
    toned(theme, theme.graph_lane_palette.color_at(color), tone)
}

/// `lane` at `tone`: washed lanes mix toward the muted text colour, as rows
/// unrelated to the selection do.
pub(in crate::view) fn toned(theme: AppTheme, lane: Rgba, tone: LaneTone) -> Rgba {
    match tone {
        LaneTone::Full => lane,
        LaneTone::Washed => {
            crate::theme::mix_colors(lane, theme.colors.foreground.secondary, WASHED_LANE_MIX)
        }
    }
}

/// A chip label beside a lane at `tone`: washed lanes' labels grey out with
/// them, as the log's unrelated rows do.
pub(in crate::view) fn label_rgba(theme: AppTheme, full: Rgba, tone: LaneTone) -> Rgba {
    match tone {
        LaneTone::Full => full,
        LaneTone::Washed => theme.colors.foreground.secondary,
    }
}

/// The solid surface every branch chip and badge sits on, log and sidebar alike.
pub(in crate::view) fn chip_surface(theme: AppTheme) -> Rgba {
    if theme.is_dark {
        theme.colors.surface.raised
    } else {
        theme.colors.surface.canvas
    }
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub(in crate::view) struct ChipColors {
    pub(in crate::view) bg: Rgba,
    pub(in crate::view) border: Rgba,
}

impl ChipColors {
    pub(in crate::view) fn menu_open(theme: AppTheme) -> Self {
        Self {
            bg: crate::theme::composite_over(
                chip_surface(theme),
                crate::kit::interaction::control_open_background(theme),
            ),
            border: theme.colors.interaction.selected_indicator,
        }
    }
}

/// A lane chip in the log or sidebar uses a solid surface with the lane
/// colour on its border and icon.
#[derive(Clone, Copy, Debug, PartialEq)]
pub(in crate::view) struct LaneChipColors {
    pub(in crate::view) bg: Rgba,
    pub(in crate::view) border: Rgba,
    /// The border while the chip is hovered, selected or picked.
    pub(in crate::view) strong_border: Rgba,
    pub(in crate::view) icon: Rgba,
}

impl LaneChipColors {
    /// `lane` is the lane's colour at the tone it shows in.
    pub(in crate::view) fn new(theme: AppTheme, lane: Rgba) -> Self {
        Self {
            bg: chip_surface(theme),
            border: super::color::with_alpha(lane, lane.alpha * CHIP_BORDER_ALPHA),
            strong_border: lane,
            icon: lane,
        }
    }
}

/// The lane highlighted by each tab in one window. Repository IDs are
/// allocated per store, so two windows can both have a repository 1.
#[derive(Debug, Default)]
pub(in crate::view) struct SelectedLaneColors {
    by_repo: FxHashMap<RepoId, LaneSelection>,
}

impl SelectedLaneColors {
    pub(in crate::view) fn retain_open(&mut self, open: &FxHashSet<RepoId>) {
        self.by_repo.retain(|id, _| open.contains(id));
    }

    pub(in crate::view) fn for_repo(&self, repo_id: RepoId) -> LaneSelection {
        self.by_repo.get(&repo_id).cloned().unwrap_or_default()
    }

    pub(in crate::view) fn holds(&self, repo_id: RepoId, selection: &LaneSelection) -> bool {
        self.by_repo.get(&repo_id) == Some(selection)
    }

    /// Whether a lane, or no lane, is recorded for `repo_id`: by its log, or by
    /// a guess the log will confirm.
    pub(in crate::view) fn is_settled(&self, repo_id: RepoId) -> bool {
        self.by_repo
            .get(&repo_id)
            .is_some_and(|selection| selection.focus != LaneFocus::Unknown)
    }

    /// Records `repo_id`'s focus; `true` when that changed it.
    pub(in crate::view) fn set(&mut self, repo_id: RepoId, selection: LaneSelection) -> bool {
        if self.holds(repo_id, &selection) {
            return false;
        }
        self.by_repo.insert(repo_id, selection);
        true
    }
}

#[cfg(test)]
mod tests;

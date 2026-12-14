//! Lane colours for the git log and everything that matches it: which colour a
//! branch owns, how a lane fades beside a selection, and a chip's colours.

use super::history_graph::LaneColorIx;
use crate::theme::AppTheme;
use gitcomet_core::domain::{Branch, RemoteBranch};
use gitcomet_state::model::{RepoId, RepoState};
use gitcomet_ui_kit::theme::GRAPH_LANE_PALETTE_SIZE;
use gpui::Rgba;
use rustc_hash::FxHashMap;
use std::hash::{Hash as _, Hasher as _};
use std::sync::Arc;

/// The current branch's colour, which the log's main lane always takes.
pub(in crate::view) const HEAD_LANE_COLOR: LaneColorIx = 0;

/// How far a lane off the selection mixes toward the muted text colour, so it
/// recedes with the unrelated rows' text.
const WASHED_LANE_MIX: f32 = 0.75;
/// A chip border's share of its lane colour at rest.
const CHIP_BORDER_ALPHA: f32 = 0.65;

/// The colour each branch owns, from the branch lists alone: no commit is read,
/// so a badge can take its lane's colour before the log has loaded.
///
/// A branch's colour is a hash of its name, moved to the next free colour when
/// another branch already holds it. A remote branch shares its local branch's
/// colour, by name. Local branches choose first, so they stay distinct while
/// the palette lasts.
#[derive(Clone, Debug, Default, Eq, PartialEq)]
pub(in crate::view) struct BranchLaneColors {
    by_name: FxHashMap<String, LaneColorIx>,
}

impl BranchLaneColors {
    pub(in crate::view) fn new(
        branches: &[Branch],
        remotes: &[RemoteBranch],
        head_branch: Option<&str>,
    ) -> Self {
        let mut by_name =
            FxHashMap::with_capacity_and_hasher(branches.len() + remotes.len(), Default::default());
        let mut taken = [false; GRAPH_LANE_PALETTE_SIZE];
        taken[usize::from(HEAD_LANE_COLOR)] = true;
        if let Some(head) = head_branch.filter(|head| *head != "HEAD") {
            by_name.insert(head.to_owned(), HEAD_LANE_COLOR);
        }
        let mut locals: Vec<&str> = branches.iter().map(|branch| branch.name.as_str()).collect();
        locals.sort_unstable();
        let mut remote_names: Vec<&str> =
            remotes.iter().map(|remote| remote.name.as_str()).collect();
        remote_names.sort_unstable();
        remote_names.dedup();
        for name in locals.into_iter().chain(remote_names) {
            if by_name.contains_key(name) {
                continue;
            }
            by_name.insert(name.to_owned(), Self::claim(name, &mut taken));
        }
        Self { by_name }
    }

    /// The hashed colour, or the next free one after it. With every colour
    /// taken the hash stands and two branches share.
    fn claim(name: &str, taken: &mut [bool; GRAPH_LANE_PALETTE_SIZE]) -> LaneColorIx {
        let mut hasher = rustc_hash::FxHasher::default();
        name.hash(&mut hasher);
        let preferred = (hasher.finish() % GRAPH_LANE_PALETTE_SIZE as u64) as usize;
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

    /// The colour of the lane born at each branch tip. Where several branches
    /// sit on one commit the current branch owns it, then local branches by
    /// name, then remote ones.
    pub(in crate::view) fn tip_colors<'a>(
        &self,
        branches: &'a [Branch],
        remotes: &'a [RemoteBranch],
        head_branch: Option<&str>,
    ) -> FxHashMap<&'a str, LaneColorIx> {
        // Lowest rank owns the tip: current branch, then local, then by name.
        type Rank<'a> = (bool, bool, &'a str);
        let mut tips: FxHashMap<&str, (Rank<'a>, LaneColorIx)> =
            FxHashMap::with_capacity_and_hasher(branches.len() + remotes.len(), Default::default());
        let mut offer = |target: &'a str, remote: bool, name: &'a str| {
            let Some(color) = self.by_name.get(name).copied() else {
                return;
            };
            let rank = (remote || head_branch != Some(name), remote, name);
            tips.entry(target)
                .and_modify(|owner| {
                    if rank < owner.0 {
                        *owner = (rank, color);
                    }
                })
                .or_insert((rank, color));
        };
        for branch in branches {
            offer(branch.target.as_ref(), false, branch.name.as_str());
        }
        for remote in remotes {
            offer(remote.target.as_ref(), true, remote.name.as_str());
        }
        tips.into_iter()
            .map(|(target, (_, color))| (target, color))
            .collect()
    }
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
struct BranchLaneColorsKey {
    repo_id: RepoId,
    lifetime: u64,
    branches_rev: u64,
    remote_branches_rev: u64,
    head_branch_rev: u64,
}

/// One repository's [`BranchLaneColors`], rebuilt only when its branch lists
/// or current branch change.
#[derive(Default)]
pub(in crate::view) struct BranchLaneColorsCache {
    cached: Option<(BranchLaneColorsKey, Arc<BranchLaneColors>)>,
}

impl BranchLaneColorsCache {
    pub(in crate::view) fn get(&mut self, repo: &RepoState) -> Arc<BranchLaneColors> {
        let key = BranchLaneColorsKey {
            repo_id: repo.id,
            lifetime: repo.lifetime(),
            branches_rev: repo.branches_rev,
            remote_branches_rev: repo.remote_branches_rev,
            head_branch_rev: repo.head_branch_rev,
        };
        if let Some((cached, colors)) = &self.cached
            && *cached == key
        {
            return colors.clone();
        }
        let colors = Arc::new(BranchLaneColors::new(
            repo.branches
                .ready()
                .map_or(&[][..], |rows| rows.as_slice()),
            repo.remote_branches
                .ready()
                .map_or(&[][..], |rows| rows.as_slice()),
            repo.head_branch.ready().map(String::as_str),
        ));
        self.cached = Some((key, colors.clone()));
        colors
    }
}

/// Which lane a repository's log highlights, as the sidebar fades by it.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub(in crate::view) enum LaneFocus {
    /// No lane: every lane keeps its full colour.
    Nothing,
    /// This lane keeps its colour and the rest wash out.
    Lane(LaneColorIx),
    /// The log has not said yet. Every lane washes until it does, so the lane
    /// it picks brightens instead of all the others dimming.
    Unknown,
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

/// The colours of a chip or badge that belongs to a lane, in the log, the
/// sidebar and the commit card alike: one solid surface, the lane on its
/// border and icon.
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

/// The lane each repository's log highlights, so the sidebar fades its badges
/// the way the log fades its lanes. Every log view publishes its own
/// repository's entry; one shared value let a background tab's log, redrawn
/// when the pointer left the window, clear the active repository's selection.
/// A repository with no entry has no log that highlights lanes, and fades
/// nothing.
#[derive(Clone, Debug, Default, Eq, PartialEq)]
pub(in crate::view) struct SelectedLaneColors {
    by_repo: FxHashMap<gitcomet_state::model::RepoId, LaneFocus>,
}

impl gpui::Global for SelectedLaneColors {}

impl SelectedLaneColors {
    pub(in crate::view) fn for_repo(&self, repo_id: gitcomet_state::model::RepoId) -> LaneFocus {
        self.by_repo
            .get(&repo_id)
            .copied()
            .unwrap_or(LaneFocus::Nothing)
    }

    /// Whether `focus` is what is recorded for `repo_id`.
    pub(in crate::view) fn holds(
        &self,
        repo_id: gitcomet_state::model::RepoId,
        focus: LaneFocus,
    ) -> bool {
        self.by_repo.get(&repo_id) == Some(&focus)
    }

    /// Whether a lane, or no lane, is recorded for `repo_id`: by its log, or by
    /// a guess the log will confirm.
    pub(in crate::view) fn is_settled(&self, repo_id: gitcomet_state::model::RepoId) -> bool {
        self.by_repo
            .get(&repo_id)
            .is_some_and(|focus| *focus != LaneFocus::Unknown)
    }

    /// Records `repo_id`'s focus; `true` when that changed it.
    pub(in crate::view) fn set(
        &mut self,
        repo_id: gitcomet_state::model::RepoId,
        focus: LaneFocus,
    ) -> bool {
        self.by_repo.insert(repo_id, focus) != Some(focus)
    }
}

#[cfg(test)]
mod tests;

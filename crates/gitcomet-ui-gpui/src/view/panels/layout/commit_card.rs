//! The commit card at the top of the commit details: author, dates and the
//! short SHA on one row, and the parents with the refs on this commit below.

use super::*;
use crate::theme::with_alpha;
use crate::view::branch_sidebar::BranchMenuTarget;
use crate::view::lane_colors::{
    BranchLaneColors, LaneChipColors, LaneTone, chip_surface, lane_rgba,
};
use gitcomet_core::domain::{CommitDetails, UpstreamDivergence};
use std::cell::Cell;
use std::rc::Rc;

const MAX_REF_PILLS: usize = 4;
const CHIP_HEIGHT_PX: f32 = 22.0;
/// The narrowest a ref badge gets before it wraps: badges pack onto a line
/// at this width, then share what the line has left up to their whole names.
const REF_PILL_MIN_WIDTH_PX: f32 = 100.0;

// A badge's parts. The styles use these, and so does the natural width a
// badge grows to, which flex layout cannot read off the content itself.
const REF_LABEL_PAD_X: gpui::Rems = gpui::rems(0.5);
const REF_LABEL_GAP_PX: f32 = 6.0;
const REF_ICON_PX: f32 = 14.0;
const REF_TEXT_PX: f32 = 14.0;
const CHIP_BORDER_PX: f32 = 1.0;
const CHIP_DIVIDER_PX: f32 = 1.0;
const CHIP_CHEVRON_PAD_X: gpui::Rems = gpui::rems(0.25);
const CHIP_CHEVRON_ICON_PX: f32 = 12.0;
/// Between the parent row's items, a group being one of them.
const REF_GROUP_GAP: gpui::Rems = gpui::rems(0.5);
/// On each side of the arrow from a branch to what follows it: tighter
/// than between groups, so the two read as one.
const REF_PAIR_GAP: gpui::Rems = gpui::rems(0.25);
const REF_PAIR_ARROW_PX: f32 = 12.0;
/// How far a branch is ahead of and behind an upstream on another commit,
/// after the branch's name.
const REF_DIVERGENCE_ICON_PX: f32 = 10.0;
const REF_DIVERGENCE_GAP_PX: f32 = 2.0;
/// The rule between the parents and the refs.
const REF_DIVIDER_WIDTH_PX: f32 = 1.0;
const REF_DIVIDER_HEIGHT_PX: f32 = 14.0;

/// How wide a badge packs onto a line and the most it grows to.
#[derive(Clone, Copy)]
struct BadgeWidth {
    packed: Pixels,
    natural: Pixels,
}

#[derive(Clone, Copy)]
enum ShaChip {
    /// Washed when the history find query matched the SHA.
    Commit {
        find_matched: bool,
    },
    Parent {
        number: usize,
    },
}

impl ShaChip {
    fn id(self) -> SharedString {
        match self {
            Self::Commit { .. } => "commit_card_sha".into(),
            Self::Parent { number: 1 } => "commit_card_parent".into(),
            Self::Parent { number } => format!("commit_card_parent_{number}").into(),
        }
    }

    fn menu_id(self) -> SharedString {
        match self {
            Self::Commit { .. } => "commit_card_sha_menu".into(),
            Self::Parent { number: 1 } => "commit_card_parent_menu".into(),
            Self::Parent { number } => format!("commit_card_parent_menu_{number}").into(),
        }
    }

    fn tooltip(self) -> SharedString {
        match self {
            Self::Commit { .. } => "Copy commit SHA".into(),
            Self::Parent { number: 1 } => "Go to parent commit".into(),
            Self::Parent { number } => format!("Go to parent {number}").into(),
        }
    }

    fn icon(self) -> Option<&'static str> {
        match self {
            Self::Commit { .. } => Some("icons/copy.svg"),
            Self::Parent { .. } => None,
        }
    }

    fn washed(self) -> bool {
        matches!(self, Self::Commit { find_matched: true })
    }

    /// The chip surface every badge on the card shares, unless washed.
    fn colors(self, theme: AppTheme) -> ChipColors {
        ChipColors {
            bg: if self.washed() {
                with_alpha(theme.colors.accent.foreground, 0.18)
            } else {
                chip_surface(theme)
            },
            border: theme.colors.stroke.default,
        }
    }
}

enum RefPillKind {
    /// Opens the sidebar's branch menu from its chevron.
    Branch(BranchMenuTarget),
    /// A local branch with what follows it: the badge shares a line too
    /// narrow for the pair with that, and says how far the branch is ahead
    /// of and behind an upstream on another commit, as its log chip does.
    PairedBranch {
        name: String,
        divergence: Option<UpstreamDivergence>,
    },
    Tag(String),
    /// The listed stash this commit is; its chevron opens the stash menu.
    Stash {
        index: usize,
        message: String,
    },
    /// After a local branch with no upstream; its chevron opens the action
    /// bar's upstream picker for that branch.
    NoUpstream {
        branch: String,
    },
    /// After the local branch `branch`: the upstream it tracks. Its chevron
    /// opens the remote branch's menu.
    Upstream {
        branch: String,
        target: BranchMenuTarget,
        place: UpstreamPlace,
    },
}

/// How a ref badge packs onto a line and gives way on one too narrow.
#[derive(Clone, Copy)]
enum RefPillSizing {
    /// Packs at [`REF_PILL_MIN_WIDTH_PX`] and narrows to the badge without
    /// its name.
    GivesWay,
    /// A branch or its upstream in a pair: packs whole, and on a line too
    /// narrow for the pair narrows with the other, each by its share.
    Paired,
    /// "No upstream": cut short it says nothing, so it never narrows.
    Whole,
}

/// Where a branch's upstream points.
#[derive(Clone, Copy, Debug, PartialEq)]
enum UpstreamPlace {
    /// At this commit too.
    Here,
    /// At another commit.
    Elsewhere,
}

/// A chip's fill, and the colour of its border and the divider before its
/// chevron.
#[derive(Clone, Copy, Debug, PartialEq)]
struct ChipColors {
    bg: gpui::Rgba,
    border: gpui::Rgba,
}

/// A ref badge's icon and colours.
#[derive(Clone, Copy, Debug, PartialEq)]
struct RefPillStyle {
    icon: &'static str,
    icon_color: gpui::Rgba,
    label_color: gpui::Rgba,
    chip: ChipColors,
}

impl RefPillStyle {
    /// A branch takes its lane's colours, as the log's chips and the
    /// sidebar's worktree badges do; a remote one the log's cloud icon.
    /// An upstream after its branch takes that branch's colours, so the
    /// two read as one, and stays neutral when it points at another commit.
    /// Without a lane (lists still loading), a branch is a neutral chip.
    fn of(kind: &RefPillKind, lanes: &BranchLaneColors, theme: AppTheme) -> Self {
        let primary = theme.colors.foreground.primary;
        let secondary = theme.colors.foreground.secondary;
        let (icon, label_color, lane) = match kind {
            RefPillKind::Branch(BranchMenuTarget::Local { name })
            | RefPillKind::PairedBranch { name, .. } => {
                ("icons/git_branch.svg", primary, lanes.local(name))
            }
            RefPillKind::Branch(BranchMenuTarget::Remote { branch, .. }) => {
                ("icons/cloud.svg", secondary, lanes.remote(branch))
            }
            RefPillKind::Upstream {
                branch,
                place: UpstreamPlace::Here,
                ..
            } => ("icons/cloud.svg", secondary, lanes.local(branch)),
            RefPillKind::Upstream {
                place: UpstreamPlace::Elsewhere,
                ..
            } => ("icons/cloud.svg", secondary, None),
            RefPillKind::Tag(_) => ("icons/tag.svg", secondary, None),
            RefPillKind::Stash { .. } => (crate::view::icons::STASH_ICON_PATH, primary, None),
            RefPillKind::NoUpstream { .. } => (
                gitcomet_ui_kit::icons::NO_UPSTREAM_ICON_PATH,
                secondary,
                None,
            ),
        };
        let neutral = ChipColors {
            bg: chip_surface(theme),
            border: theme.colors.stroke.default,
        };
        let Some(lane) =
            lane.map(|color| LaneChipColors::new(theme, lane_rgba(theme, color, LaneTone::Full)))
        else {
            return Self {
                icon,
                icon_color: secondary,
                label_color,
                chip: neutral,
            };
        };
        Self {
            icon,
            icon_color: lane.icon,
            label_color,
            chip: ChipColors {
                bg: lane.bg,
                border: lane.border,
            },
        }
    }
}

/// What a chip's chevron opens, anchored under the whole chip. `invoker`
/// also names the chevron element.
struct ChipMenu {
    invoker: SharedString,
    kind: PopoverKind,
    tooltip: &'static str,
    enabled: bool,
}

/// What follows a local branch's badge.
#[derive(Debug, PartialEq)]
enum Companion {
    /// Its upstream, which points at this commit too.
    Upstream(BranchMenuTarget),
    /// Its upstream, which points at another commit.
    Elsewhere {
        target: BranchMenuTarget,
        divergence: Option<UpstreamDivergence>,
    },
    /// It has none, as the action bar's "No upstream" badge reads, and the
    /// repository has a remote to pick one from.
    NoUpstream,
    /// It has none and the repository has no remote, or its remotes have
    /// not loaded; or what it tracks is no remote branch the repository
    /// lists, as a local branch or a bare URL is not.
    Nothing,
}

/// Badges kept together: a local branch with what follows it, or a lone
/// ref.
#[derive(Debug, PartialEq)]
enum RefGroup {
    Stash { index: usize, message: String },
    Local { name: String, companion: Companion },
    Remote(BranchMenuTarget),
    Tag(String),
}

impl RefGroup {
    fn chips(&self) -> usize {
        match self {
            Self::Local {
                companion:
                    Companion::Upstream(_) | Companion::Elsewhere { .. } | Companion::NoUpstream,
                ..
            } => 2,
            Self::Local {
                companion: Companion::Nothing,
                ..
            }
            | Self::Stash { .. }
            | Self::Remote(_)
            | Self::Tag(_) => 1,
        }
    }

    /// How many refs on this commit the group names, for the "+N" of
    /// hidden ones; a "No upstream" chip names none, and neither does an
    /// upstream on another commit.
    fn refs(&self) -> usize {
        match self {
            Self::Local {
                companion: Companion::Upstream(_),
                ..
            } => 2,
            Self::Local {
                companion: Companion::Elsewhere { .. } | Companion::NoUpstream | Companion::Nothing,
                ..
            }
            | Self::Stash { .. }
            | Self::Remote(_)
            | Self::Tag(_) => 1,
        }
    }

    /// The group's badge, and the one that follows it.
    fn into_pills(self) -> (RefPillKind, Option<RefPillKind>) {
        match self {
            Self::Stash { index, message } => (RefPillKind::Stash { index, message }, None),
            Self::Local { name, companion } => {
                let paired = |divergence| RefPillKind::PairedBranch {
                    name: name.clone(),
                    divergence,
                };
                match companion {
                    Companion::Upstream(target) => (
                        paired(None),
                        Some(RefPillKind::Upstream {
                            branch: name,
                            target,
                            place: UpstreamPlace::Here,
                        }),
                    ),
                    Companion::Elsewhere { target, divergence } => (
                        paired(divergence),
                        Some(RefPillKind::Upstream {
                            branch: name,
                            target,
                            place: UpstreamPlace::Elsewhere,
                        }),
                    ),
                    Companion::NoUpstream => {
                        (paired(None), Some(RefPillKind::NoUpstream { branch: name }))
                    }
                    Companion::Nothing => {
                        (RefPillKind::Branch(BranchMenuTarget::local(name)), None)
                    }
                }
            }
            Self::Remote(target) => (RefPillKind::Branch(target), None),
            Self::Tag(name) => (RefPillKind::Tag(name), None),
        }
    }
}

/// Where a group stands among the refs on a commit; groups of one rank
/// keep the order the lists give them.
#[derive(Clone, Copy, Debug, Eq, Ord, PartialEq, PartialOrd)]
enum RefRank {
    /// The checked-out branch.
    Head,
    /// A remote's default branch (`refs/remotes/<remote>/HEAD`), alone or
    /// after the local branch that tracks it.
    DefaultBranch,
    Local,
    Remote,
    Tag,
}

/// The branches and tags on `commit`, grouped and ranked. Each local
/// branch is followed by the remote branch it tracks, wherever that points
/// and however many branches share it, or by a "No upstream" chip when it
/// has none. The checked-out branch's group comes first, then any remote's
/// default branch, so neither hides behind other local branches. A remote
/// branch stands alone only when no local branch here tracks it.
fn commit_ref_groups(repo: &RepoState, commit: &CommitId) -> Vec<RefGroup> {
    let head = repo.head_branch.ready().map(String::as_str);
    let on_commit = |target: &CommitId| target == commit;
    let locals = repo
        .branches
        .ready()
        .into_iter()
        .flat_map(|branches| branches.iter())
        .filter(|branch| on_commit(&branch.target));
    let listed_remotes = || {
        repo.remote_branches
            .ready()
            .into_iter()
            .flat_map(|branches| branches.iter())
    };
    let remotes: Vec<&gitcomet_core::domain::RemoteBranch> = listed_remotes()
        .filter(|branch| on_commit(&branch.target))
        .collect();
    let is_default = |remote: &str, branch: &str| {
        repo.remotes.ready().is_some_and(|known| {
            known.iter().any(|known| {
                known.name == remote && known.default_branch.as_deref() == Some(branch)
            })
        })
    };

    // With no remote, the picker a "No upstream" chip opens has nothing to
    // offer.
    let has_remote = repo
        .remotes
        .ready()
        .is_some_and(|remotes| !remotes.is_empty());

    let mut tracked = vec![false; remotes.len()];
    let mut ranked = Vec::new();
    for local in locals {
        let rank = if head == Some(local.name.as_str()) {
            RefRank::Head
        } else if local
            .upstream
            .as_ref()
            .is_some_and(|upstream| is_default(&upstream.remote, &upstream.branch))
        {
            RefRank::DefaultBranch
        } else {
            RefRank::Local
        };
        let companion = match &local.upstream {
            Some(upstream) => {
                let target = BranchMenuTarget::remote(&upstream.remote, &upstream.branch);
                let is_upstream = |remote: &&gitcomet_core::domain::RemoteBranch| {
                    remote.remote == upstream.remote && remote.name == upstream.branch
                };
                match remotes.iter().position(is_upstream) {
                    Some(ix) => {
                        tracked[ix] = true;
                        Companion::Upstream(target)
                    }
                    None if listed_remotes().any(|remote| is_upstream(&remote)) => {
                        Companion::Elsewhere {
                            target,
                            divergence: local.divergence,
                        }
                    }
                    // A local branch (remote `.`) or a bare URL: the badge's
                    // menu acts on a remote branch, and this is none.
                    None => Companion::Nothing,
                }
            }
            None if has_remote => Companion::NoUpstream,
            None => Companion::Nothing,
        };
        ranked.push((
            rank,
            RefGroup::Local {
                name: local.name.clone(),
                companion,
            },
        ));
    }
    for (remote, _) in remotes
        .iter()
        .zip(&tracked)
        .filter(|(_, tracked)| !**tracked)
    {
        let rank = if is_default(&remote.remote, &remote.name) {
            RefRank::DefaultBranch
        } else {
            RefRank::Remote
        };
        ranked.push((
            rank,
            RefGroup::Remote(BranchMenuTarget::remote(&remote.remote, &remote.name)),
        ));
    }
    if let Some(tags) = repo.tags.ready() {
        ranked.extend(
            tags.iter()
                .filter(|tag| on_commit(&tag.target))
                .map(|tag| (RefRank::Tag, RefGroup::Tag(tag.name.clone()))),
        );
    }
    ranked.sort_by_key(|(rank, _)| *rank);
    ranked.into_iter().map(|(_, group)| group).collect()
}

/// The groups that fit [`MAX_REF_PILLS`] badges, taken in order up to the
/// first that does not, so a later, smaller group never shows while an
/// earlier one hides; and the groups after them, which the card lists
/// only when expanded.
fn fit_ref_groups(mut groups: Vec<RefGroup>) -> (Vec<RefGroup>, Vec<RefGroup>) {
    let mut room = MAX_REF_PILLS;
    let shown = groups
        .iter()
        .take_while(|group| {
            let fits = group.chips() <= room;
            if fits {
                room -= group.chips();
            }
            fits
        })
        .count();
    let hidden = groups.split_off(shown);
    (groups, hidden)
}

/// How many refs `groups` name, for the "+N" of hidden ones.
fn ref_count(groups: &[RefGroup]) -> usize {
    groups.iter().map(RefGroup::refs).sum()
}

impl DetailsPaneView {
    /// The refs on `commit`, grouped and ranked: its stash entry first,
    /// then [`commit_ref_groups`].
    fn commit_ref_groups(&self, commit: &CommitId) -> Vec<RefGroup> {
        let Some(repo) = self.active_repo() else {
            return Vec::new();
        };
        let stash = self.listed_stash(commit).map(|stash| RefGroup::Stash {
            index: stash.index,
            message: stash.message.to_string(),
        });
        stash
            .into_iter()
            .chain(commit_ref_groups(repo, commit))
            .collect()
    }

    /// A short SHA whose body runs the chip's click and whose chevron opens
    /// the commit menu under the whole chip. While the card still shows the
    /// previous selection (`!current`) only copying stays live.
    fn commit_card_sha_chip(
        &self,
        chip: ShaChip,
        repo_id: RepoId,
        commit_id: CommitId,
        current: bool,
        cx: &mut gpui::Context<Self>,
    ) -> Div {
        let theme = AppTheme::current(cx);
        let body_enabled = current || matches!(chip, ShaChip::Commit { .. });
        let ui_scale = self.ui_scale();
        let menu_id = chip.menu_id();

        let body = div()
            .id(chip.id())
            .debug_selector(move || chip.id().to_string())
            .flex()
            .items_center()
            .gap_1()
            .px_2()
            .h_full()
            .font_family(crate::view::UI_MONOSPACE_FONT_FAMILY)
            .text_size(theme.ui_text(12.0))
            .control_interaction(
                components::InteractionStyle::new(theme),
                components::InteractionState::default().disabled(!body_enabled),
            )
            .child(crate::view::caches::short_commit_sha(commit_id.as_ref()).to_owned())
            .when_some(chip.icon(), |d, icon| {
                d.child(svg_icon(
                    icon,
                    theme.colors.foreground.secondary,
                    ui_scale.px(12.0),
                ))
            })
            .on_activate(
                !body_enabled,
                components::ControlActivation::Action,
                cx.listener({
                    let commit_id = commit_id.clone();
                    move |this, e: &ClickEvent, _w, cx| {
                        if !e.standard_click() {
                            return;
                        }
                        match chip {
                            ShaChip::Commit { .. } => this.copy_commit_sha(commit_id.clone(), cx),
                            ShaChip::Parent { .. } => {
                                this.reveal_commit_in_history(repo_id, commit_id.clone(), cx)
                            }
                        }
                    }
                }),
            )
            .gitcomet_tooltip(theme, chip.tooltip());

        let menu = ChipMenu {
            invoker: menu_id,
            kind: PopoverKind::CommitShaLinkMenu {
                repo_id,
                commit_id: commit_id.clone(),
                edit_message: matches!(chip, ShaChip::Commit { .. }),
            },
            tooltip: "Commit actions",
            enabled: current,
        };
        self.commit_card_chip(body, chip.colors(theme), menu, cx)
            .when(chip.washed(), |d| {
                d.debug_selector(|| "commit_card_sha_find_wash".to_string())
            })
    }

    /// A bordered chip: `body`, a divider and a chevron that opens `menu`
    /// under the whole chip.
    fn commit_card_chip(
        &self,
        body: impl IntoElement,
        colors: ChipColors,
        menu: ChipMenu,
        cx: &mut gpui::Context<Self>,
    ) -> Div {
        let theme = AppTheme::current(cx);
        let ui_scale = self.ui_scale();
        let ChipMenu {
            invoker,
            kind,
            tooltip,
            enabled,
        } = menu;
        let open = self
            .active_context_menu_invoker
            .as_ref()
            .is_some_and(|active| active == &invoker);
        let chip_bounds: Rc<Cell<Option<Bounds<Pixels>>>> = Rc::default();
        let chevron = div()
            .id(invoker.clone())
            .debug_selector({
                let invoker = invoker.clone();
                move || invoker.to_string()
            })
            .flex()
            .items_center()
            .justify_center()
            .px(CHIP_CHEVRON_PAD_X)
            .h_full()
            .control_interaction(
                components::InteractionStyle::new(theme),
                components::InteractionState::default()
                    .open(open)
                    .disabled(!enabled),
            )
            .child(svg_icon(
                "icons/chevron_down.svg",
                if open {
                    theme.colors.accent.foreground
                } else {
                    theme.colors.foreground.secondary
                },
                ui_scale.px(CHIP_CHEVRON_ICON_PX),
            ))
            .on_activate(
                !enabled,
                components::ControlActivation::Action,
                cx.listener({
                    let chip_bounds = Rc::clone(&chip_bounds);
                    move |this, e: &ClickEvent, window, cx| {
                        let Some(bounds) = chip_bounds.get().filter(|_| e.standard_click()) else {
                            return;
                        };
                        this.open_popover_for_bounds(
                            kind.clone().invoked_by(invoker.clone()),
                            bounds,
                            window,
                            cx,
                        );
                    }
                }),
            )
            .gitcomet_tooltip(theme, tooltip.into());

        div()
            .flex_none()
            .on_children_prepainted(move |children, _window, _cx| {
                chip_bounds.set(children.first().copied());
            })
            .child(
                div()
                    .flex()
                    .items_center()
                    .min_w(px(0.0))
                    .max_w_full()
                    .h(ui_scale.px(CHIP_HEIGHT_PX))
                    .rounded(px(theme.radii.control))
                    .border(px(CHIP_BORDER_PX))
                    .border_color(colors.border)
                    .bg(colors.bg)
                    .overflow_hidden()
                    .text_color(theme.colors.foreground.primary)
                    .child(body)
                    .child(
                        div()
                            .flex_none()
                            .w(px(CHIP_DIVIDER_PX))
                            .h_full()
                            .bg(colors.border),
                    )
                    .child(chevron.flex_none()),
            )
    }

    /// What [`Self::commit_card_chip`] adds around its body: the border, the
    /// divider and the chevron.
    fn commit_card_chip_chrome_width(&self, window: &Window) -> Pixels {
        let rem = window.rem_size();
        px(CHIP_BORDER_PX) * 2.0
            + px(CHIP_DIVIDER_PX)
            + CHIP_CHEVRON_PAD_X.to_pixels(rem) * 2.0
            + self.ui_scale().px(CHIP_CHEVRON_ICON_PX)
    }

    /// A ref with the log's icon. A branch is a chip in its lane's colours,
    /// as the log and the sidebar's worktree badges draw it, whose chevron
    /// opens the sidebar's branch menu; a "No upstream" chip's opens the
    /// upstream picker; a tag is a plain pill.
    ///
    /// Badges pack onto a line at [`REF_PILL_MIN_WIDTH_PX`], a "No upstream"
    /// chip at its whole width, so as many share it as fit, and then grow into the space the line has left, each up to
    /// its whole name. A name that still does not fit keeps the part after
    /// its last `/`, as the history graph's ref chips do, and shows in full
    /// in a tooltip.
    fn commit_card_ref_pill(
        &self,
        kind: RefPillKind,
        lanes: &BranchLaneColors,
        repo_id: RepoId,
        current: bool,
        window: &mut Window,
        cx: &mut gpui::Context<Self>,
    ) -> (Div, BadgeWidth) {
        let theme = AppTheme::current(cx);
        let ui_scale = self.ui_scale();
        let RefPillStyle {
            icon,
            icon_color,
            label_color,
            chip,
        } = RefPillStyle::of(&kind, lanes, theme);
        let name: SharedString = match &kind {
            RefPillKind::Branch(target) | RefPillKind::Upstream { target, .. } => {
                target.display_name()
            }
            RefPillKind::PairedBranch { name, .. } => name.clone(),
            RefPillKind::Tag(name) => name.clone(),
            // The chevron's menu names which stash; the pill says what it is.
            RefPillKind::Stash { .. } => "Stash".to_owned(),
            RefPillKind::NoUpstream { .. } => "No upstream".to_owned(),
        }
        .into();
        // Names the badge's elements. Each branch has its own "No upstream"
        // chip and its own upstream badge, which several branches may
        // share; `:` never appears in a ref name.
        let key: SharedString = match &kind {
            RefPillKind::NoUpstream { branch } => format!("{branch}:no-upstream").into(),
            RefPillKind::Upstream { branch, .. } => format!("{branch}:upstream").into(),
            RefPillKind::Branch(_)
            | RefPillKind::PairedBranch { .. }
            | RefPillKind::Tag(_)
            | RefPillKind::Stash { .. } => name.clone(),
        };
        let font = crate::font_preferences::current_ui_font(cx);
        let font_family = font.family.clone();
        let text_size = theme.ui_text(REF_TEXT_PX);
        let shape_width = |text: SharedString, window: &mut Window| {
            let font_size = text_size.to_pixels(window.rem_size());
            let run = gpui::TextRun {
                len: text.len(),
                font: font.clone(),
                ..Default::default()
            };
            window
                .text_system()
                .shape_line(text, font_size, &[run])
                .width
        };
        let text_width = shape_width(name.clone(), window);
        // Ahead then behind, each an arrow and a count in the log chip's
        // colours, after the name of a branch whose upstream is on another
        // commit; they never give way to the name.
        let divergence: Vec<(&'static str, gpui::Rgba, SharedString, Pixels)> = match &kind {
            RefPillKind::PairedBranch {
                divergence: Some(divergence),
                ..
            } => [
                (
                    "icons/arrow_up.svg",
                    theme.colors.status.success.foreground,
                    divergence.ahead,
                ),
                (
                    "icons/arrow_down.svg",
                    theme.colors.status.warning.foreground,
                    divergence.behind,
                ),
            ]
            .into_iter()
            .filter(|(_, _, count)| *count > 0)
            .map(|(icon, color, count)| {
                let count: SharedString = count.to_string().into();
                let width = shape_width(count.clone(), window);
                (icon, color, count, width)
            })
            .collect(),
            _ => Vec::new(),
        };
        let divergence_width = divergence
            .iter()
            .map(|(_, _, _, count_width)| {
                px(REF_LABEL_GAP_PX)
                    + ui_scale.px(REF_DIVERGENCE_ICON_PX)
                    + px(REF_DIVERGENCE_GAP_PX)
                    + *count_width
            })
            .sum::<Pixels>();
        let label_width = REF_LABEL_PAD_X.to_pixels(window.rem_size()) * 2.0
            + ui_scale.px(REF_ICON_PX)
            + px(REF_LABEL_GAP_PX)
            + text_width
            + divergence_width;
        // Basis at the packing width; grown at most to the whole name, with a
        // pixel to spare so rounding never cuts its last glyph. Only a group
        // alone on a line too narrow for it shrinks a badge below its basis.
        let sizing = match &kind {
            RefPillKind::NoUpstream { .. } => RefPillSizing::Whole,
            RefPillKind::PairedBranch { .. } | RefPillKind::Upstream { .. } => {
                RefPillSizing::Paired
            }
            RefPillKind::Branch(_) | RefPillKind::Tag(_) | RefPillKind::Stash { .. } => {
                RefPillSizing::GivesWay
            }
        };
        let badge_selector = format!("commit_card_ref_badge_{key}");
        let sized = move |badge: Div, natural: Pixels| {
            let natural = natural.ceil() + px(1.0);
            let without_name = natural - text_width;
            let (packed, shrink, floor) = match sizing {
                RefPillSizing::GivesWay => (
                    natural.min(ui_scale.px(REF_PILL_MIN_WIDTH_PX)),
                    1.0,
                    without_name,
                ),
                RefPillSizing::Paired => (natural, 1.0, without_name),
                RefPillSizing::Whole => (natural, 0.0, natural),
            };
            let width = BadgeWidth { packed, natural };
            let badge = badge
                .debug_selector(move || badge_selector)
                .flex_grow(1.0)
                .flex_shrink(shrink)
                .flex_basis(width.packed)
                .min_w(floor)
                .max_w(width.natural);
            (badge, width)
        };
        let label = div()
            .debug_selector({
                let key = key.clone();
                move || format!("commit_card_ref_{key}")
            })
            .flex()
            .items_center()
            .gap(px(REF_LABEL_GAP_PX))
            .min_w(px(0.0))
            .px(REF_LABEL_PAD_X)
            .h_full()
            .text_size(text_size)
            .text_color(label_color)
            .whitespace_nowrap()
            .child(svg_icon(icon, icon_color, ui_scale.px(REF_ICON_PX)))
            .child(
                components::TruncatedText::new(name.clone(), text_size)
                    .profile(components::TextTruncationProfile::RefLeaf)
                    .font_family(font_family)
                    .id(SharedString::from(format!("commit_card_ref_label_{key}")))
                    // Explicit: the line is shaped in a deferred closure that
                    // never sees the label's `.text_color`.
                    .text_color(label_color)
                    .flex(components::TruncatedTextFlex::Shrink)
                    .full_text_tooltip(self.tooltip_host.clone())
                    .render(cx),
            )
            .children(divergence.into_iter().map(|(icon, color, count, _)| {
                div()
                    .debug_selector({
                        let key = key.clone();
                        move || format!("commit_card_ref_divergence_{key}_{icon}")
                    })
                    .flex()
                    .flex_none()
                    .items_center()
                    .gap(px(REF_DIVERGENCE_GAP_PX))
                    .text_color(color)
                    .child(svg_icon(icon, color, ui_scale.px(REF_DIVERGENCE_ICON_PX)))
                    .child(count)
            }));
        let menu = match kind {
            RefPillKind::PairedBranch { name, .. } => ChipMenu {
                invoker: format!("commit_card_ref_menu_{key}").into(),
                kind: PopoverKind::BranchMenu {
                    repo_id,
                    target: BranchMenuTarget::local(name),
                },
                tooltip: "Branch actions",
                enabled: current,
            },
            RefPillKind::Branch(target) | RefPillKind::Upstream { target, .. } => ChipMenu {
                invoker: format!("commit_card_ref_menu_{key}").into(),
                kind: PopoverKind::BranchMenu { repo_id, target },
                tooltip: "Branch actions",
                enabled: current,
            },
            RefPillKind::Stash { index, message } => ChipMenu {
                invoker: format!("commit_card_stash_menu_{index}").into(),
                kind: PopoverKind::StashMenu {
                    repo_id,
                    index,
                    message,
                },
                tooltip: "Stash actions",
                enabled: current,
            },
            RefPillKind::NoUpstream { branch } => ChipMenu {
                invoker: format!("commit_card_upstream_menu_{branch}").into(),
                kind: PopoverKind::UpstreamPicker { repo_id, branch },
                tooltip: "Set upstream",
                enabled: current,
            },
            RefPillKind::Tag(_) => {
                let (badge, width) = sized(label, label_width);
                return (
                    badge
                        .h(ui_scale.px(CHIP_HEIGHT_PX))
                        .rounded(px(theme.radii.row)),
                    width,
                );
            }
        };
        // Unlike the SHA chips, a ref chip narrows below its whole name;
        // its label gives way and the chevron stays whole.
        let natural = label_width + self.commit_card_chip_chrome_width(window);
        sized(self.commit_card_chip(label, chip, menu, cx), natural)
    }

    /// A group's badges side by side, wrapping as one, so a branch never
    /// sits on another line than the upstream or "No upstream" chip after
    /// it; an arrow points from the branch to it, as in the action bar.
    /// A lone badge packs and grows as [`Self::commit_card_ref_pill`] says;
    /// a pair packs whole, so it wraps before its names are cut.
    /// The first group carries the rule from the parents in the gap before
    /// it, out of the flow: beside the parents it divides them from the
    /// refs, and when the group starts a line the ref row clips it, so no
    /// rule ends or starts a line.
    fn commit_card_ref_group(
        &self,
        group: RefGroup,
        after_parents: bool,
        lanes: &BranchLaneColors,
        repo_id: RepoId,
        current: bool,
        window: &mut Window,
        cx: &mut gpui::Context<Self>,
    ) -> Div {
        let theme = AppTheme::current(cx);
        let ui_scale = self.ui_scale();
        let gap = REF_GROUP_GAP.to_pixels(window.rem_size());
        let pair_gap = REF_PAIR_GAP.to_pixels(window.rem_size());
        let arrow_width = ui_scale.px(REF_PAIR_ARROW_PX);
        let branch = match &group {
            RefGroup::Local { name, .. } => Some(name.clone()),
            RefGroup::Stash { .. } | RefGroup::Remote(_) | RefGroup::Tag(_) => None,
        };
        let (first, second) = group.into_pills();
        let (badge, mut width) =
            self.commit_card_ref_pill(first, lanes, repo_id, current, window, cx);
        let mut row = div().flex().items_center().gap(REF_PAIR_GAP);
        if after_parents {
            row = row.relative().child(
                div()
                    .debug_selector(|| "commit_card_refs_divider".to_string())
                    .absolute()
                    .top_0()
                    .bottom_0()
                    .left(-(gap + px(REF_DIVIDER_WIDTH_PX)) * 0.5)
                    .w(px(REF_DIVIDER_WIDTH_PX))
                    .flex()
                    .items_center()
                    .child(
                        div()
                            .w_full()
                            .h(px(REF_DIVIDER_HEIGHT_PX))
                            .bg(theme.colors.stroke.default),
                    ),
            );
        }
        row = row.child(badge);
        if let Some(second) = second {
            let (badge, second_width) =
                self.commit_card_ref_pill(second, lanes, repo_id, current, window, cx);
            // A pair packs at its whole width: it takes a line of its own
            // before either name is cut.
            let natural = width.natural + pair_gap * 2.0 + arrow_width + second_width.natural;
            width = BadgeWidth {
                packed: natural,
                natural,
            };
            row = row
                .child(
                    div()
                        .debug_selector(move || {
                            format!(
                                "commit_card_upstream_arrow_{}",
                                branch.as_deref().unwrap_or_default()
                            )
                        })
                        .flex()
                        .flex_none()
                        .items_center()
                        .child(svg_icon(
                            "icons/arrow_right.svg",
                            theme.colors.foreground.secondary,
                            arrow_width,
                        )),
                )
                .child(badge);
        }
        // No minimum of its own: lines break at the basis, and alone on a
        // line too narrow the group shrinks as far as its badges allow.
        row.flex_grow(1.0)
            .flex_shrink(1.0)
            .flex_basis(width.packed)
            .min_w(px(0.0))
            .max_w(width.natural)
    }

    /// After the refs that fit: "+N" lists every ref on `commit` and its
    /// upstream, and "Show less" folds them back. Another commit starts
    /// folded.
    fn commit_card_refs_toggle(
        &self,
        commit: CommitId,
        expanded: bool,
        hidden_refs: usize,
        cx: &mut gpui::Context<Self>,
    ) -> Stateful<Div> {
        let theme = AppTheme::current(cx);
        let ui_scale = self.ui_scale();
        let (label, icon, tooltip): (SharedString, _, _) = if expanded {
            (
                "Show less".into(),
                "icons/chevron_up.svg",
                "Show fewer refs",
            )
        } else {
            (
                format!("+{hidden_refs}").into(),
                "icons/chevron_down.svg",
                "Show every ref on this commit",
            )
        };
        div()
            .id("commit_card_refs_toggle")
            .debug_selector(|| "commit_card_refs_toggle".to_string())
            .flex()
            .flex_none()
            .items_center()
            .gap_1()
            .px_1()
            .h(ui_scale.px(CHIP_HEIGHT_PX))
            .rounded(px(theme.radii.control))
            .text_size(theme.ui_text(12.0))
            .text_color(theme.colors.foreground.secondary)
            .control_interaction(
                components::InteractionStyle::new(theme),
                components::InteractionState::default(),
            )
            .child(label)
            .child(svg_icon(
                icon,
                theme.colors.foreground.secondary,
                ui_scale.px(CHIP_CHEVRON_ICON_PX),
            ))
            .on_activate(
                false,
                components::ControlActivation::Action,
                cx.listener(move |this, e: &ClickEvent, _window, cx| {
                    if !e.standard_click() {
                        return;
                    }
                    this.commit_refs_expanded = (!expanded).then(|| commit.clone());
                    cx.notify();
                }),
            )
            .gitcomet_tooltip(theme, tooltip.into())
    }

    pub(super) fn commit_details_card(
        &mut self,
        details: &CommitDetails,
        signature: Option<&gitcomet_core::domain::CommitSignature>,
        name_matches: &[std::ops::Range<usize>],
        sha_matched: bool,
        repo_id: RepoId,
        current: bool,
        window: &mut Window,
        cx: &mut gpui::Context<Self>,
    ) -> Stateful<Div> {
        let theme = AppTheme::current(cx);
        let ui_scale = self.ui_scale();
        let date = self.commit_details_date_display(details);
        let relative = (details.authored_at_unix != 0).then(|| {
            crate::view::date_time::format_relative_time(
                details.authored_at_unix,
                std::time::SystemTime::now(),
            )
        });
        let when = match (relative, date.is_empty()) {
            (Some(relative), false) => format!("{relative} · {date}"),
            (Some(relative), true) => relative,
            (None, _) => date,
        };

        let display_name = commit_details_author_display_name(details).to_owned();
        let wash = crate::view::rows::query_highlight_style(theme);
        let mut name_highlights: crate::view::commit_message_text::TextHighlights = name_matches
            .iter()
            .map(|range| (range.clone(), wash))
            .collect();
        crate::text_runs::sanitize_highlights(&display_name, &mut name_highlights);

        let sha_chip = self.commit_card_sha_chip(
            ShaChip::Commit {
                find_matched: sha_matched,
            },
            repo_id,
            details.id.clone(),
            current,
            cx,
        );

        let author = div()
            .debug_selector(|| "commit_card_author".to_string())
            .flex()
            .flex_auto()
            .items_center()
            .gap_2()
            .min_w(px(0.0))
            .child(components::author_avatar(theme, ui_scale, &display_name))
            .child(
                div()
                    .flex()
                    .flex_auto()
                    .flex_col()
                    .min_w(px(0.0))
                    .child(
                        div()
                            .text_size(theme.ui_text(14.0))
                            .font_weight(FontWeight::MEDIUM)
                            .line_clamp(1)
                            .truncate()
                            .unicode_bidi(gpui::UnicodeBidi::Plaintext)
                            .child(
                                gpui::StyledText::new(display_name)
                                    .with_highlights(name_highlights),
                            ),
                    )
                    .child(
                        div()
                            .text_size(theme.ui_text(12.0))
                            .text_color(theme.colors.foreground.secondary)
                            .line_clamp(1)
                            .whitespace_nowrap()
                            .child(when),
                    ),
            );
        let badges = div()
            .flex()
            .flex_none()
            .items_center()
            .gap_2()
            .when_some(signature, |row, signature| {
                row.child(commit_details_signature_badge(theme, signature))
            })
            .child(sha_chip);
        let top = div()
            .flex()
            .flex_wrap()
            .items_center()
            .gap_2()
            .w_full()
            .min_w(px(0.0))
            .child(author)
            .child(badges);

        let (mut groups, hidden) = fit_ref_groups(self.commit_ref_groups(&details.id));
        let refs_toggle = if hidden.is_empty() {
            None
        } else {
            let hidden_refs = ref_count(&hidden);
            let expanded = self.commit_refs_expanded.as_ref() == Some(&details.id);
            if expanded {
                groups.extend(hidden);
            }
            Some(self.commit_card_refs_toggle(details.id.clone(), expanded, hidden_refs, cx))
        };
        let lanes = match self.active_repo_index.get(&self.state) {
            Some(repo) => self.branch_lane_colors.get(repo),
            None => Arc::default(),
        };
        // Clips the rule before the refs when their first group starts a line.
        let mut bottom = div()
            .debug_selector(|| "commit_card_ref_row".to_string())
            .flex()
            .flex_wrap()
            .items_center()
            .gap(REF_GROUP_GAP)
            .overflow_hidden()
            .pt_2()
            .border_t_1()
            .border_color(theme.colors.stroke.subtle)
            .child(
                div()
                    .text_size(theme.ui_text(12.0))
                    .text_color(theme.colors.foreground.secondary)
                    .child(if details.parent_ids.len() > 1 {
                        "Parents"
                    } else {
                        "Parent"
                    }),
            );
        if details.parent_ids.is_empty() {
            bottom = bottom.child(
                div()
                    .text_size(theme.ui_text(12.0))
                    .text_color(theme.colors.foreground.secondary)
                    .child("none (root commit)"),
            );
        }
        for (index, parent) in details.parent_ids.iter().enumerate() {
            bottom = bottom.child(self.commit_card_sha_chip(
                ShaChip::Parent { number: index + 1 },
                repo_id,
                parent.clone(),
                current,
                cx,
            ));
        }
        for (index, group) in groups.into_iter().enumerate() {
            bottom = bottom.child(self.commit_card_ref_group(
                group,
                index == 0,
                &lanes,
                repo_id,
                current,
                window,
                cx,
            ));
        }
        bottom = bottom.children(refs_toggle);

        div()
            .id("commit_details_card")
            .debug_selector(|| "commit_details_card".to_string())
            .flex()
            .flex_col()
            .gap_2()
            .w_full()
            .min_w(px(0.0))
            .p_2()
            .border_1()
            .border_color(theme.colors.stroke.default)
            .rounded(px(theme.radii.panel))
            .child(top)
            .child(bottom)
    }
}

#[cfg(test)]
mod tests;

//! Worktree and upstream badge palette, labels and chips.

use super::*;
use crate::view::lane_colors::{ChipColors, LaneChipColors};

pub(in crate::view) const WORKTREE_ICON_PATH: &str = "icons/git_worktree.svg";

#[derive(Clone, Copy, Debug, PartialEq)]
pub(in crate::view) struct WorktreeBadgePalette {
    pub(in crate::view) bg: gpui::Rgba,
    pub(super) active_bg: gpui::Rgba,
    pub(in crate::view) border: gpui::Rgba,
    pub(in crate::view) hover_border: gpui::Rgba,
    pub(super) open_border: gpui::Rgba,
    open_hover_border: gpui::Rgba,
    pub(in crate::view) icon: gpui::Rgba,
    pub(super) open_icon: gpui::Rgba,
    pub(in crate::view) text: gpui::Rgba,
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub(super) struct WorktreeBadgeColors {
    pub(super) bg: gpui::Rgba,
    pub(super) border: gpui::Rgba,
    hover_border: gpui::Rgba,
    pub(super) icon: gpui::Rgba,
    pub(super) text: gpui::Rgba,
}

impl WorktreeBadgeColors {
    pub(super) fn with_menu_open(self, theme: AppTheme, open: bool) -> Self {
        if !open {
            return self;
        }
        let menu = ChipColors::menu_open(theme);
        Self {
            bg: menu.bg,
            border: menu.border,
            text: theme.colors.foreground.emphasis,
            ..self
        }
    }

    fn from_lane(theme: AppTheme, lane: gpui::Rgba, text: gpui::Rgba) -> Self {
        let chip = LaneChipColors::new(theme, lane);
        Self {
            bg: chip.bg,
            border: chip.border,
            hover_border: chip.strong_border,
            icon: chip.icon,
            text,
        }
    }
}

/// Shared chip palette for the sidebar badges (workspace/worktree/upstream),
/// with a transparent body and a quiet border at rest. Badges that refer to an
/// open workspace use the main canvas surface on light themes and a lighter,
/// raised surface on dark themes. Their text stays high-contrast and the icon
/// retains the workspace state color.
pub(in crate::view) fn worktree_badge_palette(theme: AppTheme) -> WorktreeBadgePalette {
    let transparent = gpui::rgba(0x00000000);
    let text = theme.colors.foreground.emphasis;
    WorktreeBadgePalette {
        bg: transparent,
        active_bg: crate::view::lane_colors::chip_surface(theme),
        border: with_alpha(theme.colors.stroke.default, 0.90),
        hover_border: with_alpha(
            theme.colors.foreground.secondary,
            if theme.is_dark { 0.55 } else { 0.40 },
        ),
        open_border: with_alpha(
            theme.colors.accent.foreground,
            if theme.is_dark { 0.56 } else { 0.34 },
        ),
        open_hover_border: with_alpha(
            theme.colors.accent.foreground,
            if theme.is_dark { 0.72 } else { 0.46 },
        ),
        icon: theme.colors.foreground.secondary,
        open_icon: theme.colors.accent.foreground,
        text,
    }
}

pub(super) fn worktree_badge_colors(
    palette: WorktreeBadgePalette,
    is_open: bool,
) -> WorktreeBadgeColors {
    WorktreeBadgeColors {
        bg: if is_open {
            palette.active_bg
        } else {
            palette.bg
        },
        border: if is_open {
            palette.open_border
        } else {
            palette.border
        },
        hover_border: if is_open {
            palette.open_hover_border
        } else {
            palette.hover_border
        },
        icon: if is_open {
            palette.open_icon
        } else {
            palette.icon
        },
        text: palette.text,
    }
}

/// Worktree chip colours in a branch's lane, as the log draws them; `neutral`
/// when the log has no lane for it.
pub(super) fn lane_badge_colors(
    theme: AppTheme,
    neutral: WorktreeBadgeColors,
    lane: Option<(gpui::Rgba, crate::view::lane_colors::LaneTone)>,
) -> WorktreeBadgeColors {
    let Some((lane, tone)) = lane else {
        return neutral;
    };
    WorktreeBadgeColors::from_lane(
        theme,
        lane,
        crate::view::lane_colors::label_rgba(theme, neutral.text, tone),
    )
}

/// A configured upstream is the active remote relationship, so its status chip
/// uses the same colors as a worktree badge whose workspace is open.
pub(super) fn upstream_badge_colors(palette: WorktreeBadgePalette) -> WorktreeBadgeColors {
    worktree_badge_colors(palette, true)
}

/// What a worktree has checked out. An open tab's live HEAD wins over the
/// listing, which can lag behind it.
#[derive(Clone, Debug, Eq, PartialEq)]
pub(in crate::view::rows) enum WorktreeHead {
    Branch(SharedString),
    Detached,
    /// Neither the tab nor the listing says.
    Unknown,
}

impl WorktreeHead {
    pub(in crate::view::rows) fn of(
        branch: Option<&SharedString>,
        detached: bool,
        open_repo: Option<&RepoState>,
    ) -> Self {
        if let Some(open_repo) = open_repo {
            if open_repo.detached_head_commit.is_some() {
                return Self::Detached;
            }
            match &open_repo.head_branch {
                Loadable::Ready(head_branch) if head_branch != "HEAD" => {
                    return Self::Branch(SharedString::new(head_branch.as_str()));
                }
                Loadable::Ready(_) if detached => return Self::Detached,
                _ => {}
            }
        }
        match branch {
            Some(branch) => Self::Branch(branch.clone()),
            None if detached => Self::Detached,
            None => Self::Unknown,
        }
    }

    pub(in crate::view::rows) fn branch(&self) -> Option<&SharedString> {
        match self {
            Self::Branch(branch) => Some(branch),
            Self::Detached | Self::Unknown => None,
        }
    }
}

pub(in crate::view::rows) fn worktree_branch_badge_label(
    branch: Option<&SharedString>,
    detached: bool,
    open_repo: Option<&RepoState>,
) -> Option<SharedString> {
    match WorktreeHead::of(branch, detached, open_repo) {
        WorktreeHead::Branch(branch) => Some(branch),
        WorktreeHead::Detached => Some("(detached)".into()),
        WorktreeHead::Unknown => None,
    }
}

/// `"{branch} · {folder}"` — the branch says what is checked out, the folder says
/// which worktree it is checked out in, and only the pair is unambiguous when
/// several worktrees sit on related branches.
///
/// Falls back to the folder alone when there is no branch to name, and to the
/// branch alone when the path has no final component.
pub(in crate::view) fn worktree_origin_label(
    branch: Option<&str>,
    detached: bool,
    path: &std::path::Path,
) -> SharedString {
    let branch =
        worktree_branch_badge_label(branch.map(SharedString::new).as_ref(), detached, None);
    let folder = path
        .file_name()
        .map(|name| name.to_string_lossy().into_owned());
    match (branch, folder) {
        (Some(branch), Some(folder)) => SharedString::new(format!("{branch} · {folder}")),
        (Some(branch), None) => branch,
        (None, Some(folder)) => SharedString::new(folder),
        (None, None) => "worktree".into(),
    }
}

/// Height of a worktree badge. Comfortable lifts it with the rows and title
/// bars it sits in.
const WORKTREE_BADGE_HEIGHT_PX: f32 = 18.0;
const WORKTREE_BADGE_COMFORTABLE_HEIGHT_PX: f32 = 24.0;

pub(in crate::view) fn worktree_badge_height(scale: impl Into<ui_scale::UiScale>) -> Pixels {
    scale.into().row_height(
        WORKTREE_BADGE_HEIGHT_PX,
        WORKTREE_BADGE_COMFORTABLE_HEIGHT_PX,
    )
}

/// Marks content belonging to another worktree in history, details and diff
/// headers. Worktree chips share their interaction profile; callers supply the
/// action.
pub(in crate::view) fn worktree_origin_chip(
    id: impl Into<gpui::ElementId>,
    theme: AppTheme,
    label: SharedString,
    icon_size: Pixels,
    height: Pixels,
    max_width: Pixels,
    pad_x: Pixels,
) -> gpui::Stateful<gpui::Div> {
    worktree_origin_chip_with_lane(
        id, theme, label, icon_size, height, max_width, pad_x, None, false,
    )
}

/// A worktree chip drawn like the log's branch chips: the solid chip surface,
/// lane border and icon, and the label in the row's commit-message colour.
#[derive(Clone, Copy, Debug)]
pub(in crate::view) struct LaneChipStyle {
    pub(in crate::view) lane: gpui::Rgba,
    pub(in crate::view) label: gpui::Rgba,
    pub(in crate::view) text_size: gpui::Rems,
}

pub(in crate::view) fn worktree_origin_chip_with_lane(
    id: impl Into<gpui::ElementId>,
    theme: AppTheme,
    label: SharedString,
    icon_size: Pixels,
    height: Pixels,
    max_width: Pixels,
    pad_x: Pixels,
    lane: Option<LaneChipStyle>,
    menu_open: bool,
) -> gpui::Stateful<gpui::Div> {
    let (colors, text_size) = match lane {
        Some(style) => (
            WorktreeBadgeColors::from_lane(theme, style.lane, style.label),
            style.text_size,
        ),
        None => (
            worktree_badge_colors(worktree_badge_palette(theme), false),
            theme.ui_text(12.0),
        ),
    };
    let colors = colors.with_menu_open(theme, menu_open);
    div()
        .id(id)
        .control_interaction(
            worktree_badge_interaction(theme, colors),
            controls::InteractionState::default().open(menu_open),
        )
        .flex()
        .items_center()
        .gap_1()
        .flex_shrink_0()
        .max_w(max_width)
        .px(pad_x)
        .h(height)
        .rounded(px(theme.radii.control))
        .border_1()
        .border_color(colors.border)
        .child(svg_icon(WORKTREE_ICON_PATH, colors.icon, icon_size))
        .child(
            div()
                .min_w(px(0.0))
                .text_size(text_size)
                .text_color(colors.text)
                .line_clamp(1)
                .whitespace_nowrap()
                .text_ellipsis()
                .child(label),
        )
}

pub(super) fn worktree_badge_interaction(
    theme: AppTheme,
    colors: WorktreeBadgeColors,
) -> controls::InteractionStyle {
    controls::InteractionStyle::new(theme)
        .persistent_background(ChipColors::menu_open(theme).bg)
        .hover(
            gpui::StyleRefinement::default()
                .bg(theme.hover_overlay())
                .border_color(colors.hover_border)
                .text_color(colors.text),
        )
        .pressed(
            gpui::StyleRefinement::default()
                .bg(theme.active_overlay())
                .border_color(colors.hover_border)
                .text_color(colors.text),
        )
        .resting_background(colors.bg)
}

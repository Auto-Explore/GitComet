use super::*;
use crate::kit::click::PointerClickExt as _;
use crate::kit::interaction::{self as controls, ControlInteractionExt as _};
use crate::ui_scale;
use crate::view::components::InteractiveRowExt as _;
use crate::view::sidebar_presentation::SidebarPresentation;
use crate::view::sidebar_sticky::SidebarRowSurface;
use crate::view::worktree_checkouts::WorktreeHead;
use gitcomet_core::domain::LogScope;
use gitcomet_core::domain::SubmoduleStatus;
use palette::IntoColor;
use std::num::NonZeroU32;

mod badges;
mod branch_lookup;
pub(in crate::view) mod branch_rows;
mod file_rows;
mod search_labels;

pub(in crate::view) use badges::*;
pub(in crate::view) use branch_lookup::*;
pub(in crate::view) use file_rows::change_file_menu;
use search_labels::*;

/// Row height of every continuous list in the sidebar. The tabs swap lists in
/// place, so a differing rhythm would make the rows jump.
const SIDEBAR_TREE_ROW_HEIGHT_PX: f32 = 24.0;
const SIDEBAR_TREE_COMFORTABLE_ROW_HEIGHT_PX: f32 = 30.0;
const SIDEBAR_SECTION_COMFORTABLE_HEIGHT_PX: f32 = 36.0;

/// Unscaled height shared by both sidebar modes. Round the density ramp before
/// scaling so natural rows and sticky overlays use the same slot geometry.
pub(in crate::view) fn sidebar_list_row_height_px(theme: AppTheme) -> f32 {
    theme
        .metrics
        .row_height(
            SIDEBAR_TREE_ROW_HEIGHT_PX,
            SIDEBAR_TREE_COMFORTABLE_ROW_HEIGHT_PX,
        )
        .round()
}

pub(in crate::view) fn sidebar_list_row_height(
    theme: AppTheme,
    ui_scale_percent: u32,
) -> gpui::Pixels {
    ui_scale::design_px_from_percent(sidebar_list_row_height_px(theme), ui_scale_percent)
}

pub(in crate::view) fn sidebar_section_height(
    theme: AppTheme,
    ui_scale_percent: u32,
) -> gpui::Pixels {
    let height = theme.metrics.row_height(
        SIDEBAR_TREE_ROW_HEIGHT_PX,
        SIDEBAR_SECTION_COMFORTABLE_HEIGHT_PX,
    );
    ui_scale::design_px_from_percent(height.round(), ui_scale_percent)
}

/// One line of an item's details: room for a small button.
const SIDEBAR_DETAILS_LINE_PX: f32 = 22.0;
/// The gap between an item's last detail line and the next row.
const SIDEBAR_DETAILS_GAP_PX: f32 = 6.0;

pub(in crate::view) fn sidebar_details_line_height(ui_scale_percent: u32) -> gpui::Pixels {
    ui_scale::design_px_from_percent(SIDEBAR_DETAILS_LINE_PX, ui_scale_percent)
}

pub(in crate::view) fn sidebar_details_gap(ui_scale_percent: u32) -> gpui::Pixels {
    ui_scale::design_px_from_percent(SIDEBAR_DETAILS_GAP_PX, ui_scale_percent)
}

#[cfg(test)]
mod tests;

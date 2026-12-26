//! Focused-mergetool mode, and taking one side of a conflict as a file.

use super::*;

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub(in crate::view::panes::diff) enum ClearDiffSelectionAction {
    ClearSelection,
    ExitFocusedMergetool,
}

pub(in crate::view::panes::diff) fn clear_diff_selection_action(
    view_mode: GitCometViewMode,
) -> ClearDiffSelectionAction {
    match view_mode {
        GitCometViewMode::Normal | GitCometViewMode::FocusedDiff => {
            ClearDiffSelectionAction::ClearSelection
        }
        GitCometViewMode::FocusedMergetool => ClearDiffSelectionAction::ExitFocusedMergetool,
    }
}

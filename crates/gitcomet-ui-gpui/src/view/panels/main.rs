use super::*;

use conflict_frame::ConflictFrame;

mod binary_conflict;
mod conflict_frame;
mod conflict_resolver_view;
mod decision_conflict;
mod diff;
mod diff_bar;
mod diff_text;
mod diff_view;
mod diff_view_helpers;
mod history;
mod keep_delete_conflict;
mod next_file_advance;
mod status_nav;
mod text_format_strip;

#[cfg(test)]
pub(super) use diff_bar::position_label;

pub(super) fn show_external_mergetool_actions(view_mode: GitCometViewMode) -> bool {
    matches!(view_mode, GitCometViewMode::Normal)
}

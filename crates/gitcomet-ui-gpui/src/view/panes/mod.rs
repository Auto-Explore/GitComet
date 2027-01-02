mod details;
pub(in crate::view) mod diff;
pub(in crate::view) mod file_history;
pub(in crate::view) mod history;
pub(in crate::view) mod main;
mod reflog;
mod sidebar;

pub(super) use details::{
    CommitRewordDraft, CommitRewordSubmission, ComparisonCardCache, ComparisonOrderCache,
    DetailsPaneInit, DetailsPaneView, RECENT_COMMIT_MESSAGES_LIMIT,
};
pub(crate) use diff::DiffRenderer;
pub(in crate::view) use diff::DiffRendererInit;
#[cfg(feature = "benchmarks")]
pub use diff::merge::{MergeToolFixture, MergeToolMetrics};
pub(in crate::view) use diff::read_worktree_file_for_editing;
pub(super) use history::HistoryView;
#[allow(unused_imports)]
pub(in crate::view) use history::{
    HistoryColumnDragLayout, HistoryPrimarySelection, HistoryRowHoverArea,
    history_column_resize_drag_params, history_column_resize_max_width,
    history_column_resize_state, history_primary_selection, history_resize_state_visible_columns,
    history_visible_columns_for_layout, history_visible_columns_for_layout_with_resize_state,
};
#[cfg(test)]
#[allow(unused_imports)]
pub(in crate::view) use history::{
    history_resize_state_preserves_visible_columns,
    history_resize_state_visible_columns_for_current_width,
};
pub(crate) use main::MainPaneView;
pub(super) use reflog::{ReflogPaneInit, ReflogPaneView};
pub(in crate::view) use sidebar::explorer_operations::ExplorerDrag;
pub(in crate::view) use sidebar::file_browser_search_is_active;
pub(in crate::view) use sidebar::hidden_sections;
pub(in crate::view) use sidebar::section_preferences;
pub(super) use sidebar::{CollapsedSidebarSection, SidebarPaneView};
pub(in crate::view) use sidebar::{ExplorerAction, SidebarExtensionTabs, SidebarHeaderChanged};
#[cfg(feature = "benchmarks")]
pub use sidebar::{SidebarStickyFrameFixture, SidebarStickyGeometry};

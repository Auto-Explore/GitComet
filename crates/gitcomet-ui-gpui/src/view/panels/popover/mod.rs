use super::*;
use crate::view::components::ControlInteractionExt;
use crate::view::gitcomet_view_requests::{RootRequest, RootRequests as _};
use gitcomet_core::services::InteractiveRebaseAction;
use gitcomet_ui_kit::focus_order::{self, TabScope};
use std::rc::Rc;

mod abort_wait;
mod add_repo_menu;
mod add_to_gitignore_prompt;
mod annex_prompt;
mod app_menu;
mod apply_file_change_confirm;
mod author_filter;
pub(in crate::view) mod bare_mode;
mod branch_exists_prompt;
mod branch_picker;
mod checkout_remote_branch_prompt;
mod cherry_pick_commit_confirm;
mod clone_repo;
mod close_deletes_confirm;
mod close_guard_confirm;
mod close_repo_group;
mod commit_mainline;
mod commit_prompt;
pub(in super::super) mod context_menu;
pub(in crate::view) use context_menu::compare_with_mark_label;
mod create_branch_from_ref_prompt;
mod create_tag_prompt;
mod delete_branches_confirm;
mod delete_permanently_confirm;
mod delete_remote_branch_confirm;
mod dialog_size;
mod discard_changes_confirm;
mod discard_folder_changes_confirm;
mod error_details;
mod extension_dialog;
pub(in crate::view) use extension_dialog::OnClosed;
pub(super) use extension_dialog::hosted_menu_entries;
mod file_history_file_picker;
mod filesystem_conflict_prompt;
mod filesystem_unsaved_edits_confirm;
mod fingerprint;
mod force_push_confirm;
pub(in crate::view) mod git_flow;
mod hook_activity;
mod interactive_cherry_pick_confirm;
mod keyboard_shortcuts;
mod linked_push_confirm;
mod menu_layer;
mod merge_abort_confirm;
mod merge_commit_confirm;
pub(in crate::view) mod picker_nav;
mod picker_row_menu;
mod pull_reconcile_prompt;
mod push_set_upstream_prompt;
mod rebase_onto_confirm;
mod remote_add_prompt;
mod remote_branch_picker;
mod remote_edit_url_prompt;
mod remote_remove_confirm;
mod rename_branch_prompt;
mod repo_picker;
mod repository_requirements;
mod reset_prompt;
mod restore_paths_confirm;
mod revert_commit_confirm;
pub(in crate::view) mod rows_cache;
mod search_inputs;
mod squash_prompt;
mod stage_conflict_markers_confirm;
mod stash_actions;
mod stash_branch_prompt;
mod stash_drop_confirm;
mod stash_picker_prompt;
mod stash_prompt;
mod submenus;
mod submodule_add_prompt;
mod submodule_change_pointer_prompt;
mod submodule_checkout_confirm;
mod submodule_leave_behind_confirm;
mod submodule_picker;
mod submodule_remove_confirm;
mod submodule_trust_confirm;
mod tag_push;
mod terminal_shutdown_confirm;
mod trash_files_confirm;
mod unpushed_submodules_confirm;
mod unsaved_file_edits_confirm;
mod worktree_add_prompt;
mod worktree_badge_picker;
mod worktree_picker;
mod worktree_remove_confirm;

#[derive(Clone, Debug)]
enum PopoverAnchor {
    Point(Point<Pixels>),
    Bounds(Bounds<Pixels>),
    Centered,
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub(in super::super) struct PopoverWidthSpec {
    preferred: f32,
    min: f32,
    max: f32,
}

impl PopoverWidthSpec {
    pub(in super::super) const fn fixed(width: f32) -> Self {
        Self {
            preferred: width,
            min: width,
            max: width,
        }
    }

    pub(in super::super) const fn range(preferred: f32, min: f32, max: f32) -> Self {
        Self {
            preferred,
            min,
            max,
        }
    }

    pub(in super::super) fn preferred_px(self, ui_scale: ui_scale::UiScale) -> Pixels {
        ui_scale.px(self.preferred)
    }

    pub(in super::super) fn min_px(self, ui_scale: ui_scale::UiScale) -> Pixels {
        ui_scale.px(self.min)
    }

    pub(in super::super) fn max_px(self, ui_scale: ui_scale::UiScale) -> Pixels {
        ui_scale.px(self.max)
    }
}

const DEFAULT_CONTEXT_MENU_WIDTH: PopoverWidthSpec = PopoverWidthSpec::range(260.0, 180.0, 380.0);
const NARROW_CONTEXT_MENU_WIDTH: PopoverWidthSpec = PopoverWidthSpec::range(220.0, 160.0, 220.0);
const TEXT_FORMAT_MENU_WIDTH: PopoverWidthSpec = PopoverWidthSpec::range(300.0, 220.0, 360.0);
/// The sort menu's labels name both what is ordered and which way ("File type:
/// Descending"), which is wider than `NARROW` leaves room for -- at 220px the
/// icon column and padding leave ~150px of ink and the longest label ellipsises.
const SORT_CONTEXT_MENU_WIDTH: PopoverWidthSpec = PopoverWidthSpec::range(260.0, 220.0, 300.0);
const REBASE_ACTION_MENU_WIDTH: PopoverWidthSpec = PopoverWidthSpec::fixed(110.0);
const REBASE_AUTOSQUASH_MENU_WIDTH: PopoverWidthSpec = PopoverWidthSpec::fixed(190.0);
const CHANGE_TRACKING_MENU_WIDTH: PopoverWidthSpec = PopoverWidthSpec::range(220.0, 220.0, 320.0);
const DIFF_ACTION_MENU_WIDTH: PopoverWidthSpec = PopoverWidthSpec::range(240.0, 200.0, 320.0);
const MERGETOOL_SETTINGS_MENU_WIDTH: PopoverWidthSpec =
    PopoverWidthSpec::range(320.0, 280.0, 420.0);
const DIFF_EDITOR_MENU_WIDTH: PopoverWidthSpec = PopoverWidthSpec::range(260.0, 200.0, 340.0);
const CONFLICT_INPUT_MENU_WIDTH: PopoverWidthSpec = PopoverWidthSpec::range(220.0, 180.0, 280.0);
const CONFLICT_CHUNK_MENU_WIDTH: PopoverWidthSpec = PopoverWidthSpec::range(320.0, 220.0, 360.0);
const CONFLICT_OUTPUT_MENU_WIDTH: PopoverWidthSpec = PopoverWidthSpec::range(240.0, 200.0, 300.0);
const STASH_MENU_WIDTH: PopoverWidthSpec = PopoverWidthSpec::range(220.0, 180.0, 360.0);
/// Wider than the sibling column menus: it carries a search box, and author
/// names run long — "Firstname Middlename Lastname" truncates at the menu
/// default.
const HISTORY_AUTHOR_FILTER_WIDTH: PopoverWidthSpec = PopoverWidthSpec::range(320.0, 240.0, 420.0);
const REPO_TAB_MENU_WIDTH: PopoverWidthSpec = PopoverWidthSpec::fixed(360.0);
/// Rows read "origin — github.com/owner/repo", so wider than a plain menu.
const REMOTE_WEB_PICKER_WIDTH: PopoverWidthSpec = PopoverWidthSpec::range(360.0, 260.0, 520.0);
const PICKER_WIDTH: PopoverWidthSpec = PopoverWidthSpec::range(420.0, 420.0, 820.0);
const LARGE_PICKER_WIDTH: PopoverWidthSpec = PopoverWidthSpec::range(520.0, 520.0, 820.0);
const DIALOG_320_WIDTH: PopoverWidthSpec = PopoverWidthSpec::fixed(320.0);
const DIALOG_360_WIDTH: PopoverWidthSpec = PopoverWidthSpec::fixed(360.0);
const DIALOG_380_WIDTH: PopoverWidthSpec = PopoverWidthSpec::fixed(380.0);
const DIALOG_420_WIDTH: PopoverWidthSpec = PopoverWidthSpec::fixed(420.0);
const DIALOG_440_WIDTH: PopoverWidthSpec = PopoverWidthSpec::fixed(440.0);
const DIALOG_460_WIDTH: PopoverWidthSpec = PopoverWidthSpec::fixed(460.0);
const DIALOG_540_WIDTH: PopoverWidthSpec = PopoverWidthSpec::fixed(540.0);
const DIALOG_640_WIDTH: PopoverWidthSpec = PopoverWidthSpec::fixed(640.0);
const DIALOG_900_WIDTH: PopoverWidthSpec = PopoverWidthSpec::fixed(900.0);
// Leaves enough room for “Open in code editor” and its three-key shortcut
// badge to remain on one line on non-macOS platforms.
const APP_MENU_WIDTH: PopoverWidthSpec = PopoverWidthSpec::fixed(320.0);

/// A prompt's Cancel and submit buttons, held so the prompt can focus them;
/// Tab reaches them in the order they are painted.
pub(super) struct DialogFocus {
    pub(super) cancel: FocusHandle,
    pub(super) submit: FocusHandle,
}

impl DialogFocus {
    fn new(cx: &mut gpui::Context<PopoverHost>) -> Self {
        Self {
            cancel: focus_order::field(cx),
            submit: focus_order::field(cx),
        }
    }
}

pub(in super::super) struct PopoverHost {
    window_id: gpui::WindowId,
    store: crate::view::pane_store::PaneStore,
    history_store: crate::view::pane_store::PaneStore,
    primary_diff_renderer: Entity<DiffRenderer>,
    main_pane: Entity<MainPaneView>,
    extension_dialog: Option<extension_dialog::ExtensionDialog>,
    state: Arc<AppState>,
    active_repo_index: ActiveRepoIndex,
    date_time_format: DateTimeFormat,
    timezone: Timezone,
    show_timezone: bool,
    history_relative_dates: bool,
    git_activity_auto_open: gitcomet_state::model::GitActivityAutoOpen,
    change_tracking_view: ChangeTrackingView,
    menu_generation: u64,
    diff_settings_subscription: Option<gpui::Subscription>,
    _ui_model_subscription: gpui::Subscription,
    _repo_picker_search_input_subscription: Option<gpui::Subscription>,
    _branch_picker_search_input_subscription: Option<gpui::Subscription>,
    _remote_branch_picker_search_input_subscription: Option<gpui::Subscription>,
    _worktree_picker_search_input_subscription: Option<gpui::Subscription>,
    _worktree_badge_picker_search_input_subscription: Option<gpui::Subscription>,
    _submodule_picker_search_input_subscription: Option<gpui::Subscription>,
    _history_author_filter_search_input_subscription: Option<gpui::Subscription>,
    _squash_message_input_subscription: gpui::Subscription,
    _squash_description_input_subscription: gpui::Subscription,
    _prompt_input_subscriptions: Vec<gpui::Subscription>,
    notify_fingerprint: fingerprint::NotifyFingerprint,
    root_view: WeakEntity<GitCometView>,
    /// Mirror of the root view's mode, which is fixed for the window's lifetime.
    /// Held here because menu models are built while the root view's update
    /// borrow is active, so its entity can't be read at that point.
    root_view_mode: GitCometViewMode,
    /// The window shows a gate instead of its repository.
    window_gated: bool,
    pub(in crate::view) extension_editor_available: bool,
    tooltip_host: WeakEntity<TooltipHost>,
    diff_renderer: Entity<DiffRenderer>,
    details_pane: Entity<DetailsPaneView>,
    reflog_pane: Entity<ReflogPaneView>,
    sidebar_pane: Entity<SidebarPaneView>,
    /// Mirror of the sidebar pane's pinned branches, keyed by repository
    /// workdir. Kept here because context menus are built from click handlers
    /// that already hold the sidebar pane's update borrow, so its entity can't
    /// be read at that point.
    pinned_branches_by_repo:
        std::collections::BTreeMap<std::path::PathBuf, std::collections::BTreeSet<String>>,
    /// Mirror of the sidebar's branch filter, for the same reason.
    branch_filter_query: String,
    branch_search: crate::view::sidebar_search::SidebarSearch,

    tag_push_preview_key: Option<u64>,
    tag_push_cancellations: Vec<gitcomet_core::services::CancellationToken>,
    pending_tag_push: Option<tag_push::PendingTagPush>,
    popover: Option<PopoverKind>,
    /// The confirmed abort the open confirmation waits to run.
    abort_wait: Option<abort_wait::AbortWait>,
    popover_anchor: Option<PopoverAnchor>,
    hook_activity_selected: Option<GitOperationId>,
    hook_activity_text: hook_activity::TextState,
    hook_activity_history_scroll: ScrollHandle,
    hook_activity_hooks_scroll: ScrollHandle,
    hook_activity_output_scroll: ScrollHandle,
    /// The error shown in the error details dialog, by its toast id.
    error_details_selected: Option<u64>,
    error_details_text: error_details::TextState,
    error_details_scroll: ScrollHandle,
    error_details_rail_scroll: ScrollHandle,
    keyboard_shortcuts: keyboard_shortcuts::State,
    /// Explicit 1-based mainline selected in the open merge-commit
    /// cherry-pick or revert confirmation. Reset every time either opens.
    commit_mainline: Option<usize>,
    /// The lease the open force-push confirmation pushes with, taken when it
    /// opened so a later fetch cannot move it.
    force_push_lease: Option<gitcomet_core::services::ForcePushLease>,
    context_menu_focus_handle: FocusHandle,
    /// Focus held by the menu or confirmation's invoker, restored on dismissal.
    menu_invoker_focus: Option<FocusHandle>,
    focus_return: Option<FocusHandle>,
    markdown_image_approval: Option<crate::view::markdown_interaction::MarkdownInteraction>,
    menu: crate::view::MenuContext,
    active_invoker: Option<SharedString>,
    /// Whether the open popover was invoked from inside the diff panel.
    ///
    /// Some menus — the web link menu above all — can be raised from either the
    /// diff panel or the commit details pane, and only the former should hand
    /// focus back to the diff panel when it closes.
    popover_opened_from_diff_panel: bool,
    /// Keeps Tab inside the open popover.
    tab_scope: TabScope,
    /// Every picker search field made so far.
    picker_search_inputs: Vec<Entity<components::TextInput>>,
    context_menu_selected_ix: Option<usize>,
    submenus: submenus::Submenus,
    worktree_menu_location: Option<(std::path::PathBuf, Option<bool>)>,
    worktree_menu_location_task: Option<gpui::Task<()>>,
    context_menu_scroll: ScrollHandle,
    /// Where the open context menu sits, measured and resolved each frame by
    /// the kit's `menu_placement` element.
    context_menu_placement: Rc<std::cell::RefCell<crate::kit::menu_placement::MenuPlacementState>>,
    context_menu_arrows: menu_layer::MenuArrows,
    pin_menu_entries: Option<(RepoId, bool, PinMenuEntries)>,
    pin_menu_scroll: UniformListScrollHandle,
    /// Content-space `(top, height)` of each context menu row from the last
    /// prepaint, indexed like the model's items: what keyboard navigation
    /// scrolls into view.
    context_menu_row_extents: context_menu::RowExtents,
    expanded_history_ref: Option<HistoryMenuRef>,
    repo_picker_selected_index: Option<usize>,
    /// Last trimmed query handled by the repository picker. Kept separately
    /// from the input so text edits can reset keyboard selection without
    /// mistaking cursor, focus, or styling notifications for query changes.
    repo_picker_search_query: String,
    /// Session recent repositories snapshotted when a repository picker opens,
    /// so the list can't shift under the user mid-interaction.
    cached_recent_repos: Vec<std::path::PathBuf>,
    repository_names: crate::view::repository_names::RepositoryNames,
    /// Session pins snapshotted alongside `cached_recent_repos`. Held apart from
    /// the recents so a pin outlives the recents cap.
    cached_pinned_repos: Vec<std::path::PathBuf>,
    /// Durable workspaces snapshotted with the repository picker so its
    /// rows remain stable for the duration of one keyboard interaction.
    cached_workspaces: Vec<session::Workspace>,
    cached_workspace_id: Option<session::WorkspaceId>,
    /// Whether an extension supplies "Check for updates", fixed at construction.
    extension_update_check: bool,
    /// Extension commands in the app menu, fixed at construction.
    extension_app_menu: Rc<[crate::view::extension_host::ExtensionMenuEntry]>,
    /// Extension commands in a repository tab's menu, fixed at construction.
    extension_repo_tab_menu: Rc<[crate::view::extension_host::ExtensionMenuEntry]>,
    /// Extension entries in branch and commit menus, fixed at construction.
    extension_ref_menu: Rc<[crate::view::extension_host::ExtensionRefMenuEntry]>,
    /// Storage keys of the repository picker sections the user folded away.
    cached_collapsed_picker_sections: std::collections::BTreeSet<String>,
    repo_picker_sort: repo_picker::RepoPickerSort,
    repo_picker_sort_menu_open: bool,
    /// Repository row whose context menu floats over the picker, and the window
    /// position it was invoked at. The picker stays open underneath it.
    picker_row_menu: Option<picker_row_menu::PickerRowMenu>,
    /// The open row menu's scroll area, placement, arrows, row extents (by
    /// keyboard index) and the selection last scrolled into view.
    picker_row_menu_scroll: ScrollHandle,
    picker_row_menu_placement:
        Rc<std::cell::RefCell<crate::kit::menu_placement::MenuPlacementState>>,
    picker_row_menu_arrows: menu_layer::MenuArrows,
    picker_row_menu_rows: context_menu::RowExtents,
    picker_row_menu_revealed: std::cell::Cell<Option<usize>>,
    branch_picker_selected_index: Option<usize>,
    remote_branch_picker_selected_index: Option<usize>,
    worktree_picker_selected_index: Option<usize>,
    worktree_badge_picker_selected_index: Option<usize>,
    /// What another surface hands the Add-worktree dialog. Consumed when that
    /// dialog opens, so a later open from elsewhere starts from the defaults.
    pending_worktree_add_prefill: Option<WorktreeAddPrefill>,
    submodule_picker_selected_index: Option<usize>,
    history_author_filter_selected_index: Option<usize>,
    /// Collected author names survive frames and active author filters.
    history_author_suggestions: Option<author_filter::SuggestionCache>,
    /// Row models for the pickers that build one row per repository, ref or
    /// worktree, rebuilt only when the data behind them changes rather than on
    /// every frame. See [`rows_cache`] — a hover moving between rows re-renders
    /// this whole view.
    branch_picker_rows_cache: rows_cache::RowsCache<branch_picker::BranchPickerNavTarget>,
    remote_branch_picker_rows_cache:
        rows_cache::RowsCache<remote_branch_picker::RemoteBranchTarget>,
    worktree_badge_picker_rows_cache:
        rows_cache::RowsCache<worktree_badge_picker::WorktreeBadgeRow>,
    repo_picker_rows_cache: rows_cache::RowsCache<repo_picker::RepoPickerEntry>,
    stash_picker_rows_cache: rows_cache::RowsCache<StashTarget>,
    file_history_file_picker_rows_cache: rows_cache::RowsCache<std::path::PathBuf>,
    submodule_picker_rows_cache: rows_cache::RowsCache<std::path::PathBuf>,
    worktree_picker_rows_cache: rows_cache::RowsCache<std::path::PathBuf>,
    branch_ref_rows_cache: rows_cache::RowsCache<String>,
    history_author_rows_cache: rows_cache::RowsCache<author_filter::AuthorTarget>,

    repo_picker_search_input: Option<Entity<components::TextInput>>,
    branch_picker_search_input: Option<Entity<components::TextInput>>,
    remote_picker_search_input: Option<Entity<components::TextInput>>,
    history_author_filter_search_input: Option<Entity<components::TextInput>>,
    worktree_picker_search_input: Option<Entity<components::TextInput>>,
    worktree_badge_picker_search_input: Option<Entity<components::TextInput>>,
    submodule_picker_search_input: Option<Entity<components::TextInput>>,
    picker_prompt_scroll: ScrollHandle,

    clone_repo_url_input: Entity<components::TextInput>,
    clone_repo_parent_dir_input: Entity<components::TextInput>,
    create_tag_input: Entity<components::TextInput>,
    create_tag_message_input: Entity<components::TextInput>,
    create_tag_message_scroll: ScrollHandle,
    /// One `.gitignore` line per row. Multiline so a multi-file selection and a
    /// single file share one code path, and so the field reads like the file it
    /// is about to become.
    gitignore_patterns_input: Entity<components::TextInput>,
    gitignore_patterns_scroll: ScrollHandle,
    /// Which scope's patterns the input was last prefilled with. Only a prefill
    /// shortcut — submit reads the input, never this.
    gitignore_scope: gitcomet_core::gitignore::GitignoreScope,
    /// Computed once when the dialog opens, so a status refresh arriving
    /// mid-edit cannot change the offered scopes under the user.
    gitignore_suggestions: Option<gitcomet_core::gitignore::GitignoreSuggestions>,
    /// The paths the dialog is about, for the "Ignore <file>" body text.
    gitignore_explorer: bool,
    gitignore_paths: Vec<std::path::PathBuf>,
    squash_message_input: Entity<components::TextInput>,
    squash_description_input: Entity<components::TextInput>,
    squash_description_scroll: ScrollHandle,
    /// The `(oldest, head)` range the squash prompt's message inputs were last
    /// prefilled for. Prevents re-prefilling the same range (so a user who
    /// clears the fields keeps them cleared) and, together with the empty-input
    /// check, prevents clobbering text the user typed while the preview loaded.
    squash_prompt_prefilled_range: Option<(
        gitcomet_core::domain::CommitId,
        gitcomet_core::domain::CommitId,
    )>,
    remote_name_input: Entity<components::TextInput>,
    remote_url_input: Entity<components::TextInput>,
    remote_url_edit_input: Entity<components::TextInput>,
    create_branch_input: Entity<components::TextInput>,
    create_branch_checkout_enabled: bool,
    create_branch_source_target: String,
    worktree_ref_source_target: WorktreeSource,
    suppress_worktree_submit_after_ref_enter: bool,
    /// Set while a row menu floating over a picker runs one of its entries. The
    /// menu has already closed itself by then, and the popover underneath is the
    /// picker — which stays up so the next row can be acted on.
    suppress_popover_close_after_action: bool,
    create_branch_from_ref_checkout_focus_handle: FocusHandle,
    create_branch_from_ref_focus: DialogFocus,
    create_tag_annotated: bool,
    create_tag_annotated_focus_handle: FocusHandle,
    /// "Apply to all remaining" in the open file-collision dialog.
    filesystem_conflict_apply_to_all: bool,
    filesystem_conflict_apply_to_all_focus_handle: FocusHandle,
    /// "Also delete local branch" in the open Remove-worktree dialog; off on every open.
    worktree_remove_delete_branch: bool,
    worktree_remove_delete_branch_focus_handle: FocusHandle,
    checkout_remote_branch_focus: DialogFocus,
    stash_message_input: Entity<components::TextInput>,
    stash_prompt: Option<Box<stash_prompt::StashPromptState>>,
    stash_focus: DialogFocus,
    stash_picker_prompt_selected_index: Option<usize>,
    file_history_file_picker_selected_index: Option<usize>,
    file_history_file_picker_query: String,
    #[cfg(test)]
    file_browser_loads_for_tests: usize,
    file_history_file_picker_search_input: Option<Entity<components::TextInput>>,
    _file_history_file_picker_search_input_subscription: Option<gpui::Subscription>,
    stash_picker_search_input: Option<Entity<components::TextInput>>,
    _stash_picker_search_input_subscription: Option<gpui::Subscription>,
    commit_prompt_message_drafts: FxHashMap<RepoId, SharedString>,
    pending_commit_prompts: FxHashMap<RepoId, crate::view::pending_commit::PendingCommit>,
    commit_prompt_message_input: Entity<components::TextInput>,
    commit_prompt_message_scroll: ScrollHandle,
    commit_prompt_focus: DialogFocus,
    clone_repo_browse_focus_handle: FocusHandle,
    squash_cancel_focus_handle: FocusHandle,
    squash_submit_focus_handle: FocusHandle,
    rebase_onto_submit_focus_handle: FocusHandle,
    clone_repo_focus: DialogFocus,
    create_tag_focus: DialogFocus,
    remote_add_focus: DialogFocus,
    remote_edit_focus: DialogFocus,
    push_upstream_focus: DialogFocus,
    push_upstream_remote_focus_handle: FocusHandle,
    push_upstream_remote_menu_open: bool,
    push_upstream_remote_selected_index: Option<usize>,
    worktree_browse_focus_handle: FocusHandle,
    worktree_focus: DialogFocus,
    submodule_advanced_focus_handle: FocusHandle,
    submodule_force_focus_handle: FocusHandle,
    submodule_focus: DialogFocus,
    push_upstream_branch_input: Entity<components::TextInput>,
    worktree_path_input: Entity<components::TextInput>,
    worktree_suggested_path: Option<crate::kit::text_model::TextModelSnapshot>,
    worktree_ref_input: Entity<components::TextInput>,
    worktree_new_branch_input: Entity<components::TextInput>,
    worktree_add_create_branch: bool,
    worktree_add_create_branch_focus_handle: FocusHandle,
    worktree_add_open_after: bool,
    submodule_url_input: Entity<components::TextInput>,
    submodule_path_input: Entity<components::TextInput>,
    submodule_ref_input: Entity<components::TextInput>,
    submodule_branch_input: Entity<components::TextInput>,
    submodule_name_input: Entity<components::TextInput>,
    submodule_add_advanced_expanded: bool,
    submodule_force_enabled: bool,
    rebase_reword_input: Entity<components::TextInput>,
    rebase_reword_description_input: Entity<components::TextInput>,
    rebase_reword_description_scroll: ScrollHandle,
    git_flow: git_flow::GitFlowForms,
}

type PinMenuEntries = std::rc::Rc<[(SharedString, SharedString)]>;

pub(in crate::view) struct PopoverHostInit {
    pub(in crate::view) root_view: WeakEntity<GitCometView>,
    pub(in crate::view) root_view_mode: GitCometViewMode,
    pub(in crate::view) tooltip_host: WeakEntity<TooltipHost>,
    pub(in crate::view) diff_renderer: Entity<DiffRenderer>,
    pub(in crate::view) main_pane: Entity<MainPaneView>,
    pub(in crate::view) details_pane: Entity<DetailsPaneView>,
    pub(in crate::view) reflog_pane: Entity<ReflogPaneView>,
    pub(in crate::view) sidebar_pane: Entity<SidebarPaneView>,
    pub(in crate::view) pinned_branches_by_repo:
        std::collections::BTreeMap<std::path::PathBuf, std::collections::BTreeSet<String>>,
}

/// Rows the branch badge's checkout picker would show for `query`, for the
/// picker benchmarks. The builder is a pure function of the repository, so the
/// benchmark measures exactly what a frame used to rebuild.
#[cfg(feature = "benchmarks")]
pub(in crate::view) fn benchmark_branch_checkout_rows(
    repo: &RepoState,
    query: &str,
    now: std::time::SystemTime,
) -> Vec<components::PickerPromptItem> {
    branch_picker::rows(repo, query, now).items
}

/// Rows the workspace badge's picker would show for `query`, for the picker
/// benchmarks.
#[cfg(feature = "benchmarks")]
pub(in crate::view) fn benchmark_workspace_rows(
    repo: &RepoState,
    query: &str,
) -> Vec<components::PickerPromptItem> {
    worktree_badge_picker::rows(repo, query).items
}

/// `time` in the user's date, time and timezone settings.
fn timestamp_label(this: &PopoverHost, time: std::time::SystemTime) -> String {
    let mut label = String::with_capacity(24);
    format_datetime_into(
        &mut label,
        time,
        this.date_time_format,
        this.timezone,
        this.show_timezone,
    );
    label
}

pub(in super::super) fn popover_ui_scale(cx: &mut gpui::Context<PopoverHost>) -> ui_scale::UiScale {
    ui_scale::UiScale::current(cx)
}

pub(in super::super) fn popover_ui_scale_percent(cx: &mut gpui::Context<PopoverHost>) -> u32 {
    popover_ui_scale(cx).percent()
}

/// One-line replacement for the per-panel `ui_scale_percent` + closure
/// preamble: returns a copyable `f32 -> Pixels` scaler for the current
/// UI scale.
pub(super) fn popover_scaled_px_fn(
    cx: &mut gpui::Context<PopoverHost>,
) -> impl Fn(f32) -> Pixels + Copy + use<> {
    ui_scale::scaler(popover_ui_scale(cx))
}

pub(in super::super) fn focusable_toggle_row<V: 'static>(
    id: impl Into<ElementId>,
    debug_selector: impl Into<SharedString>,
    theme: AppTheme,
    focus_handle: &FocusHandle,
    cx: &mut gpui::Context<V>,
) -> gpui::Stateful<gpui::Div> {
    // Callers pass a `focus_order::field`, so Tab reaches the row like any
    // other control of the popover.
    let focus_handle = focus_handle.clone();
    let debug_selector = debug_selector.into();
    div()
        .id(id)
        .debug_selector(move || debug_selector.to_string())
        .w_full()
        .px_2()
        .py_1()
        .flex()
        .items_center()
        .justify_between()
        .rounded(px(theme.radii.row))
        .border_1()
        .border_color(gpui::transparent_black())
        .track_focus(&focus_handle)
        .control_interaction(
            components::InteractionStyle::new(theme),
            components::InteractionState::default(),
        )
        .on_mouse_down(
            MouseButton::Left,
            cx.listener(move |_this, _e: &MouseDownEvent, window, cx| {
                window.focus(&focus_handle, cx);
            }),
        )
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
enum CheckState {
    Clear,
    Mixed,
    Checked,
}

fn checkbox_mark(state: CheckState, theme: AppTheme, cx: &mut App) -> gpui::Div {
    let scaled_px = crate::ui_scale::scaler(crate::ui_scale::UiScale::current(cx));
    let checked = state != CheckState::Clear;
    let border = if checked {
        theme.colors.status.success.foreground
    } else if theme.is_dark {
        with_alpha(theme.colors.foreground.secondary, 0.55)
    } else {
        theme.colors.stroke.control
    };
    let background = if checked {
        with_alpha(
            theme.colors.status.success.foreground,
            if theme.is_dark { 0.18 } else { 0.12 },
        )
    } else {
        gpui::rgba(0x00000000)
    };

    div()
        .size(scaled_px(16.0))
        .flex_none()
        .flex()
        .items_center()
        .justify_center()
        .border_1()
        .border_color(border)
        .rounded(scaled_px(theme.radii.control * 0.5))
        .bg(background)
        .when(checked, |this| {
            this.child(crate::view::icons::svg_icon(
                if state == CheckState::Mixed {
                    "icons/minus.svg"
                } else {
                    "icons/check.svg"
                },
                theme.colors.status.success.foreground,
                scaled_px(10.0),
            ))
        })
}

pub(super) fn checkbox_row(
    id: impl Into<ElementId>,
    debug_selector: impl Into<SharedString>,
    label: impl Into<SharedString>,
    checked: bool,
    focus_handle: &FocusHandle,
    theme: AppTheme,
    cx: &mut gpui::Context<PopoverHost>,
) -> gpui::Stateful<gpui::Div> {
    let scaled_px = popover_scaled_px_fn(cx);

    // The label's line box: GPUI's default for 14 px text (φ × 14 px), set
    // explicitly so the box's slot can match it and a one-line row keeps its
    // height.
    let line_height = theme.ui_text(14.0 * 1.618);
    let debug_selector: SharedString = debug_selector.into();
    let box_selector = format!("{debug_selector}_box");
    let label_selector = format!("{debug_selector}_label");

    // A long label (the branch name in "Also delete local branch '…'") is
    // wider than the dialog. The box must not shrink to make room, or it
    // collapses to a sliver; the label takes the rest of the row and wraps,
    // with the box on its first line.
    focusable_toggle_row(id, debug_selector, theme, focus_handle, cx)
        .flex()
        .gap_2()
        .justify_start()
        .items_start()
        .child(
            div()
                .h(line_height)
                .min_h(scaled_px(16.0))
                .flex_none()
                .flex()
                .items_center()
                .child(
                    checkbox_mark(
                        if checked {
                            CheckState::Checked
                        } else {
                            CheckState::Clear
                        },
                        theme,
                        cx,
                    )
                    .debug_selector(move || box_selector),
                ),
        )
        .child(
            div()
                .debug_selector(move || label_selector)
                .flex_1()
                .min_w(px(0.0))
                .text_size(theme.ui_text(14.0))
                .line_height(line_height)
                .child(label.into()),
        )
}

fn popover_is_context_menu(kind: &PopoverKind) -> bool {
    matches!(
        kind,
        PopoverKind::Hosted { menu: true, .. }
            | PopoverKind::Repo {
                kind: RepoPopoverKind::RepositoryModeMenu
                    | RepoPopoverKind::GitFlow(GitFlowPopoverKind::NextActionMenu),
                ..
            }
            | PopoverKind::AppMenu
            | PopoverKind::AddRepoMenu
            | PopoverKind::PullPicker
            | PopoverKind::PushPicker
            | PopoverKind::PreviousCommitMessagesMenu { .. }
            | PopoverKind::RepoTabMenu { .. }
            | PopoverKind::RepoTabGroupMenu(_)
            | PopoverKind::WebLinkMenu { .. }
            | PopoverKind::LocalFileLinkMenu { .. }
            | PopoverKind::CommitShaLinkMenu { .. }
            | PopoverKind::DiffMenu
            | PopoverKind::InteractiveRebaseActionMenu { .. }
            | PopoverKind::InteractiveRebaseAutosquashMenu
            | PopoverKind::MergetoolSettingsMenu
            | PopoverKind::HistoryBranchFilter { .. }
            | PopoverKind::TextFormatMenu { .. }
            | PopoverKind::CommitFileSortMenu { .. }
            | PopoverKind::FileListLayoutMenu { .. }
            | PopoverKind::ChangeTrackingSettings
            | PopoverKind::UiScalePicker
            | PopoverKind::TerminalMenu { .. }
            | PopoverKind::DiffHunkMenu { .. }
            | PopoverKind::DiffStructuralMenu { .. }
            | PopoverKind::DiffEditorMenu { .. }
            | PopoverKind::ConflictResolverInputRowMenu { .. }
            | PopoverKind::ConflictResolverChunkMenu { .. }
            | PopoverKind::ConflictResolverOutputMenu { .. }
            | PopoverKind::CommitMenu { .. }
            | PopoverKind::ReflogEntryMenu { .. }
            | PopoverKind::FileHistoryCommitMenu { .. }
            | PopoverKind::TagMenu { .. }
            | PopoverKind::TagSectionMenu { .. }
            | PopoverKind::StashSectionMenu { .. }
            | PopoverKind::StatusFileMenu { .. }
            | PopoverKind::StatusConflictMenu { .. }
            | PopoverKind::BranchMenu { .. }
            | PopoverKind::BranchSectionMenu { .. }
            | PopoverKind::SubmoduleInnerDiffMenu { .. }
            | PopoverKind::Repo {
                kind: RepoPopoverKind::Remote(
                    RemotePopoverKind::Menu { .. } | RemotePopoverKind::OpenInBrowserMenu,
                ),
                ..
            }
            | PopoverKind::StashMenu { .. }
            | PopoverKind::Repo {
                kind: RepoPopoverKind::Worktree(
                    WorktreePopoverKind::SectionMenu
                        | WorktreePopoverKind::Menu { .. }
                        | WorktreePopoverKind::CommitMenu { .. },
                ),
                ..
            }
            | PopoverKind::Repo {
                kind: RepoPopoverKind::Submodule(
                    SubmodulePopoverKind::SectionMenu | SubmodulePopoverKind::Menu { .. },
                ),
                ..
            }
            | PopoverKind::Repo {
                kind: RepoPopoverKind::Annex(
                    AnnexPopoverKind::SectionMenu | AnnexPopoverKind::RepositoryMenu { .. },
                ),
                ..
            }
            | PopoverKind::ChangeFileMenu { .. }
            | PopoverKind::WorktreeFileMenu { .. }
            | PopoverKind::FileBrowserFileMenu { .. }
            | PopoverKind::FileBrowserFolderMenu { .. }
            | PopoverKind::ExplorerSettingsMenu { .. }
            | PopoverKind::FileListFolderMenu { .. }
            | PopoverKind::BranchGroupMenu { .. }
            | PopoverKind::SidebarPinnedOverflow { .. }
            | PopoverKind::SidebarAncestorMenu { .. }
            | PopoverKind::SidebarSectionMenu { .. }
            | PopoverKind::BrowseHistoryMenu { .. }
            | PopoverKind::NavigationMenu { .. }
    )
}

fn popover_is_confirm_dialog(kind: &PopoverKind) -> bool {
    matches!(
        kind,
        PopoverKind::StashDropConfirm { .. }
            | PopoverKind::Repo {
                kind: RepoPopoverKind::DisableBareModeConfirm,
                ..
            }
            | PopoverKind::ErrorDetails { .. }
            | PopoverKind::KeyboardShortcuts
            | PopoverKind::ForcePushConfirm { .. }
            | PopoverKind::CherryPickCommitConfirm { .. }
            | PopoverKind::InteractiveCherryPickConfirm { .. }
            | PopoverKind::RevertCommitConfirm { .. }
            | PopoverKind::ApplyFileChangeConfirm { .. }
            | PopoverKind::RestorePathsConfirm { .. }
            | PopoverKind::MergeCommitConfirm { .. }
            | PopoverKind::MergeAbortConfirm { .. }
            | PopoverKind::RebaseOntoConfirm { .. }
            | PopoverKind::RebaseReword { .. }
            | PopoverKind::BranchExistsPrompt { .. }
            | PopoverKind::DeleteBranchesConfirm { .. }
            | PopoverKind::UnpushedSubmodulesConfirm(_)
            | PopoverKind::LinkedPushConfirm(_)
            | PopoverKind::SubmoduleCheckoutConfirm(_)
            | PopoverKind::SubmoduleLeaveBehindConfirm(_)
            | PopoverKind::DiscardChangesConfirm { .. }
            | PopoverKind::DiscardFolderChangesConfirm { .. }
            | PopoverKind::AddToGitignorePrompt { .. }
            | PopoverKind::StageConflictMarkersConfirm { .. }
            | PopoverKind::ResetPrompt { .. }
            | PopoverKind::PullReconcilePrompt { .. }
            | PopoverKind::FilesystemConflict(_)
            | PopoverKind::TrashFilesConfirm { .. }
            | PopoverKind::DeletePermanentlyConfirm(_)
            | PopoverKind::FilesystemUnsavedEditsConfirm(_)
            | PopoverKind::CloseRepoGroupConfirm(_)
            | PopoverKind::Repo {
                kind: RepoPopoverKind::GitFlow(
                    GitFlowPopoverKind::Start { .. }
                        | GitFlowPopoverKind::Finish { .. }
                        | GitFlowPopoverKind::Update { .. }
                        | GitFlowPopoverKind::Integrate { .. }
                        | GitFlowPopoverKind::AbortConfirm
                        | GitFlowPopoverKind::UndoConfirm
                ),
                ..
            }
            | PopoverKind::Repo {
                kind: RepoPopoverKind::Remote(RemotePopoverKind::RemoveConfirm { .. }),
                ..
            }
            | PopoverKind::Repo {
                kind: RepoPopoverKind::Remote(RemotePopoverKind::DeleteBranchConfirm { .. }),
                ..
            }
            | PopoverKind::Repo {
                kind: RepoPopoverKind::Worktree(WorktreePopoverKind::RemoveConfirm { .. }),
                ..
            }
            | PopoverKind::Repo {
                kind: RepoPopoverKind::Submodule(SubmodulePopoverKind::RemoveConfirm { .. }),
                ..
            }
    ) || popover_is_close_confirmation(kind)
}

/// The dialogs the close paths raise (window, workspace, app, repository tab,
/// terminal). They are modal: dimmed scrim, above the toasts, and only
/// another one replaces one (`PopoverHost::refuses_popover`).
pub(in crate::view) fn popover_is_close_confirmation(kind: &PopoverKind) -> bool {
    matches!(
        kind,
        PopoverKind::UnsavedFileEditsConfirm(_)
            | PopoverKind::TerminalShutdownConfirm(_)
            | PopoverKind::CloseGuardConfirm(_)
            | PopoverKind::CloseDeletesConfirm
    )
}

/// The root-side key of a file-operation dialog.
fn filesystem_prompt_id(kind: &PopoverKind) -> Option<u64> {
    match kind {
        PopoverKind::FilesystemConflict(prompt) => Some(prompt.prompt_id),
        PopoverKind::DeletePermanentlyConfirm(prompt) => Some(prompt.prompt_id),
        PopoverKind::FilesystemUnsavedEditsConfirm(prompt) => Some(prompt.prompt_id),
        _ => None,
    }
}

pub(super) fn hotkey_hint(
    theme: AppTheme,
    debug_selector: &'static str,
    label: impl Into<SharedString>,
) -> components::ButtonSlot {
    components::ButtonSlot::keys(
        label,
        theme.colors.foreground.secondary,
        Some(debug_selector),
    )
}

/// Shared Cancel button for confirm dialogs and prompt popovers: consistent
/// label, outlined style, and "Esc" hint. Attach the dismiss handler with
/// `.on_click(...)` at the call site.
pub(super) fn cancel_button_labeled(
    id: &'static str,
    hint_debug_selector: &'static str,
    label: impl Into<SharedString>,
    theme: AppTheme,
) -> components::Button {
    components::Button::new(id, label)
        .separated_end_slot(hotkey_hint(theme, hint_debug_selector, "Esc"))
        .style(components::ButtonStyle::Outlined)
}

pub(super) fn cancel_button(
    id: &'static str,
    hint_debug_selector: &'static str,
    theme: AppTheme,
) -> components::Button {
    cancel_button_labeled(id, hint_debug_selector, "Cancel", theme)
}

/// Cancel button whose click simply closes the popover.
pub(super) fn dialog_cancel_button(
    id: &'static str,
    hint_debug_selector: &'static str,
    theme: AppTheme,
    cx: &mut gpui::Context<PopoverHost>,
) -> gpui::Stateful<gpui::Div> {
    cancel_button(id, hint_debug_selector, theme).on_click(theme, cx, |this, _e, window, cx| {
        this.close_popover_and_restore_focus(window, cx);
    })
}

/// Shared scaffolding for confirm-style dialogs: title, divider, body
/// sections, divider, then a footer with a cancel button on the left and the
/// action button(s) on the right. Width comes from the same `PopoverWidthSpec`
/// constants used by `popover_width_spec`, so the two can't drift apart.
pub(super) struct ConfirmDialog {
    title: SharedString,
    width: PopoverWidthSpec,
    sections: Vec<AnyElement>,
}

impl ConfirmDialog {
    /// The rows of files that fit above the buttons in the smallest window.
    pub(super) const MAX_LISTED_FILES: usize = 8;

    pub(super) fn new(title: impl Into<SharedString>, width: PopoverWidthSpec) -> Self {
        Self {
            title: title.into(),
            width,
            sections: Vec::new(),
        }
    }

    /// Muted body paragraph.
    pub(super) fn text(mut self, theme: AppTheme, text: impl Into<SharedString>) -> Self {
        self.sections
            .push(Self::body(theme).child(text.into()).into_any_element());
        self
    }

    /// A body paragraph at least `lines` tall, so a text that changes length
    /// while the dialog is open does not move what is below it.
    pub(super) fn text_of_lines(
        mut self,
        theme: AppTheme,
        text: impl Into<SharedString>,
        lines: usize,
    ) -> Self {
        let strut = div()
            .flex_none()
            .w_0()
            .children((0..lines).map(|_| div().child("\u{a0}")));
        self.sections.push(
            Self::body(theme)
                .debug_selector(|| "confirm_dialog_body".into())
                .flex()
                .child(strut)
                .child(div().flex_1().min_w_0().child(text.into()))
                .into_any_element(),
        );
        self
    }

    fn body(theme: AppTheme) -> gpui::Div {
        div()
            .px_2()
            .py_1()
            .text_size(theme.ui_text(14.0))
            .text_color(theme.colors.foreground.secondary)
    }

    /// Smaller muted footnote.
    pub(super) fn note(mut self, theme: AppTheme, text: impl Into<SharedString>) -> Self {
        self.sections.push(
            div()
                .px_2()
                .pb_1()
                .text_size(theme.ui_text(12.0))
                .text_color(theme.colors.foreground.secondary)
                .child(text.into())
                .into_any_element(),
        );
        self
    }

    /// Monospace value line (branch name, path, stash ref…).
    pub(super) fn mono_value(mut self, theme: AppTheme, text: impl Into<SharedString>) -> Self {
        self.sections.push(
            div()
                .px_2()
                .py_1()
                .text_size(theme.ui_text(14.0))
                .child(
                    div()
                        .font_family(crate::font_preferences::EDITOR_MONOSPACE_FONT_FAMILY)
                        .text_color(theme.colors.foreground.secondary)
                        .child(text.into()),
                )
                .into_any_element(),
        );
        self
    }

    /// Monospace git command preview.
    pub(super) fn command(mut self, theme: AppTheme, text: impl Into<SharedString>) -> Self {
        self.sections.push(
            div()
                .px_2()
                .pb_1()
                .text_size(theme.ui_text(12.0))
                .font_family(crate::font_preferences::EDITOR_MONOSPACE_FONT_FAMILY)
                .text_color(theme.colors.foreground.secondary)
                .child(text.into())
                .into_any_element(),
        );
        self
    }

    pub(super) fn divider(mut self, theme: AppTheme) -> Self {
        self.sections.push(popover_rule(theme).into_any_element());
        self
    }

    /// Monospace list of the affected files.
    pub(super) fn file_list(self, theme: AppTheme, files: &[SharedString]) -> Self {
        self.file_list_capped(theme, files, Self::MAX_LISTED_FILES)
    }

    /// For a dialog with several lists, which share [`Self::MAX_LISTED_FILES`].
    pub(super) fn file_list_capped(
        mut self,
        theme: AppTheme,
        files: &[SharedString],
        max: usize,
    ) -> Self {
        self.sections.push(
            div()
                .px_2()
                .pb_1()
                .text_size(theme.ui_text(14.0))
                .text_color(theme.colors.foreground.secondary)
                .child(
                    div()
                        .flex()
                        .flex_col()
                        // Capped: a long list would push the buttons out of the
                        // dialog, and the count above already says how many.
                        .children(files.iter().take(max).map(|label| {
                            div()
                                .font_family(crate::font_preferences::EDITOR_MONOSPACE_FONT_FAMILY)
                                .ml_2()
                                .child(label.clone())
                        }))
                        .when(files.len() > max, |d| {
                            d.child(
                                div()
                                    .ml_2()
                                    .child(format!("…and {} more", files.len() - max)),
                            )
                        }),
                )
                .into_any_element(),
        );
        self
    }

    /// Escape hatch for dialog-specific body content.
    pub(super) fn section(mut self, section: impl IntoElement) -> Self {
        self.sections.push(section.into_any_element());
        self
    }

    /// Keep the title and actions visible when the panel has a height limit.
    pub(super) fn scrollable_body(mut self, theme: AppTheme, scroll: ScrollHandle) -> Self {
        let body = div()
            .flex()
            .flex_col()
            .children(std::mem::take(&mut self.sections));
        let surface = restrict_scroll_to_vertical_axis(
            div()
                .id("confirm_dialog_scroll")
                .w_full()
                .min_h(px(0.0))
                .pr(components::Scrollbar::visible_gutter(
                    &scroll,
                    components::ScrollbarAxis::Vertical,
                ))
                .overflow_y_scroll()
                .track_scroll(&scroll),
        );
        let scrollbar = components::Scrollbar::new("confirm_dialog_scrollbar", scroll);
        self.section(
            div()
                .relative()
                .flex()
                .min_h(px(0.0))
                .child(surface.child(body))
                .child(scrollbar.render(theme)),
        )
    }

    pub(super) fn render(
        self,
        theme: AppTheme,
        cancel: impl IntoElement,
        actions: impl IntoElement,
        cx: &mut gpui::Context<PopoverHost>,
    ) -> gpui::Div {
        let ui_scale = popover_ui_scale(cx);
        div()
            .flex()
            .flex_col()
            .min_w(self.width.preferred_px(ui_scale))
            .max_w(self.width.max_px(ui_scale))
            .child(popover_title(theme, self.title))
            .child(popover_rule(theme))
            .children(self.sections)
            .child(popover_rule(theme))
            .child(prompt_footer_row().child(cancel).child(actions))
    }
}

/// Whether the create/rename prompt's name field holds something worth
/// submitting.
///
/// Not just "non-empty": the prompt can open pre-filled with a group prefix
/// (`feat/`), and git rejects a ref ending in `/`. Without this the Create
/// button would be live the instant that prompt opens, and pressing it would
/// produce an error toast instead of the prompt simply declining.
pub(super) fn is_submittable_branch_name(name: &str) -> bool {
    let name = name.trim();
    !name.is_empty() && !name.ends_with('/')
}

pub(super) fn popover_title(theme: AppTheme, title: impl Into<SharedString>) -> gpui::Div {
    let title: SharedString = title.into();
    div()
        .px_2()
        .py_1()
        .text_size(theme.ui_text(14.0))
        .font_weight(FontWeight::BOLD)
        .child(title)
}

/// A prompt's action row: cancel on the left, the action button(s) on the
/// right. The caller adds those two as children.
pub(super) fn prompt_footer_row() -> gpui::Div {
    div().px_2().py_1().flex().items_center().justify_between()
}

/// The rule between a prompt's sections.
pub(super) fn popover_rule(theme: AppTheme) -> gpui::Div {
    div().border_t_1().border_color(theme.colors.stroke.default)
}

/// The line under a prompt's title naming what it acts on. Bigger than an
/// [`input_label`], which names a field rather than the subject.
pub(super) fn popover_detail(theme: AppTheme, text: impl Into<SharedString>) -> gpui::Div {
    div()
        .px_2()
        .py_1()
        .text_size(theme.ui_text(14.0))
        .text_color(theme.colors.foreground.secondary)
        .child(text.into())
}

pub(super) fn input_label(theme: AppTheme, label: &'static str) -> gpui::Div {
    div()
        .px_2()
        .py_1()
        .text_size(theme.ui_text(12.0))
        .text_color(theme.colors.foreground.secondary)
        .child(label)
}

/// Which corner of the popover is placed on its anchor.
///
/// Most menus hang off a button on the right of their row, so they open
/// leftwards. The link menus are the exception: their anchor is the box of a
/// span of text, and a menu that reads as belonging to that span has to start
/// where the span starts.
fn popover_anchor_corner(kind: &PopoverKind) -> Anchor {
    match kind {
        PopoverKind::PullPicker
        | PopoverKind::HookActivity { .. }
        | PopoverKind::ErrorDetails { .. }
        | PopoverKind::PushPicker
        | PopoverKind::CreateBranchFromRefPrompt { .. }
        | PopoverKind::RenameBranchPrompt { .. }
        | PopoverKind::StashPrompt(_)
        | PopoverKind::StashDropConfirm { .. }
        | PopoverKind::CloneRepo
        | PopoverKind::ResetPrompt { .. }
        | PopoverKind::CreateTagPrompt { .. }
        | PopoverKind::Repo {
            kind:
                RepoPopoverKind::Remote(
                    RemotePopoverKind::AddPrompt
                    | RemotePopoverKind::EditUrlPrompt { .. }
                    | RemotePopoverKind::RemoveConfirm { .. },
                ),
            ..
        }
        | PopoverKind::Repo {
            kind:
                RepoPopoverKind::Worktree(
                    WorktreePopoverKind::AddPrompt
                    | WorktreePopoverKind::OpenPicker
                    | WorktreePopoverKind::RemovePicker
                    | WorktreePopoverKind::RemoveConfirm { .. },
                ),
            ..
        }
        | PopoverKind::Repo {
            kind:
                RepoPopoverKind::Submodule(
                    SubmodulePopoverKind::AddPrompt
                    | SubmodulePopoverKind::ChangePointerPrompt { .. }
                    | SubmodulePopoverKind::TrustConfirm
                    | SubmodulePopoverKind::OpenPicker
                    | SubmodulePopoverKind::RemovePicker
                    | SubmodulePopoverKind::RemoveConfirm { .. },
                ),
            ..
        }
        | PopoverKind::PushSetUpstreamPrompt { .. }
        | PopoverKind::ForcePushConfirm { .. }
        | PopoverKind::CherryPickCommitConfirm { .. }
        | PopoverKind::InteractiveCherryPickConfirm { .. }
        | PopoverKind::RevertCommitConfirm { .. }
        | PopoverKind::ApplyFileChangeConfirm { .. }
        | PopoverKind::RestorePathsConfirm { .. }
        | PopoverKind::MergeCommitConfirm { .. }
        | PopoverKind::MergeAbortConfirm { .. }
        | PopoverKind::BranchExistsPrompt { .. }
        | PopoverKind::FilesystemConflict(_)
        | PopoverKind::TrashFilesConfirm { .. }
        | PopoverKind::DeletePermanentlyConfirm(_)
        | PopoverKind::FilesystemUnsavedEditsConfirm(_)
        | PopoverKind::UnpushedSubmodulesConfirm(_)
        | PopoverKind::LinkedPushConfirm(_)
        | PopoverKind::SubmoduleCheckoutConfirm(_)
        | PopoverKind::SubmoduleLeaveBehindConfirm(_)
        | PopoverKind::PullReconcilePrompt { .. }
        | PopoverKind::RebaseOntoConfirm { .. }
        | PopoverKind::RebaseReword { .. }
        | PopoverKind::PreviousCommitMessagesMenu { .. }
        | PopoverKind::RepoTabMenu { .. }
        | PopoverKind::RepoTabGroupMenu(_)
        | PopoverKind::DiffMenu
        | PopoverKind::ExplorerSettingsMenu { .. }
        | PopoverKind::MergetoolSettingsMenu
        | PopoverKind::HistoryBranchFilter { .. }
        | PopoverKind::HistoryAuthorFilter { .. }
        | PopoverKind::CommitFileSortMenu { .. }
        | PopoverKind::FileListLayoutMenu { .. }
        | PopoverKind::ChangeTrackingSettings
        | PopoverKind::TerminalMenu { .. } => Anchor::TopRight,
        // The strip and the bottom bar sit at the bottom edge; open upwards.
        PopoverKind::TextFormatMenu { .. } | PopoverKind::UiScalePicker => Anchor::BottomRight,
        _ => Anchor::TopLeft,
    }
}

fn repo_popover_width(kind: &RepoPopoverKind) -> PopoverWidthSpec {
    match kind {
        RepoPopoverKind::RepositoryModeMenu
        | RepoPopoverKind::GitFlow(GitFlowPopoverKind::NextActionMenu)
        | RepoPopoverKind::Remote(RemotePopoverKind::Menu { .. })
        | RepoPopoverKind::Worktree(
            WorktreePopoverKind::SectionMenu
            | WorktreePopoverKind::Menu { .. }
            | WorktreePopoverKind::CommitMenu { .. },
        )
        | RepoPopoverKind::Submodule(
            SubmodulePopoverKind::SectionMenu | SubmodulePopoverKind::Menu { .. },
        )
        | RepoPopoverKind::Annex(
            AnnexPopoverKind::SectionMenu | AnnexPopoverKind::RepositoryMenu { .. },
        ) => DEFAULT_CONTEXT_MENU_WIDTH,
        RepoPopoverKind::DisableBareModeConfirm
        | RepoPopoverKind::GitFlow(
            GitFlowPopoverKind::Start { .. }
            | GitFlowPopoverKind::Update { .. }
            | GitFlowPopoverKind::Integrate { .. },
        ) => DIALOG_540_WIDTH,
        RepoPopoverKind::Remote(RemotePopoverKind::OpenInBrowserMenu) => REMOTE_WEB_PICKER_WIDTH,
        RepoPopoverKind::Remote(
            RemotePopoverKind::RemoveConfirm { .. } | RemotePopoverKind::DeleteBranchConfirm { .. },
        )
        | RepoPopoverKind::GitFlow(
            GitFlowPopoverKind::AbortConfirm | GitFlowPopoverKind::UndoConfirm,
        )
        | RepoPopoverKind::Worktree(WorktreePopoverKind::RemoveConfirm { .. })
        | RepoPopoverKind::Submodule(
            SubmodulePopoverKind::RemoveConfirm { .. }
            | SubmodulePopoverKind::ChangePointerPrompt { .. },
        ) => DIALOG_420_WIDTH,
        RepoPopoverKind::Remote(
            RemotePopoverKind::AddPrompt | RemotePopoverKind::EditUrlPrompt { .. },
        )
        | RepoPopoverKind::GitFlow(GitFlowPopoverKind::Finish { .. })
        | RepoPopoverKind::Worktree(WorktreePopoverKind::AddPrompt)
        | RepoPopoverKind::Submodule(SubmodulePopoverKind::AddPrompt) => DIALOG_640_WIDTH,
        RepoPopoverKind::Submodule(SubmodulePopoverKind::TrustConfirm)
        | RepoPopoverKind::Annex(AnnexPopoverKind::Prompt(_)) => DIALOG_460_WIDTH,
        RepoPopoverKind::Worktree(
            WorktreePopoverKind::OpenPicker
            | WorktreePopoverKind::RemovePicker
            | WorktreePopoverKind::BadgePicker,
        )
        | RepoPopoverKind::Submodule(
            SubmodulePopoverKind::OpenPicker | SubmodulePopoverKind::RemovePicker,
        ) => LARGE_PICKER_WIDTH,
    }
}

pub(in super::super) fn popover_width_spec(kind: &PopoverKind) -> Option<PopoverWidthSpec> {
    match kind {
        PopoverKind::Repo { kind, .. } => Some(repo_popover_width(kind)),
        PopoverKind::RepoPicker { .. }
        | PopoverKind::BranchPicker {
            purpose:
                BranchPickerPurpose::Delete
                | BranchPickerPurpose::RebaseOnto
                | BranchPickerPurpose::FastForward
                | BranchPickerPurpose::Push,
        } => Some(PICKER_WIDTH),
        PopoverKind::BranchPicker {
            purpose: BranchPickerPurpose::Checkout,
        }
        | PopoverKind::RemoteBranchPicker(_) => Some(LARGE_PICKER_WIDTH),
        PopoverKind::CommitPrompt { .. }
        | PopoverKind::StashPickerPrompt { .. }
        | PopoverKind::FileHistoryFilePicker { .. }
        | PopoverKind::CloneRepo
        | PopoverKind::CreateTagPrompt { .. }
        | PopoverKind::SquashPrompt { .. } => Some(DIALOG_420_WIDTH),
        PopoverKind::HookActivity { .. }
        | PopoverKind::ErrorDetails { .. }
        | PopoverKind::StashPrompt(_) => Some(DIALOG_900_WIDTH),
        PopoverKind::KeyboardShortcuts => Some(keyboard_shortcuts::WIDTH),
        PopoverKind::CreateBranchFromRefPrompt { .. }
        | PopoverKind::RenameBranchPrompt { .. }
        | PopoverKind::StashBranchPrompt { .. }
        | PopoverKind::CheckoutRemoteBranchPrompt { .. } => Some(DIALOG_540_WIDTH),
        PopoverKind::StashDropConfirm { .. }
        | PopoverKind::ForcePushConfirm { .. }
        | PopoverKind::DeleteBranchesConfirm { .. }
        | PopoverKind::DiscardChangesConfirm { .. }
        | PopoverKind::DiscardFolderChangesConfirm { .. }
        | PopoverKind::RestorePathsConfirm { .. }
        | PopoverKind::StageConflictMarkersConfirm { .. } => Some(DIALOG_420_WIDTH),
        PopoverKind::PushSetUpstreamPrompt { .. } => Some(DIALOG_320_WIDTH),
        PopoverKind::ResetPrompt { .. }
        | PopoverKind::RebaseOntoConfirm { .. }
        | PopoverKind::CherryPickCommitConfirm { .. }
        | PopoverKind::InteractiveCherryPickConfirm { .. }
        | PopoverKind::RevertCommitConfirm { .. }
        | PopoverKind::ApplyFileChangeConfirm { .. }
        | PopoverKind::MergeCommitConfirm { .. } => Some(DIALOG_380_WIDTH),
        PopoverKind::BranchExistsPrompt { .. } | PopoverKind::FilesystemConflict(_) => {
            Some(DIALOG_540_WIDTH)
        }
        PopoverKind::MergeAbortConfirm { .. } => Some(DIALOG_360_WIDTH),
        PopoverKind::SubmoduleCheckoutConfirm(_) | PopoverKind::SubmoduleLeaveBehindConfirm(_) => {
            Some(DIALOG_540_WIDTH)
        }
        PopoverKind::PullReconcilePrompt { .. }
        | PopoverKind::AddToGitignorePrompt { .. }
        | PopoverKind::UnpushedSubmodulesConfirm(_)
        | PopoverKind::LinkedPushConfirm(_) => Some(DIALOG_440_WIDTH),
        PopoverKind::AppMenu => Some(APP_MENU_WIDTH),
        PopoverKind::AddRepoMenu => Some(DEFAULT_CONTEXT_MENU_WIDTH),
        PopoverKind::TerminalShutdownConfirm(_)
        | PopoverKind::UnsavedFileEditsConfirm(_)
        | PopoverKind::CloseGuardConfirm(_)
        | PopoverKind::CloseDeletesConfirm
        | PopoverKind::CloseRepoGroupConfirm(_)
        | PopoverKind::TrashFilesConfirm { .. }
        | PopoverKind::DeletePermanentlyConfirm(_)
        | PopoverKind::FilesystemUnsavedEditsConfirm(_) => Some(DIALOG_440_WIDTH),
        PopoverKind::TerminalMenu { .. } => Some(DEFAULT_CONTEXT_MENU_WIDTH),
        PopoverKind::WebLinkMenu { .. }
        | PopoverKind::LocalFileLinkMenu { .. }
        | PopoverKind::DiffMenu
        | PopoverKind::ExplorerSettingsMenu { .. } => Some(DIFF_ACTION_MENU_WIDTH),
        // Both menus need room for the longer commit actions.
        PopoverKind::CommitShaLinkMenu { .. } | PopoverKind::CommitMenu { .. } => {
            Some(PopoverWidthSpec::range(300.0, 220.0, 400.0))
        }
        // Resolver settings have substantially longer labels than diff actions.
        // A dedicated preferred width also feeds the shared anchor-side chooser,
        // allowing the menu to flip toward the side where the full label fits.
        PopoverKind::MergetoolSettingsMenu => Some(MERGETOOL_SETTINGS_MENU_WIDTH),
        PopoverKind::PullPicker
        | PopoverKind::PushPicker
        | PopoverKind::PreviousCommitMessagesMenu { .. }
        | PopoverKind::TagMenu { .. }
        | PopoverKind::TagSectionMenu { .. }
        | PopoverKind::StashSectionMenu { .. }
        | PopoverKind::StatusFileMenu { .. }
        | PopoverKind::StatusConflictMenu { .. }
        | PopoverKind::BranchMenu { .. }
        | PopoverKind::BranchSectionMenu { .. }
        | PopoverKind::SubmoduleInnerDiffMenu { .. }
        | PopoverKind::ChangeFileMenu { .. }
        | PopoverKind::WorktreeFileMenu { .. }
        | PopoverKind::FileBrowserFileMenu { .. }
        | PopoverKind::FileBrowserFolderMenu { .. }
        | PopoverKind::BranchGroupMenu { .. }
        | PopoverKind::SidebarPinnedOverflow { .. }
        | PopoverKind::SidebarAncestorMenu { .. }
        | PopoverKind::SidebarSectionMenu { .. }
        | PopoverKind::ReflogEntryMenu { .. }
        | PopoverKind::FileHistoryCommitMenu { .. }
        | PopoverKind::FileListFolderMenu { .. }
        | PopoverKind::BrowseHistoryMenu { .. }
        | PopoverKind::NavigationMenu { .. } => Some(DEFAULT_CONTEXT_MENU_WIDTH),
        PopoverKind::RepoTabMenu { .. } => Some(REPO_TAB_MENU_WIDTH),
        PopoverKind::RepoTabGroupMenu(_) => Some(NARROW_CONTEXT_MENU_WIDTH),
        PopoverKind::CommitFileSortMenu { .. } => Some(SORT_CONTEXT_MENU_WIDTH),
        PopoverKind::FileListLayoutMenu { .. } => Some(NARROW_CONTEXT_MENU_WIDTH),
        PopoverKind::HistoryBranchFilter { .. }
        | PopoverKind::UiScalePicker
        | PopoverKind::DiffHunkMenu { .. } => Some(NARROW_CONTEXT_MENU_WIDTH),
        PopoverKind::TextFormatMenu { .. } => Some(TEXT_FORMAT_MENU_WIDTH),
        PopoverKind::HistoryAuthorFilter { .. } => Some(HISTORY_AUTHOR_FILTER_WIDTH),
        PopoverKind::ChangeTrackingSettings => Some(CHANGE_TRACKING_MENU_WIDTH),
        PopoverKind::DiffStructuralMenu { .. } | PopoverKind::DiffEditorMenu { .. } => {
            Some(DIFF_EDITOR_MENU_WIDTH)
        }
        PopoverKind::ConflictResolverInputRowMenu { .. } => Some(CONFLICT_INPUT_MENU_WIDTH),
        PopoverKind::ConflictResolverChunkMenu { .. } => Some(CONFLICT_CHUNK_MENU_WIDTH),
        PopoverKind::ConflictResolverOutputMenu { .. } => Some(CONFLICT_OUTPUT_MENU_WIDTH),
        PopoverKind::StashMenu { .. } => Some(STASH_MENU_WIDTH),
        // A hosted menu is a context menu; a hosted dialog frames its content.
        PopoverKind::Hosted { menu: true, .. } => Some(DEFAULT_CONTEXT_MENU_WIDTH),
        PopoverKind::RebaseReword { .. } | PopoverKind::Hosted { .. } => Some(DIALOG_440_WIDTH),
        PopoverKind::InteractiveRebaseActionMenu { .. } => Some(REBASE_ACTION_MENU_WIDTH),
        PopoverKind::InteractiveRebaseAutosquashMenu => Some(REBASE_AUTOSQUASH_MENU_WIDTH),
    }
}

fn popover_preferred_anchor_width(kind: &PopoverKind, ui_scale: ui_scale::UiScale) -> Pixels {
    popover_width_spec(kind)
        .map(|spec| spec.preferred_px(ui_scale).max(spec.min_px(ui_scale)))
        .unwrap_or_else(|| ui_scale.px(640.0))
}

fn choose_popover_anchor_corner(
    anchor_corner: Anchor,
    space_left: Pixels,
    space_right: Pixels,
    preferred_width: Pixels,
) -> Anchor {
    match anchor_corner {
        Anchor::TopRight if space_left < preferred_width && space_right > space_left => {
            Anchor::TopLeft
        }
        Anchor::BottomRight if space_left < preferred_width && space_right > space_left => {
            Anchor::BottomLeft
        }
        Anchor::TopLeft if space_right < preferred_width && space_left > space_right => {
            Anchor::TopRight
        }
        Anchor::BottomLeft if space_right < preferred_width && space_left > space_right => {
            Anchor::BottomRight
        }
        _ => anchor_corner,
    }
}

/// The directory name to clone into, derived from the URL's last segment.
///
/// The result is joined onto the parent folder the user picked, so it must be
/// exactly one ordinary path component: `..`, `.`, an empty segment or a drive
/// prefix fall back to `repo` instead of resolving somewhere else.
fn clone_repo_name_from_url(url: &str) -> String {
    let trimmed = url.trim().trim_end_matches(['/', '\\']);
    let last = trimmed.rsplit(['/', '\\']).next().unwrap_or(trimmed);
    let name = last.strip_suffix(".git").unwrap_or(last).trim();
    let mut components = std::path::Path::new(name).components();
    match (components.next(), components.next()) {
        (Some(std::path::Component::Normal(_)), None) => name.to_string(),
        _ => "repo".to_string(),
    }
}

#[cfg(test)]
mod clone_repo_name_tests {
    use super::clone_repo_name_from_url;

    #[test]
    fn clone_repo_name_takes_the_last_url_segment() {
        assert_eq!(
            clone_repo_name_from_url("https://example.com/org/repo.git"),
            "repo"
        );
        assert_eq!(
            clone_repo_name_from_url("git@github.com:org/tools.git/"),
            "tools"
        );
        assert_eq!(
            clone_repo_name_from_url("C:\\src\\local-repo"),
            "local-repo"
        );
    }

    #[test]
    fn clone_repo_name_never_resolves_outside_the_parent_folder() {
        for url in [
            "https://example.com/org/..",
            "https://example.com/org/../",
            "https://example.com/org/.",
            "https://example.com/org/..git",
            "",
            "   ",
            "/",
        ] {
            assert_eq!(clone_repo_name_from_url(url), "repo", "{url:?}");
        }
    }
}

mod host;
mod host_render;
mod prompt_actions;

#[cfg(test)]
mod tests;

use crate::app::{
    CloseWindow, DecreaseUiScale, IncreaseUiScale, NewWindow, OpenRepository, ResetUiScale,
};
use crate::theme::AppTheme;
use crate::ui_scale;
use gitcomet_core::diff::AnnotatedDiffLine;
#[cfg(test)]
use gitcomet_core::diff::annotate_unified;
use gitcomet_core::diff_engine::{DiffEngine, DiffEngineStatus};
#[cfg(test)]
use gitcomet_core::domain::RepoStatus;
use gitcomet_core::domain::{
    Branch, Commit, CommitId, DiffArea, DiffTarget, FileStatus, FileStatusKind, Tag,
};
use gitcomet_core::file_diff::FileDiffRow;
use gitcomet_core::git_operation::GitOperationId;
use gitcomet_core::process::current_git_runtime;
use gitcomet_core::remote_url::{RemoteProtocol, RemoteUrlPolicy};
use gitcomet_core::services::{
    CheckoutRemoteBranchMode, MergeFastForward, PullMode, RemoteUrlKind, ResetMode,
};
use gitcomet_state::model::{
    AppNotificationKind, AppState, AuthPromptKind, AuthPromptStatus, BranchExistsPromptOperation,
    BranchExistsPromptState, CloneOpState, CloneOpStatus, DefaultTagType, DiagnosticKind,
    FileBrowserSettings, GitHookOperation, GitHookOperationStatus, GitHookRunStatus, Loadable,
    MaintenanceSettings, RepoId, RepoState, StashTarget, SubmoduleTrustPromptOperation,
};
use gitcomet_state::msg::{BranchExistsChoice, Msg, StoreEvent};
use gitcomet_state::session;
use gitcomet_state::store::AppStore;
use gpui::prelude::*;
use gpui::{
    Anchor, Animation, AnimationExt, AnyElement, AnyView, App, Bounds, ClickEvent, CursorStyle,
    Decorations, DispatchPhase, Element, ElementId, Entity, FocusHandle, FontWeight,
    GlobalElementId, InspectorElementId, IsZero, LayoutId, MouseButton, MouseDownEvent,
    MouseMoveEvent, MouseUpEvent, Pixels, Point, Render, ResizeEdge, ScrollEvent, ScrollHandle,
    ShapedLine, SharedString, Size, Style, StyleRefinement, Styled, TextRun,
    UniformListScrollHandle, WeakEntity, Window, WindowControlArea, actions, anchored, div, point,
    px, relative, size, uniform_list,
};
use rustc_hash::{FxHashMap, FxHashSet};
#[cfg(test)]
use std::cell::Cell;
#[cfg(test)]
use std::collections::BTreeMap;
use std::hash::Hash;
use std::ops::Range;
use std::sync::Arc;
use std::sync::atomic::AtomicI32;
use std::time::{Duration, Instant};

/// An invoker travels with the surface it opens, so opening and highlighting
/// are one operation. Root requests start a new workflow; host-local requests
/// can continue the current one.
#[derive(Clone)]
pub(in crate::view) struct PopoverRequest {
    kind: PopoverKind,
    invoker: Option<SharedString>,
    focus_return: Option<FocusHandle>,
    new_source: bool,
    markdown_image_approval: Option<markdown_interaction::MarkdownInteraction>,
    menu: MenuContext,
}

#[derive(Clone, Default)]
struct MenuContext {
    /// A diff heading acts on its file even inside a larger sidebar selection.
    diff_file: Option<Box<DiffTarget>>,
    /// Entries added after the menu's own and above a destructive last entry:
    /// an extension's, or the host controls a stream heading leaves out.
    extension_items: Vec<gitcomet_extension_api::HostedMenuItem>,
}

impl From<PopoverKind> for PopoverRequest {
    fn from(kind: PopoverKind) -> Self {
        Self {
            kind,
            invoker: None,
            focus_return: None,
            new_source: false,
            markdown_image_approval: None,
            menu: MenuContext::default(),
        }
    }
}

impl PopoverRequest {
    fn for_diff_file(mut self, target: &DiffTarget) -> Self {
        self.menu.diff_file = Some(Box::new(target.clone()));
        self
    }

    fn image_menu(menu: image_preview::ImageMenu, invoker: SharedString) -> Self {
        PopoverKind::TextFormatMenu {
            section: mod_helpers::TextFormatMenuSection::Image(menu),
        }
        .invoked_by(invoker)
    }

    pub(in crate::view) fn returning_focus_to(mut self, focus: FocusHandle) -> Self {
        self.focus_return = Some(focus);
        self
    }

    /// Adds entries to the menu's own: an extension's, e.g. a sidebar
    /// decorator's for the row the menu is on, or the host controls a
    /// stream heading leaves out.
    pub(in crate::view) fn with_extension_items(
        mut self,
        items: Vec<gitcomet_extension_api::HostedMenuItem>,
    ) -> Self {
        self.menu.extension_items = items;
        self
    }
}

impl PopoverKind {
    pub(in crate::view) fn invoked_by(self, invoker: SharedString) -> PopoverRequest {
        PopoverRequest {
            invoker: Some(invoker),
            new_source: true,
            ..self.into()
        }
    }
}

const REPO_ACTIVATION_THROTTLE: Duration = Duration::from_secs(5);
/// Clicking Refresh in an unfocused window activates it first, and that
/// activation's refresh already answers the click.
const REFRESH_CLICK_THROTTLE: Duration = Duration::from_secs(1);

/// How long after requesting an interactive move/resize grab a deactivation is
/// still attributed to that grab. Compositors hand over focus within a frame;
/// generous enough for a loaded system, short enough that a genuine alt-tab
/// right after a drag is not mistaken for the grab.
const WINDOW_GRAB_DEACTIVATE_GRACE: Duration = Duration::from_millis(1_500);
/// Upper bound on how long a drag may hold the grab before the re-activation is
/// no longer treated as its echo. Only a safety valve: arming already requires a
/// fresh grab plus a deactivation within [`WINDOW_GRAB_DEACTIVATE_GRACE`].
const WINDOW_GRAB_REACTIVATE_GRACE: Duration = Duration::from_secs(120);

actions!(
    text_input_diff_navigation,
    [
        DiffPrevFile,
        DiffNextFile,
        DiffPrevChange,
        DiffNextChange,
        TextInputCommitSubmit,
        TextInputCommitAndPushSubmit,
        TextInputDiffPrevFile,
        TextInputDiffNextFile,
        TextInputDiffPrevChange,
        TextInputDiffNextChange,
        HistoryFindPrevious,
        PopoverPromptDismiss,
        PushUpstreamRemoteClose,
        PushUpstreamRemoteNext,
        PushUpstreamRemoteOpenOrSelect,
        PushUpstreamRemotePrev,
        TerminalCopy,
        TerminalPaste,
        TerminalSelectAll,
        ToggleCommandPalette,
        CommandPaletteDismiss,
        ToggleRevealCommit,
        LocateFileInExplorer,
        OpenRemoteInBrowser,
        FocusNextReviewPane,
        FocusPreviousReviewPane,
    ]
);

/// Chords owned by a focused status section, including empty sections.
pub(crate) fn is_status_section_shortcut(keystroke: &gpui::Keystroke) -> bool {
    let mods = keystroke.modifiers;
    if mods.alt || mods.shift || mods.function {
        return false;
    }
    if mods.control || mods.platform {
        matches!(keystroke.key.as_str(), "a" | "s" | "u")
    } else {
        keystroke.key == "space" || is_remove_key(&keystroke.key)
    }
}

/// Mac laptops have no forward Delete, so Backspace stands in for it there.
pub(crate) fn is_remove_key(key: &str) -> bool {
    is_remove_key_for(key, cfg!(target_os = "macos"))
}

fn is_remove_key_for(key: &str, is_macos: bool) -> bool {
    key == "delete" || (is_macos && key == "backspace")
}

/// Bare S or U: stage diff lines, or unstage / discard them.
pub(crate) fn is_diff_line_key(keystroke: &gpui::Keystroke) -> bool {
    panes::diff::diff_text::DiffLineAction::is_line_key(keystroke)
}

pub(crate) fn is_diff_shortcut_candidate(keystroke: &gpui::Keystroke) -> bool {
    let key = keystroke.key.as_str();
    let mods = keystroke.modifiers;
    let no_command_modifiers = !mods.control && !mods.alt && !mods.platform && !mods.function;

    (key == "escape" && no_command_modifiers)
        || (is_secondary(&mods) && mods.number_of_modifiers() == 1 && key == "f")
        || (matches!(key, "f1" | "f2" | "f3" | "f4" | "f7") && no_command_modifiers)
        || (key == "space" && no_command_modifiers)
        || (mods.alt
            && !mods.control
            && !mods.platform
            && !mods.function
            && matches!(key, "e" | "i" | "s" | "w" | "up" | "down"))
        || ((mods.control || mods.platform)
            && !mods.alt
            && !mods.function
            // Ctrl/Cmd+Shift+A is the app-level recent-repositories shortcut.
            && (key != "a" || !mods.shift)
            && matches!(
                key,
                "1" | "2" | "3" | "a" | "c" | "e" | "s" | "d" | "h" | "u"
            ))
        || (matches!(key, "a" | "b" | "c" | "d") && no_command_modifiers)
}

/// Whether this activation is the tail of a move/resize grab we started, and so
/// must not be treated as the user returning to the app. Always consumes the
/// marker; a drag that outlives [`WINDOW_GRAB_REACTIVATE_GRACE`] falls back to
/// refreshing, which is the conservative direction.
fn consume_window_grab_activation(suppressed_at: &mut Option<Instant>, now: Instant) -> bool {
    match suppressed_at.take() {
        Some(at) => now.saturating_duration_since(at) <= WINDOW_GRAB_REACTIVATE_GRACE,
        None => false,
    }
}

fn repo_activation_msg(
    state: &AppState,
    last_activation_dispatch: &mut FxHashMap<RepoId, Instant>,
    now: Instant,
    throttle: Duration,
) -> Option<Msg> {
    let repo_id = state.active_repo?;
    let repo = state.repos.iter().find(|repo| repo.id == repo_id)?;
    if !matches!(repo.open, Loadable::Ready(_)) {
        return None;
    }
    if last_activation_dispatch
        .get(&repo_id)
        .is_some_and(|last| now.saturating_duration_since(*last) < throttle)
    {
        return None;
    }
    last_activation_dispatch.insert(repo_id, now);
    Some(Msg::RepoActivated { repo_id })
}

/// When this window last refreshed on coming back into use.
pub(super) struct ActivationRefreshes {
    /// The selected repository's refresh, per repository.
    pub(super) repos: FxHashMap<RepoId, Instant>,
    /// The recheck of the tabs nothing watches. Opening the window reads them.
    tabs: Instant,
}

impl ActivationRefreshes {
    pub(super) fn opened(state: &AppState, now: Instant) -> Self {
        Self {
            repos: state
                .repos
                .iter()
                .filter(|repo| matches!(repo.open, Loadable::Ready(_)))
                .map(|repo| (repo.id, now))
                .collect(),
            tabs: now,
        }
    }
}

/// What a window coming back into use dispatches: the selected repository's
/// refresh and a recheck of the tabs that load nothing themselves. The
/// recheck has its own throttle, so it runs while the selected tab is not open.
fn activation_refresh_msgs(
    state: &AppState,
    refreshed: &mut ActivationRefreshes,
    now: Instant,
    throttle: Duration,
) -> impl Iterator<Item = Msg> {
    let refresh = repo_activation_msg(state, &mut refreshed.repos, now, throttle);
    let recheck = (!state.repos.is_empty()
        && now.saturating_duration_since(refreshed.tabs) >= throttle)
        .then(|| {
            refreshed.tabs = now;
            Msg::RepoTabs(gitcomet_state::msg::RepoTabsMsg::Recheck)
        });
    refresh.into_iter().chain(recheck)
}

/// Opening a repository already schedules a full refresh. Count that load
/// toward the focus throttle too: the compositor's initial activation can
/// arrive after RepoOpened and otherwise queues the same work a second time.
fn note_opened_repos_for_activation(
    previous: &FxHashMap<RepoId, &RepoState>,
    next: &AppState,
    open_ids: &FxHashSet<RepoId>,
    last_activation_dispatch: &mut FxHashMap<RepoId, Instant>,
    now: Instant,
) {
    last_activation_dispatch.retain(|id, _| open_ids.contains(id));
    for repo in &next.repos {
        if matches!(repo.open, Loadable::Ready(_))
            && !previous
                .get(&repo.id)
                .is_some_and(|old| matches!(old.open, Loadable::Ready(_)))
        {
            last_activation_dispatch.insert(repo.id, now);
        }
    }
}

mod app_model;
mod bottom_panel_providers;
mod branch_actions;
mod branch_ops;
mod branch_sidebar;
mod caches;
mod changed_file_list;
pub(crate) mod chrome;
pub(crate) mod clone_progress;
pub(crate) mod close_deletes;
mod close_guards;
mod color;
mod command_palette;
pub(crate) mod command_shortcuts;
mod commands;
mod commit_message_editor;
mod commit_message_hover;
mod commit_message_text;
mod commit_signature;
pub(crate) mod components;
mod conflict_markers;
mod review_navigation;
pub(crate) use gitcomet_conflict_resolver as conflict_resolver;
mod conflict_style_cache;
#[cfg(feature = "benchmarks")]
pub use diagram_preview::benchmarks::MermaidPreviewFixture;
use gitcomet_text::{date_time, path_display};
use gitcomet_ui_media::rendered_preview::{
    RenderedPreviewKind, RenderedPreviewMode, RenderedPreviewModes,
};
use gitcomet_ui_media::{diagram_preview, image_preview, rendered_preview};
#[cfg(feature = "benchmarks")]
pub use image_preview::benchmarks::ImageInspectionFixture;
mod canvas_overlays;
mod diff_commands;
pub(crate) mod diff_navigation;
mod diff_preview;
mod diff_side_panel;
mod diff_text_model;
mod diff_text_selection;
mod diff_utils;
pub(crate) mod documents;
pub(crate) mod error_notices;
pub(crate) mod extension_host;
mod extension_panels;
mod external_diff;
mod external_drag;
mod external_tools;
mod fetch_ref;
mod file_diff_display;
mod file_list_controller;
mod file_operations;
mod file_paths;
mod fingerprint;
mod git_version_notice;
pub(crate) mod history_focus;
mod history_graph;
pub(crate) mod history_mode;
mod history_refs_hover;
mod home;
pub(crate) mod hosted;
mod hover_layout;
mod lane_colors;
mod large_file_card;
#[cfg(any(test, target_os = "linux", target_os = "freebsd"))]
mod linux_desktop_integration;
use gitcomet_markdown as markdown_preview;
mod hosted_progress;
mod markdown_disclosures;
mod markdown_interaction;
mod menu_presentation;
mod mod_helpers;
mod open_source_licenses_data;
mod operation_progress;
mod pane_store;
mod panels;
mod panes;
mod patch_split;
mod path_prompt;
mod pending_commit;
mod perf;
pub(super) mod platform_open;
mod poller;
mod pop_out;
mod preference_change;
mod preference_sync;
mod preferences;
mod prompt_toasts;
mod reflog_panel;
mod repo_open;
pub(crate) mod repository_names;
mod repository_views;
mod reveal_commit;
pub(crate) mod rows;
pub(crate) mod scenario_driver;
pub(crate) mod settings_window;
mod shell_policy;
pub(crate) mod shortcut_labels;
mod side_panels;
mod sidebar_details;
mod sidebar_presentation;
mod sidebar_search;
mod sidebar_sticky;
mod splash;
mod state_apply;
mod status_actions;
mod status_position_cache;
mod submodule_state;
mod syntax_warmup;
mod text_geometry;
mod text_width;
pub(in crate::view) use gitcomet_text::tab_width;
mod terminal_panel;
mod terminal_preferences;
#[cfg(test)]
pub(crate) mod test_support;
mod toast_host;
mod ui_persistence;
pub(crate) mod window_bootstrap;
mod window_gates;
mod worktree_checkouts;
#[cfg(target_os = "linux")]
pub(crate) mod wslg;
use gitcomet_ui_kit::modifiers::is_secondary;
use gitcomet_ui_kit::zoom_wheel;
pub(crate) use gitcomet_ui_kit::{file_icons, icons, tooltip, tooltip_host};
mod nav_timeline;
mod nav_timeline_host;
mod update_check;
mod workspace_picker;
pub(crate) use update_check::{
    manual_update_check_disabled_reason, update_checks_available,
    update_checks_disabled_by_environment,
};
mod user_survey;
use gitcomet_core::word_diff;

use app_model::{ActiveRepoIndex, AppUiModel};
use branch_sidebar::{BranchMenuTarget, BranchSection, BranchSidebarRow, SidebarSection};
use caches::{
    HistoryAuthorVm, HistoryBaseCache, HistoryBaseCacheRequest, HistoryBaseRowVm,
    HistoryBranchChipKind, HistoryBranchChipVm, HistoryCache, HistoryCacheBuildRequest,
    HistoryDecorationCache, HistoryDecorationCacheRequest, HistoryDecorationRowVm,
    HistoryDisplayKey, HistoryRefListItem, HistoryRefListItemKind, HistoryRemoteBranchesKey,
    HistoryStashIdsCache, HistoryTextVm, WorktreeSummaryCache,
};
use chrome::TitleBarView;
use conflict_resolver::{ConflictPickSide, ConflictResolverViewMode};
#[cfg(test)]
use date_time::format_datetime;
#[cfg(test)]
use date_time::format_datetime_utc;
use date_time::{DateTimeFormat, Timezone, format_datetime_into};
use diff_preview::build_new_file_preview_from_diff;
use patch_split::build_patch_split_rows;
use poller::Poller;
pub(in crate::view) use preferences::FileListDefaults;
use preferences::{HistoryBranchNamesMode, RemoteMarkdownImagePolicy, UiPreferences};
pub(in crate::view) use terminal_preferences::{
    ExternalTerminalLaunchContext, ExternalTerminalMode, TerminalButtonTarget, TerminalPreferences,
    parse_terminal_args_multiline, resolve_embedded_shell_program,
    resolve_external_terminal_launch_spec,
};
use word_diff::{
    capped_word_diff_ranges, capped_word_diff_ranges_for_file_diff_texts,
    capped_word_diff_ranges_for_file_diff_texts_ignoring_case,
    capped_word_diff_ranges_ignoring_case,
};

use branch_actions::{BranchActions, PushRequest};
use commit_message_hover::{CommitMessageHoverHost, CommitMessageHoverState};
use diff_text_model::CachedDiffStyledText;
#[cfg(test)]
use diff_text_model::CachedDiffTextSegment;
use diff_text_selection::{
    ConflictRowSelectionTracker, DiffTextEmptySpaceDecoration, DiffTextSelectionOverlay,
    DiffTextSelectionTracker, empty_diff_text_document, flowing_diff_text_empty_space,
};
use diff_utils::{
    build_unified_patch_for_hunks, build_unified_patch_for_selected_lines_across_hunks,
    build_unified_patch_for_selected_lines_across_hunks_for_reverse_apply,
    compute_diff_file_for_src_ix, compute_diff_file_stats, diff_content_text,
    image_format_for_path, parse_unified_hunk_header_for_display,
};
use error_notices::{ErrorAction, ErrorNotice, ErrorReport};
use file_diff_display::{
    LARGE_DIFF_TEXT_MIN_BYTES, append_diff_display_text_slice, append_file_diff_display_text_slice,
    file_diff_display_len, file_diff_display_text, should_truncate_file_diff_display,
};
use gitcomet_text::SyntaxTokenKind;
use history_refs_hover::{HISTORY_REFS_HOVER_MENU_INVOKER_PREFIX, HistoryRefsHoverHost};
pub(crate) use mod_helpers::TerminalPanelResizeState;
use mod_helpers::*;
pub use mod_helpers::{
    FocusedMergetoolLabels, FocusedMergetoolViewConfig, GitCometView, GitCometViewConfig,
    GitCometViewMode, InitialRepositoryLaunchMode, StartupCrashReport, WorkspaceBootstrap,
};
use panels::{
    ActionBarView, BottomStatusBarView, CommitMenuRefs, HistoryMenuRef, PopoverHost,
    PopoverHostInit, RepoTabsBarView, action_bar_density, action_bar_height,
    bottom_status_bar_height,
};
pub(crate) use panes::DiffRenderer;
use panes::{
    CollapsedSidebarSection, CommitRewordDraft, CommitRewordSubmission, DetailsPaneInit,
    DetailsPaneView, DiffRendererInit, HistoryPrimarySelection, HistoryView, MainPaneView,
    ReflogPaneInit, ReflogPaneView, SidebarPaneView, history_primary_selection,
};
pub(crate) use settings_window::{SettingsWindowView, open_settings_window};
use toast_host::ToastHost;
pub(crate) use tooltip::GitCometTooltipExt;
use tooltip_host::TooltipHost;

#[cfg(test)]
pub(crate) use crate::kit::window_chrome::window_frame;
use color::{composite_over, with_alpha};
pub(crate) use icons::svg_icon;
use icons::svg_spinner;

const HISTORY_COL_BRANCH_PX: f32 = 130.0;
const HISTORY_COL_GRAPH_PX: f32 = 104.0;
const HISTORY_GRAPH_FULL_WIDTH_LANES: usize = 14;
const HISTORY_COL_GRAPH_MAX_PX: f32 = HISTORY_GRAPH_MARGIN_X_PX
    + HISTORY_GRAPH_COL_GAP_PX * (HISTORY_GRAPH_FULL_WIDTH_LANES - 1) as f32
    + HISTORY_GRAPH_MARGIN_RIGHT_PX;
const HISTORY_COL_AUTHOR_PX: f32 = 140.0;
const HISTORY_COL_DATE_PX: f32 = 160.0;
const HISTORY_COL_SHA_PX: f32 = 88.0;
const HISTORY_COL_HANDLE_PX: f32 = 8.0;

const HISTORY_COL_BRANCH_MIN_PX: f32 = 60.0;
const HISTORY_COL_BRANCH_MAX_PX: f32 = 320.0;
/// One lane: the graph's left and right insets around column 0; every other lane
/// pins onto it.
const HISTORY_COL_GRAPH_MIN_PX: f32 = HISTORY_GRAPH_MARGIN_X_PX + HISTORY_GRAPH_MARGIN_RIGHT_PX;
const HISTORY_COL_AUTHOR_MIN_PX: f32 = 80.0;
const HISTORY_COL_AUTHOR_MAX_PX: f32 = 260.0;
const HISTORY_COL_DATE_MIN_PX: f32 = 110.0;
const HISTORY_COL_DATE_MAX_PX: f32 = 240.0;
const HISTORY_COL_SHA_MIN_PX: f32 = 60.0;
const HISTORY_COL_SHA_MAX_PX: f32 = 160.0;
const HISTORY_COL_MESSAGE_MIN_PX: f32 = 220.0;

const HISTORY_GRAPH_COL_GAP_PX: f32 = 28.0;
/// The 26px Spacious author node fits inside either inset, with room for its glow.
const HISTORY_GRAPH_MARGIN_X_PX: f32 = 16.0;
/// Keep author nodes clear of the message border, even on the pinned edge lane.
const HISTORY_GRAPH_MARGIN_RIGHT_PX: f32 = 18.0;
const HISTORY_GRAPH_TANGENT_PX: f32 = 6.0;

/// Width of the lane-coloured wash at the right edge of the graph column. It
/// fades from transparent into the border on the message cell, tying a commit's
/// dot to its message.
const HISTORY_GRAPH_FADE_WIDTH_PX: f32 = 44.0;
/// Below this much ref-column width the hover branch badge is dropped rather
/// than truncated to an unreadable stub.
const HISTORY_BRANCH_BADGE_MIN_W_PX: f32 = 34.0;
/// Alpha of the hover branch badge. Faint by design -- it is an on-demand hint
/// in a column that otherwise holds solid ref chips, and must not read as one.
const HISTORY_BRANCH_BADGE_ALPHA: f32 = 0.70;
/// Width of the lane-coloured border down the left edge of the message cell. It
/// spans the full row height with square ends.
const HISTORY_MESSAGE_BORDER_W_PX: f32 = 3.0;
/// Gap between that border and the message text.
const HISTORY_MESSAGE_BORDER_GAP_PX: f32 = 6.0;

/// Left offset of the message text inside its cell, in design px.
///
/// With the lane border shown the text clears the border by a fixed gap rather
/// than using the cell's own padding — the border would otherwise sit almost
/// against the text. Shared by the commit rows, which paint their text on a
/// canvas, and the two uncommitted-changes rows, which lay theirs out as
/// elements, so the three cannot drift apart.
const fn history_message_text_left_px(show_graph_color_marker: bool) -> f32 {
    if show_graph_color_marker {
        HISTORY_MESSAGE_BORDER_W_PX + HISTORY_MESSAGE_BORDER_GAP_PX
    } else {
        HISTORY_COL_HANDLE_PX / 2.0
    }
}

/// An extension's row-mark icon, the size of the hosted file list's glyph.
const ROW_MARK_ICON_PX: f32 = 14.0;

const PANE_RESIZE_HANDLE_PX: f32 = 8.0;
const PANE_COLLAPSED_PX: f32 = 34.0;
const PANE_COLLAPSE_ANIM_MS: u64 = 120;
/// Fade-in/out duration for the collapsed-sidebar section popover.
const COLLAPSED_POPOVER_FADE_MS: u64 = 110;
const SIDEBAR_MIN_PX: f32 = 200.0;
const DETAILS_MIN_PX: f32 = 280.0;
const MAIN_MIN_PX: f32 = 280.0;

const DIFF_SPLIT_COL_MIN_PX: f32 = 160.0;

const DIFF_TEXT_LAYOUT_CACHE_MAX_ENTRIES: usize = 4000;
const DIFF_TEXT_LAYOUT_CACHE_PRUNE_OVERAGE: usize = 256;
const TOAST_FADE_IN_MS: u64 = 180;
const TOAST_FADE_OUT_MS: u64 = 220;
const TOAST_SLIDE_PX: f32 = 12.0;
const TERMINAL_PANEL_DEFAULT_HEIGHT_PX: f32 = 220.0;
const TERMINAL_PANEL_RESIZE_HANDLE_PX: f32 = 6.0;

/// Product links from the installed identity; `None` hides the entry point.
pub(crate) fn website_url() -> Option<&'static str> {
    gitcomet_core::identity::current()
        .links()
        .website
        .as_deref()
}

pub(crate) fn editions_url() -> Option<&'static str> {
    gitcomet_core::identity::current()
        .links()
        .editions
        .as_deref()
}

pub(crate) fn releases_url() -> Option<&'static str> {
    gitcomet_core::identity::current()
        .links()
        .releases
        .as_deref()
}

pub(crate) fn community_url() -> Option<&'static str> {
    gitcomet_core::identity::current()
        .links()
        .community
        .as_deref()
}

/// The product name in window titles, menus, and messages.
pub(crate) fn product_name() -> &'static str {
    gitcomet_core::identity::current().display_name()
}

pub(in crate::view) use gitcomet_ui_kit::restrict_scroll_to_vertical_axis;

// A cached view reuses its previous frame's layout and paint whenever the frame
// was requested through `notify` on some other view (spinner ticks, store
// updates elsewhere) and its own bounds, content mask and text style are
// unchanged; `window.refresh()` frames (hover changes) bypass every cache.
// The view around it is such another view, so a change notifies the cached view
// itself.
//
// Unmounting is safe: GPUI keeps only the element states accessed during a
// frame, so a pane collapsed for one frame loses its cache entry and renders
// from scratch when it returns. The wrapper needs a definite size, which the
// helpers below provide; the view's own root must fill it (`size_full`), since
// a cached root is laid out against the wrapper's bounds rather than stretched
// by a flex parent.
#[cfg(test)]
thread_local! {
    static STABLE_CACHED_VIEWS_ENABLED: Cell<bool> = const { Cell::new(false) };
}

#[cfg(test)]
struct StableCachedViewsTestGuard(bool);

#[cfg(test)]
impl Drop for StableCachedViewsTestGuard {
    fn drop(&mut self) {
        STABLE_CACHED_VIEWS_ENABLED.with(|enabled| enabled.set(self.0));
    }
}

#[cfg(test)]
fn enable_stable_cached_views_for_test() -> StableCachedViewsTestGuard {
    let previous = STABLE_CACHED_VIEWS_ENABLED.with(|enabled| enabled.replace(true));
    StableCachedViewsTestGuard(previous)
}

fn stable_cached_views_enabled() -> bool {
    #[cfg(test)]
    {
        STABLE_CACHED_VIEWS_ENABLED.with(Cell::get)
    }
    #[cfg(not(test))]
    {
        true
    }
}

fn stable_cached_view<V: Render>(view: Entity<V>, style: StyleRefinement) -> AnyElement {
    let view = AnyView::from(view);
    // Visual tests may draw again without notifying the view they changed, so
    // they mount views uncached. Focused cache-invalidation tests opt in so
    // production cache behavior remains covered.
    if stable_cached_views_enabled() {
        view.cached(style).into_any_element()
    } else {
        view.into_any_element()
    }
}

fn stable_cached_fill_view<V: Render>(view: Entity<V>) -> AnyElement {
    stable_cached_view(view, StyleRefinement::default().size_full())
}

fn stable_cached_fixed_height_view<V: Render>(view: Entity<V>, height: Pixels) -> AnyElement {
    stable_cached_view(
        view,
        StyleRefinement::default().w_full().h(height).flex_none(),
    )
}

fn stable_overlay_view<V: Render>(view: Entity<V>) -> impl IntoElement {
    // Uncached: anchored popovers and hover cards would need their own
    // invalidation checked before they could reuse a frame. The input-handler
    // panic that once kept every host uncached is fixed in gpui (zed #50665);
    // see `stable_cached_overlay_view`.
    div().absolute().top_0().left_0().size_full().child(view)
}

/// An overlay host behind a stable cache boundary. Overlays paint after the
/// panes and their focused input, and replaying such a paint range panicked in
/// gpui's `reuse_paint` until it stopped popping the frame's input handler
/// (zed #50665).
fn stable_cached_overlay_view<V: Render>(view: Entity<V>) -> gpui::Div {
    div()
        .absolute()
        .inset_0()
        .child(stable_cached_fill_view(view))
}

struct UiScaleScrollCapture {
    view: Entity<GitCometView>,
}

impl gpui::IntoElement for UiScaleScrollCapture {
    type Element = gitcomet_ui_kit::paint_hook::PaintHookElement<Self>;

    fn into_element(self) -> Self::Element {
        gitcomet_ui_kit::paint_hook::PaintHookElement(self)
    }
}

impl gitcomet_ui_kit::paint_hook::PaintHook for UiScaleScrollCapture {
    fn paint(&mut self, window: &mut Window, cx: &mut App) {
        // macOS uses Command +/- for window scaling; scrolling belongs to content.
        if cfg!(target_os = "macos") || !renders_full_chrome(self.view.read(cx).view_mode) {
            return;
        }

        let view = self.view.clone();
        window.on_mouse_event(move |event: &ScrollEvent, phase, window, cx| {
            if phase != DispatchPhase::Capture || !zoom_wheel::is_zoom_wheel(&event.modifiers) {
                return;
            }

            if !renders_full_chrome(view.read(cx).view_mode) {
                return;
            }

            // A gesture's start can carry no distance; the accumulator still sees it.
            let step = view.update(cx, |view, _| view.zoom_wheel.step(event));
            // Horizontal-only Ctrl/Cmd+scroll falls through to the content.
            if event
                .delta
                .pixel_delta(window.line_height(), window.viewport_size())
                .y
                .is_zero()
            {
                return;
            }
            cx.stop_propagation();
            let Some(step) = step else {
                return;
            };
            let current = crate::ui_scale::current(cx).percent;
            let next = match step {
                zoom_wheel::ZoomStep::In => crate::ui_scale::step_up(current),
                zoom_wheel::ZoomStep::Out => crate::ui_scale::step_down(current),
            };
            if next == current {
                return;
            }

            let window_id = window.window_handle().window_id();
            cx.defer(move |cx| {
                crate::app::set_window_ui_scale_percent(cx, window_id, Some(next));
            });
        });
    }
}

fn active_merge_view_target(repo: &RepoState) -> Option<&DiffTarget> {
    let target = repo.diff_state.diff_target.as_ref()?;
    let DiffTarget::WorkingTree { path, area, .. } = target else {
        return None;
    };
    if *area != DiffArea::Unstaged {
        return None;
    }

    repo.status_entry_for_path(DiffArea::Unstaged, path)
        .filter(|entry| entry.kind == FileStatusKind::Conflicted && entry.conflict.is_some())?;
    Some(target)
}

#[cfg(test)]
pub(in crate::view) fn pane_resize_drag_width_bounds(
    handle: SidePane,
    start_sidebar: Pixels,
    start_details: Pixels,
    total_w: Pixels,
    sidebar_collapsed: bool,
    details_collapsed: bool,
) -> (Pixels, Pixels) {
    let (min_width, other_width, other_collapsed) = match handle {
        SidePane::Sidebar => (px(SIDEBAR_MIN_PX), start_details, details_collapsed),
        SidePane::Details => (px(DETAILS_MIN_PX), start_sidebar, sidebar_collapsed),
    };
    pane_resize_drag_width_bounds_for_other_pane(
        min_width,
        other_width,
        other_collapsed,
        total_w,
        px(MAIN_MIN_PX),
        px(PANE_COLLAPSED_PX),
    )
}

#[inline]
pub(in crate::view) fn pane_resize_drag_width_bounds_for_other_pane(
    min_width: Pixels,
    other_width: Pixels,
    other_collapsed: bool,
    total_w: Pixels,
    main_min: Pixels,
    collapsed_w: Pixels,
) -> (Pixels, Pixels) {
    let available_w = total_w - main_min;
    let other_width = if other_collapsed {
        collapsed_w
    } else {
        other_width
    };
    let max_width = (available_w - other_width).max(min_width);
    (min_width, max_width)
}

pub(in crate::view) fn next_pane_resize_drag_width(
    state: &PaneResizeState,
    current_x: Pixels,
    total_w: Pixels,
    sidebar_collapsed: bool,
    details_collapsed: bool,
) -> Pixels {
    let dx = current_x - state.start_x;
    let (min_width, max_width) =
        state.drag_width_bounds(total_w, sidebar_collapsed, details_collapsed);
    (state.start_width + (dx * state.drag_delta_sign))
        .max(min_width)
        .min(max_width)
}

pub(in crate::view) fn clamp_vertical_split_height(
    requested_top: Pixels,
    total_height: Pixels,
    min_top: Pixels,
    min_bottom: Pixels,
) -> Pixels {
    if total_height <= px(0.0) {
        return px(0.0);
    }

    let min_total = min_top + min_bottom;
    if total_height <= min_total {
        return (total_height - min_bottom).max(px(0.0));
    }

    requested_top.max(min_top).min(total_height - min_bottom)
}

/// Pure helper: compute the next diff-split ratio for a single drag step.
///
/// Returns `None` when the available width is too narrow for two columns
/// (the caller should force 50/50 in that case).
pub(in crate::view) fn next_diff_split_drag_ratio(
    available: Pixels,
    min_col_w: Pixels,
    start_ratio: f32,
    dx: Pixels,
) -> Option<f32> {
    if available <= min_col_w * 2.0 {
        return None;
    }
    let max_left = available - min_col_w;
    let next_left = ((available * start_ratio) + dx)
        .max(min_col_w)
        .min(max_left);
    Some((next_left / available).clamp(0.0, 1.0))
}

/// Returns `(available, min_col_w)` for the diff-split layout given the main
/// pane's content width.  Bundles the handle-width and column-min constants so
/// callers do not need to reference them directly.
#[inline]
pub(in crate::view) fn diff_split_drag_params(main_pane_content_width: Pixels) -> (Pixels, Pixels) {
    let handle_w = px(PANE_RESIZE_HANDLE_PX);
    let min_col_w = px(DIFF_SPLIT_COL_MIN_PX);
    let available = (main_pane_content_width - handle_w).max(px(0.0));
    (available, min_col_w)
}

#[inline]
pub(in crate::view) fn diff_split_column_widths_from_available(
    available: Pixels,
    min_col_w: Pixels,
    ratio: f32,
) -> (Pixels, Pixels) {
    let left_w = if available <= min_col_w * 2.0 {
        available * 0.5
    } else {
        (available * ratio)
            .max(min_col_w)
            .min(available - min_col_w)
    };
    let right_w = available - left_w;
    (left_w, right_w)
}

#[inline]
pub(in crate::view) fn diff_split_column_widths(
    main_pane_content_width: Pixels,
    ratio: f32,
) -> (Pixels, Pixels) {
    let (available, min_col_w) = diff_split_drag_params(main_pane_content_width);
    diff_split_column_widths_from_available(available, min_col_w, ratio)
}

pub(crate) use crate::bundled_fonts::UI_MONOSPACE_FONT_FAMILY;

mod gitcomet_view;
mod gitcomet_view_commands;
mod gitcomet_view_render;
mod gitcomet_view_requests;
mod large_file_tools_probe;
mod runtime_probe;

#[cfg(test)]
mod tests;

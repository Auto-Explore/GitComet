//! The workspace overview: one row per tab with its branch, counts against
//! its upstream, uncommitted files and last fetch, and Fetch all.

mod layout;
mod overview;

use super::{PopoverHost, PopoverKind, PopoverWidthSpec};
use crate::kit::interaction as controls;
use crate::theme::AppTheme;
use crate::view::components;
use crate::view::components::ControlInteractionExt as _;
use gitcomet_core::services::PullMode;
use gitcomet_state::model::RepoId;
use gitcomet_state::msg::Msg;
use gitcomet_state::workspace_overview::{
    FetchOutcome, LastFetch, OverviewRow, OverviewSort, RowState, WorkspaceOverviewMsg, rows,
};
use gitcomet_ui_kit::tooltip::GitCometTooltipExt as _;
use gpui::prelude::FluentBuilder as _;
use gpui::{
    ClickEvent, InteractiveElement as _, ParentElement as _, SharedString, Styled as _, Window,
    div, px,
};
use layout::{Layout, Table};
use std::time::SystemTime;

pub(super) const WIDTH: PopoverWidthSpec = PopoverWidthSpec::range(360., 320., 1120.);
pub(in crate::view) const NO_REPOSITORIES: &str = "Open a repository first.";
const OPEN_FIRST: &str = "Open this repository first.";

#[derive(Default)]
pub(super) struct State {
    pub(super) selected: usize,
    selected_repo: Option<RepoId>,
    pub(super) sort: OverviewSort,
    table: Table,
}

impl State {
    pub(super) fn restore_selection(&mut self, listed: &[OverviewRow]) {
        let index = self
            .selected_repo
            .and_then(|id| listed.iter().position(|row| row.repo_id == id))
            .unwrap_or_else(|| self.selected.min(listed.len().saturating_sub(1)));
        self.selected = index;
        self.selected_repo = listed.get(index).map(|row| row.repo_id);
    }

    fn reset(&mut self) {
        self.selected = 0;
        self.selected_repo = None;
        self.table.top();
    }
}

/// The workspace picker's way in, before its sort toggle.
pub(super) fn picker_trailing(
    this: &PopoverHost,
    sort: gpui::AnyElement,
    cx: &mut gpui::Context<PopoverHost>,
) -> gpui::Div {
    div()
        .flex()
        .items_center()
        .child(picker_button(this, cx))
        .child(sort)
}

fn picker_button(
    this: &PopoverHost,
    cx: &mut gpui::Context<PopoverHost>,
) -> impl gpui::IntoElement {
    let theme = AppTheme::current(cx);
    let badge = gitcomet_state::workspace_overview::sync_badge(&this.state);
    let scale = super::popover_ui_scale(cx);
    let label = match badge.to_sync {
        0 => "Synchronizer".to_owned(),
        n if scale.ui_text(14.) > scale.px(14.) => format!("Synchronizer · {n}"),
        n => format!("Synchronizer · {n} to sync"),
    };
    components::Button::new("repo_picker_workspace_overview", label)
        .style(components::ButtonStyle::Subtle)
        .disabled_reason(this.state.repos.is_empty().then_some(NO_REPOSITORIES))
        .tooltip(crate::menu_labels::WORKSPACE_OVERVIEW)
        .on_click(theme, cx, |this, _, window, cx| {
            this.open_popover_centered(PopoverKind::WorkspaceOverview, window, cx);
        })
}

/// The panel opened: refresh every row.
pub(super) fn open(this: &mut PopoverHost) {
    this.workspace_overview.reset();
    this.store
        .dispatch(Msg::WorkspaceOverview(WorkspaceOverviewMsg::Open));
}

/// What the panel shows changed: the batch, a read, or a tab's tracking,
/// status or last fetch.
pub(super) fn fingerprint(
    state: &gitcomet_state::model::AppState,
    hasher: &mut impl std::hash::Hasher,
) {
    use std::hash::Hash as _;
    state.workspace_overview.rev.hash(hasher);
    state.repo_tabs_rev.hash(hasher);
    for repo in &state.repos {
        repo.id.hash(hasher);
        repo.is_backend_parked().hash(hasher);
        crate::view::fingerprint::hash_loadable_kind(&repo.open, hasher);
        repo.head_branch_rev.hash(hasher);
        repo.branches_rev.hash(hasher);
        repo.upstream_divergence_rev.hash(hasher);
        repo.status_rev.hash(hasher);
        repo.last_fetch.as_ref().map(|last| last.at).hash(hasher);
        repo.auto_fetch.last_success_at.hash(hasher);
    }
}

pub(super) fn close(this: &PopoverHost, kind: Option<&PopoverKind>) {
    if matches!(kind, Some(PopoverKind::WorkspaceOverview)) {
        this.store
            .dispatch(Msg::WorkspaceOverview(WorkspaceOverviewMsg::Close));
    }
}

fn ago(at: SystemTime, now: SystemTime) -> String {
    let seconds = now
        .duration_since(at)
        .map_or(0, |elapsed| elapsed.as_secs());
    match seconds {
        0..60 => "just now".to_owned(),
        60..3600 => format!("{}m ago", seconds / 60),
        3600..86400 => format!("{}h ago", seconds / 3600),
        _ => format!("{}d ago", seconds / 86400),
    }
}

/// The last-fetch column: what the fetch changed and when.
pub(in crate::view) fn last_fetch_label(row: &OverviewRow, now: SystemTime) -> String {
    if row.fetching {
        return "Fetching…".to_owned();
    }
    if row.queued {
        return "Queued".to_owned();
    }
    match &row.last_fetch {
        None => "Not fetched this session".to_owned(),
        Some(LastFetch { at, outcome }) => match outcome {
            FetchOutcome::Fetched(summary) => format!("{} · {}", summary.label(), ago(*at, now)),
            FetchOutcome::Succeeded => format!("Fetched {}", ago(*at, now)),
            FetchOutcome::Failed(_) => format!("Failed {}", ago(*at, now)),
        },
    }
}

/// The counts column: behind and ahead, or the state that replaces them.
pub(in crate::view) fn counts_label(row: &OverviewRow) -> String {
    match (&row.state, row.divergence) {
        (RowState::Tracking, Some(divergence)) => match (divergence.behind, divergence.ahead) {
            (0, 0) => "in sync".to_owned(),
            (behind, 0) => format!("↓{behind}"),
            (0, ahead) => format!("↑{ahead}"),
            (behind, ahead) => format!("↓{behind} ↑{ahead}"),
        },
        (state, _) => state.label().unwrap_or("in sync").to_owned(),
    }
}

fn dirty_label(row: &OverviewRow) -> Option<String> {
    match row.dirty_files? {
        0 => None,
        1 => Some("1 modified".to_owned()),
        n => Some(format!("{n} modified")),
    }
}

/// Why Pull cannot run for a row.
pub(in crate::view) fn pull_unavailable(row: &OverviewRow) -> Option<&'static str> {
    if !row.live {
        return Some(OPEN_FIRST);
    }
    match row.state {
        RowState::Tracking | RowState::FetchFailed(_) if row.divergence.is_some() => None,
        RowState::Detached => Some("HEAD is detached; check out a branch first."),
        RowState::NoCommits => Some("The branch has no commits yet."),
        RowState::CannotRead(_) => Some("The repository cannot be read."),
        _ => Some("The branch has no upstream. Set one first."),
    }
}

fn upstream_unavailable(row: &OverviewRow) -> Option<&'static str> {
    if !row.live {
        Some(OPEN_FIRST)
    } else if row.branch.is_none() {
        Some("HEAD is detached; check out a branch first.")
    } else {
        None
    }
}

fn header(this: &PopoverHost, count: usize) -> String {
    let overview = &this.state.workspace_overview;
    if let Some(fetch) = &overview.fetch {
        let totals = fetch.totals;
        let mut text = format!("Fetching {} of {}", totals.finished(), totals.total);
        if fetch.cancelling {
            text.push_str(" · cancelling");
        }
        return text;
    }
    match &overview.last_batch {
        Some(totals) => totals.label(),
        None => match count {
            1 => "1 repository".to_owned(),
            n => format!("{n} repositories"),
        },
    }
}

fn activate_row(
    this: &mut PopoverHost,
    repo_id: RepoId,
    window: &mut Window,
    cx: &mut gpui::Context<PopoverHost>,
) {
    this.close_popover_and_restore_focus(window, cx);
    this.store.dispatch(Msg::SetActiveRepo { repo_id });
}

/// Arrow keys move the selection, Enter opens the selected repository.
pub(super) fn key_down(
    this: &mut PopoverHost,
    event: &gpui::KeyDownEvent,
    window: &mut Window,
    cx: &mut gpui::Context<PopoverHost>,
) {
    let listed = rows(&this.state, this.workspace_overview.sort);
    if listed.is_empty() {
        return;
    }
    this.workspace_overview.restore_selection(&listed);
    let selected = &mut this.workspace_overview.selected;
    match event.keystroke.key.as_str() {
        "down" => *selected = (*selected + 1).min(listed.len() - 1),
        "up" => *selected = selected.saturating_sub(1),
        "home" => *selected = 0,
        "end" => *selected = listed.len() - 1,
        "enter" => {
            let repo_id = listed[(*selected).min(listed.len() - 1)].repo_id;
            cx.stop_propagation();
            activate_row(this, repo_id, window, cx);
            return;
        }
        _ => return,
    }
    this.workspace_overview.selected_repo = Some(listed[*selected].repo_id);
    this.workspace_overview
        .table
        .scroll
        .scroll_to_reveal_item(*selected);
    window.focus(this.tab_scope.container(), cx);
    cx.stop_propagation();
    cx.notify();
}

fn row_button(
    id: String,
    label: &'static str,
    reason: Option<&'static str>,
    theme: AppTheme,
    cx: &mut gpui::Context<PopoverHost>,
    action: impl Fn(&mut PopoverHost, &mut Window, &mut gpui::Context<PopoverHost>) + 'static,
) -> impl gpui::IntoElement {
    components::Button::new(SharedString::from(id), label)
        .style(components::ButtonStyle::Subtle)
        .disabled_reason(reason)
        .on_click(theme, cx, move |this, _, window, cx| {
            action(this, window, cx)
        })
}

fn path_name(path: &std::path::Path) -> String {
    path.file_name().map_or_else(
        || path.display().to_string(),
        |name| name.to_string_lossy().into_owned(),
    )
}

pub(super) fn panel(
    this: &mut PopoverHost,
    window: &Window,
    cx: &mut gpui::Context<PopoverHost>,
) -> gpui::Div {
    let layout = Layout::new(window, cx);
    overview::panel(this, window, layout, cx)
}

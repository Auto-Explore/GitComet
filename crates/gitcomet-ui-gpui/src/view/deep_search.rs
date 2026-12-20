//! The Deep search dialog: one query across file paths, file contents,
//! commit messages and the lines commits changed.
//!
//! A sibling of the command palette and the Go to dialog: same scrim, surface
//! and search row. The search itself runs in the store, per repository, and
//! outlives the dialog: Escape hides the dialog, the status bar keeps showing
//! the progress, and clicking it brings the results back.

mod navigate;
mod render;
mod rows;
#[cfg(test)]
mod tests;

use crate::kit::focus_order::TabScope;
use gitcomet_core::deep_search::{
    ByteSearchMatcher, DeepSearchChangeSide, DeepSearchQuery, DeepSearchReach, DeepSearchSource,
    DeepSearchSources, TextSearchOptions,
};
use gitcomet_core::domain::CommitId;
use gitcomet_state::deep_search::{
    DeepSearchMsg, DeepSearchScope, DeepSearchState, DeepSearchStatus,
};
use gitcomet_state::model::RepoId;
use gitcomet_state::msg::Msg;
use gitcomet_state::store::AppStore;
use gpui::prelude::*;
use gpui::{Entity, FocusHandle, SharedString, Task, UniformListScrollHandle, WeakEntity, Window};
use std::path::PathBuf;
use std::sync::Arc;
use std::time::Duration;

use super::gitcomet_view_requests::{RootRequest, RootRequests as _};
use super::{GitCometView, components};
pub(in crate::view) use render::grouped;
use rows::{ResultRow, ResultRows};

/// How long typing has to pause before a search starts, when it reads only
/// paths and commit messages: both are small and fast to scan.
const QUICK_SETTLE: Duration = Duration::from_millis(120);
/// The pause before a search that reads every file's contents.
const CONTENT_SETTLE: Duration = Duration::from_millis(250);
/// Recent searches the empty dialog offers.
const RECENT_SHOWN: usize = 8;
/// File contents are only searched as you type from this many characters;
/// Enter searches them for a shorter query too.
const MIN_CONTENT_QUERY_CHARS: usize = 2;

/// The scope controls, as edited in the dialog: everything about a query but
/// its text.
#[derive(Clone, Debug, PartialEq)]
pub(in crate::view) struct DeepSearchDraft {
    pub(in crate::view) options: TextSearchOptions,
    pub(in crate::view) sources: DeepSearchSources,
    pub(in crate::view) reach: DeepSearchReach,
    pub(in crate::view) include_untracked: bool,
    pub(in crate::view) include_ignored: bool,
    pub(in crate::view) all_branches: bool,
    pub(in crate::view) include_merges: bool,
    /// Comma-separated globs.
    pub(in crate::view) include: String,
    pub(in crate::view) exclude: String,
}

impl Default for DeepSearchDraft {
    fn default() -> Self {
        Self::from_query(&DeepSearchQuery::default())
    }
}

impl DeepSearchDraft {
    pub(in crate::view) fn from_query(query: &DeepSearchQuery) -> Self {
        Self {
            options: query.options,
            sources: query.sources,
            reach: query.reach,
            include_untracked: query.include_untracked,
            include_ignored: query.include_ignored,
            all_branches: query.all_branches,
            include_merges: query.include_merges,
            include: query.include.join(", "),
            exclude: query.exclude.join(", "),
        }
    }

    /// The query for `text`. A `full` query reads every chosen source; the one
    /// typing starts leaves out commit changes, the slowest by far, and file
    /// contents while the text is too short to narrow them.
    pub(in crate::view) fn query(&self, text: &str, full: bool) -> DeepSearchQuery {
        let mut sources = self.sources;
        if !full {
            sources.changes = false;
            if text.chars().count() < MIN_CONTENT_QUERY_CHARS {
                sources.contents = false;
            }
        }
        DeepSearchQuery {
            text: text.to_owned(),
            options: self.options,
            sources,
            reach: self.reach,
            include_untracked: self.include_untracked,
            include_ignored: self.include_ignored,
            include: split_patterns(&self.include),
            exclude: split_patterns(&self.exclude),
            all_branches: self.all_branches,
            include_merges: self.include_merges,
        }
    }

    /// Whether only history is read: no source reads the worktree's files,
    /// and at least one reads commits.
    pub(in crate::view) fn history_only(&self) -> bool {
        let sources = self.sources;
        !sources.paths && !sources.contents && (sources.messages || sources.changes)
    }

    /// History only reads commit messages and commit changes and leaves the
    /// worktree's files alone; turning it off restores the default sources.
    pub(in crate::view) fn set_history_only(&mut self, on: bool) {
        self.sources = if on {
            DeepSearchSources {
                paths: false,
                contents: false,
                messages: true,
                changes: true,
            }
        } else {
            DeepSearchSources::default()
        };
    }

    /// Whether the scope filters differ from the defaults, so the dialog
    /// shows them without being asked.
    pub(in crate::view) fn filters_changed(&self) -> bool {
        let defaults = Self::default();
        self.include_untracked != defaults.include_untracked
            || self.include_ignored != defaults.include_ignored
            || self.all_branches != defaults.all_branches
            || self.include_merges != defaults.include_merges
            || !self.include.trim().is_empty()
            || !self.exclude.trim().is_empty()
    }
}

/// Glob patterns from a comma-separated list, blanks dropped.
pub(in crate::view) fn split_patterns(text: &str) -> Vec<String> {
    text.split([',', '\n'])
        .map(str::trim)
        .filter(|pattern| !pattern.is_empty())
        .map(str::to_owned)
        .collect()
}

/// A hit to open, handed to the root view when the dialog closes on one.
#[derive(Clone, Debug, PartialEq)]
pub(in crate::view) struct DeepSearchOpen {
    pub(in crate::view) source: DeepSearchSource,
    pub(in crate::view) worktree: PathBuf,
    /// Relative to `worktree`.
    pub(in crate::view) path: Option<PathBuf>,
    pub(in crate::view) commit: Option<CommitId>,
    /// 1-based; 0 when the hit is not on a line (a path, a whole commit).
    pub(in crate::view) line: u32,
    pub(in crate::view) side: Option<DeepSearchChangeSide>,
    pub(in crate::view) query: SharedString,
    pub(in crate::view) options: TextSearchOptions,
}

pub(crate) struct DeepSearchView {
    pub(crate) query_input: Entity<components::TextInput>,
    include_input: Entity<components::TextInput>,
    exclude_input: Entity<components::TextInput>,
    tab_scope: TabScope,
    restore_focus: Option<FocusHandle>,
    fallback_focus: Option<FocusHandle>,
    root_view: WeakEntity<GitCometView>,
    /// Held directly, as the Go to dialog does: searches also start from
    /// `sync_from_state`, which runs inside the root's own update.
    store: Arc<AppStore>,
    open: bool,
    repo_id: Option<RepoId>,
    /// The checkout the repository tab shows: hits elsewhere name theirs.
    workdir: Option<PathBuf>,
    text: SharedString,
    draft: DeepSearchDraft,
    /// Enter asked for every source, commit changes included. Typing again
    /// goes back to the quick sources.
    full: bool,
    show_filters: bool,
    /// The query text is not a valid pattern; nothing was started.
    pattern_error: Option<SharedString>,
    /// The search the dialog shows: the workspace search while the scope is
    /// the workspace, else the tab's.
    search: DeepSearchState,
    tab_search: DeepSearchState,
    workspace_search: DeepSearchState,
    rows: ResultRows,
    /// Show only one source's results.
    source_filter: Option<DeepSearchSource>,
    selected: Option<usize>,
    /// The tab's recent queries, most recent first.
    history: Vec<String>,
    scroll_handle: UniformListScrollHandle,
    settle: Option<Task<()>>,
    _subscriptions: Vec<gpui::Subscription>,
}

impl DeepSearchView {
    pub(crate) fn new(
        repo_id: Option<RepoId>,
        root_view: WeakEntity<GitCometView>,
        store: Arc<AppStore>,
        window: &mut Window,
        cx: &mut gpui::Context<Self>,
    ) -> Self {
        let input = |placeholder: &'static str, cx: &mut gpui::Context<Self>| {
            cx.new(|cx| {
                components::TextInput::new(
                    components::TextInputOptions {
                        placeholder: placeholder.into(),
                        chrome: components::TextInputChrome::None,
                        ..Default::default()
                    },
                    cx,
                )
            })
        };
        let query_input = input(
            "Search paths, file contents, commit messages and changes…",
            cx,
        );
        let include_input = input("Include, e.g. src/**, *.rs", cx);
        let exclude_input = input("Exclude, e.g. target, *.lock", cx);
        let subscriptions = vec![
            cx.observe_in(&query_input, window, |this, input, window, cx| {
                this.handle_query_notification(input, window, cx);
            }),
            cx.observe_in(&include_input, window, |this, input, window, cx| {
                this.handle_filter_notification(input, true, window, cx);
            }),
            cx.observe_in(&exclude_input, window, |this, input, window, cx| {
                this.handle_filter_notification(input, false, window, cx);
            }),
        ];
        Self {
            query_input,
            include_input,
            exclude_input,
            tab_scope: TabScope::modal(cx),
            restore_focus: None,
            fallback_focus: None,
            root_view,
            store,
            open: false,
            repo_id,
            workdir: None,
            text: SharedString::default(),
            draft: DeepSearchDraft::default(),
            full: false,
            show_filters: false,
            pattern_error: None,
            search: DeepSearchState::default(),
            tab_search: DeepSearchState::default(),
            workspace_search: DeepSearchState::default(),
            rows: ResultRows::default(),
            source_filter: None,
            selected: None,
            history: Vec::new(),
            scroll_handle: UniformListScrollHandle::default(),
            settle: None,
            _subscriptions: subscriptions,
        }
    }

    pub(crate) fn is_open(&self) -> bool {
        self.open
    }

    /// Picks a reach as its segmented control does.
    #[cfg(test)]
    pub(crate) fn choose_reach_for_test(
        &mut self,
        reach: DeepSearchReach,
        window: &mut Window,
        cx: &mut gpui::Context<Self>,
    ) {
        self.edit_draft(|draft| draft.reach = reach, window, cx);
    }

    #[cfg(test)]
    pub(crate) fn reach_for_test(&self) -> DeepSearchReach {
        self.draft.reach
    }

    /// Push the active repository, its search and the workspace search in
    /// from the store. Called on every snapshot, so it returns early when
    /// nothing moved.
    pub(crate) fn sync_from_state(
        &mut self,
        repo_id: Option<RepoId>,
        workdir: Option<&std::path::Path>,
        tab: Option<&DeepSearchState>,
        workspace: &DeepSearchState,
        history: &[String],
        cx: &mut gpui::Context<Self>,
    ) {
        if self.history != history {
            self.history = history.to_vec();
            if self.open {
                cx.notify();
            }
        }
        let repo_changed = self.repo_id != repo_id;
        let tab_changed = match tab {
            Some(search) => search.rev != self.tab_search.rev || repo_changed,
            None => self.tab_search.query.is_some() || repo_changed,
        };
        let workspace_changed = workspace.rev != self.workspace_search.rev;
        if !tab_changed && !workspace_changed {
            return;
        }
        self.repo_id = repo_id;
        self.workdir = workdir.map(std::path::Path::to_path_buf);
        self.tab_search = tab.cloned().unwrap_or_default();
        self.workspace_search = workspace.clone();
        self.show_scope();
        if repo_changed && !self.in_workspace() {
            // Each repository has its own search: show the new one's, as the
            // dialog would on opening there. The workspace search stays.
            self.adopt_search_query(cx);
            self.selected = None;
        }
        self.sync_rows();
        if self.open {
            cx.notify();
        }
    }

    /// Whether the scope is every open repository.
    fn in_workspace(&self) -> bool {
        self.draft.reach == DeepSearchReach::Workspace
    }

    fn scope(&self) -> Option<DeepSearchScope> {
        if self.in_workspace() {
            Some(DeepSearchScope::Workspace)
        } else {
            self.repo_id.map(DeepSearchScope::Repository)
        }
    }

    /// Shows the search of the scope the draft names.
    fn show_scope(&mut self) {
        self.search = if self.in_workspace() {
            self.workspace_search.clone()
        } else {
            self.tab_search.clone()
        };
    }

    /// Switches to the workspace search and its query, as the status bar's
    /// item does while it shows that search.
    pub(crate) fn show_workspace(&mut self, cx: &mut gpui::Context<Self>) {
        if self.in_workspace() || self.workspace_search.query.is_none() {
            return;
        }
        self.search = self.workspace_search.clone();
        self.adopt_search_query(cx);
        self.selected = None;
        self.sync_rows();
    }

    /// Takes the text and scope of the tab's search into the inputs.
    fn adopt_search_query(&mut self, cx: &mut gpui::Context<Self>) {
        let Some(query) = self.search.query.clone() else {
            return;
        };
        self.text = query.text.clone().into();
        self.draft = DeepSearchDraft::from_query(&query);
        self.full = query.sources.changes;
        self.show_filters |= self.draft.filters_changed();
        let (text, include, exclude) = (
            query.text.clone(),
            self.draft.include.clone(),
            self.draft.exclude.clone(),
        );
        self.query_input
            .update(cx, |input, cx| input.set_text(text, cx));
        self.include_input
            .update(cx, |input, cx| input.set_text(include, cx));
        self.exclude_input
            .update(cx, |input, cx| input.set_text(exclude, cx));
    }

    fn sync_rows(&mut self) {
        if self.rows.sync(&self.search.results, self.source_filter) {
            self.selected = self
                .selected
                .filter(|&ix| ix < self.rows.len())
                .or_else(|| self.rows.first_hit());
        }
    }

    pub(crate) fn open(
        &mut self,
        restore_focus: Option<FocusHandle>,
        fallback_focus: FocusHandle,
        window: &mut Window,
        cx: &mut gpui::Context<Self>,
    ) {
        self.open = true;
        self.restore_focus = restore_focus;
        self.fallback_focus = Some(fallback_focus);
        self.adopt_search_query(cx);
        let focus = self.query_input.update(cx, |input, cx| {
            input.clear_transient_key_presses();
            input.select_all_text(window, cx);
            input.focus_handle()
        });
        window.focus(&focus, cx);
        cx.notify();
    }

    pub(crate) fn close(&mut self, window: &mut Window, cx: &mut gpui::Context<Self>) {
        if !self.open {
            return;
        }
        self.open = false;
        // A pending start belongs to the open dialog: typing that closed it
        // with Escape was not a request.
        self.settle = None;
        let own = [
            self.query_input.read(cx).focus_handle(),
            self.include_input.read(cx).focus_handle(),
            self.exclude_input.read(cx).focus_handle(),
        ];
        let restore = self
            .restore_focus
            .take()
            .filter(|focus| !own.contains(focus));
        if let Some(focus) = restore.or_else(|| self.fallback_focus.take()) {
            window.focus(&focus, cx);
        }
        cx.notify();
    }

    fn handle_query_notification(
        &mut self,
        input: Entity<components::TextInput>,
        window: &mut Window,
        cx: &mut gpui::Context<Self>,
    ) {
        let keys = input.update(cx, |input, _| {
            let keys = QueryKeys {
                escape: input.take_escape_pressed(),
                enter: input.take_enter_pressed(),
                up: input.take_arrow_up_pressed(),
                down: input.take_arrow_down_pressed(),
                page_up: input.take_page_up_pressed(),
                page_down: input.take_page_down_pressed(),
            };
            input.clear_transient_key_presses();
            keys
        });
        if !self.open {
            return;
        }
        if keys.escape {
            self.close_and_notify_root(None, window, cx);
            return;
        }
        let page = 10;
        let step = match (keys.up, keys.down, keys.page_up, keys.page_down) {
            (true, ..) => Some(-1),
            (_, true, ..) => Some(1),
            (_, _, true, _) => Some(-page),
            (.., true) => Some(page),
            _ => None,
        };
        if let Some(step) = step {
            if self.showing_recent() {
                self.move_recent_selection(step, cx);
            } else {
                self.move_selection(step, cx);
            }
            return;
        }
        let text = input.read(cx).text().to_owned();
        if text != self.text.as_ref() {
            self.text = text.into();
            self.full = false;
            self.schedule_start(window, cx);
        }
        if keys.enter {
            self.enter(window, cx);
        }
    }

    fn handle_filter_notification(
        &mut self,
        input: Entity<components::TextInput>,
        include: bool,
        window: &mut Window,
        cx: &mut gpui::Context<Self>,
    ) {
        let (escape, enter) = input.update(cx, |input, _| {
            let keys = (input.take_escape_pressed(), input.take_enter_pressed());
            input.clear_transient_key_presses();
            keys
        });
        if !self.open {
            return;
        }
        if escape {
            self.close_and_notify_root(None, window, cx);
            return;
        }
        let text = input.read(cx).text().to_owned();
        let field = if include {
            &mut self.draft.include
        } else {
            &mut self.draft.exclude
        };
        if *field != text {
            *field = text;
            self.schedule_start(window, cx);
        }
        if enter {
            self.start(true, cx);
        }
    }

    /// Enter: search every source if the results are not for what is typed,
    /// else open the selected hit.
    fn enter(&mut self, window: &mut Window, cx: &mut gpui::Context<Self>) {
        if self.showing_recent() {
            let ix = self.selected.unwrap_or(0);
            self.run_recent(ix, window, cx);
            return;
        }
        let wanted = self.draft.query(self.text.as_ref(), true);
        if !self.answers(&wanted) {
            self.remember();
            self.start(true, cx);
            return;
        }
        if let Some(row) = self.selected.or_else(|| self.rows.first_hit()) {
            self.activate_row(row, window, cx);
        }
    }

    /// Starts the search for what is typed once typing pauses.
    fn schedule_start(&mut self, window: &mut Window, cx: &mut gpui::Context<Self>) {
        let query = self.draft.query(self.text.as_ref(), self.full);
        let delay = if query.sources.contents {
            CONTENT_SETTLE
        } else {
            QUICK_SETTLE
        };
        let full = self.full;
        self.settle = Some(cx.spawn_in(window, async move |this, cx| {
            cx.background_executor().timer(delay).await;
            let _ = this.update(cx, |this, cx| {
                this.settle = None;
                this.start(full, cx);
            });
        }));
        cx.notify();
    }

    /// Starts the search for what is typed now. An empty query clears it.
    fn start(&mut self, full: bool, cx: &mut gpui::Context<Self>) {
        self.settle = None;
        self.full = full;
        let Some(scope) = self.scope() else {
            return;
        };
        let query = self.draft.query(self.text.as_ref(), full);
        self.pattern_error = None;
        if !query.text.is_empty()
            && let Err(error) = ByteSearchMatcher::new(&query.text, query.options)
        {
            self.pattern_error = Some(error.into());
            cx.notify();
            return;
        }
        if self.answers(&query) && !query.text.is_empty() {
            return;
        }
        self.selected = None;
        self.scroll_handle
            .scroll_to_item(0, gpui::ScrollStrategy::Top);
        self.store
            .dispatch(Msg::DeepSearch(DeepSearchMsg::Start { scope, query }));
        cx.notify();
    }

    /// Changes the scope and searches again with it.
    fn edit_draft(
        &mut self,
        edit: impl FnOnce(&mut DeepSearchDraft),
        window: &mut Window,
        cx: &mut gpui::Context<Self>,
    ) {
        let was_workspace = self.in_workspace();
        edit(&mut self.draft);
        if was_workspace != self.in_workspace() {
            self.show_scope();
            self.selected = None;
            self.sync_rows();
        }
        let full = self.full;
        self.start(full, cx);
        self.refocus_query(window, cx);
    }

    fn refocus_query(&self, window: &mut Window, cx: &mut gpui::Context<Self>) {
        let focus = self.query_input.read(cx).focus_handle();
        window.focus(&focus, cx);
    }

    fn cancel(&mut self, cx: &mut gpui::Context<Self>) {
        if let Some(scope) = self.scope() {
            self.store
                .dispatch(Msg::DeepSearch(DeepSearchMsg::Cancel { scope }));
        }
        cx.notify();
    }

    fn set_source_filter(
        &mut self,
        filter: Option<DeepSearchSource>,
        cx: &mut gpui::Context<Self>,
    ) {
        if self.source_filter == filter {
            return;
        }
        self.source_filter = filter;
        self.selected = None;
        self.sync_rows();
        self.scroll_handle
            .scroll_to_item(0, gpui::ScrollStrategy::Top);
        cx.notify();
    }

    fn move_selection(&mut self, step: isize, cx: &mut gpui::Context<Self>) {
        let Some(last) = self.rows.len().checked_sub(1) else {
            return;
        };
        let next = match self.selected {
            None => self.rows.first_hit().unwrap_or(0),
            Some(current) => current.saturating_add_signed(step).min(last),
        };
        self.selected = Some(next);
        self.scroll_handle
            .scroll_to_item(next, gpui::ScrollStrategy::Nearest);
        cx.notify();
    }

    fn activate_row(&mut self, row: usize, window: &mut Window, cx: &mut gpui::Context<Self>) {
        let Some(open) = self.open_target(row) else {
            return;
        };
        self.remember();
        self.close_and_notify_root(Some(open), window, cx);
    }

    /// Puts what is typed first in the tab's search history.
    fn remember(&self) {
        let (Some(repo_id), false) = (self.repo_id, self.text.trim().is_empty()) else {
            return;
        };
        self.store
            .dispatch(Msg::DeepSearch(DeepSearchMsg::Remember {
                repo_id,
                text: self.text.to_string(),
            }));
    }

    /// The empty dialog lists recent searches in place of results.
    fn showing_recent(&self) -> bool {
        self.text.is_empty() && self.rows.len() == 0 && !self.history.is_empty()
    }

    fn recent(&self) -> &[String] {
        &self.history[..self.history.len().min(RECENT_SHOWN)]
    }

    fn move_recent_selection(&mut self, step: isize, cx: &mut gpui::Context<Self>) {
        let last = self.recent().len().saturating_sub(1);
        self.selected = Some(match self.selected {
            None => 0,
            Some(current) => current.saturating_add_signed(step).min(last),
        });
        cx.notify();
    }

    /// Runs recent search `ix` again, every source included.
    fn run_recent(&mut self, ix: usize, window: &mut Window, cx: &mut gpui::Context<Self>) {
        let Some(text) = self.recent().get(ix).cloned() else {
            return;
        };
        self.text = text.clone().into();
        self.query_input.update(cx, |input, cx| {
            input.set_text(text, cx);
            input.select_all_text(window, cx);
        });
        self.remember();
        self.start(true, cx);
    }

    /// What opening row `row` shows.
    fn open_target(&self, row: usize) -> Option<DeepSearchOpen> {
        let query = self.search.query.as_ref()?;
        let (chunk, group, hit) = match *self.rows.get(row)? {
            ResultRow::Group { chunk, group } => (chunk, group, None),
            ResultRow::Hit { chunk, group, hit } => (chunk, group, Some(hit)),
        };
        let chunk = self.search.results.chunks.get(chunk as usize)?;
        let group = chunk.groups.get(group as usize)?;
        // A group opens at its first hit.
        let hit = chunk.hits.get(hit.unwrap_or(group.hits.start) as usize);
        Some(DeepSearchOpen {
            source: group.source,
            worktree: group.worktree.to_path_buf(),
            path: group.path.clone(),
            commit: group.commit.as_ref().map(|commit| commit.id.clone()),
            line: hit.map_or(0, |hit| hit.line),
            side: hit.and_then(|hit| hit.side),
            query: query.text.clone().into(),
            options: query.options,
        })
    }

    fn close_and_notify_root(
        &mut self,
        open: Option<DeepSearchOpen>,
        window: &mut Window,
        cx: &mut gpui::Context<Self>,
    ) {
        self.close(window, cx);
        let request = RootRequest::DeepSearchDidClose(open.map(Box::new));
        let _ = self.root_view.request(request, Some(window), cx);
    }

    /// Whether the tab's search is for `query` and found, or is finding, all
    /// it can: a stopped or failed one is run again.
    fn answers(&self, query: &DeepSearchQuery) -> bool {
        self.search.query.as_ref() == Some(query)
            && matches!(
                self.search.status,
                DeepSearchStatus::Running | DeepSearchStatus::Done
            )
    }

    fn running(&self) -> bool {
        self.search.status == DeepSearchStatus::Running
    }
}

#[derive(Clone, Copy, Default)]
struct QueryKeys {
    escape: bool,
    enter: bool,
    up: bool,
    down: bool,
    page_up: bool,
    page_down: bool,
}

//! The diff stream: every file of the selection's list stacked in one
//! scroller, each file a section drawn by its own session-bound renderer.

mod geometry;
mod scrollbars;
pub(in crate::view) mod targets;

use super::diff_search::{DiffSearchMatcher, DiffSearchOptions};
use super::hosted_binding::HostedLayout;
use super::input::DiffPaneInput;
use super::review_navigation::StreamStep;
use super::scroll::{StreamScrollRequest, paged_offset_y};
use super::services::DiffNavigation;
use super::*;
use crate::kit::interaction::{ControlActivation, ControlInteractionExt as _};
use crate::kit::variable_height_list::{VariableHeightListDecoration, variable_height_list};
use crate::view::hosted::environment::DiffPaneEnvironment;
use crate::view::pane_store::DiffBinding;
use gitcomet_extension_api::{DiffPaneOptions, DiffPanePolicy};
use gitcomet_state::diff_session::DiffViewId;
use gitcomet_state::model::{DiffSelectionMode, StreamScope};
use std::path::PathBuf;
use std::rc::Rc;
use targets::{ListInputs, StreamBody, StreamEntry, StreamList, stream_entries, stream_list};

/// Rows for a loaded file whose body is not rows: room for a notice.
const NON_ROW_BODY_ROWS: usize = 10;
/// Rows for a file shown as a card in place of its diff.
const PLACEHOLDER_ROWS: usize = 4;
/// Sections kept loaded beyond the viewport on each side, so a file's real
/// height is known before it scrolls into view.
const LOADED_MARGIN: usize = 2;

/// The stream a repository's selection is shown in: its scope, and the list
/// within it that the sections follow.
#[derive(Clone, Debug, PartialEq)]
struct StreamKey {
    repo_id: RepoId,
    lifetime: u64,
    scope: StreamScope,
    list: StreamList,
}

struct StreamSection {
    entry: StreamEntry,
    /// The rows it last drew, kept after its renderer goes so the stream's
    /// length does not change as files unload.
    rows: Option<usize>,
    /// Kept with the measured rows when the file scrolls out of memory.
    bottom_gutter: Pixels,
    live: Option<LiveSection>,
}

/// A loaded section's session and the renderer bound to it. Each load opens
/// a session under a new id: a session reopened under an old one would
/// count its generations from zero again, and a late reply to the closed
/// session could pass for the new one's.
struct LiveSection {
    view: DiffViewId,
    renderer: Entity<DiffRenderer>,
    _observer: gpui::Subscription,
}

impl StreamSection {
    fn renderer(&self) -> Option<&Entity<DiffRenderer>> {
        self.live.as_ref().map(|live| &live.renderer)
    }

    fn view(&self) -> Option<DiffViewId> {
        self.live.as_ref().map(|live| live.view)
    }
}

pub(crate) struct DiffStreamView {
    store: Arc<AppStore>,
    environment: DiffPaneEnvironment,
    theme: AppTheme,
    view_mode: GitCometViewMode,
    state: Arc<AppState>,
    scroll: UniformListScrollHandle,
    key: Option<StreamKey>,
    /// What `sections` were last built from.
    listed: Option<ListInputs>,
    /// How many times the sections were rebuilt from the list.
    #[cfg(test)]
    list_rebuilds: usize,
    /// How many times the search read a file it had no count for.
    #[cfg(test)]
    search_files_read: usize,
    sections: Vec<StreamSection>,
    /// Each section's top as last drawn, and the end of the last one.
    tops: Rc<[Pixels]>,
    /// The repository's selection request the stream last scrolled for.
    seen_request: Option<u64>,
    /// A file to bring to the top once the list has a size.
    reveal: Option<PathBuf>,
    /// The file at the viewport's top and how far into it the viewport
    /// starts: the place held while the heights above it change.
    anchor: Option<(PathBuf, Pixels)>,
    /// Where the last frame left the scroll, to tell a scroll from outside.
    placed: Pixels,
    /// A revealed file may sit below the top at the list's end; the
    /// selection stays on it until the user scrolls.
    selection_held: bool,
    /// The viewed file last reported to the store.
    reported: Option<DiffTarget>,
    /// The pane's search over every file of the stream.
    search: Option<StreamSearch>,
    /// Long diffs the user asked to see; the rest wait behind a card.
    shown: FxHashSet<PathBuf>,
    /// The split columns' ratio, one for every file: a drag in any file
    /// moves them all.
    split_ratio: f32,
    /// The layout, content mode and wrap the sections' rows were counted
    /// under; a change makes them estimates again.
    measured_under: Option<(DiffViewMode, DiffContentMode, bool)>,
    /// The file last pressed or stepped in: where change steps start while
    /// it is on screen.
    active: Option<PathBuf>,
    /// A file a step put its change outline in, owed the keyboard focus
    /// that draws it.
    focus_step: Option<PathBuf>,
    /// A file stepped into from its neighbour, and whether to land on its
    /// last change, once it has loaded.
    landing: Option<(PathBuf, bool)>,
}

impl DiffStreamView {
    pub(in crate::view) fn new(
        store: Arc<AppStore>,
        environment: DiffPaneEnvironment,
        state: Arc<AppState>,
        theme: AppTheme,
        view_mode: GitCometViewMode,
    ) -> Self {
        Self {
            store,
            environment,
            theme,
            view_mode,
            state,
            scroll: UniformListScrollHandle::new(),
            key: None,
            listed: None,
            #[cfg(test)]
            list_rebuilds: 0,
            #[cfg(test)]
            search_files_read: 0,
            sections: Vec::new(),
            tops: Rc::from([px(0.0)]),
            seen_request: None,
            reveal: None,
            anchor: None,
            placed: px(0.0),
            selection_held: false,
            reported: None,
            search: None,
            shown: FxHashSet::default(),
            split_ratio: 0.5,
            measured_under: None,
            active: None,
            focus_step: None,
            landing: None,
        }
    }

    /// Whether `state`'s active repository is shown as a stream.
    pub(in crate::view) fn shows(state: &AppState) -> bool {
        state.diff_selection_mode == DiffSelectionMode::Stream
            && state
                .active_repo
                .and_then(|id| state.repos.iter().find(|repo| repo.id == id))
                .is_some_and(|repo| repo.diff_state.stream_scope.is_some())
    }

    pub(in crate::view) fn set_theme(&mut self, theme: AppTheme, cx: &mut Context<Self>) {
        self.theme = theme;
        for renderer in self.sections.iter().filter_map(StreamSection::renderer) {
            renderer.update(cx, |pane, cx| pane.set_theme(theme, cx));
        }
        cx.notify();
    }

    pub(in crate::view) fn set_state(&mut self, state: Arc<AppState>, cx: &mut Context<Self>) {
        self.state = state;
        // Against the list as drawn, before it changes.
        self.note_outside_scroll();
        self.reconcile(cx);
        self.follow_selection_request();
        for section in &self.sections {
            let Some(renderer) = section.renderer() else {
                continue;
            };
            let Some(binding) = section.view().and_then(|view| self.binding(view)) else {
                continue;
            };
            let input = DiffPaneInput::session(self.state.clone(), binding);
            renderer.update(cx, |pane, cx| {
                pane.apply_input(input, cx);
            });
        }
        self.apply_display_settings(cx);
        cx.notify();
    }

    /// The header's title: the list the stream walks and how many files it has.
    pub(in crate::view) fn title(&self) -> SharedString {
        let list = match self.key.as_ref().map(|key| key.list) {
            Some(StreamList::Status(StatusSection::Staged)) => "Staged",
            Some(StreamList::Status(StatusSection::Untracked)) => "Untracked",
            Some(StreamList::Status(StatusSection::Unstaged | StatusSection::CombinedUnstaged)) => {
                "Unstaged"
            }
            Some(StreamList::Files { range: true }) => "Commit range",
            Some(StreamList::Files { range: false }) => "Commit",
            None => return "Changes".into(),
        };
        let files = match self.sections.len() {
            1 => "1 file".to_string(),
            count => format!("{count} files"),
        };
        format!("{list} · {files}").into()
    }

    /// Gives every live file the window's display settings. The pane calls
    /// this as it draws: its own setters are what a changed setting notifies.
    pub(in crate::view) fn apply_display_settings(&mut self, cx: &mut Context<Self>) {
        let preferences = self.environment.preferences.read(cx).diff;
        for renderer in self.sections.iter().filter_map(StreamSection::renderer) {
            renderer.update(cx, |pane, cx| Self::apply_display(pane, &preferences, cx));
        }
    }

    /// One file's display settings; each setter is a no-op when unchanged.
    fn apply_display(
        pane: &mut DiffRenderer,
        preferences: &crate::view::preferences::DiffPreferences,
        cx: &mut Context<DiffRenderer>,
    ) {
        pane.sync_hosted_layout(Some(preferences.view_mode), cx);
        pane.set_diff_scroll_sync(preferences.scroll_sync, cx);
        pane.set_diff_content_mode(preferences.content_mode, cx);
        pane.set_diff_word_wrap(preferences.word_wrap, cx);
        pane.set_diff_show_line_numbers(preferences.show_line_numbers, cx);
        pane.set_diff_engine_default(preferences.engine, cx);
        pane.set_annotate_enabled(preferences.annotate_enabled, cx);
        pane.set_diff_whitespace_mode(preferences.whitespace_mode, cx);
        pane.set_diff_case_mode(preferences.case_mode, cx);
        pane.set_diff_reveal_whitespace_chars(preferences.reveal_whitespace_chars, cx);
        pane.set_default_tab_size(preferences.tab_size, cx);
    }

    fn binding(&self, view: DiffViewId) -> Option<DiffBinding> {
        let key = self.key.as_ref()?;
        Some(DiffBinding {
            repo_id: key.repo_id,
            lifetime: key.lifetime,
            view,
        })
    }

    /// The stream the active selection belongs in, if any.
    fn current_key(&self, cx: &App) -> Option<StreamKey> {
        if !Self::shows(&self.state) {
            return None;
        }
        let repo = self
            .state
            .active_repo
            .and_then(|id| self.state.repos.iter().find(|repo| repo.id == id))?;
        let scope = repo.diff_state.stream_scope.clone()?;
        let view = self
            .navigation()
            .map(|navigation| navigation.change_tracking(cx))
            .unwrap_or_default();
        // A selection that is cleared, or whose file left the status, keeps
        // the list this stream already walks; another repository's or
        // scope's list is never borrowed.
        let remembered = self
            .key
            .as_ref()
            .filter(|key| {
                key.repo_id == repo.id && key.lifetime == repo.lifetime() && key.scope == scope
            })
            .map(|key| key.list);
        let list = repo
            .diff_state
            .diff_target
            .as_ref()
            .and_then(|selected| stream_list(repo, &scope, selected, view))
            .or(remembered)
            .unwrap_or_else(|| targets::default_stream_list(&scope, view));
        Some(StreamKey {
            repo_id: repo.id,
            lifetime: repo.lifetime(),
            scope,
            list,
        })
    }

    fn navigation(&self) -> Option<Rc<dyn DiffNavigation>> {
        self.environment.services.commands.navigation.clone()
    }

    /// Follows the list: a new stream starts over, and the same stream keeps
    /// each file's section and session by path.
    fn reconcile(&mut self, cx: &mut Context<Self>) {
        let key = self.current_key(cx);
        if key != self.key {
            // The old stream's sessions close under its own repository.
            let closed = self.close_all();
            if let Some(old) = self.key.take() {
                self.dispatch_window(&old, Vec::new(), closed);
            }
            self.key = key;
            self.listed = None;
            self.seen_request = None;
            self.anchor = None;
            self.reported = None;
            self.active = None;
            self.landing = None;
            // Another stream's files, even under the same paths.
            if let Some(search) = &mut self.search {
                search.forget_counts();
            }
        }
        let Some(key) = self.key.clone() else {
            return;
        };
        let Some(repo) = self.state.repos.iter().find(|repo| repo.id == key.repo_id) else {
            return;
        };
        if let Some(search) = &mut self.search {
            search.follow_worktree(repo, &key.scope);
        }
        // A status list being refreshed keeps the files it had.
        if matches!(key.list, StreamList::Status(_)) && !matches!(repo.status, Loadable::Ready(_)) {
            return;
        }
        let order = self.navigation().and_then(|navigation| match key.list {
            StreamList::Status(section) => navigation.status_order(key.repo_id, section, cx),
            StreamList::Files { range } => navigation.file_order(key.repo_id, range, cx),
        });
        // A session's reply changes nothing the list is read from.
        let inputs = ListInputs::read(repo, &key.scope, order.clone());
        if self.listed.as_ref() == Some(&inputs) {
            return;
        }
        // A commit's or comparison's list that is not loaded keeps the
        // files the stream had.
        let Some(entries) = stream_entries(repo, &key.scope, key.list, order) else {
            return;
        };
        self.listed = Some(inputs);
        let (open, close) = self.rebuild_sections(&key, entries);
        self.dispatch_window(&key, open, close);
    }

    /// Makes the sections follow `entries`, keeping each file's section by
    /// path. Returns the sessions to retarget and the ones to close.
    fn rebuild_sections(
        &mut self,
        key: &StreamKey,
        entries: Vec<StreamEntry>,
    ) -> (Vec<(DiffViewId, DiffTarget)>, Vec<DiffViewId>) {
        #[cfg(test)]
        {
            self.list_rebuilds += 1;
        }
        // Where the active file sits, for the file that takes its place.
        let active_ix = self.active.as_ref().and_then(|key| self.section_ix(key));
        let had_files = !self.sections.is_empty();
        let mut previous: FxHashMap<PathBuf, StreamSection> = self
            .sections
            .drain(..)
            .map(|section| (section.entry.key.clone(), section))
            .collect();
        let mut open = Vec::new();
        let mut close = Vec::new();
        for entry in entries {
            let section = match previous.remove(&entry.key) {
                Some(mut section) => {
                    // `DiffTarget` equality leaves the rename source out.
                    let retargeted = section.entry.target != entry.target
                        || section.entry.target.old_file_path() != entry.target.old_file_path();
                    // Another target, or the same with other stats or kind:
                    // its content moved, and its matches with it.
                    if (retargeted || section.entry != entry)
                        && let Some(search) = &mut self.search
                    {
                        search.counts.remove(&entry.key);
                    }
                    if retargeted && let Some(view) = section.view() {
                        open.push((view, entry.target.clone()));
                    }
                    section.entry = entry;
                    section
                }
                None => StreamSection {
                    entry,
                    rows: None,
                    bottom_gutter: px(0.0),
                    live: None,
                },
            };
            self.sections.push(section);
        }
        // The search counts the files the stream shows.
        if let Some(search) = &mut self.search {
            let listed: FxHashSet<&PathBuf> = self
                .sections
                .iter()
                .map(|section| &section.entry.key)
                .collect();
            search.counts.retain(|key, _| listed.contains(key));
            if search
                .landing
                .as_ref()
                .is_some_and(|(key, _)| !listed.contains(key))
            {
                search.landing = None;
            }
        }
        // A file that left hands its place to the one now where it was.
        let key_at = |sections: &[StreamSection], ix: usize| {
            sections
                .get(ix.min(sections.len().saturating_sub(1)))
                .map(|section| section.entry.key.clone())
        };
        let present = |sections: &[StreamSection], key: &PathBuf| {
            sections.iter().any(|section| section.entry.key == *key)
        };
        if let Some((gone, _)) = &self.anchor
            && !present(&self.sections, gone)
        {
            let ix = self.top_section(self.placed);
            self.anchor = key_at(&self.sections, ix).map(|key| (key, px(0.0)));
        }
        if let Some(ix) = active_ix
            && !self
                .active
                .as_ref()
                .is_some_and(|key| present(&self.sections, key))
        {
            self.active = key_at(&self.sections, ix);
            // The hold kept the selection on the file a request revealed.
            // That file left: the one in its place is selected as viewed.
            self.selection_held = false;
        }
        // The last file left a status list (staged, say): nothing to stream.
        if had_files && self.sections.is_empty() && matches!(key.list, StreamList::Status(_)) {
            self.store.dispatch(Msg::ClearDiffSelection {
                repo_id: key.repo_id,
            });
        }
        close.extend(previous.values().filter_map(StreamSection::view));
        (open, close)
    }

    fn section_ix(&self, key: &std::path::Path) -> Option<usize> {
        self.sections
            .iter()
            .position(|section| section.entry.key == key)
    }

    fn selected_repo(&self) -> Option<&RepoState> {
        let key = self.key.as_ref()?;
        self.state.repos.iter().find(|repo| repo.id == key.repo_id)
    }

    /// A selection the user asked for brings its file to the top; the
    /// stream's own reports of its top never bump the request.
    fn follow_selection_request(&mut self) {
        let Some(repo) = self.selected_repo() else {
            return;
        };
        let request = repo.diff_state.selection_request_rev;
        if self.seen_request == Some(request) {
            return;
        }
        let selected = repo
            .diff_state
            .diff_target
            .as_ref()
            .and_then(DiffTarget::file_path)
            .map(PathBuf::from);
        self.seen_request = Some(request);
        self.reveal = selected;
    }

    /// The section the drawn list has at `top`.
    fn top_section(&self, top: Pixels) -> usize {
        self.tops
            .partition_point(|section| *section <= top)
            .saturating_sub(1)
    }

    /// A scroll the stream did not make (wheel, scrollbar, a section's
    /// request) moves the anchor and frees the selection to follow the
    /// viewed file.
    fn note_outside_scroll(&mut self) {
        let current = -self.scroll.0.borrow().base_handle.offset().y;
        if current == self.placed {
            return;
        }
        self.placed = current;
        self.selection_held = false;
        let ix = self.top_section(current);
        self.anchor = self
            .sections
            .get(ix)
            .map(|section| (section.entry.key.clone(), current - self.tops[ix]));
    }

    /// Where the viewport starts in the new `tops`: a requested file's top,
    /// else the anchor's place.
    fn place(&mut self, tops: &[Pixels]) -> Pixels {
        self.note_outside_scroll();
        let handle = self.scroll.0.borrow().base_handle.clone();
        let viewport = handle.bounds().size.height;
        // Before the first layout there is no end to clamp to.
        if viewport > px(0.0)
            && let Some(key) = self.reveal.take()
            && self.sections.iter().any(|section| section.entry.key == key)
        {
            // The requested file is the one being worked in now.
            self.active = Some(key.clone());
            self.anchor = Some((key, px(0.0)));
            self.selection_held = true;
        }
        let anchored = self.anchor.as_ref().and_then(|(key, into)| {
            let ix = self
                .sections
                .iter()
                .position(|section| section.entry.key == *key)?;
            Some(tops[ix] + *into)
        });
        let end = tops.last().copied().unwrap_or_default();
        let top = anchored
            .unwrap_or(self.placed)
            .min((end - viewport).max(px(0.0)))
            .max(px(0.0));
        if top != self.placed {
            handle.set_offset(point(handle.offset().x, -top));
            self.placed = top;
        }
        top
    }

    /// Has the file list show section `ix`'s file, which the stream moved
    /// the selection to.
    fn follow_in_file_list(&self, ix: usize, cx: &mut App) {
        let (Some(key), Some(section)) = (&self.key, self.sections.get(ix)) else {
            return;
        };
        let command = match key.list {
            StreamList::Status(status) => super::services::DiffCommand::FollowStreamFile {
                repo: key.repo_id,
                section: status,
                path: section.entry.key.clone(),
            },
            // The sections stand in the list's drawn order, which is what
            // the reveal counts in.
            StreamList::Files { range } => super::services::DiffCommand::RevealCommitFile {
                position: ix,
                range,
            },
        };
        // Deferred: the root view may be the one drawing this stream.
        self.environment.services.commands.defer(command, cx);
    }

    /// Tells the store which file is being viewed, so the file list, the
    /// header and the bottom bar's Stage act on it.
    fn report_viewed(&mut self, viewed: usize, cx: &mut App) {
        let Some(section) = self.sections.get(viewed) else {
            return;
        };
        let target = &section.entry.target;
        let selected = self
            .selected_repo()
            .and_then(|repo| repo.diff_state.diff_target.as_ref());
        if selected == Some(target) {
            self.reported = None;
            return;
        }
        if self.selection_held || self.reported.as_ref() == Some(target) {
            return;
        }
        let Some(key) = &self.key else {
            return;
        };
        // The request this frame's state holds: a click since makes the
        // report stale, and the store drops it.
        let Some(request) = self
            .selected_repo()
            .map(|repo| repo.diff_state.selection_request_rev)
        else {
            return;
        };
        self.follow_in_file_list(viewed, cx);
        self.reported = Some(target.clone());
        self.store.dispatch(Msg::StreamViewedChanged {
            repo_id: key.repo_id,
            target: target.clone(),
            request,
        });
    }

    /// The file being viewed: the active one while any of it shows, else
    /// the file at the top. Change steps start in it and the selection
    /// follows it.
    fn viewed_section(&self) -> usize {
        let handle = self.scroll.0.borrow().base_handle.clone();
        let bottom = self.placed + handle.bounds().size.height;
        self.active
            .as_ref()
            .and_then(|key| {
                self.sections
                    .iter()
                    .position(|section| section.entry.key == *key)
            })
            .filter(|&ix| {
                self.tops.len() > ix + 1
                    && self.tops[ix + 1] > self.placed
                    && self.tops[ix] < bottom
            })
            .unwrap_or_else(|| self.top_section(self.placed))
    }

    /// Steps to the next or previous change, on into the neighbouring file
    /// past a file's last one.
    pub(in crate::view) fn step_change(&mut self, previous: bool, cx: &mut Context<Self>) -> bool {
        let origin = self.viewed_section();
        let Some(section) = self.sections.get(origin) else {
            return false;
        };
        let stepped = section.renderer().map_or(StreamStep::AtEdge, |renderer| {
            renderer.update(cx, |pane, _| pane.step_stream_change(previous, false))
        });
        match stepped {
            StreamStep::Loading => {}
            StreamStep::Stepped => {
                self.active = Some(section.entry.key.clone());
                self.focus_step = self.active.clone();
            }
            StreamStep::AtEdge => {
                // Past the cards: a step lands in a diff.
                let reads_as_diff = |section: &&StreamSection| self.placeholder(section).is_none();
                let neighbour = if previous {
                    self.sections[..origin].iter().rev().find(reads_as_diff)
                } else {
                    self.sections[origin + 1..].iter().find(reads_as_diff)
                };
                if let Some(next) = neighbour
                    && let Some(key) = &self.key
                {
                    if let Some(ix) = self.section_ix(&next.entry.key) {
                        self.follow_in_file_list(ix, cx);
                    }
                    self.active = Some(next.entry.key.clone());
                    self.landing = Some((next.entry.key.clone(), previous));
                    self.store.dispatch(Msg::SelectDiff {
                        repo_id: key.repo_id,
                        target: next.entry.target.clone(),
                    });
                }
            }
        }
        cx.notify();
        true
    }

    /// Lands in the file a step crossed into, once it has loaded.
    fn land_step(&mut self, cx: &mut Context<Self>) {
        let Some((key, previous)) = &self.landing else {
            return;
        };
        let Some(section) = self
            .sections
            .iter()
            .find(|section| section.entry.key == *key)
        else {
            self.landing = None;
            return;
        };
        let Some(renderer) = section.renderer() else {
            return;
        };
        let previous = *previous;
        match renderer.update(cx, |pane, _| pane.step_stream_change(previous, true)) {
            StreamStep::Loading => {}
            StreamStep::Stepped => {
                self.focus_step = Some(section.entry.key.clone());
                self.landing = None;
            }
            StreamStep::AtEdge => self.landing = None,
        }
    }

    /// Keeps every live file as wide as the list, and at one split ratio: a
    /// file made before the first layout guessed its width, and a resize or
    /// a divider drag moves the split's columns.
    fn sync_section_width(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let width = self.scroll.0.borrow().base_handle.bounds().size.width;
        if width <= px(0.0) {
            cx.on_next_frame(window, |_, _, cx| cx.notify());
            return;
        }
        let live = || self.sections.iter().filter_map(StreamSection::renderer);
        // A file whose divider was dragged sets the ratio for the rest.
        let ratio = live()
            .map(|renderer| renderer.read(cx).diff_split_ratio)
            .find(|ratio| *ratio != self.split_ratio)
            .unwrap_or(self.split_ratio);
        for renderer in live() {
            renderer.update(cx, |pane, cx| {
                if pane.hosted_content_width != Some(width) || pane.diff_split_ratio != ratio {
                    pane.hosted_content_width = Some(width);
                    pane.diff_split_ratio = ratio;
                    cx.notify();
                }
            });
        }
        self.split_ratio = ratio;
    }

    /// Focuses the file a step outlined a change in: a file draws its
    /// outline only while it holds the focus.
    fn focus_stepped_file(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some(key) = self.focus_step.take() else {
            return;
        };
        if let Some(renderer) = self
            .sections
            .iter()
            .find(|section| section.entry.key == key)
            .and_then(StreamSection::renderer)
        {
            let focus = renderer.read(cx).diff_panel_focus_handle.clone();
            window.focus(&focus, cx);
        }
    }

    /// PageUp/PageDown and Home/End over the whole stream.
    pub(in crate::view) fn scroll_key(&mut self, key: &str, cx: &mut Context<Self>) -> bool {
        let handle = self.scroll.0.borrow().base_handle.clone();
        let y = match key {
            "pageup" => paged_offset_y(&handle, true),
            "pagedown" => paged_offset_y(&handle, false),
            "home" => px(0.0),
            "end" => -handle.max_offset().y,
            _ => return false,
        };
        handle.set_offset(point(handle.offset().x, y));
        cx.notify();
        true
    }

    fn close_all(&mut self) -> Vec<DiffViewId> {
        self.sections
            .drain(..)
            .filter_map(|section| section.view())
            .collect()
    }

    /// Moves `key`'s sessions: each window message names the stream whose
    /// sessions it opens and closes.
    fn dispatch_window(
        &self,
        key: &StreamKey,
        open: Vec<(DiffViewId, DiffTarget)>,
        close: Vec<DiffViewId>,
    ) {
        if open.is_empty() && close.is_empty() {
            return;
        }
        self.store.dispatch(Msg::DiffSessionWindow {
            repo_id: key.repo_id,
            lifetime: key.lifetime,
            open,
            close,
        });
    }

    fn section_renderer(
        &self,
        view: DiffViewId,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Option<Entity<DiffRenderer>> {
        let binding = self.binding(view)?;
        let mut policy = DiffPanePolicy::default();
        policy.close_button = false;
        policy.escape_clears_target = false;
        policy.search = false;
        policy.header_divider = false;
        let options = DiffPaneOptions {
            policy,
            ..DiffPaneOptions::default()
        };
        let mut services = self.environment.services.clone();
        services.store.bind(binding, policy);
        let preferences = self.environment.preferences.read(cx);
        let input = DiffPaneInput::session(self.state.clone(), binding);
        let init = DiffRendererInit {
            theme: self.theme,
            view_mode: self.view_mode,
            focused_mergetool_labels: None,
            focused_mergetool_exit_code: None,
        };
        // The list's own width: its box already leaves the scrollbar's gutter.
        let width = self.scroll.0.borrow().base_handle.bounds().size.width;
        let width = if width > px(0.0) {
            width
        } else {
            window.viewport_size().width
        };
        // A new file splits where the others do; only a drag differs.
        let split_ratio = self.split_ratio;
        Some(cx.new(|cx| {
            let mut pane = DiffRenderer::new(input, &preferences, services, init, window, cx);
            pane.set_hosted_decor(
                view.0,
                options,
                Default::default(),
                Arc::from([]),
                Arc::from([]),
            );
            if let Some(decor) = pane.hosted_decor.as_mut() {
                decor.layout = HostedLayout::StreamSection;
            }
            Self::apply_display(&mut pane, &preferences.diff, cx);
            pane.hosted_content_width = Some(width);
            pane.diff_split_ratio = split_ratio;
            pane.ensure_file_diff_cache(cx);
            pane
        }))
    }

    /// Starts, changes or ends the search the pane's bar asks for.
    pub(in crate::view) fn set_search(
        &mut self,
        search: Option<(SharedString, DiffSearchOptions)>,
        cx: &mut Context<Self>,
    ) {
        let unchanged = match (&self.search, &search) {
            (None, None) => true,
            (Some(current), Some((query, options))) => {
                current.query == *query && current.options == *options
            }
            _ => false,
        };
        if unchanged {
            return;
        }
        self.search = search.map(|(query, options)| {
            // Checked once here: an expression that does not compile reads
            // no file and reports itself, not "no matches" from each file.
            let invalid = DiffSearchMatcher::new(query.as_ref(), options)
                .regex_error()
                .is_some();
            StreamSearch {
                query,
                options,
                invalid,
                counts: FxHashMap::default(),
                counted_under: None,
                worktree: None,
                landing: None,
            }
        });
        if self.search.as_ref().is_none_or(|search| search.invalid) {
            for renderer in self.sections.iter().filter_map(StreamSection::renderer) {
                renderer.update(cx, |pane, cx| {
                    pane.stream_search_clear();
                    cx.notify();
                });
            }
        }
        cx.notify();
    }

    /// The first file the search has not read, which is loaded for it.
    fn search_scan_target(&self) -> Option<usize> {
        let search = self.search.as_ref().filter(|search| !search.invalid)?;
        // A long diff behind its card is read too; a conflict is the merge
        // tool's and a submodule has a summary, not text.
        self.sections.iter().position(|section| {
            !matches!(
                section.entry.body,
                StreamBody::Conflict | StreamBody::Submodule
            ) && !search.counts.contains_key(&section.entry.key)
        })
    }

    /// Searches every loaded file for the query and records its matches.
    /// True when a file was read for the first time, so the next one can be.
    fn search_live_sections(&mut self, cx: &mut Context<Self>) -> bool {
        let preferences = self.environment.preferences.read(cx).diff;
        let Some(search) = self.search.as_mut().filter(|search| !search.invalid) else {
            return false;
        };
        // Rows are what is counted, and the display decides the rows.
        let display = SearchDisplay {
            view_mode: preferences.view_mode,
            content_mode: preferences.content_mode,
            word_wrap: preferences.word_wrap,
            whitespace_mode: preferences.whitespace_mode,
            case_mode: preferences.case_mode,
            engine: preferences.engine,
        };
        if search.counted_under.replace(display) != Some(display) {
            search.forget_counts();
        }
        let read_before = search.counts.len();
        for section in &self.sections {
            let Some(renderer) = section.renderer() else {
                continue;
            };
            let matches = renderer.update(cx, |pane, cx| {
                // A file read off screen is never drawn, and drawing is what
                // builds an added or removed file's rows.
                pane.ensure_file_diff_cache(cx);
                pane.stream_search_count(&search.query, search.options, cx)
            });
            if let Some(matches) = matches
                && search
                    .counts
                    .insert(section.entry.key.clone(), matches)
                    .is_none()
            {
                #[cfg(test)]
                {
                    self.search_files_read += 1;
                }
            }
        }
        // A file stepped into shows its first or last match once searched.
        if let Some((key, last)) = search.landing.clone()
            && let Some(&matches) = search.counts.get(&key)
        {
            search.landing = None;
            if matches > 0
                && let Some(renderer) = self
                    .sections
                    .iter()
                    .find(|section| section.entry.key == key)
                    .and_then(StreamSection::renderer)
            {
                let ix = if last { matches - 1 } else { 0 };
                renderer.update(cx, |pane, cx| {
                    pane.stream_search_select(ix);
                    cx.notify();
                });
            }
        }
        search.counts.len() > read_before
    }

    /// The bar's label: the focused match over all files, how many there
    /// are, and in how many files.
    pub(in crate::view) fn search_status(&self, cx: &App) -> components::QuickSearchStatus {
        use components::QuickSearchStatus;
        let Some(search) = &self.search else {
            return QuickSearchStatus::Empty;
        };
        if search.invalid {
            return QuickSearchStatus::InvalidRegex;
        }
        let complete = self.search_scan_target().is_none();
        let total: usize = search.counts.values().sum();
        if total == 0 {
            return if complete {
                QuickSearchStatus::NoMatches
            } else {
                QuickSearchStatus::Searching
            };
        }
        // The focused match is the viewed file's; those before it count first.
        let viewed = self.viewed_section();
        let current = self
            .sections
            .get(viewed)
            .and_then(StreamSection::renderer)
            .and_then(|renderer| renderer.read(cx).diff_search_match_ix)
            .map(|ix| {
                let before: usize = self.sections[..viewed]
                    .iter()
                    .filter_map(|section| search.counts.get(&section.entry.key))
                    .sum();
                before + ix
            });
        QuickSearchStatus::Stream {
            current,
            total,
            files: search.counts.values().filter(|count| **count > 0).count(),
            complete,
        }
    }

    /// Whether a step has a match to go to: the pane's previous and next
    /// follow the stream's files, not the pane's own renderer.
    pub(in crate::view) fn search_can_step(&self) -> bool {
        self.search
            .as_ref()
            .is_some_and(|search| search.counts.values().any(|count| *count > 0))
    }

    /// Steps to the next or previous match, on into the next file that has
    /// one, wrapping at the ends.
    pub(in crate::view) fn step_search(&mut self, forward: bool, cx: &mut Context<Self>) {
        let Some(search) = &self.search else {
            return;
        };
        let viewed = self.viewed_section();
        let Some(section) = self.sections.get(viewed) else {
            return;
        };
        // Inside the viewed file while it has a match that way.
        let within = section.renderer().and_then(|renderer| {
            let pane = renderer.read(cx);
            let matches = pane.diff_search_matches.len();
            match pane.diff_search_match_ix {
                _ if matches == 0 => None,
                None => Some(if forward { 0 } else { matches - 1 }),
                Some(ix) if forward => (ix + 1 < matches).then_some(ix + 1),
                Some(ix) => ix.checked_sub(1),
            }
        });
        if let (Some(ix), Some(renderer)) = (within, section.renderer()) {
            renderer.update(cx, |pane, cx| {
                pane.stream_search_select(ix);
                cx.notify();
            });
            self.active = Some(section.entry.key.clone());
            cx.notify();
            return;
        }
        // The next file with a match, around the ends and back to this one.
        let files = self.sections.len();
        let order = (1..=files).map(|step| {
            if forward {
                (viewed + step) % files
            } else {
                (viewed + files - step) % files
            }
        });
        let Some(next) = order.map(|ix| &self.sections[ix]).find(|section| {
            search
                .counts
                .get(&section.entry.key)
                .is_some_and(|n| *n > 0)
        }) else {
            return;
        };
        let (key, target) = (next.entry.key.clone(), next.entry.target.clone());
        // A match behind a long diff's card: the step asks for the diff.
        if next.entry.body == StreamBody::Deferred {
            self.shown.insert(key.clone());
        }
        let Some(stream) = &self.key else {
            return;
        };
        self.store.dispatch(Msg::SelectDiff {
            repo_id: stream.repo_id,
            target,
        });
        if let Some(ix) = self.section_ix(&key) {
            self.follow_in_file_list(ix, cx);
        }
        self.active = Some(key.clone());
        if let Some(search) = &mut self.search {
            // The file may have unloaded since it was read: search it again.
            search.counts.remove(&key);
            search.landing = Some((key, !forward));
        }
        cx.notify();
    }

    /// The card a section shows in place of its diff, if it does.
    fn placeholder(&self, section: &StreamSection) -> Option<Placeholder> {
        match section.entry.body {
            StreamBody::Diff => None,
            StreamBody::Conflict => Some(Placeholder::Conflict),
            StreamBody::Submodule => Some(Placeholder::Submodule),
            StreamBody::Deferred => {
                (!self.shown.contains(&section.entry.key)).then_some(Placeholder::Deferred)
            }
        }
    }

    /// Loads the sections around the viewport and drops the rest.
    fn plan_loaded_sections(
        &mut self,
        visible: Range<usize>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let wanted = visible.start.saturating_sub(LOADED_MARGIN)
            ..(visible.end + LOADED_MARGIN).min(self.sections.len());
        let mut open = Vec::new();
        let mut close = Vec::new();
        // One file beyond the window at a time, while a search still has
        // files to read.
        let scan = self.search_scan_target();
        for ix in 0..self.sections.len() {
            let loaded = self.sections[ix].live.is_some();
            // A card loads nothing, unless the search is reading its file.
            let wanted = scan == Some(ix)
                || (wanted.contains(&ix) && self.placeholder(&self.sections[ix]).is_none());
            if wanted && !loaded {
                let view = DiffViewId::next();
                let Some(renderer) = self.section_renderer(view, window, cx) else {
                    continue;
                };
                let _observer = cx.observe(&renderer, |_, _, cx| cx.notify());
                let section = &mut self.sections[ix];
                section.live = Some(LiveSection {
                    view,
                    renderer,
                    _observer,
                });
                open.push((view, section.entry.target.clone()));
            } else if !wanted && let Some(live) = self.sections[ix].live.take() {
                close.push(live.view);
            }
        }
        if let Some(key) = &self.key {
            self.dispatch_window(key, open, close);
        }
    }

    /// Records the rows each live section draws, and forgets every count
    /// taken under another layout, content mode or wrap.
    fn measure_sections(&mut self, cx: &mut Context<Self>) {
        let preferences = self.environment.preferences.read(cx).diff;
        let display = (
            preferences.view_mode,
            preferences.content_mode,
            preferences.word_wrap,
        );
        if self.measured_under != Some(display) {
            self.measured_under = Some(display);
            for section in &mut self.sections {
                section.rows = None;
                section.bottom_gutter = px(0.0);
            }
        }
        for section in &mut self.sections {
            let Some(renderer) = section.renderer() else {
                continue;
            };
            let (loaded, rows, gutter) = renderer.update(cx, |pane, _| {
                (
                    pane.stream_file_loaded(),
                    pane.diff_list_len(),
                    scrollbars::bottom_gutter(pane),
                )
            });
            section.bottom_gutter = gutter;
            if rows > 0 {
                section.rows = Some(rows);
            } else if loaded && section.rows.is_none() {
                section.rows = Some(NON_ROW_BODY_ROWS);
            }
        }
    }

    /// Each section's height: its heading and the rows it drew last, or is
    /// expected to draw.
    fn section_heights(&self, pitch: Pixels, header: Pixels, cx: &App) -> Vec<Pixels> {
        let preferences = self.environment.preferences.read(cx).diff;
        let changed = |section: &StreamSection| {
            let stats = section.entry.stats?;
            Some((stats.additions? + stats.deletions?) as usize)
        };
        // What a Full diff draws beyond its changes, from the files seen.
        let (measured, unchanged) = self
            .sections
            .iter()
            .filter_map(|section| Some(section.rows?.saturating_sub(changed(section)?)))
            .fold((0usize, 0usize), |(count, sum), rows| {
                (count + 1, sum + rows)
            });
        let unchanged_rows = unchanged
            .checked_div(measured)
            .unwrap_or(geometry::DEFAULT_UNCHANGED_ROWS);
        let split = preferences.view_mode == DiffViewMode::Split;
        self.sections
            .iter()
            .map(|section| {
                if self.placeholder(section).is_some() {
                    return header + pitch * PLACEHOLDER_ROWS as f32;
                }
                let rows = section.rows.unwrap_or_else(|| {
                    geometry::estimated_rows(
                        section.entry.stats.as_ref(),
                        preferences.content_mode,
                        split,
                        unchanged_rows,
                    )
                });
                header + pitch * rows as f32 + section.bottom_gutter
            })
            .collect()
    }

    /// Makes the moves the sections asked for since the last frame.
    fn take_scroll_requests(
        &mut self,
        tops: &[Pixels],
        header: Pixels,
        pitch: Pixels,
        cx: &mut Context<Self>,
    ) {
        let handle = self.scroll.0.borrow().base_handle.clone();
        for (ix, section) in self.sections.iter().enumerate() {
            let Some(renderer) = section.renderer() else {
                continue;
            };
            let Some(request) = renderer.update(cx, |pane, _| pane.take_stream_scroll_request())
            else {
                continue;
            };
            let view_top = -handle.offset().y;
            let viewport = (handle.bounds().size.height - section.bottom_gutter).max(px(0.0));
            let y = match request {
                StreamScrollRequest::Reveal { row, strategy } => {
                    let row_top = tops[ix] + header + pitch * row as f32;
                    // The pinned heading covers the first `header` pixels.
                    let shown =
                        row_top >= view_top + header && row_top + pitch <= view_top + viewport;
                    match strategy {
                        gpui::ScrollStrategy::Top => -(row_top - header),
                        _ if shown => continue,
                        _ => -(row_top - viewport / 2.0),
                    }
                }
                StreamScrollRequest::Page { up } => paged_offset_y(&handle, up),
            };
            let max = handle.max_offset().y;
            handle.set_offset(point(handle.offset().x, y.max(-max).min(px(0.0))));
            cx.notify();
        }
    }
}

/// A query over every file of the stream.
struct StreamSearch {
    query: SharedString,
    options: DiffSearchOptions,
    /// The query is a regular expression that does not compile.
    invalid: bool,
    /// Matches per file, for each file searched so far. A count stands for
    /// the content and display it was taken under: `forget_counts` and
    /// `follow_worktree` drop the ones a change made stale.
    counts: FxHashMap<PathBuf, usize>,
    counted_under: Option<SearchDisplay>,
    /// The repository's worktree-change, local-write and index-change
    /// revisions at the last look.
    worktree: Option<[u64; 3]>,
    /// A file stepped into for its first match, or its last, once it has
    /// loaded and been searched.
    landing: Option<(PathBuf, bool)>,
}

/// The settings that decide which rows a file draws, and so what a search
/// of it counts.
#[derive(Clone, Copy, PartialEq)]
struct SearchDisplay {
    view_mode: DiffViewMode,
    content_mode: DiffContentMode,
    word_wrap: bool,
    whitespace_mode: DiffWhitespaceMode,
    case_mode: DiffCaseMode,
    engine: DiffEngine,
}

impl StreamSearch {
    /// Every file is read again.
    fn forget_counts(&mut self) {
        self.counts.clear();
        self.landing = None;
    }

    /// Drops the counts of the files the working tree or the index changed
    /// since the last look, when `scope` reads either.
    fn follow_worktree(&mut self, repo: &RepoState, scope: &StreamScope) {
        let follows = matches!(
            scope,
            StreamScope::Worktree { .. } | StreamScope::Range { to: None, .. }
        );
        if !follows {
            return;
        }
        let now = [
            repo.worktree_change_rev,
            repo.local_worktree_write_rev,
            repo.index_change_rev,
        ];
        let Some(seen) = self.worktree.replace(now) else {
            return;
        };
        if seen == now {
            return;
        }
        // Our own write and an index change name no path; neither does a
        // worktree change too broad or too far back to list.
        match repo.worktree_paths_changed_since(seen[0]).paths() {
            Some(paths) if seen[1..] == now[1..] => {
                let changed = gitcomet_state::msg::ChangedPaths::Known(paths.into());
                self.counts
                    .retain(|path, _| !changed.may_have_changed(path));
            }
            _ => self.forget_counts(),
        }
    }
}

/// What a section's button does: its heading's Edit, or its card's action.
type SectionAction = Rc<dyn Fn(&mut App)>;

/// A card standing in for a file's diff.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
enum Placeholder {
    /// A conflicted file, resolved in the merge tool.
    Conflict,
    /// A submodule, whose summary the single-file view shows.
    Submodule,
    /// A long diff, not loaded until asked for.
    Deferred,
}

/// The heading of the file at the viewport's top, held there until the next
/// file's heading pushes it out.
struct PinnedHeading {
    stream: WeakEntity<DiffStreamView>,
    tops: Rc<[Pixels]>,
    /// The selected file's section, whose heading wears the selected fill.
    selected: Option<usize>,
    height: Pixels,
}

impl VariableHeightListDecoration for PinnedHeading {
    fn compute(
        &self,
        _visible_range: Range<usize>,
        _bounds: Bounds<Pixels>,
        scroll_offset: Point<Pixels>,
        _window: &mut Window,
        cx: &mut App,
    ) -> AnyElement {
        let scrolled = -scroll_offset.y;
        let first = self
            .tops
            .partition_point(|top| *top <= scrolled)
            .saturating_sub(1);
        if scrolled <= px(0.0) || first + 1 >= self.tops.len() {
            return div().into_any_element();
        }
        let heading = self.stream.update(cx, |stream, cx| {
            (first < stream.sections.len()).then(|| {
                stream.section_heading(
                    first,
                    "diff_stream_pinned",
                    self.selected == Some(first),
                    self.height,
                    cx,
                )
            })
        });
        let Ok(Some(heading)) = heading else {
            return div().into_any_element();
        };
        // The decoration scrolls with the rows; `scrolled` is the viewport's
        // top in its coordinates.
        let until_next = self.tops[first + 1] - scrolled;
        let top = scrolled - (self.height - until_next).max(px(0.0));
        div()
            .absolute()
            .top(top)
            .left_0()
            .right_0()
            .occlude()
            .debug_selector(|| "diff_stream_pinned_heading".to_string())
            .child(heading)
            .into_any_element()
    }
}

impl DiffStreamView {
    fn section_heading(
        &self,
        ix: usize,
        id: &'static str,
        selected: bool,
        height: Pixels,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let theme = self.theme;
        let scale = ui_scale::UiScale::current(cx).with_appearance(theme.metrics);
        let section = &self.sections[ix];
        let entry = &section.entry;
        // The chrome band, so a pinned heading stands apart from the rows
        // sliding under it; the selected file's wears the file list's
        // selected-row fill.
        let background = if selected {
            crate::view::rows::selected_file_row_bg(theme, theme.colors.surface.canvas)
        } else {
            theme.colors.surface.chrome
        };
        let (icon, color) = crate::view::rows::file_row_icon(&entry.key, entry.kind, &theme);
        let icon = crate::view::rows::file_row_icon_slot(
            icon,
            color,
            None,
            crate::view::rows::file_row_kind_badge(entry.kind, &theme),
            crate::view::rows::FileRowBadgeDisc::still(background),
            14.0,
            16.0,
            scale.percent(),
        )
        .h(scale.px(20.0))
        // Centre the glyph against the path text, as the pane's title does.
        .pt(scale.px(4.0));
        // The folder in grey, the name in full contrast and kept in view
        // when the path is cut short.
        let text: SharedString = entry.key.display().to_string().into();
        let name_start = text.rfind(['/', '\\']).map_or(0, |at| at + 1);
        let folder = gpui::HighlightStyle {
            color: Some(palette::IntoColor::into_color(
                theme.colors.foreground.secondary,
            )),
            font_weight: Some(FontWeight::NORMAL),
            ..gpui::HighlightStyle::default()
        };
        let name = (name_start < text.len()).then(|| name_start..text.len());
        let path = components::TruncatedText::path(text, theme.ui_text(14.0))
            .text_color(theme.colors.foreground.primary)
            .highlights((name_start > 0).then_some((0..name_start, folder)))
            .focus_range(name)
            .id((id, ix))
            .full_text_tooltip(self.environment.services.tooltip.clone())
            .render(cx);
        // Edit opens the working-tree file alone; the stream returns when
        // the editor closes.
        let edit = self
            .key
            .as_ref()
            .filter(|_| self.section_is_editable(section, cx))
            .map(|key| {
                let store = self.store.clone();
                let repo_id = key.repo_id;
                let (target, file) = (entry.target.clone(), entry.key.clone());
                components::Button::new(format!("{id}_edit_{ix}"), "Edit")
                    .borderless()
                    .style(components::ButtonStyle::Subtle)
                    .on_click_handler(theme, scale, move |_, _, _| {
                        store.dispatch(Msg::SelectDiff {
                            repo_id,
                            target: target.clone(),
                        });
                        store.dispatch(Msg::OpenFileEditor {
                            repo_id,
                            path: file.clone(),
                        });
                    })
                    .flex_none()
                    .debug_selector(|| "diff_stream_file_edit".to_string())
            });
        div()
            .h(height)
            .w_full()
            .flex()
            .items_center()
            .gap_2()
            .px_2()
            .bg(background)
            .when(selected, |heading| {
                heading.debug_selector(|| "diff_stream_selected_heading".to_string())
            })
            .border_b_1()
            .border_color(theme.colors.stroke.default)
            .child(icon)
            .child(
                div()
                    .flex_1()
                    .min_w(px(0.0))
                    .font_weight(FontWeight::BOLD)
                    .child(path),
            )
            .children(edit)
            .children(self.section_stage_button(entry, id, ix, scale))
            .into_any_element()
    }

    fn section_stage_button(
        &self,
        entry: &StreamEntry,
        id: &'static str,
        ix: usize,
        scale: ui_scale::UiScale,
    ) -> Option<AnyElement> {
        let DiffTarget::WorkingTree {
            path,
            area,
            worktree: None,
            ..
        } = &entry.target
        else {
            return None;
        };
        let repo = self.selected_repo()?;
        if self.view_mode != GitCometViewMode::Normal
            || !self.environment.services.store.policy.allow_stage
            || repo.is_bare()
            || matches!(entry.body, StreamBody::Conflict | StreamBody::Submodule)
        {
            return None;
        }

        let (action, label) = match area {
            DiffArea::Unstaged => ("stage", "Stage"),
            DiffArea::Staged => ("unstage", "Unstage"),
        };
        let button_id = format!("{id}_{action}_{}_{path:?}", repo.lifetime());
        let (repo, area, path) = (repo.id, *area, path.clone());
        let commands = self.environment.services.commands.clone();
        Some(
            components::Button::new(button_id, label)
                .style(components::ButtonStyle::Outlined)
                .render(self.theme, scale)
                .flex_none()
                .debug_selector(move || format!("{id}_{action}_{ix}"))
                .on_activate(false, ControlActivation::Nested, move |event, _, cx| {
                    commands.defer(
                        DiffCommand::ToggleStageFile {
                            repo,
                            area,
                            path: path.clone(),
                            anchor: event.position(),
                        },
                        cx,
                    );
                })
                .gitcomet_tooltip(self.theme, format!("{label} this file").into())
                .into_any_element(),
        )
    }

    /// Whether the section's heading offers Edit: by the single-file Edit
    /// control's rule, and never on a card, whose file has its own action.
    /// A file not loaded yet is a picture as a renderer would first show it.
    fn section_is_editable(&self, section: &StreamSection, cx: &App) -> bool {
        let Some(repo) = self.selected_repo() else {
            return false;
        };
        let entry = &section.entry;
        !matches!(entry.body, StreamBody::Conflict | StreamBody::Submodule)
            && super::file_editor::edit_offered(
                self.environment.services.store.policy.allow_edit,
                repo,
                &entry.target,
                |path| match section.renderer() {
                    Some(renderer) => renderer.read(cx).preview_is_picture(path),
                    None => super::preview::shows_as_picture(
                        path,
                        false,
                        RenderedPreviewModes::default(),
                    ),
                },
            )
    }

    /// Section `ix`: its heading over its diff, its card, or the space its
    /// diff will take.
    fn section_element(
        &self,
        ix: usize,
        height: Pixels,
        header: Pixels,
        selected: bool,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let theme = self.theme;
        let section = &self.sections[ix];
        let file = section.entry.key.clone();
        let this = cx.entity().downgrade();
        let body = match (self.placeholder(section), section.renderer()) {
            (None, Some(renderer)) => renderer.clone().into_any_element(),
            (None, None) => div()
                .w_full()
                .flex_1()
                .bg(theme.colors.surface.canvas)
                .into_any_element(),
            (Some(placeholder), _) => {
                let (message, label, act): (&'static str, &'static str, SectionAction) =
                    match placeholder {
                        Placeholder::Conflict => {
                            let store = self.store.clone();
                            let repo_id = self.key.as_ref().map(|key| key.repo_id);
                            let file = file.clone();
                            (
                                "This file has conflicts.",
                                "Resolve",
                                Rc::new(move |_: &mut App| {
                                    if let Some(repo_id) = repo_id {
                                        store.dispatch(Msg::SelectConflictDiff {
                                            repo_id,
                                            path: file.clone(),
                                        });
                                    }
                                }),
                            )
                        }
                        Placeholder::Submodule => {
                            let store = self.store.clone();
                            let repo_id = self.key.as_ref().map(|key| key.repo_id);
                            let target = section.entry.target.clone();
                            (
                                "This is a submodule.",
                                "Show summary",
                                Rc::new(move |_: &mut App| {
                                    if let Some(repo_id) = repo_id {
                                        store.dispatch(Msg::SelectDiff {
                                            repo_id,
                                            target: target.clone(),
                                        });
                                    }
                                }),
                            )
                        }
                        Placeholder::Deferred => {
                            let file = file.clone();
                            (
                                "This diff is long, so it was not loaded.",
                                "Show diff",
                                Rc::new(move |cx: &mut App| {
                                    let _ = this.update(cx, |this, cx| {
                                        this.shown.insert(file.clone());
                                        cx.notify();
                                    });
                                }),
                            )
                        }
                    };
                let scale = ui_scale::UiScale::current(cx).with_appearance(theme.metrics);
                div()
                    .debug_selector(|| "diff_stream_card".to_string())
                    .w_full()
                    .flex_1()
                    .flex()
                    .items_center()
                    .gap_3()
                    // The heading's inset: the message starts under the
                    // file's icon.
                    .px_2()
                    .bg(theme.colors.surface.canvas)
                    .text_color(theme.colors.foreground.secondary)
                    .child(message)
                    .child(
                        components::Button::new(format!("diff_stream_card_{ix}"), label)
                            .style(components::ButtonStyle::Outlined)
                            .on_click_handler(theme, scale, move |_, _, cx| act(cx))
                            .debug_selector(|| "diff_stream_card_action".to_string()),
                    )
                    .into_any_element()
            }
        };
        let pressed = cx.entity().downgrade();
        // Keyed by path, so a section keeps its element state when files
        // above it come and go.
        div()
            .id(ElementId::Name(file.display().to_string().into()))
            .h(height)
            .w_full()
            .flex()
            .flex_col()
            .on_mouse_down(MouseButton::Left, move |_, _, cx| {
                let _ = pressed.update(cx, |this, cx| {
                    this.active = this
                        .sections
                        .get(ix)
                        .map(|section| section.entry.key.clone());
                    // The pressed file takes the selection.
                    this.selection_held = false;
                    cx.notify();
                });
            })
            .child(self.section_heading(ix, "diff_stream_section", selected, header, cx))
            .child(body)
            .into_any_element()
    }
}

impl Render for DiffStreamView {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let scale = ui_scale::UiScale::current(cx);
        let header = components::content_header_height(scale.with_appearance(self.theme.metrics));
        let pitch = device_snapped(
            self.theme.editor_row_height(scale.percent()),
            window.scale_factor(),
        );
        self.measure_sections(cx);
        let heights = self.section_heights(pitch, header, cx);
        let mut tops = Vec::with_capacity(heights.len() + 1);
        let mut top = px(0.0);
        tops.push(top);
        for height in &heights {
            top += *height;
            tops.push(top);
        }
        let tops: Rc<[Pixels]> = tops.into();
        let view_top = self.place(&tops);
        self.tops = tops.clone();
        let handle = self.scroll.0.borrow().base_handle.clone();
        let view_bottom = view_top
            + handle
                .bounds()
                .size
                .height
                .max(window.viewport_size().height);
        let first = tops
            .partition_point(|top| *top <= view_top)
            .saturating_sub(1);
        let end = tops[..tops.len() - 1].partition_point(|top| *top < view_bottom);
        if self.reveal.is_some() {
            // No size yet: place the requested file once the list has one.
            cx.on_next_frame(window, |_, _, cx| cx.notify());
        } else {
            self.report_viewed(self.viewed_section(), cx);
        }
        self.plan_loaded_sections(first..end.max(first), window, cx);
        self.land_step(cx);
        if self.search_live_sections(cx) {
            // Draw again to load the next file the search has not read.
            cx.on_next_frame(window, |_, _, cx| cx.notify());
        }
        self.focus_stepped_file(window, cx);
        self.sync_section_width(window, cx);
        self.take_scroll_requests(&tops, header, pitch, cx);

        let theme = self.theme;
        let this = cx.entity().downgrade();
        // The heading of the file the pane's bar and keys act on.
        let selected = self.selected_repo().and_then(|repo| {
            let target = repo.diff_state.diff_target.as_ref()?;
            self.sections
                .iter()
                .position(|section| section.entry.target == *target)
        });
        let pinned = PinnedHeading {
            stream: this.clone(),
            tops: tops.clone(),
            selected,
            height: header,
        };
        // Built for the rows the list shows, not for every file of it.
        let heights: Rc<[Pixels]> = heights.into();
        let list = variable_height_list("diff_stream", tops, &self.scroll, move |range, _, cx| {
            this.update(cx, |stream, cx| {
                range
                    .filter(|ix| *ix < stream.sections.len())
                    .map(|ix| {
                        stream.section_element(ix, heights[ix], header, selected == Some(ix), cx)
                    })
                    .collect::<Vec<_>>()
            })
            .unwrap_or_default()
        })
        .with_decoration(scrollbars::HorizontalScrollbars(cx.entity().downgrade()))
        .with_decoration(pinned)
        .restrict_scroll_to_axis()
        .size_full();
        let gutter = components::Scrollbar::visible_gutter(
            self.scroll.clone(),
            components::ScrollbarAxis::Vertical,
        );
        let scrollbar = components::Scrollbar::new("diff_stream_scrollbar", self.scroll.clone())
            .always_visible();
        #[cfg(test)]
        let scrollbar = scrollbar.debug_selector("diff_stream_scrollbar");
        div()
            .id("diff_stream")
            .debug_selector(|| "diff_stream".to_string())
            .relative()
            .size_full()
            .bg(theme.colors.surface.canvas)
            .child(div().size_full().pr(gutter).child(list))
            .child(scrollbar.render(theme))
    }
}

#[cfg(test)]
impl DiffStreamView {
    /// Each section's file, in stream order.
    pub(in crate::view) fn section_keys(&self) -> Vec<PathBuf> {
        self.sections
            .iter()
            .map(|section| section.entry.key.clone())
            .collect()
    }

    /// Each section's top, and the end of the last one.
    pub(in crate::view) fn section_tops(&self) -> Rc<[Pixels]> {
        self.tops.clone()
    }

    /// The first pixel shown.
    pub(in crate::view) fn scroll_top(&self) -> Pixels {
        -self.scroll.0.borrow().base_handle.offset().y
    }

    /// Scrolls so `top` is the first pixel shown.
    pub(in crate::view) fn scroll_to(&mut self, top: Pixels, cx: &mut Context<Self>) {
        let handle = self.scroll.0.borrow().base_handle.clone();
        handle.set_offset(point(handle.offset().x, -top));
        cx.notify();
    }

    /// How many files the search has read, and whether it has read them all.
    pub(in crate::view) fn search_progress(&self) -> Option<(usize, bool)> {
        let search = self.search.as_ref()?;
        Some((search.counts.len(), self.search_scan_target().is_none()))
    }

    /// How many times the sections were rebuilt from the list.
    pub(in crate::view) fn list_rebuilds(&self) -> usize {
        self.list_rebuilds
    }

    /// How many times the search read a file it had no count for.
    pub(in crate::view) fn search_files_read(&self) -> usize {
        self.search_files_read
    }

    /// The live sections' renderers.
    pub(in crate::view) fn loaded_renderers(&self) -> Vec<Entity<DiffRenderer>> {
        self.sections
            .iter()
            .filter_map(|section| section.renderer().cloned())
            .collect()
    }

    /// The sections with a live renderer, and the sessions they read.
    pub(in crate::view) fn loaded_sections(&self) -> Vec<(usize, DiffViewId)> {
        self.sections
            .iter()
            .enumerate()
            .filter_map(|(ix, section)| Some((ix, section.view()?)))
            .collect()
    }
}

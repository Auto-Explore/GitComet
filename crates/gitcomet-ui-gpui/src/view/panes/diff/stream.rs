//! The diff stream: every file of the selection's list stacked in one
//! scroller, each file a section drawn by its own session-bound renderer.

mod bar;
mod controls;
mod edits;
mod geometry;
mod minimap;
mod scrollbars;
mod search;
pub(in crate::view) mod source;
pub(in crate::view) mod targets;
mod thumb;
mod viewport;

use super::review_navigation::StreamStep;
use super::scroll::{StreamScrollRequest, paged_offset_y};
use super::{DiffRenderer, DiffRendererInit, DiffViewport, device_snapped};
use crate::kit::click::{PointerClickExt as _, canvas_target};
use crate::kit::interaction::{ControlActivation, ControlInteractionExt as _};
use crate::kit::variable_height_list::{VariableHeightListDecoration, variable_height_list};
use crate::theme::AppTheme;
use crate::ui_scale;
use crate::view::hosted::environment::DiffPaneEnvironment;
use crate::view::preferences::{DiffPreferences, UiPreferences};
use crate::view::{
    DiffContentMode, DiffViewMode, GitCometTooltipExt, GitCometViewMode, RemoteMarkdownImagePolicy,
    components,
};
pub(in crate::view) use bar::StreamBarChanged;
use controls::SectionDisplay;
use gitcomet_core::diff_engine::DiffEngine;
use gitcomet_core::domain::{DiffArea, DiffTarget};
use gitcomet_extension_api::{DiffFile, DiffHeaderItem};
use gitcomet_state::diff_session::DiffViewId;
use gitcomet_state::model::{AppState, Loadable};
use gitcomet_state::msg::ChangedPaths;
use gpui::prelude::*;
use gpui::{
    AnyElement, App, Bounds, Context, ElementId, Entity, MouseButton, MouseDownEvent, Pixels,
    Point, SharedString, WeakEntity, Window, div, point, px,
};
use rustc_hash::{FxHashMap, FxHashSet};
use search::StreamSearch;
use source::{ChangedList, Closed, ListMemo, StreamSource, WorktreeRevisions};
use std::ops::Range;
use std::path::PathBuf;
use std::rc::Rc;
use std::sync::Arc;
use targets::{StreamBody, StreamEntry};

/// Rows for a loaded file whose body is not rows: room for a notice.
const NON_ROW_BODY_ROWS: usize = 10;
/// Rows for a file shown as a card in place of its diff.
const PLACEHOLDER_ROWS: usize = 4;
/// Sections kept loaded beyond the viewport on each side, so a file's real
/// height is known before it scrolls into view.
const LOADED_MARGIN: usize = 2;

/// A change or search hit to reveal once a file selection has moved the
/// viewport to its heading. The destination may already be loaded.
struct FileLanding {
    key: PathBuf,
    last: bool,
    after_request: Option<u64>,
}

impl FileLanding {
    fn matches(&self, selected: Option<&PathBuf>, request: u64) -> bool {
        selected == Some(&self.key)
            && self
                .after_request
                .is_none_or(|old| request == old.wrapping_add(1))
    }
}

#[derive(Clone, Copy, PartialEq)]
enum Selection {
    FollowViewport,
    AwaitingFirstEdit,
    HoldFile,
    ResumingEditor,
}

impl Selection {
    fn cancel_reveal(&mut self) {
        if *self == Self::AwaitingFirstEdit {
            *self = Self::HoldFile;
        }
    }
}

/// Where a frame put the viewport, and whether a request (a revealed file
/// or its first edit) moved it rather than the layout under the anchor.
struct Placement {
    top: Pixels,
    requested: bool,
}

#[derive(Clone, Copy, PartialEq)]
enum MeasuredBody {
    Rows(usize),
    Document(Pixels),
}

struct StreamSection {
    entry: StreamEntry,
    display: SectionDisplay,
    approved_images: Option<Arc<FxHashSet<SharedString>>>,
    measured: Option<MeasuredBody>,
    /// Kept with the measured rows when the file scrolls out of memory.
    bottom_gutter: Pixels,
    live: Option<Box<LiveSection>>,
}

/// A loaded section's session and the renderer bound to it. Each load opens
/// a session under a new id: a session reopened under an old one would
/// count its generations from zero again, and a late reply to the closed
/// session could pass for the new one's.
struct LiveSection {
    view: DiffViewId,
    renderer: Entity<DiffRenderer>,
    edits: super::marker_map::EditIndex,
    /// The file whose decoration the renderer holds, once its owner gave it.
    decorated: Option<DiffTarget>,
    _observer: gpui::Subscription,
}

impl StreamSection {
    fn renderer(&self) -> Option<&Entity<DiffRenderer>> {
        self.live.as_ref().map(|live| &live.renderer)
    }

    fn view(&self) -> Option<DiffViewId> {
        self.live.as_ref().map(|live| live.view)
    }

    fn measurement_pending(&self, pane: &DiffRenderer) -> bool {
        !pane.stream_file_loaded()
            || (self.entry.key.extension().is_none()
                && self
                    .view()
                    .and_then(|view| pane.input.repository()?.diff_sessions.get(&view))
                    .is_some_and(|session| session.is_loading()))
            || pane
                .input
                .diff()
                .is_some_and(|diff| diff.diff_reload_in_flight)
            || pane.rendered_diff_target().is_none_or(|target| {
                *target != self.entry.target
                    || target.old_file_path() != self.entry.target.old_file_path()
            })
            || (pane.is_file_preview_active()
                && matches!(
                    pane.worktree_preview,
                    Loadable::Loading | Loadable::NotLoaded
                ))
            || (matches!(
                pane.rendered_file_diff_loadable(),
                Some(Loadable::Ready(Some(_)))
            ) && !pane.rendered_file_diff_cache_is_current()
                && pane.file_diff_cache_error.is_none())
    }

    fn forget_detected_picture(&mut self) -> bool {
        self.entry.key.extension().is_none() && std::mem::take(&mut self.display.picture)
    }

    fn unload(&mut self, cx: &App) -> Option<Closed> {
        let live = self.live.take()?;
        let pane = live.renderer.read(cx);
        self.display.annotation_width = Some(pane.annotate_column_width);
        let urls = &pane.remote_markdown_images.approved_urls;
        if !urls.is_empty() {
            self.approved_images = Some(Arc::clone(urls));
        }
        Some(Closed {
            view: live.view,
            released: live.decorated,
        })
    }
}

pub(crate) struct DiffStreamView {
    source: StreamSource,
    environment: DiffPaneEnvironment,
    theme: AppTheme,
    engine_override: Option<DiffEngine>,
    hosted_modes: Option<(DiffViewMode, DiffContentMode)>,
    view_mode: GitCometViewMode,
    scroll: scrollbars::StreamScroll,
    /// What `sections` were last built from.
    listed: Option<ListMemo>,
    /// How many times the sections were rebuilt from the list.
    #[cfg(test)]
    list_rebuilds: usize,
    /// How many times the search read a file it had no count for.
    #[cfg(test)]
    search_files_read: usize,
    sections: Vec<StreamSection>,
    positions: FxHashMap<PathBuf, usize>,
    live: Vec<usize>,
    dimensions: Option<(Pixels, Pixels, Pixels)>,
    /// Each section's top as last drawn, and the end of the last one.
    tops: Rc<[Pixels]>,
    scrollbar: components::Scrollbar,
    minimap: Rc<super::marker_map::MarkerMap<Self>>,
    /// The content the map shows at once, from the files' typical height.
    map_span: Option<Pixels>,
    has_comparison: bool,
    /// The repository's selection request the stream last scrolled for.
    seen_request: Option<u64>,
    /// A file to bring to the top once the list has a size.
    reveal: Option<PathBuf>,
    /// The anchored heading and the viewport's signed offset from it.
    anchor: Option<geometry::Anchor>,
    history: Option<Box<DiffViewport>>,
    /// Where the last frame left the scroll, to tell a scroll from outside.
    placed: Pixels,
    follow_end: bool,
    /// A revealed file may sit below the top at the list's end; the
    /// selection stays on it until the user scrolls.
    selection: Selection,
    /// The viewed file last reported to the store.
    reported: Option<DiffTarget>,
    /// The repository's worktree-change, local-write and diff-base
    /// revisions at the last look.
    worktree: Option<WorktreeRevisions>,
    /// The pane's search over every file of the stream.
    search: Option<StreamSearch>,
    bar: Option<bar::StreamBarState>,
    /// Long diffs the user asked to see; the rest wait behind a card.
    shown: FxHashSet<PathBuf>,
    /// The split columns' ratio, one for every file: a drag in any file
    /// moves them all.
    split_ratio: f32,
    /// The display settings the sections' rows were measured under.
    measured_under: Option<geometry::MeasurementSettings>,
    /// The file last pressed or stepped in: where change steps start while
    /// it is on screen.
    active: Option<PathBuf>,
    /// A file a step put its change outline in, owed the keyboard focus
    /// that draws it.
    focus_step: Option<PathBuf>,
    /// A file stepped into from its neighbour, and whether to land on its
    /// last change, once it has loaded.
    landing: Option<FileLanding>,
}

impl DiffStreamView {
    pub(in crate::view) fn new(
        owner: WeakEntity<Self>,
        source: StreamSource,
        environment: DiffPaneEnvironment,
        theme: AppTheme,
        view_mode: GitCometViewMode,
    ) -> Self {
        let scroll = scrollbars::StreamScroll::new();
        let scrollbar = components::Scrollbar::new("diff_stream_scrollbar", scroll.clone());
        Self {
            source,
            environment,
            theme,
            engine_override: None,
            hosted_modes: None,
            view_mode,
            scroll,
            listed: None,
            #[cfg(test)]
            list_rebuilds: 0,
            #[cfg(test)]
            search_files_read: 0,
            sections: Vec::new(),
            positions: FxHashMap::default(),
            live: Vec::new(),
            dimensions: None,
            tops: Rc::from([px(0.0)]),
            scrollbar,
            minimap: Rc::new(super::marker_map::MarkerMap::new(owner, ())),
            map_span: None,
            has_comparison: false,
            seen_request: None,
            reveal: None,
            history: None,
            anchor: None,
            placed: px(0.0),
            follow_end: false,
            selection: Selection::FollowViewport,
            reported: None,
            worktree: None,
            search: None,
            bar: None,
            shown: FxHashSet::default(),
            split_ratio: 0.5,
            measured_under: None,
            active: None,
            focus_step: None,
            landing: None,
        }
    }

    pub(in crate::view) fn set_state(&mut self, state: Arc<AppState>, cx: &mut Context<Self>) {
        self.source.set_state(state);
        if self.suspend_for_editor(cx) {
            return;
        }
        self.refresh_list(cx);
        for &ix in &self.live {
            let section = &self.sections[ix];
            let Some(renderer) = section.renderer() else {
                continue;
            };
            let Some(binding) = section.view().and_then(|view| self.source.binding(view)) else {
                continue;
            };
            let input = self.source.session_input(binding);
            renderer.update(cx, |pane, cx| {
                pane.apply_input(input, cx);
            });
        }
        self.apply_display_settings(self.theme, self.engine_override, self.hosted_modes, cx);
    }

    pub(in crate::view) fn refresh_list(&mut self, cx: &mut Context<Self>) {
        self.note_outside_scroll(cx);
        self.reconcile(cx);
        self.follow_selection_request();
        cx.notify();
    }

    fn suspend_for_editor(&mut self, cx: &mut App) -> bool {
        if !self.source.suspended_for_editor() {
            return false;
        }
        if self.listed.is_some() {
            let target = self.source.editor_return_target();
            self.history = self
                .capture_viewport(cx)
                .filter(|saved| Some(&saved.target) == target)
                .map(Box::new);
            self.listed = None;
            self.minimap.reset();
            self.scroll.clear_drag();
            let closed = self
                .live
                .drain(..)
                .filter_map(|ix| self.sections[ix].unload(cx))
                .collect();
            self.source.open_close(Vec::new(), closed, cx);
            self.seen_request = None;
            self.active = target.and_then(DiffTarget::file_path).map(PathBuf::from);
            self.selection = Selection::ResumingEditor;
            self.landing = None;
            self.focus_step = None;
            if let Some(search) = &mut self.search {
                search.forget_counts();
            }
        }
        true
    }

    pub(in crate::view) fn shown_when(&self) -> source::ShownWhen {
        self.source.shown_when()
    }

    pub(in crate::view) fn shows(&self) -> bool {
        self.source.shows()
    }

    pub(in crate::view) fn selected_target(&self) -> Option<&DiffTarget> {
        self.source.selected()
    }

    pub(in crate::view) fn update_source(
        &mut self,
        change: impl FnOnce(&mut StreamSource),
        cx: &mut Context<Self>,
    ) {
        change(&mut self.source);
        self.refresh_list(cx);
    }

    pub(in crate::view) fn set_hosted_policy(
        &mut self,
        policy: gitcomet_extension_api::DiffPanePolicy,
        cx: &mut Context<Self>,
    ) {
        self.source.set_hosted_policy(policy);
        let policy = self.source.section_policy();
        for renderer in self.live_renderers() {
            renderer.update(cx, |pane, cx| {
                if let Some(decor) = pane.hosted_decor.as_mut() {
                    decor.options.policy = policy;
                }
                pane.store.set_policy(policy);
                cx.notify();
            });
        }
        cx.notify();
    }

    fn section_showing(&self, target: &DiffTarget) -> Option<(usize, &StreamSection)> {
        let ix = self.section_ix(target.file_path()?)?;
        let section = &self.sections[ix];
        (section.entry.target == *target).then_some((ix, section))
    }

    pub(in crate::view) fn file_renderer(
        &self,
        target: &DiffTarget,
    ) -> Option<&Entity<DiffRenderer>> {
        self.section_showing(target)?.1.renderer()
    }

    pub(in crate::view) fn file_is_loaded(&self, target: &DiffTarget, cx: &App) -> bool {
        let Some((_, section)) = self.section_showing(target) else {
            return false;
        };
        self.placeholder(section).is_some()
            || section.renderer().is_some_and(|renderer| {
                let pane = renderer.read(cx);
                pane.stream_file_loaded() && pane.rendered_diff_target() == Some(target)
            })
    }

    pub(in crate::view) fn reveal_line_in_file(
        &mut self,
        target: &DiffTarget,
        anchor: gitcomet_extension_api::DiffScrollAnchor,
        at_the_top: bool,
        cx: &mut Context<Self>,
    ) -> bool {
        if self.reveal.is_some() || !self.file_is_loaded(target, cx) {
            return false;
        }
        let Some(renderer) = self.file_renderer(target).cloned() else {
            return false;
        };
        let revealed = renderer.update(cx, |pane, _| {
            pane.hosted_reveal_at(anchor.side, anchor.line, at_the_top)
        });
        if revealed {
            cx.notify();
        }
        revealed
    }

    pub(in crate::view) fn scroll_anchor_in_file(
        &self,
        target: &DiffTarget,
        cx: &App,
    ) -> Option<gitcomet_extension_api::DiffScrollAnchor> {
        let (ix, section) = self.section_showing(target)?;
        let (pitch, ..) = self.dimensions?;
        let top = *self.tops.get(ix)?;
        let first_row_under_the_heading = ((self.placed - top) / pitch).floor().max(0.0) as usize;
        section
            .renderer()?
            .read(cx)
            .diff_line_anchor(first_row_under_the_heading)
    }

    /// The header's title: the list the stream walks and how many files it has.
    pub(in crate::view) fn title(&self) -> SharedString {
        self.source.title(self.sections.len())
    }

    pub(super) fn set_image_policy(
        &mut self,
        policy: RemoteMarkdownImagePolicy,
        cx: &mut Context<Self>,
    ) {
        for section in &mut self.sections {
            section.approved_images = None;
            if let Some(renderer) = section.renderer() {
                renderer.update(cx, |pane, cx| {
                    pane.set_remote_markdown_image_policy(policy, cx)
                });
            }
        }
    }

    fn preferences(&self, cx: &App) -> UiPreferences {
        let mut preferences = self.environment.preferences.read(cx);
        if let Some((layout, content)) = self.hosted_modes {
            preferences.diff.view_mode = layout;
            preferences.diff.content_mode = content;
        }
        if let Some(engine) = self.engine_override {
            preferences.diff.engine = engine;
        }
        preferences
    }

    /// Gives every live file the window's display settings. The pane calls
    /// this as it draws: its own setters are what a changed setting notifies.
    pub(in crate::view) fn apply_display_settings(
        &mut self,
        theme: AppTheme,
        engine_override: Option<DiffEngine>,
        hosted_modes: Option<(DiffViewMode, DiffContentMode)>,
        cx: &mut Context<Self>,
    ) {
        self.engine_override = engine_override;
        self.hosted_modes = hosted_modes;
        let changed_theme = self.theme != theme;
        if changed_theme {
            self.theme = theme;
            cx.notify();
        }
        let preferences = self.preferences(cx);
        for &ix in &self.live {
            let section = &mut self.sections[ix];
            let Some(live) = &section.live else {
                continue;
            };
            live.renderer.update(cx, |pane, cx| {
                if changed_theme {
                    pane.set_theme(theme, cx);
                }
                if section.entry.key.extension().is_none()
                    && let Some(diff) = pane.input.diff()
                    && !diff.diff_reload_in_flight
                {
                    let picture = diff.selected_content_is_image();
                    if section.display.picture != picture {
                        section.display.picture = picture;
                        self.dimensions = None;
                    }
                }
                Self::apply_display(pane, &preferences, section.display, cx);
                if section.approved_images.is_some()
                    && pane.rendered_diff_target() == Some(&section.entry.target)
                    && let Some(urls) = section.approved_images.take()
                    && pane.remote_markdown_images.policy
                        == RemoteMarkdownImagePolicy::AskBeforeLoading
                {
                    let images = &mut pane.remote_markdown_images;
                    images.approved_urls = urls;
                    images.approval_revision = images.approval_revision.wrapping_add(1);
                    cx.notify();
                }
            });
        }
    }

    /// One file's display settings; each setter is a no-op when unchanged.
    fn apply_display(
        pane: &mut DiffRenderer,
        preferences: &crate::view::preferences::UiPreferences,
        display: SectionDisplay,
        cx: &mut Context<DiffRenderer>,
    ) {
        pane.set_remote_markdown_image_policy(preferences.security.remote_markdown_images, cx);
        let preferences = &preferences.diff;
        pane.set_diff_view_mode(display.layout.unwrap_or(preferences.view_mode), cx);
        pane.set_diff_scroll_sync(preferences.scroll_sync, cx);
        pane.set_diff_content_mode(display.content.unwrap_or(preferences.content_mode), cx);
        pane.set_diff_word_wrap(preferences.word_wrap, cx);
        pane.set_diff_lens(preferences.lens, cx);
        pane.set_diff_show_line_numbers(preferences.show_line_numbers, cx);
        pane.set_diff_engine_default(preferences.engine, cx);
        pane.set_annotate_enabled(
            display.shows_blame()
                && !display.uses_media_viewport()
                && !pane.is_markdown_preview_active(),
            cx,
        );
        pane.set_diff_whitespace_mode(preferences.whitespace_mode, cx);
        pane.set_diff_case_mode(preferences.case_mode, cx);
        pane.set_diff_reveal_whitespace_chars(preferences.reveal_whitespace_chars, cx);
        pane.set_default_tab_size(preferences.tab_size, cx);
    }

    fn follow_worktree(&mut self, now: WorktreeRevisions) {
        let Some(seen) = self.worktree.replace(now) else {
            return;
        };
        if seen == now {
            return;
        }
        let changed = self.source.worktree_paths_changed(seen, now);
        if let Some(search) = &mut self.search {
            match changed {
                ChangedPaths::Known(_) => search.retain(|path| !changed.may_have_changed(path)),
                _ => search.forget_counts(),
            }
        }
        for section in &mut self.sections {
            if changed.may_have_changed(&section.entry.key)
                || section
                    .entry
                    .target
                    .old_file_path()
                    .is_some_and(|path| changed.may_have_changed(path))
            {
                section.clear_edits();
                if section.forget_detected_picture() {
                    self.dimensions = None;
                }
            }
        }
    }

    /// Follows the list: a new stream starts over, and the same stream keeps
    /// each file's section and session by path.
    fn reconcile(&mut self, cx: &mut Context<Self>) {
        let key = self.source.current_key(cx);
        if key.as_ref() != self.source.key() {
            self.minimap.reset();
            self.scroll.forget_thumb();
            let closed = self.close_all(cx);
            self.source.switch_to(key, closed, cx);
            self.shown.clear();
            self.worktree = None;
            self.listed = None;
            self.history = None;
            self.reveal = None;
            self.seen_request = None;
            self.anchor = None;
            self.follow_end = false;
            self.selection = Selection::FollowViewport;
            self.reported = None;
            self.active = None;
            self.landing = None;
            self.focus_step = None;
            // Another stream's files, even under the same paths.
            if let Some(search) = &mut self.search {
                search.forget_counts();
            }
        }
        if let Some(now) = self.source.worktree_revisions() {
            self.follow_worktree(now);
        }
        let Some(ChangedList { memo, entries }) =
            self.source.list_changed_since(self.listed.as_ref(), cx)
        else {
            return;
        };
        self.listed = Some(memo);
        let (open, closed) = self.rebuild_sections(entries, cx);
        self.source.open_close(open, closed, cx);
    }

    /// Makes the sections follow `entries`, keeping each file's section by
    /// path. Returns the sessions to retarget and the sections closed. A
    /// retargeted section lets go of its old file's decoration and asks for
    /// its new one's.
    fn rebuild_sections(
        &mut self,
        entries: Vec<StreamEntry>,
        cx: &mut Context<Self>,
    ) -> (Vec<(DiffViewId, DiffTarget)>, Vec<Closed>) {
        #[cfg(test)]
        {
            self.list_rebuilds += 1;
        }
        // Where the active file sits, for the file that takes its place.
        let active_ix = self.active.as_ref().and_then(|key| self.section_ix(key));
        // The anchor keeps the viewport's content through the rebuild, and
        // the map moves with it.
        self.minimap.cancel_press();
        self.dimensions = None;
        self.live.clear();
        self.positions.clear();
        self.positions.reserve(entries.len());
        let mut previous: FxHashMap<PathBuf, StreamSection> = self
            .sections
            .drain(..)
            .map(|section| (section.entry.key.clone(), section))
            .collect();
        let mut open = Vec::new();
        let mut retargeted_live = Vec::new();
        for entry in entries {
            let section = match previous.remove(&entry.key) {
                Some(mut section) => {
                    if section.entry.selection_target().is_some()
                        != entry.selection_target().is_some()
                    {
                        if self.active.as_ref() == Some(&entry.key) {
                            self.selection = Selection::FollowViewport;
                            self.landing = None;
                            self.focus_step = None;
                        }
                        if self.reported.as_ref() == Some(&entry.target) {
                            self.reported = None;
                        }
                    }
                    // `DiffTarget` equality leaves the rename source out.
                    let retargeted = section.entry.target != entry.target
                        || section.entry.target.old_file_path() != entry.target.old_file_path();
                    if retargeted
                        || section.entry.kind != entry.kind
                        || section.entry.body != entry.body
                        || section.entry.is_submodule != entry.is_submodule
                        || (section.entry.stats.is_some() && section.entry.stats != entry.stats)
                    {
                        section.forget_measurement();
                        section.forget_detected_picture();
                        if let Some(search) = &mut self.search {
                            search.forget(&entry.key);
                        }
                    }
                    if retargeted {
                        section.approved_images = None;
                        if let Some(view) = section.view() {
                            open.push((view, entry.target.clone()));
                        }
                        if let Some(live) = &mut section.live {
                            if let Some(file) = live.decorated.take() {
                                self.source.released(file, cx);
                            }
                            live.renderer
                                .update(cx, |pane, cx| pane.set_file_decor(Default::default(), cx));
                            retargeted_live.push(entry.key.clone());
                        }
                    }
                    section.entry = entry;
                    section
                }
                None => StreamSection {
                    display: SectionDisplay::for_path(&entry.key),
                    approved_images: None,
                    entry,
                    measured: None,
                    bottom_gutter: px(0.0),
                    live: None,
                },
            };
            let ix = self.sections.len();
            if section.live.is_some() {
                self.live.push(ix);
            }
            self.positions.insert(section.entry.key.clone(), ix);
            self.sections.push(section);
        }
        let drop_missing = |landing: &mut Option<FileLanding>| {
            if let Some(step) = landing
                && self
                    .positions
                    .get(&step.key)
                    .is_none_or(|&ix| self.sections[ix].entry.selection_target().is_none())
            {
                *landing = None;
            }
        };
        drop_missing(&mut self.landing);
        // The search counts the files the stream shows.
        if let Some(search) = &mut self.search {
            search.retain(|key| self.positions.contains_key(key));
            drop_missing(&mut search.landing);
        }
        // A file that left hands its place to the one now where it was.
        let key_at = |sections: &[StreamSection], ix: usize| {
            sections
                .get(ix.min(sections.len().saturating_sub(1)))
                .map(|section| section.entry.key.clone())
        };
        if let Some(anchor) = &self.anchor
            && !self.positions.contains_key(&anchor.key)
        {
            let ix = self.top_section(self.placed);
            self.anchor = key_at(&self.sections, ix).map(geometry::Anchor::heading);
        }
        if let Some(ix) = active_ix
            && !self
                .active
                .as_ref()
                .is_some_and(|key| self.positions.contains_key(key))
        {
            self.active = key_at(&self.sections, ix);
            // The hold kept the selection on the file a request revealed.
            // That file left: the one in its place is selected as viewed.
            self.selection = Selection::FollowViewport;
        }
        // The last file left a status list (staged, say): nothing to stream.
        if self.sections.is_empty() {
            self.source.emptied();
        }
        for key in retargeted_live {
            if let Some(ix) = self.section_ix(&key) {
                self.ask_for_decor(ix, cx);
            }
        }
        let closed = previous
            .into_values()
            .filter_map(|mut section| section.unload(cx))
            .collect();
        (open, closed)
    }

    fn section_ix(&self, key: &std::path::Path) -> Option<usize> {
        self.positions.get(key).copied()
    }

    fn live_renderers(&self) -> impl Iterator<Item = &Entity<DiffRenderer>> {
        self.live
            .iter()
            .filter_map(|&ix| self.sections[ix].renderer())
    }

    /// A selection the user asked for brings its file to the top; the
    /// stream's own reports of its top never bump the request.
    fn follow_selection_request(&mut self) {
        let Some(request) = self.source.request() else {
            return;
        };
        if self.seen_request == Some(request) {
            return;
        }
        let selected = self
            .source
            .selected()
            .and_then(DiffTarget::file_path)
            .map(PathBuf::from);
        self.seen_request = Some(request);
        self.minimap.reset();
        if self.selection != Selection::ResumingEditor
            || selected.is_none()
            || self.active != selected
        {
            self.history = None;
            self.selection = Selection::FollowViewport;
        }
        self.reported = None;
        self.follow_end = false;
        if self
            .landing
            .as_ref()
            .is_some_and(|landing| !landing.matches(selected.as_ref(), request))
        {
            self.landing = None;
        }
        if let Some(search) = &mut self.search
            && search
                .landing
                .as_ref()
                .is_some_and(|landing| !landing.matches(selected.as_ref(), request))
        {
            search.landing = None;
        }
        if self.focus_step != selected {
            self.focus_step = None;
        }
        self.reveal = self
            .history
            .as_ref()
            .and_then(|saved| saved.target.file_path().map(PathBuf::from))
            .or(selected);
    }

    /// The section the drawn list has at `top`.
    fn top_section(&self, top: Pixels) -> usize {
        self.tops
            .partition_point(|section| *section <= top)
            .saturating_sub(1)
    }

    fn visible_at(&self, top: Pixels, bottom: Pixels) -> Range<usize> {
        let start = self.top_section(top);
        let end = self.tops[..self.sections.len()].partition_point(|y| *y < bottom);
        start..end
    }

    fn cancel_navigation(&mut self) {
        self.history = None;
        self.reveal = None;
        self.landing = None;
        self.focus_step = None;
        self.selection = Selection::FollowViewport;
        if let Some(search) = &mut self.search {
            search.landing = None;
        }
    }

    /// A scroll the stream did not make (wheel, scrollbar, a section's
    /// request) moves the anchor and frees the selection to follow the
    /// viewed file.
    fn note_outside_scroll(&mut self, cx: &App) {
        let scroll = self.scroll.handle();
        let current = -scroll.offset().y;
        if self.scroll.take_end_request() && current == scroll.max_offset().y {
            self.cancel_navigation();
            self.follow_end = true;
            self.placed = current;
            return;
        }
        // A taller viewport can make GPUI clamp the offset during layout.
        // Keep the requested file or End while the remaining files load.
        if current < self.placed && current == scroll.max_offset().y {
            self.placed = current;
            return;
        }
        if current == self.placed {
            if self.scroll.dragging() {
                self.cancel_navigation();
            }
            return;
        }
        let mut ix = self.top_section(current);
        let up = current < self.placed;
        let bottom = current + scroll.bounds().size.height;
        if up
            && let Some(section) = self.sections.get(ix + 1)
            && let Some(&next) = self.tops.get(ix + 1)
            && next < bottom
            && (next <= self.placed
                || self
                    .anchor
                    .as_ref()
                    .is_some_and(|anchor| anchor.key == section.entry.key))
            && current > self.tops[ix]
        {
            ix += 1;
        }
        self.placed = current;
        self.follow_end = false;
        self.cancel_navigation();
        let pitch = self.dimensions.map_or(px(0.0), |dims| dims.0);
        self.anchor = self.sections.get(ix).map(|section| {
            geometry::Anchor::at(
                self.anchor.take(),
                section,
                current - self.tops[ix],
                pitch,
                cx,
            )
        });
    }

    fn is_comparison(&self, section: &StreamSection) -> bool {
        !section.one_sided()
            && !section.display.uses_media_viewport()
            && self.placeholder(section).is_none()
    }

    /// Anchors the active file's first edit once it is indexed; true when it
    /// moved the anchor.
    fn reveal_first_edit(
        &mut self,
        tops: &[Pixels],
        pitch: Pixels,
        mode: DiffContentMode,
        cx: &App,
    ) -> bool {
        let Some(ix) = self.active.as_ref().and_then(|key| self.section_ix(key)) else {
            self.selection = Selection::FollowViewport;
            return false;
        };
        let section = &self.sections[ix];
        if section.display.content.unwrap_or(mode) != DiffContentMode::Full
            || !self.is_comparison(section)
            || self.source.selected() != section.entry.selection_target()
        {
            self.selection = Selection::HoldFile;
            return false;
        }
        let Some(live) = &section.live else {
            return false;
        };
        if !live.edits.ready() {
            return false;
        }
        self.selection = Selection::HoldFile;
        let Some(&edit) = section.edits().first() else {
            return false;
        };
        let offset = self.edit_offset(ix, edit);
        self.anchor = Some(geometry::Anchor::at(
            self.anchor.take(),
            section,
            offset,
            pitch,
            cx,
        ));
        let pane = live.renderer.read(cx);
        if pane.is_markdown_preview_active()
            && let Some((_, heading, _)) = self.dimensions
        {
            pane.markdown_interaction
                .reveal
                .request_in_section(edit.first, tops[ix], heading);
        }
        true
    }

    /// Where the viewport starts in the new `tops`: a requested file's top,
    /// else the anchor's place.
    fn place(
        &mut self,
        tops: &[Pixels],
        pitch: Pixels,
        mode: DiffContentMode,
        cx: &App,
    ) -> Placement {
        let handle = self.scroll.handle();
        let viewport = handle.bounds().size.height;
        let mut requested = false;
        // Before the first layout there is no end to clamp to.
        if viewport > px(0.0)
            && self.listed.is_some()
            && let Some(key) = self.reveal.take()
            && let Some(ix) = self.section_ix(&key)
        {
            // The requested file is the one being worked in now.
            requested = true;
            self.active = Some(key.clone());
            self.anchor = Some(geometry::Anchor::heading(key));
            self.selection = if self.sections[ix].entry.selection_target().is_none() {
                Selection::FollowViewport
            } else if self.selection == Selection::ResumingEditor
                || self.history.is_some()
                || self.landing.is_some()
                || self.search.is_some()
            {
                Selection::HoldFile
            } else {
                Selection::AwaitingFirstEdit
            };
        }
        if self.selection == Selection::AwaitingFirstEdit {
            requested |= self.reveal_first_edit(tops, pitch, mode, cx);
        }
        requested |= self.place_history_anchor(tops, pitch, cx);
        let anchored = self.anchor.as_ref().and_then(|anchor| {
            let ix = self.section_ix(&anchor.key)?;
            let into = anchor.offset(&self.sections[ix], pitch, cx);
            let height = tops[ix + 1] - tops[ix];
            Some(tops[ix] + if into >= height { px(0.0) } else { into })
        });
        let end = tops.last().copied().unwrap_or_default();
        let top = if self.follow_end {
            // Once at the end, a key that cannot scroll any farther must
            // not reapply the file we left to get here.
            self.anchor = None;
            end
        } else {
            anchored.unwrap_or(self.placed)
        }
        .min((end - viewport).max(px(0.0)))
        .max(px(0.0));
        if top != self.placed {
            handle.set_offset(point(handle.offset().x, -top));
            self.placed = top;
        }
        Placement { top, requested }
    }

    /// Has the file list show section `ix`'s file, which the stream moved
    /// the selection to.
    fn follow_in_file_list(&self, ix: usize, cx: &mut App) {
        let Some(section) = self.sections.get(ix) else {
            return;
        };
        self.source.follow_in_list(ix, &section.entry.key, cx);
    }

    /// Tells the store which file is being viewed, so the file list, the
    /// header and the bottom bar's Stage act on it.
    fn report_viewed(&mut self, viewed: usize, cx: &mut App) {
        let Some(section) = self.sections.get(viewed) else {
            return;
        };
        let target = &section.entry.target;
        if self.source.selected() == section.entry.selection_target()
            && self
                .reported
                .as_ref()
                .is_none_or(|pending| pending == target)
        {
            self.reported = None;
            return;
        }
        if self.selection != Selection::FollowViewport || self.reported.as_ref() == Some(target) {
            return;
        }
        if !self.source.viewed(target, cx) {
            return;
        }
        self.follow_in_file_list(viewed, cx);
        self.reported = Some(target.clone());
    }

    /// The file being viewed: the active one while any of it shows, else
    /// the file at the top. Change steps start in it and the selection
    /// follows it.
    fn viewed_section(&self) -> usize {
        let handle = self.scroll.handle();
        let bottom = self.placed + handle.bounds().size.height;
        self.active
            .as_ref()
            .and_then(|key| self.section_ix(key))
            .filter(|&ix| {
                self.tops.len() > ix + 1
                    && self.tops[ix + 1] > self.placed
                    && self.tops[ix] < bottom
            })
            .unwrap_or_else(|| self.top_section(self.placed))
    }

    pub(in crate::view) fn file_position(&self) -> Option<(usize, usize)> {
        let ix = self.viewed_section();
        (ix < self.sections.len()).then_some((ix, self.sections.len()))
    }

    pub(in crate::view) fn viewed_target(&self) -> Option<&DiffTarget> {
        self.sections
            .get(self.viewed_section())?
            .entry
            .selection_target()
    }

    pub(in crate::view) fn step_file(
        &mut self,
        delta: isize,
        review: bool,
        cx: &mut Context<Self>,
    ) -> bool {
        let Some(ix) = self.viewed_section().checked_add_signed(delta) else {
            return false;
        };
        let Some(section) = self.sections.get(ix) else {
            return false;
        };
        let landing = (review && self.placeholder(section).is_none()).then_some(delta < 0);
        self.go_to_file(ix, landing, cx);
        cx.notify();
        true
    }

    fn go_to_file(&mut self, ix: usize, landing: Option<bool>, cx: &mut Context<Self>) {
        let entry = &self.sections[ix].entry;
        self.history = None;
        self.follow_in_file_list(ix, cx);
        self.selection.cancel_reveal();
        self.focus_step = None;
        self.landing = landing.map(|last| FileLanding {
            key: entry.key.clone(),
            last,
            after_request: self.seen_request,
        });
        if let Some(search) = &mut self.search {
            search.landing = None;
        }
        if let Some(target) = entry.selection_target() {
            self.source.step_to(target, cx);
        } else {
            // Selecting a card directly opens its resolver or summary.
            // Scroll to it and let the viewed-file report clear selection.
            self.follow_end = false;
            self.reveal = Some(entry.key.clone());
        }
    }

    fn selected_landing(&self, landing: Option<&FileLanding>) -> Option<(usize, bool)> {
        let landing = landing?;
        if self.seen_request == landing.after_request || self.reveal.is_some() {
            return None;
        }
        let ix = self.section_ix(&landing.key)?;
        let selected = self.source.selected()?;
        (selected == &self.sections[ix].entry.target).then_some((ix, landing.last))
    }

    /// Steps to the next or previous change, on into the neighbouring file
    /// past a file's last one.
    pub(in crate::view) fn step_change(&mut self, previous: bool, cx: &mut Context<Self>) -> bool {
        self.selection.cancel_reveal();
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
                let reads_as_diff = |&ix: &usize| self.placeholder(&self.sections[ix]).is_none();
                let neighbour = if previous {
                    (0..origin).rev().find(reads_as_diff)
                } else {
                    (origin + 1..self.sections.len()).find(reads_as_diff)
                };
                if let Some(ix) = neighbour {
                    self.go_to_file(ix, Some(previous), cx);
                }
            }
        }
        cx.notify();
        true
    }

    /// Lands in the file a step crossed into, once it has loaded.
    fn land_step(&mut self, cx: &mut Context<Self>) {
        let Some((ix, previous)) = self.selected_landing(self.landing.as_ref()) else {
            return;
        };
        let section = &self.sections[ix];
        let Some(renderer) = section.renderer() else {
            return;
        };
        match renderer.update(cx, |pane, _| pane.step_stream_change(previous, true)) {
            StreamStep::Loading => {}
            StreamStep::Stepped => {
                self.focus_step = Some(section.entry.key.clone());
                self.landing = None;
            }
            StreamStep::AtEdge => self.landing = None,
        }
    }

    /// Whether focus is inside a stacked file's hosted view.
    pub(in crate::view) fn hosted_view_focused(&self, window: &Window, cx: &App) -> bool {
        self.live_renderers()
            .any(|renderer| renderer.read(cx).hosted_view_focused(window, cx))
    }

    pub(in crate::view) fn viewed_text_renderer(&self) -> Option<Entity<DiffRenderer>> {
        let section = self.sections.get(self.viewed_section())?;
        if self.placeholder(section).is_some() || section.display.uses_media_viewport() {
            return None;
        }
        section.renderer().cloned()
    }

    /// One lens below the viewport follows the viewed file. It takes no space
    /// in the measured rows of individual sections.
    fn viewed_lens(&self, window: &mut Window, cx: &mut Context<Self>) -> Option<AnyElement> {
        let renderer = self.viewed_text_renderer()?;
        let pane = renderer.read(cx);
        if !pane.diff_lens_visible()
            || pane.is_file_preview_active()
            || pane.is_markdown_preview_active()
            || pane.diff_visible_len() == 0
        {
            return None;
        }
        Some(renderer.update(cx, |pane, cx| pane.render_diff_lens_strip(window, cx)))
    }

    /// Keeps every live file as wide as the list, and at one split ratio: a
    /// file made before the first layout guessed its width, and a resize or
    /// a divider drag moves the split's columns.
    fn sync_section_width(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let width = self.scroll.handle().bounds().size.width;
        if width <= px(0.0) {
            cx.on_next_frame(window, |_, _, cx| cx.notify());
            return;
        }
        // A file whose divider was dragged sets the ratio for the rest.
        let ratio = self
            .live_renderers()
            .map(|renderer| renderer.read(cx).diff_split_ratio)
            .find(|ratio| *ratio != self.split_ratio)
            .unwrap_or(self.split_ratio);
        for renderer in self.live_renderers() {
            let pane = renderer.read(cx);
            if pane.measured_content_width != Some(width) || pane.diff_split_ratio != ratio {
                renderer.update(cx, |pane, cx| {
                    pane.measured_content_width = Some(width);
                    pane.diff_split_ratio = ratio;
                    cx.notify();
                });
            }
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
            .section_ix(&key)
            .and_then(|ix| self.sections[ix].renderer())
        {
            let focus = renderer.read(cx).diff_panel_focus_handle.clone();
            window.focus(&focus, cx);
        }
    }

    /// PageUp/PageDown and Home/End over the whole stream.
    pub(in crate::view) fn scroll_key(&mut self, key: &str, cx: &mut Context<Self>) -> bool {
        let handle = self.scroll.handle();
        let y = match key {
            "pageup" => paged_offset_y(&handle, true),
            "pagedown" => paged_offset_y(&handle, false),
            "home" => px(0.0),
            "end" => -handle.max_offset().y,
            _ => return false,
        };
        self.cancel_navigation();
        handle.set_offset(point(handle.offset().x, y));
        self.note_outside_scroll(cx);
        self.follow_end = key == "end";
        cx.notify();
        true
    }

    fn close_all(&mut self, cx: &App) -> Vec<Closed> {
        self.scroll.clear_drag();
        self.live.clear();
        self.positions.clear();
        self.dimensions = None;
        self.sections
            .drain(..)
            .filter_map(|mut section| section.unload(cx))
            .collect()
    }

    /// Asks the owner for section `ix`'s decoration once nothing is being
    /// drawn, and gives it to the section if it still shows that file.
    fn ask_for_decor(&self, ix: usize, cx: &mut Context<Self>) {
        if self.source.file_decor().is_none() {
            return;
        }
        let section = &self.sections[ix];
        let Some(view) = section.view() else {
            return;
        };
        let (key, target) = (section.entry.key.clone(), section.entry.target.clone());
        let stream = cx.weak_entity();
        cx.defer(move |cx| {
            let Ok(Some(provider)) = stream.read_with(cx, |stream, _| {
                stream
                    .section_live_on(&key, view, &target)
                    .and_then(|_| stream.source.file_decor())
            }) else {
                return;
            };
            let decor = provider(&DiffFile::Target(target.clone()), cx).into();
            let _ = stream.update(cx, |stream, cx| {
                let Some(ix) = stream.section_live_on(&key, view, &target) else {
                    return;
                };
                if let Some(live) = &mut stream.sections[ix].live {
                    live.decorated = Some(target);
                    live.renderer
                        .update(cx, |pane, cx| pane.set_file_decor(decor, cx));
                }
                cx.notify();
            });
        });
    }

    /// The section at `key`, while it is still the load under `view` of
    /// `target`.
    fn section_live_on(
        &self,
        key: &std::path::Path,
        view: DiffViewId,
        target: &DiffTarget,
    ) -> Option<usize> {
        let ix = self.section_ix(key)?;
        let section = &self.sections[ix];
        (section.view() == Some(view)
            && section.entry.target == *target
            && section.entry.target.old_file_path() == target.old_file_path())
        .then_some(ix)
    }

    /// Asks again for the decoration of the loaded section showing `target`.
    pub(in crate::view) fn refresh_file(&self, target: &DiffTarget, cx: &mut Context<Self>) {
        if let Some((ix, section)) = self.section_showing(target)
            && section.live.is_some()
            && section.entry.target.old_file_path() == target.old_file_path()
        {
            self.ask_for_decor(ix, cx);
        }
    }

    fn section_renderer(
        &self,
        view: DiffViewId,
        display: SectionDisplay,
        preferences: &UiPreferences,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Option<Entity<DiffRenderer>> {
        let binding = self.source.binding(view)?;
        let options = self.source.section_options();
        let mut services = self.environment.services.clone();
        services.store.bind(binding, options.policy);
        let input = self.source.session_input(binding);
        let init = DiffRendererInit {
            theme: self.theme,
            view_mode: self.view_mode,
            focused_mergetool_labels: None,
            focused_mergetool_exit_code: None,
        };
        // The list's own width: its box already leaves the scrollbar's gutter.
        let width = self.scroll.handle().bounds().size.width;
        let width = if width > px(0.0) {
            width
        } else {
            window.viewport_size().width
        };
        // A new file splits where the others do; only a drag differs.
        let split_ratio = self.split_ratio;
        Some(cx.new(|cx| {
            let mut pane = DiffRenderer::new(input, preferences, services, init, cx);
            pane.set_hosted_options(view.0, options);
            if let Some(decor) = pane.hosted_decor.as_mut() {
                decor.stream_scroll = Some(self.scroll.handle());
            }
            pane.rendered_preview_modes = display.preview;
            if let Some(width) = display.annotation_width {
                pane.annotate_column_width = width;
            }
            Self::apply_display(&mut pane, preferences, display, cx);
            pane.measured_content_width = Some(width);
            pane.diff_split_ratio = split_ratio;
            pane.ensure_file_diff_cache(cx);
            pane
        }))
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
        preferences: &UiPreferences,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if self.search.is_none() && self.scroll.skipping_viewports(cx) {
            cx.on_next_frame(window, |_, _, cx| cx.notify());
            return;
        }
        let wanted = visible.start.saturating_sub(LOADED_MARGIN)
            ..(visible.end + LOADED_MARGIN).min(self.sections.len());
        let mut open = Vec::new();
        let mut closed = Vec::new();
        let mut loaded = Vec::new();
        let scan = self.search_window();
        for position in (0..self.live.len()).rev() {
            let ix = self.live[position];
            if !scan.contains(&ix)
                && (!wanted.contains(&ix) || self.placeholder(&self.sections[ix]).is_some())
            {
                self.live.remove(position);
                closed.extend(self.sections[ix].unload(cx));
            }
        }
        let before = (wanted.start..visible.start).rev();
        let after = visible.end..wanted.end;
        for ix in visible
            .chain(before)
            .chain(after)
            .chain(scan.iter().copied())
        {
            let section = &self.sections[ix];
            if section.live.is_some()
                || (self.placeholder(section).is_some() && !scan.contains(&ix))
            {
                continue;
            }
            let view = DiffViewId::next();
            let Some(renderer) =
                self.section_renderer(view, section.display, preferences, window, cx)
            else {
                continue;
            };
            let _observer = cx.observe(&renderer, |_, _, cx| cx.notify());
            let section = &mut self.sections[ix];
            section.live = Some(Box::new(LiveSection {
                view,
                renderer,
                edits: super::marker_map::EditIndex::default(),
                decorated: None,
                _observer,
            }));
            let position = self.live.partition_point(|&other| other < ix);
            self.live.insert(position, ix);
            open.push((view, section.entry.target.clone()));
            loaded.push(ix);
        }
        self.source.open_close(open, closed, cx);
        for ix in loaded {
            self.ask_for_decor(ix, cx);
        }
    }

    /// Records the rows each live section draws.
    fn measure_sections(
        &mut self,
        pitch: Pixels,
        preferences: &DiffPreferences,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        for renderer in self.live_renderers() {
            renderer.update(cx, |pane, cx| pane.sync_hosted_row_height(window, cx));
            super::measure_hosted_views(renderer, window, cx);
        }
        let nearby = self.nearby_sections();
        let map = crate::session_ui::show_marker_map(cx);
        let requested = self.reveal.as_ref().or(self
            .active
            .as_ref()
            .filter(|_| self.selection == Selection::AwaitingFirstEdit));
        for &ix in &self.live {
            let section = &self.sections[ix];
            let reveal = requested == Some(&section.entry.key)
                && section.display.content.unwrap_or(preferences.content_mode)
                    == DiffContentMode::Full;
            let indexed = (map && nearby.contains(&ix) || reveal) && self.is_comparison(section);
            let section = &mut self.sections[ix];
            let Some(renderer) = section.renderer().cloned() else {
                continue;
            };
            if section.display.uses_media_viewport() {
                section.clear_edits();
                section.bottom_gutter = px(0.0);
                continue;
            }
            let pane = renderer.read(cx);
            if section.measurement_pending(pane) {
                section.clear_edits();
                continue;
            }
            if pane.is_markdown_preview_active() {
                section.measure_markdown(
                    indexed && !pane.one_sided_layout() && !pane.is_file_preview_active(),
                    cx,
                );
                continue;
            }
            let source_markers = indexed
                && !pane.one_sided_layout()
                && matches!(
                    pane.rendered_file_diff_loadable(),
                    Some(Loadable::Ready(Some(_)))
                )
                && pane.file_diff_cache_error.is_none();
            let (rows, gutter) = renderer.update(cx, |pane, cx| {
                if pane.diff_word_wrap
                    && pane.display_tab_width != usize::from(pane.effective_tab_size().0)
                {
                    pane.sync_display_tab_width(cx);
                }
                pane.ensure_diff_visible_indices();
                if pane.diff_word_wrap || pane.diff_wrap_pending_scroll.is_some() {
                    pane.ensure_diff_wrap_visible_rows(window, cx);
                }
                let rows = if pane.is_file_preview_active() {
                    pane.worktree_preview_visible_len().unwrap_or_default()
                } else {
                    pane.diff_list_len()
                };
                (rows, scrollbars::bottom_gutter(pane))
            });
            section.measured = Some(MeasuredBody::Rows(if rows == 0 {
                NON_ROW_BODY_ROWS
            } else {
                rows
            }));
            section.bottom_gutter = gutter;
            if source_markers {
                if let Some(live) = &mut section.live {
                    live.edits.measure_source(renderer.read(cx), pitch);
                }
            } else if let Some(live) = &mut section.live {
                live.edits.empty();
            }
        }
    }

    fn section_positions(
        &mut self,
        pitch: Pixels,
        header: Pixels,
        preferences: &DiffPreferences,
    ) -> Rc<[Pixels]> {
        let viewport = self.scroll.handle().bounds().size.height;
        let dimensions = (pitch, header, viewport);
        let fixed = |section: &StreamSection| {
            if self.placeholder(section).is_some() {
                Some(header + pitch * PLACEHOLDER_ROWS as f32)
            } else if section.display.uses_media_viewport() {
                Some(viewport.max(header + pitch * NON_ROW_BODY_ROWS as f32))
            } else {
                None
            }
        };
        let estimated_rows = |section: &StreamSection| {
            geometry::estimated_rows(
                section.entry.stats.as_ref(),
                section.display.content.unwrap_or(preferences.content_mode),
                section.display.layout.unwrap_or(preferences.view_mode) == DiffViewMode::Split,
                section.one_sided(),
            )
        };
        let height = |section: &StreamSection| {
            if let Some(height) = fixed(section) {
                return height;
            }
            let rows = match section.measured {
                Some(MeasuredBody::Document(height)) => return header + height,
                Some(MeasuredBody::Rows(rows)) => rows,
                None => estimated_rows(section),
            };
            header + pitch * rows as f32 + section.bottom_gutter
        };
        if self.dimensions == Some(dimensions)
            && self
                .live
                .iter()
                .all(|&ix| self.tops[ix] + height(&self.sections[ix]) == self.tops[ix + 1])
        {
            return self.tops.clone();
        }
        let mut tops = Vec::with_capacity(self.sections.len() + 1);
        let mut top = px(0.0);
        tops.push(top);
        let mut has_comparison = false;
        for section in &self.sections {
            has_comparison |= self.is_comparison(section);
            top += height(section);
            tops.push(top);
        }
        // From estimates alone, so loading files never rescales the map.
        let map_span = (self.dimensions != Some(dimensions)).then(|| {
            let mut estimates = self
                .sections
                .iter()
                .map(|section| {
                    fixed(section).unwrap_or(header + pitch * estimated_rows(section) as f32)
                })
                .collect::<Vec<_>>();
            minimap::typical_span(&mut estimates)
        });
        self.has_comparison = has_comparison;
        if let Some(map_span) = map_span {
            self.map_span = map_span;
        }
        self.dimensions = Some(dimensions);
        tops.into()
    }

    /// Makes the moves the sections asked for since the last frame.
    fn take_scroll_requests(
        &mut self,
        tops: &[Pixels],
        header: Pixels,
        pitch: Pixels,
        cx: &mut Context<Self>,
    ) {
        let handle = self.scroll.handle();
        let max =
            (tops.last().copied().unwrap_or_default() - handle.bounds().size.height).max(px(0.0));
        for &ix in &self.live {
            let section = &self.sections[ix];
            let Some(renderer) = section.renderer() else {
                continue;
            };
            let Some(request) = renderer.update(cx, |pane, _| pane.take_stream_scroll_request())
            else {
                continue;
            };
            self.selection.cancel_reveal();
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
                StreamScrollRequest::Page { up } => super::scroll::page_destination(&handle, up),
            };
            handle.set_offset(point(handle.offset().x, y.max(-max).min(px(0.0))));
            cx.notify();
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

fn heading_height(scale: ui_scale::UiScale) -> Pixels {
    components::in_row_control_height(scale) + components::control_pad_y(scale) * 2.0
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
        window: &mut Window,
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
                    window,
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
            .block_mouse_except_scroll()
            .debug_selector(|| "diff_stream_pinned_heading".to_string())
            .child(heading)
            .into_any_element()
    }
}

struct StageAction {
    toggle: source::StageToggle,
    key: &'static str,
    label: &'static str,
    icon: &'static str,
}

impl DiffStreamView {
    fn section_heading(
        &self,
        ix: usize,
        id: &'static str,
        selected: bool,
        height: Pixels,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let theme = self.theme;
        let scale = ui_scale::UiScale::current(cx).with_appearance(theme.metrics);
        let section = &self.sections[ix];
        let entry = &section.entry;
        let items = self.source.header_items(&entry.target, cx);
        let width = self.scroll.handle().bounds().size.width;
        let layout = controls::HeadingLayout::new(scale, width, &items, window, cx);
        let items: Vec<AnyElement> = items
            .into_iter()
            .filter_map(|item| match item {
                DiffHeaderItem::Button(button) => Some(
                    self.section_action(button, id, ix, layout)
                        .into_any_element(),
                ),
                DiffHeaderItem::ViewControls => self.section_controls(ix, id, layout, cx),
                DiffHeaderItem::StageToggle => self.section_stage_button(entry, id, ix, layout),
            })
            .collect();
        let text: SharedString = entry.key.display().to_string().into();
        let file = (self.source.key(), &entry.key);
        let selection_id = canvas_target("diff_stream_selection", file);
        let progress = window.with_global_id(selection_id, |key, window| {
            crate::view::rows::selection_progress(key, selected, window, cx)
        });
        let canvas = theme.colors.surface.canvas;
        let background = crate::theme::mix_rgba(
            canvas,
            crate::view::rows::selected_file_row_bg(theme, canvas),
            progress,
        );
        let (icon, color) =
            crate::view::rows::file_change_icon(&entry.key, entry.kind, entry.is_submodule, &theme);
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
        .when(icon == crate::view::icons::SUBMODULE_ICON_PATH, |slot| {
            slot.debug_selector(move || format!("{id}_submodule_icon_{ix}"))
        });
        div()
            .id(canvas_target(id, file))
            .h(height)
            .flex_none()
            .w_full()
            .flex()
            .items_center()
            .gap(layout.gap())
            .px_2()
            .bg(background)
            .border_y_1()
            .border_color(theme.colors.stroke.subtle)
            .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
            .on_pointer_click(
                MouseButton::Right,
                cx.listener(move |this, event: &MouseDownEvent, window, cx| {
                    this.open_file_menu(ix, event.position, window, cx)
                }),
            )
            .when(selected, |heading| {
                heading.debug_selector(|| "diff_stream_selected_heading".to_string())
            })
            .child(icon)
            .child(self.section_path(text, ix, id, scale, cx))
            .children(items)
            .into_any_element()
    }

    /// `entry`'s Stage or Unstage, where this stream and its source offer
    /// it: the heading's button, or the file menu's entry under a heading
    /// that leaves the button out.
    fn stage_action(&self, entry: &StreamEntry) -> Option<StageAction> {
        if self.view_mode != GitCometViewMode::Normal {
            return None;
        }
        let toggle = self.source.stage_toggle(entry)?;
        let (key, label, icon) = match toggle.area {
            DiffArea::Unstaged => ("stage", "Stage", "icons/plus.svg"),
            DiffArea::Staged => ("unstage", "Unstage", "icons/minus.svg"),
        };
        Some(StageAction {
            toggle,
            key,
            label,
            icon,
        })
    }

    fn section_stage_button(
        &self,
        entry: &StreamEntry,
        id: &'static str,
        ix: usize,
        layout: controls::HeadingLayout,
    ) -> Option<AnyElement> {
        let StageAction {
            toggle:
                source::StageToggle {
                    path,
                    repo_lifetime,
                    toggle_at,
                    ..
                },
            key: action,
            label,
            icon,
        } = self.stage_action(entry)?;
        let button_id = format!("{id}_{action}_{repo_lifetime}_{path:?}");
        let button = if layout.compact() {
            self.heading_icon(button_id, icon, layout.scale)
        } else {
            let button = components::Button::new(button_id, label)
                .borderless()
                .render(self.theme, layout.scale);
            controls::heading_button(button, layout.scale)
        };
        Some(
            button
                .debug_selector(move || format!("{id}_{action}_{ix}"))
                .on_activate(false, ControlActivation::Nested, move |event, _, cx| {
                    toggle_at(event.position(), cx)
                })
                .gitcomet_tooltip(self.theme, format!("{label} this file").into())
                .into_any_element(),
        )
    }

    pub(in crate::view) fn target_is_editable(&self, target: &DiffTarget, cx: &App) -> bool {
        self.section_showing(target)
            .is_some_and(|(_, section)| self.section_is_editable(section, cx))
    }

    pub(in crate::view) fn edit_target(&self, target: &DiffTarget, cx: &mut App) -> bool {
        if let Some((_, section)) = self.section_showing(target)
            && self.section_is_editable(section, cx)
            && let Some(edit) = self.source.edit_action(&section.entry)
        {
            edit(cx);
            return true;
        }
        false
    }

    fn section_is_editable(&self, section: &StreamSection, cx: &App) -> bool {
        self.placeholder(section).is_none()
            && self
                .source
                .can_edit(&section.entry, |path| match section.renderer() {
                    Some(renderer) => renderer.read(cx).preview_is_picture(path),
                    None => super::preview::shows_as_picture(path, false, section.display.preview),
                })
    }

    /// Section `ix`: its heading over its diff, its card, or the space its
    /// diff will take.
    fn section_element(
        &self,
        ix: usize,
        height: Pixels,
        header: Pixels,
        selected: bool,
        window: &mut Window,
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
                let (message, label, act): (&'static str, &'static str, Option<SectionAction>) =
                    match placeholder {
                        Placeholder::Conflict => (
                            "This file has conflicts.",
                            "Resolve",
                            self.source.conflict_card_action(&file),
                        ),
                        Placeholder::Submodule => (
                            "This is a submodule.",
                            "Show summary",
                            self.source.submodule_card_action(&section.entry.target),
                        ),
                        Placeholder::Deferred => {
                            let file = file.clone();
                            (
                                "This diff is long, so it was not loaded.",
                                "Show diff",
                                Some(Rc::new(move |cx: &mut App| {
                                    let _ = this.update(cx, |this, cx| {
                                        this.shown.insert(file.clone());
                                        this.dimensions = None;
                                        cx.notify();
                                    });
                                })),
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
                    .children(act.map(|act| {
                        components::Button::new(format!("diff_stream_card_{ix}"), label)
                            .style(components::ButtonStyle::Outlined)
                            .on_click_handler(theme, scale, move |_, _, cx| act(cx))
                            .debug_selector(|| "diff_stream_card_action".to_string())
                    }))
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
                    this.cancel_navigation();
                    this.active = this
                        .sections
                        .get(ix)
                        .map(|section| section.entry.key.clone());
                    cx.notify();
                });
            })
            .child(self.section_heading(ix, "diff_stream_section", selected, header, window, cx))
            .child(
                div()
                    .flex_1()
                    .min_h(px(0.0))
                    .flex()
                    .flex_col()
                    .overflow_hidden()
                    .map(|body| self.measure_document(ix, body, cx))
                    .child(body),
            )
            .into_any_element()
    }

    fn measure_document(&self, ix: usize, body: gpui::Div, cx: &mut Context<Self>) -> gpui::Div {
        let section = &self.sections[ix];
        let Some(live) = section.live.as_ref() else {
            return body;
        };
        let pane = live.renderer.read(cx);
        if !pane.is_markdown_preview_active() || self.placeholder(section).is_some() {
            return body;
        }
        if self
            .anchor
            .as_ref()
            .is_some_and(|anchor| anchor.key != section.entry.key)
        {
            pane.worktree_markdown.layout.clear_anchor();
            for layout in &pane.diff_markdown.layouts {
                layout.clear_anchor();
            }
        }
        let stream = cx.entity().downgrade();
        let measured = section.measured;
        body.on_children_prepainted(move |children, window, cx| {
            let Some(child) = children.first() else {
                return;
            };
            let height = child.size.height;
            let next = Some(MeasuredBody::Document(height));
            if height > px(0.0) && measured != next {
                let _ = stream.update(cx, |stream, cx| {
                    if let Some(section) = stream.sections.get_mut(ix)
                        && section.renderer().is_some_and(|r| {
                            r.read(cx)
                                .markdown_preview_row_count()
                                .is_some_and(|count| count > 0)
                        })
                    {
                        section.measured = next;
                        cx.on_next_frame(window, |_, _, cx| cx.notify());
                    }
                });
            }
        })
    }
}

impl Render for DiffStreamView {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let scale = ui_scale::UiScale::current(cx).with_appearance(self.theme.metrics);
        let header = heading_height(scale);
        let pitch = device_snapped(
            self.theme.editor_row_height(scale.percent()),
            window.scale_factor(),
        );
        self.minimap.autoscroll(self, window, cx);
        // Scrolling since the last frame moves the thumb; the layout below
        // moves only the content under it.
        let scrolled_to = self.scroll.top();
        let thumb = self.scroll.thumb_at(scrolled_to);
        self.note_outside_scroll(cx);
        self.sync_section_width(window, cx);
        let preferences = self.preferences(cx);
        self.follow_layout(&preferences.diff, scale);
        self.measure_sections(pitch, &preferences.diff, window, cx);
        let tops = self.section_positions(pitch, header, &preferences.diff);
        let placement = self.place(&tops, pitch, preferences.diff.content_mode, cx);
        let view_top = placement.top;
        let max = (tops.last().copied().unwrap_or_default()
            - self.scroll.handle().bounds().size.height)
            .max(px(0.0));
        // A jump can land beyond the old estimates, or be clamped to
        // their end until the next file loads. Give the thumb room to
        // move past the selection once there is more to read.
        let was_clamped =
            self.selection == Selection::HoldFile && thumb == Some(1.) && view_top < max;
        let hold_thumb = !placement.requested && !was_clamped;
        self.scroll
            .settle_thumb(thumb.filter(|_| hold_thumb), view_top, max);
        if !placement.requested {
            self.minimap.shift(view_top - scrolled_to);
        }
        self.tops = tops.clone();
        let load_top = if let Some(key) = &self.reveal
            && self.listed.is_some()
        {
            cx.on_next_frame(window, |_, _, cx| cx.notify());
            self.section_ix(key).map_or(view_top, |ix| tops[ix])
        } else {
            self.report_viewed(self.viewed_section(), cx);
            view_top
        };
        let height = self
            .scroll
            .handle()
            .bounds()
            .size
            .height
            .max(window.viewport_size().height);
        let visible = self.visible_at(load_top, load_top + height);
        if let Some(search) = &mut self.search {
            search.follow_display(&preferences.diff);
        }
        self.plan_loaded_sections(visible, &preferences, window, cx);
        self.land_step(cx);
        if self.search_live_sections(cx) {
            // Draw again to load the next file the search has not read.
            cx.on_next_frame(window, |_, _, cx| cx.notify());
        }
        self.focus_stepped_file(window, cx);
        self.take_scroll_requests(&tops, header, pitch, cx);
        self.report_bar_changes(cx);

        let theme = self.theme;
        let this = cx.entity().downgrade();
        // The heading of the file the pane's bar and keys act on.
        let selected = self.source.selected().and_then(|target| {
            self.section_ix(target.file_path()?)
                .filter(|&ix| self.sections[ix].entry.target == *target)
        });
        let pinned = PinnedHeading {
            stream: this.clone(),
            tops: tops.clone(),
            selected,
            height: header,
        };
        // Built for the rows the list shows, not for every file of it.
        let positions = tops.clone();
        let list = variable_height_list(
            "diff_stream",
            tops,
            &self.scroll.list,
            move |range, window, cx| {
                this.update(cx, |stream, cx| {
                    range
                        .filter(|ix| *ix < stream.sections.len())
                        .map(|ix| {
                            stream.section_element(
                                ix,
                                positions[ix + 1] - positions[ix],
                                header,
                                selected == Some(ix),
                                window,
                                cx,
                            )
                        })
                        .collect::<Vec<_>>()
                })
                .unwrap_or_default()
            },
        )
        .with_decoration(scrollbars::HorizontalScrollbars(cx.entity().downgrade()))
        .with_decoration(pinned)
        .restrict_scroll_to_axis()
        .size_full();
        let mut gutter = components::Scrollbar::visible_gutter(
            &self.scroll,
            components::ScrollbarAxis::Vertical,
        );
        let mut scrollbar = self.scrollbar.clone();
        if self.has_comparison && gutter > px(0.) && crate::session_ui::show_marker_map(cx) {
            let width = px(crate::kit::MINIMAP_COLUMN_WIDTH_PX);
            gutter += width;
            scrollbar = scrollbar.minimap(width, self.minimap.clone());
        } else {
            self.minimap.reset();
        }
        let viewport = div()
            .id("diff_stream")
            .debug_selector(|| "diff_stream".to_string())
            .relative()
            .size_full()
            .bg(theme.colors.surface.canvas)
            .child(div().size_full().pr(gutter).child(list))
            .child(scrollbar.render(theme));
        if preferences.diff.lens
            && let Some(lens) = self.viewed_lens(window, cx)
        {
            return div()
                .size_full()
                .flex()
                .flex_col()
                .child(viewport.flex_1().min_h(px(0.0)))
                .child(lens)
                .into_any_element();
        }
        viewport.into_any_element()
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
        -self.scroll.handle().offset().y
    }

    pub(in crate::view) fn list_scroll_handle(&self) -> gpui::UniformListScrollHandle {
        self.scroll.list.clone()
    }

    /// Scrolls so `top` is the first pixel shown.
    pub(in crate::view) fn scroll_to(&mut self, top: Pixels, cx: &mut Context<Self>) {
        let handle = self.scroll.handle();
        handle.set_offset(point(handle.offset().x, -top));
        cx.notify();
    }

    /// How many files the search has read, and whether it has read them all.
    pub(in crate::view) fn search_progress(&self) -> Option<(usize, bool)> {
        let search = self.search.as_ref()?;
        Some((search.counted_files(), self.search_scan_target().is_none()))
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

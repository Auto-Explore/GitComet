//! The merge tool: Local, an editable Result and Remote, each with its own
//! text, joined by the changes between them.
//!
//! [`MergeView`] shows a [`MergeDocument`] and owns how it looks: the panes,
//! where they are scrolled to, and which change is selected. Loading and
//! saving the file, drafts and menus stay with the
//! [`DiffRenderer`](super::DiffRenderer) that shows it.

mod align;
mod base;
#[cfg(feature = "benchmarks")]
mod benchmarks;
mod blame;
mod borders;
mod buttons;
mod cards;
mod changes;
mod clipboard;
mod difftastic;
mod excerpt;
mod folds;
mod header;
mod layout;
mod map;
mod navigation;
mod outline;
mod paint;
mod pane;
mod placement;
mod prepared;
mod regroup;
mod render;
mod scroll_map;
mod scrolling;
mod search;
mod selection;
mod simple;
mod syntax;
#[cfg(test)]
mod tests;
mod tints;
mod tones;
mod unmarked;

use super::marker_map::MarkerMap;
use crate::kit::TextInput;
use crate::kit::text_model::TextModelSnapshot;
use crate::theme::AppTheme;
use crate::view::DiffScrollSync;
use crate::view::conflict_resolver::document::{
    Folds, MarkerLines, MarkerStyle, MergeDocument, MergeInput, MergeSide, MergeState, ResultLines,
};
use crate::view::rows::{BlameLabelCache, DiffSyntaxLanguage, diff_syntax_language_for_path};
use align::Aligning;
use base::BaseCard;
pub(in crate::view) use base::NO_BASE;
#[cfg(feature = "benchmarks")]
pub use benchmarks::{MergeToolFixture, MergeToolMetrics};
use blame::{BlameColumn, SideBlame};
pub(in crate::view) use borders::Borders;
use cards::CardSizes;
use difftastic::Difftastic;
use excerpt::Excerpt;
use gitcomet_core::diff_engine::DiffEngine;
use gitcomet_core::domain::CommitId;
use gitcomet_core::merge::IgnoredDifferences;
use gpui::{
    AnyWindowHandle, App, Context, Entity, EventEmitter, FocusHandle, Pixels, Point, SharedString,
    Subscription, Window,
};
pub(in crate::view) use header::take_all_tooltip;
pub(in crate::view) use layout::MergeLayout;
use map::{ChangeMarks, PointedMark};
pub(in crate::view) use navigation::MergeStep;
pub(in crate::view) use outline::{ListedConflict, change_name};
use pane::MergePane;
pub(crate) use pane::Pane;
use placement::Placement;
pub(in crate::view) use prepared::PreparedMerge;
use rustc_hash::{FxHashMap, FxHashSet};
use scroll_map::PANES;
use scrolling::Scrolling;
pub(in crate::view) use search::{MergeMatch, MergeTexts};
use simple::BOTH_EDITS;
use simple::Simple;
pub(in crate::view) use simple::{MERGE_SIMPLE, SimpleCounts, merge_simple_label};
use std::cell::RefCell;
use std::ops::Range;
use std::path::Path;
use std::rc::Rc;
use std::sync::Arc;
pub(super) use tones::Tone;
use unmarked::Unmarked;

/// What the view tells the pane that shows it.
#[derive(Clone, Debug, PartialEq)]
pub(in crate::view) enum MergeEvent {
    /// The result or a decision is another one now.
    Changed,
    /// A right click in a pane asks for a menu at this place in the window. It
    /// selected the change there, if there is one.
    Menu {
        pane: Pane,
        change: Option<usize>,
        position: Point<Pixels>,
        window: AnyWindowHandle,
    },
    /// The button that closes the pane of the base was pressed.
    HideBasePane,
    /// Somebody moved a border between the panes.
    BordersMoved(Borders),
    /// The commit that some lines came with was clicked.
    ShowCommit(CommitId),
}

/// What the result says and what was decided, to tell one moment from another.
#[derive(Clone, Debug)]
pub(in crate::view) struct MergeVersion {
    text: TextModelSnapshot,
    decisions: Option<Arc<MergeState>>,
}

impl Eq for MergeVersion {}

impl PartialEq for MergeVersion {
    fn eq(&self, other: &Self) -> bool {
        let same_decisions = match (&self.decisions, &other.decisions) {
            (Some(own), Some(other)) => Arc::ptr_eq(own, other),
            (own, other) => own.is_none() && other.is_none(),
        };
        same_decisions && self.text == other.text
    }
}

/// How a side is called in its title: by the branch or commit it comes from
/// when that is known, with its role beside it.
#[derive(Clone, Debug, Default, Eq, PartialEq)]
pub(in crate::view) struct SideNames {
    pub(in crate::view) local: Option<SharedString>,
    pub(in crate::view) remote: Option<SharedString>,
}

impl SideNames {
    fn of(&self, side: MergeSide) -> Option<&SharedString> {
        match side {
            MergeSide::Local => self.local.as_ref(),
            MergeSide::Remote => self.remote.as_ref(),
        }
    }

    /// `None` for the versions that come from no branch or commit alone.
    pub(in crate::view::panes::diff) fn of_pane(&self, pane: Pane) -> Option<&SharedString> {
        match pane {
            Pane::Local => self.of(MergeSide::Local),
            Pane::Remote => self.of(MergeSide::Remote),
            Pane::Result | Pane::Base => None,
        }
    }
}

/// The whole text of a version. That of the result is only put together where
/// it is read, since it may be long.
pub(in crate::view::panes::diff) enum VersionText {
    Input(Arc<str>),
    Result(TextModelSnapshot),
}

impl VersionText {
    pub(in crate::view::panes::diff) fn into_shared(self) -> Arc<str> {
        match self {
            Self::Input(text) => text,
            Self::Result(text) => {
                let text = text.rope();
                text.text_for_range(0..text.len()).into()
            }
        }
    }
}

/// What a merge says, with the conflicts that are still open in it.
pub(in crate::view) struct MergeResult {
    document: MergeDocument,
    text: TextModelSnapshot,
}

impl MergeResult {
    pub(in crate::view) fn len(&self) -> usize {
        self.text.len()
    }

    pub(in crate::view) fn has_open_conflicts(&self) -> bool {
        self.document.open_conflict_count() > 0
    }

    pub(in crate::view) fn document(&self) -> &MergeDocument {
        &self.document
    }

    /// Whether the text holds markers of its own. [`MergeView::says_markers`]
    /// knows that from edit to edit, while this reads all of it.
    pub(in crate::view) fn says_markers(&self) -> bool {
        MarkerLines::of(&self.text.rope(), self.document.marker_size()).mark_a_conflict()
    }

    /// The result as it is saved, with markers around the open conflicts. This
    /// takes a while for a long one.
    pub(in crate::view) fn text_with_markers(&self, style: &MarkerStyle) -> String {
        self.document.text_with_markers(&self.text.rope(), style)
    }
}

/// How the merge is shown. The pane that shows it follows the settings and
/// the window, and passes them on before every frame.
#[derive(Clone, Copy, Debug, PartialEq)]
pub(in crate::view) struct MergeDisplay {
    pub(in crate::view) theme: AppTheme,
    pub(in crate::view) width: Pixels,
    pub(in crate::view) line_numbers: bool,
    pub(in crate::view) tab_size: usize,
    /// Go on to the next conflict once one is decided.
    pub(in crate::view) auto_advance: bool,
    /// Show the base in a pane of its own, if there is one.
    pub(in crate::view) base_pane: bool,
    /// How to arrange the panes. `None` does what fits the width.
    pub(in crate::view) layout: Option<MergeLayout>,
    /// Hide the lines that no side changed, but for some beside every change.
    pub(in crate::view) collapse_unchanged: bool,
    /// What to leave out of the marks of changes.
    pub(in crate::view) ignored: IgnoredDifferences,
    /// What says which words of a change are new.
    pub(in crate::view) engine: DiffEngine,
    /// Mark spaces, tabs and the ends of lines.
    pub(in crate::view) reveal_whitespace: bool,
    /// Go on below where a line has no more room.
    pub(in crate::view) word_wrap: bool,
    /// Which way the panes scroll together.
    pub(in crate::view) scroll_sync: DiffScrollSync,
    /// Where the borders between the panes are.
    pub(in crate::view) borders: Borders,
    /// Say who wrote the lines of the sides.
    pub(in crate::view) blame: bool,
    /// Whether there is a history to show their commits in.
    pub(in crate::view) has_history: bool,
}

pub(in crate::view) struct MergeView {
    document: Option<MergeDocument>,
    /// The decisions kept with the result's text, to tell an undo in the
    /// editor from something typed.
    recorded: Option<Arc<MergeState>>,
    panes: [MergePane; PANES],
    path: Arc<Path>,
    language: Option<DiffSyntaxLanguage>,
    names: SideNames,
    theme: AppTheme,
    display: Option<MergeDisplay>,
    /// How the panes are arranged now.
    layout: MergeLayout,
    /// The border between them that is being moved.
    dragged: Option<borders::Drag>,
    /// Who wrote the lines of each side.
    blames: [SideBlame; 2],
    blame_column: BlameColumn,
    blame_labels: RefCell<BlameLabelCache>,
    /// The change that keys and the toolbar act on.
    selected: Option<usize>,
    /// Where the caret of the result is, to tell when somebody moves it.
    caret: usize,
    /// The change under the pointer.
    hovered: Option<usize>,
    /// The mark on the map that the pointer is at.
    pointed_mark: Option<PointedMark>,
    base_card: Option<BaseCard>,
    /// The cards that have the base in them although others have not, or the
    /// other way round.
    toggled_bases: FxHashSet<usize>,
    /// The texts of the cards, by the change and by where they are from.
    excerpts: FxHashMap<(usize, MergeInput), Excerpt>,
    /// How many rows the texts on cards wrap to, of those that were laid out.
    rows_on_cards: FxHashMap<(usize, MergeInput), usize>,
    /// Texts of cards that are closed now, one of which may have the keyboard.
    left_focus: Vec<FocusHandle>,
    unmarked: Unmarked,
    difftastic: Difftastic,
    /// The conflicts that need no choice between the sides.
    simple: Simple,
    /// Lines that are being put beside others by hand.
    aligning: Option<Aligning>,
    /// The unchanged lines that every pane hides.
    folds: Folds,
    /// Which gap of the result's editor each fold is.
    fold_gaps: Vec<usize>,
    scrolling: Scrolling,
    search: search::ShownSearch,
    placement: Placement,
    /// What the lines and the cards are placed for.
    card_sizes: CardSizes,
    map: Rc<MarkerMap<Self>>,
    marks: ChangeMarks,
    /// The pane `marks` measures.
    marked_pane: Pane,
    /// Raised with everything that can move a line or a change.
    revision: u64,
    /// What the result says that reads like conflict markers.
    marker_lines: MarkerLines,
    /// Where the changes are in the result.
    result_lines: ResultLines,
    #[cfg(test)]
    parse_without_budget: bool,
    _result_changes: Subscription,
}

impl EventEmitter<MergeEvent> for MergeView {}

impl MergeView {
    pub(in crate::view) fn new(theme: AppTheme, cx: &mut Context<Self>) -> Self {
        let panes = Pane::ALL.map(|pane| MergePane::new(pane, cx));
        let result_changes = cx.observe(
            &panes[Pane::Result.index()].input,
            Self::result_input_notified,
        );
        Self {
            document: None,
            recorded: None,
            panes,
            path: Path::new("").into(),
            language: None,
            names: SideNames::default(),
            theme,
            display: None,
            layout: MergeLayout::default(),
            dragged: None,
            blames: Default::default(),
            blame_column: BlameColumn::default(),
            blame_labels: RefCell::default(),
            selected: None,
            caret: 0,
            hovered: None,
            pointed_mark: None,
            base_card: None,
            toggled_bases: FxHashSet::default(),
            excerpts: FxHashMap::default(),
            rows_on_cards: FxHashMap::default(),
            left_focus: Vec::new(),
            unmarked: Unmarked::default(),
            difftastic: Difftastic::default(),
            simple: Simple::default(),
            aligning: None,
            folds: Folds::default(),
            fold_gaps: Vec::new(),
            scrolling: Scrolling::default(),
            search: Default::default(),
            placement: Placement::default(),
            card_sizes: CardSizes::default(),
            map: Rc::new(MarkerMap::new(cx.weak_entity(), ())),
            marks: ChangeMarks::default(),
            marked_pane: Pane::Result,
            revision: 0,
            marker_lines: MarkerLines::default(),
            result_lines: ResultLines::default(),
            #[cfg(test)]
            parse_without_budget: false,
            _result_changes: result_changes,
        }
    }

    pub(in crate::view) fn document(&self) -> Option<&MergeDocument> {
        self.document.as_ref()
    }

    /// The editor of a pane.
    pub(in crate::view) fn input(&self, pane: Pane) -> &Entity<TextInput> {
        &self.panes[pane.index()].input
    }

    /// What a version says. `None` without a merge, and for the base of a file
    /// that both sides added.
    pub(in crate::view::panes::diff) fn text_of(
        &self,
        pane: Pane,
        cx: &App,
    ) -> Option<VersionText> {
        let document = self.document.as_ref()?;
        Some(match pane.input() {
            Some(input) => {
                let text = document.inputs().text(input)?.text();
                VersionText::Input(Arc::clone(text))
            }
            None => VersionText::Result(self.input(pane).read(cx).text_snapshot()),
        })
    }

    /// The lines of a change in one of the versions. Empty, above the line it
    /// stands before, where the change has no text.
    pub(in crate::view::panes::diff) fn lines_of_change(
        &self,
        index: usize,
        pane: Pane,
        cx: &App,
    ) -> Option<Range<usize>> {
        let document = self.document.as_ref()?;
        match pane.input() {
            Some(input) => Some(document.change(index)?.lines(input).clone()),
            None => {
                let result = self.input(pane).read(cx).text_snapshot().rope();
                document.result_lines(index, &result)
            }
        }
    }

    /// The result as it is now, and everything that was decided.
    pub(in crate::view) fn version(&self, cx: &App) -> MergeVersion {
        MergeVersion {
            text: self.input(Pane::Result).read(cx).text_snapshot(),
            decisions: self.recorded.clone(),
        }
    }

    /// The result as it is now, to be written into a file.
    pub(in crate::view) fn result(&self, cx: &App) -> Option<MergeResult> {
        Some(MergeResult {
            document: self.document.clone()?,
            text: self.input(Pane::Result).read(cx).text_snapshot(),
        })
    }

    /// Whether the result holds conflict markers of its own, beside those that
    /// stand for the open conflicts.
    pub(in crate::view) fn says_markers(&self) -> bool {
        self.marker_lines.mark_a_conflict()
    }

    /// As if edits had not been followed.
    #[cfg(test)]
    pub(in crate::view) fn forget_marker_lines(&mut self) {
        self.marker_lines = MarkerLines::default();
    }

    /// Show the merge of the file at `path`.
    pub(in crate::view) fn open(
        &mut self,
        merge: PreparedMerge,
        path: &Path,
        cx: &mut Context<Self>,
    ) {
        self.selected = merge.document.next_open_conflict(None);
        self.scrolling = Scrolling::default();
        self.search = Default::default();
        self.scrolling.aim.reveal = self.selected;
        for pane in &self.panes {
            pane.scroll.set_offset(Point::default());
        }
        self.show(merge, path, cx);
    }

    /// Show the open merge made anew: once all of its texts are loaded, or
    /// when its file changed. The selected conflict, the caret and the place in
    /// the file stay.
    pub(in crate::view) fn replace(
        &mut self,
        merge: PreparedMerge,
        path: &Path,
        cx: &mut Context<Self>,
    ) {
        let Some(kept) = self.kept_in(&merge, cx) else {
            return self.open(merge, path, cx);
        };
        let first_open = merge.document.next_open_conflict(None);
        self.selected = kept.conflict.or(first_open);
        self.scrolling.aim.anchors = Default::default();
        self.scrolling.aim.anchors[Pane::Result.index()] = kept.anchor;
        // The first one is not on screen yet when the texts are quick to load.
        self.scrolling.aim.reveal = self.scrolling.aim.reveal.and(self.selected);
        self.show(merge, path, cx);
        if let Some(caret) = kept.caret {
            self.put_caret_at(caret, cx);
        }
    }

    /// Go back to how the merge started, as one step to undo.
    pub(in crate::view) fn start_over(
        &mut self,
        document: MergeDocument,
        result: String,
        cx: &mut Context<Self>,
    ) {
        if !self.has_texts_of(&document) {
            // The undo steps are about other texts.
            let tab_size = self.display.map_or(1, |display| display.tab_size);
            let merge = PreparedMerge::new(document, &result, None, tab_size);
            let path = Arc::clone(&self.path);
            return self.replace(merge, &path, cx);
        }
        self.aligning = None;
        self.change_into(document, result, cx);
        let first = self
            .document
            .as_ref()
            .and_then(|document| document.next_open_conflict(None));
        if let Some(first) = first {
            self.show_change(first, cx);
        }
    }

    /// Whether `document` merges the texts that are open already.
    fn has_texts_of(&self, document: &MergeDocument) -> bool {
        let own = self.document.as_ref();
        own.is_some_and(|own| own.inputs() == document.inputs())
    }

    fn show(&mut self, merge: PreparedMerge, path: &Path, cx: &mut Context<Self>) {
        let PreparedMerge {
            document,
            texts,
            marker_lines,
            result_lines,
            ..
        } = merge;
        let line_ending = document.inputs().line_ending();
        let display = self.display;
        for (pane, text) in Pane::ALL.into_iter().zip(texts) {
            self.panes[pane.index()].input.update(cx, |input, cx| {
                if pane == Pane::Result {
                    // The same text again would keep the undo steps of the
                    // merge before this one.
                    input.set_text("", cx);
                    input.set_line_ending(line_ending);
                }
                input.set_prepared_text(text, cx);
                if let Some(display) = display {
                    // It may be another one since the text was read.
                    input.set_tab_size(display.tab_size, cx);
                }
                input.drain_recent_utf8_edit_deltas();
                input.set_caret(0, cx);
            });
        }
        self.caret = 0;
        // They are about the changes of the merge before.
        self.hovered = None;
        self.drop_base_card(cx);
        self.toggled_bases.clear();
        let excerpts = std::mem::take(&mut self.excerpts);
        self.drop_excerpts(excerpts.into_values(), cx);
        self.rows_on_cards.clear();
        self.aligning = None;
        if !self.has_texts_of(&document) {
            self.folds.clear();
            self.scrolling.aim.level = true;
        }
        self.document = Some(document);
        self.marker_lines = marker_lines;
        self.result_lines = result_lines;
        self.find_simple(cx);
        self.path = path.into();
        self.language = diff_syntax_language_for_path(path);
        self.put_caret_at_selected(cx);
        self.record_state(cx);
        self.lines_moved(cx);
        self.recolour(cx);
        self.sync_difftastic(cx);
        cx.emit(MergeEvent::Changed);
        cx.notify();
    }

    pub(in crate::view) fn set_names(&mut self, names: SideNames, cx: &mut Context<Self>) {
        if self.names != names {
            self.names = names;
            cx.notify();
        }
    }

    /// Follow the settings and the size of the window.
    pub(in crate::view) fn show_as(&mut self, display: MergeDisplay, cx: &mut Context<Self>) {
        let previous = self.display.replace(display);
        if previous == Some(display) {
            return;
        }
        self.dress_editors(cx);
        if self.theme != display.theme {
            self.theme = display.theme;
            self.recolour(cx);
        }
        let had = |option: fn(MergeDisplay) -> bool| previous.is_some_and(option);
        if had(|display| display.base_pane) != display.base_pane {
            self.panes_rearranged(cx);
        }
        if had(|display| display.collapse_unchanged) != display.collapse_unchanged
            || had(|display| display.word_wrap) != display.word_wrap
        {
            self.keep_place();
            self.lines_moved(cx);
        }
        let ignored = previous.map(|previous| previous.ignored);
        if ignored.unwrap_or_default() != display.ignored {
            self.lines_moved(cx);
            self.recolour_words(cx);
        }
        self.sync_difftastic(cx);
        cx.notify();
    }

    /// Every editor there is: of the panes and of the cards.
    fn editors(&self) -> impl Iterator<Item = &Entity<TextInput>> {
        let base = self.base_card.as_ref().and_then(BaseCard::input);
        let excerpts = self.excerpts.values().map(|excerpt| &excerpt.input);
        let panes = self.panes.iter().map(|pane| &pane.input);
        panes.chain(base).chain(excerpts)
    }

    /// Show the text of every editor as people want it.
    fn dress_editors(&self, cx: &mut Context<Self>) {
        for input in self.editors() {
            self.dress(input, cx);
        }
    }

    fn dress(&self, input: &Entity<TextInput>, cx: &mut Context<Self>) {
        let line_height = self.line_height(cx);
        let display = self.display;
        input.update(cx, |input, cx| {
            input.set_line_height(Some(line_height), cx);
            if let Some(display) = display {
                input.set_tab_size(display.tab_size, cx);
                input.set_reveal_whitespace(display.reveal_whitespace, cx);
                input.set_soft_wrap(display.word_wrap, cx);
            }
        });
    }

    fn wraps(&self) -> bool {
        self.display.is_some_and(|display| display.word_wrap)
    }

    /// Follow the font size, the density and the width, which the heights
    /// depend on.
    fn follow_sizes(&mut self, window: &Window, cx: &mut Context<Self>) {
        let sizes = self.measure_cards(window, cx);
        let previous = std::mem::replace(&mut self.card_sizes, sizes);
        if previous.line != sizes.line {
            self.dress_editors(cx);
        }
        if previous != sizes {
            // Most texts near the view keep their rows, as in a window that is
            // being resized.
            let excerpts = &self.excerpts;
            self.rows_on_cards
                .retain(|text, _| excerpts.contains_key(text));
            self.lines_moved(cx);
        }
        for row in self.pane_rows() {
            let margin = self.wrap_margin(row, cx);
            for &pane in row.panes {
                let input = self.input(pane).clone();
                input.update(cx, |input, cx| input.set_wrap_margin(margin, cx));
            }
        }
    }

    fn advances(&self) -> bool {
        self.display.is_none_or(|display| display.auto_advance)
    }
}

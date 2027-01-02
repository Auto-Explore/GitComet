//! Hosted panes: diff panes and file lists an extension creates and mounts in
//! its own views. Each is independently owned: changing, cancelling, or
//! dropping one leaves every other pane and History as they were.
//!
//! A pane lives while its handle or its mounted view does; dropping both
//! closes its session and cancels its work.
//!
//! File-line features (selection, reveal, decoration, blame, and gutter
//! actions) require a single-file target or a snapshot. Whole-commit and
//! whole-comparison patches display and search all files; their repeated
//! line numbers cannot be addressed by the side/line API.
//!
//! A pane decorates each file it shows with what its owner's
//! [`DiffPaneOptions::file_decor`] gives for that file ([`DiffFileDecor`]):
//! annotations, insets, hosted views, row decorations, the gutter and
//! annotation clicks, and the selection and context actions. The pane asks
//! when it opens the file, or loads a stacked file, outside any draw and
//! outside the owner's own update, and holds the answer while it keeps the
//! file. When it lets go (the pane retargeted, a new snapshot, the target
//! closed, a stacked file scrolled out of memory or out of the list, the
//! list let go of, the pane dropped) it sends
//! [`DiffPaneEvent::FileReleased`]. [`DiffPane::refresh_file`] asks again
//! for a file the pane holds and replaces its decoration in place: a hosted
//! view whose entity is in the new decoration keeps its state, size and
//! focus, and no `FileReleased` is sent.
//!
//! A repository pane given a file list ([`DiffPane::set_file_list`]) shows
//! every file of that list in one scroller while the user's "Scroll through
//! all files" setting is on, the one setting History's diff follows too. The
//! stack follows the list as the user sees it: its sort, layout, groups,
//! filter and chips, with the files inside collapsed groups and directories.
//! While it does, the pane's target is the viewed file:
//!
//! - [`DiffPane::target`] is the viewed file. Scrolling or stepping into
//!   another file sends [`DiffPaneEvent::FileViewed`] and moves the list's
//!   selection without running its [`FileSelected`] callback.
//! - [`DiffPane::set_target`] scrolls to the named file and echoes
//!   [`DiffPaneEvent::TargetChanged`]; naming the viewed file does neither.
//!   [`DiffPaneEvent::Loaded`] follows once that file has loaded.
//! - [`DiffPane::reveal`] and [`DiffPane::restore_scroll_anchor`] land in the
//!   viewed file once it has loaded, and [`DiffPane::selection`],
//!   [`DiffPane::selected_text`], [`DiffPane::text_for_range`] and
//!   [`DiffPane::scroll_anchor`] read it. A selection made in another file
//!   makes that file the viewed one before
//!   [`DiffPaneEvent::SelectionChanged`] reports it.
//! - Each stacked file is decorated as a file of its own, from the
//!   decoration given for it, and sends [`DiffPaneEvent::ChangeStops`] for
//!   itself once it is drawn. The selection actions shown are the viewed
//!   file's. A stacked file draws its block and end-of-line views but not
//!   its [`DiffPlacement::Over`] views, and its annotations show beside
//!   their rows but not on the scrollbar.
//! - [`DiffPane::selected_bytes`] and [`DiffPane::search_matches`] belong to
//!   the pane's single file and are not answered for the stacked files.
//! - Staging follows the pane's [`DiffPanePolicy`]; no stacked file offers
//!   Edit.
//!
//! Turning the setting off, or taking the list away, shows the viewed file
//! alone again.

use gitcomet_core::domain::{CommitFileChange, DiffTarget};
use gitcomet_core::text_format::TextEncoding;
use gitcomet_state::diff_session::ChangeSource;
use gitcomet_ui_kit::gpui::{
    AnyView, App, AsEntityId as _, Entity, Hsla, Render, SharedString, Subscription,
};
use std::collections::BTreeMap;
use std::path::{Path, PathBuf};
use std::rc::Rc;
use std::sync::Arc;

/// Which side of a file a line belongs to.
#[derive(Clone, Copy, Debug, Eq, PartialEq, Hash, PartialOrd, Ord)]
pub enum DiffLineSide {
    Old,
    New,
}

/// Lines `start..=end` (1-based) on one side of the file. Selections and
/// reveal anchors are file lines, never display rows, so they survive layout
/// and wrapping changes.
#[derive(Clone, Copy, Debug, Eq, PartialEq, Hash)]
pub struct DiffLineRange {
    pub side: DiffLineSide,
    pub start: u32,
    pub end: u32,
}

impl DiffLineRange {
    pub fn contains(&self, side: DiffLineSide, line: u32) -> bool {
        self.side == side && (self.start..=self.end).contains(&line)
    }
}

/// What a pane lets the user do. The pane checks it in its handlers, not
/// only when drawing controls.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
#[non_exhaustive]
pub struct DiffPanePolicy {
    pub close_button: bool,
    pub escape_clears_target: bool,
    pub allow_edit: bool,
    pub allow_stage: bool,
    pub allow_annotate: bool,
    pub file_navigation: bool,
    /// Clicking a line's gutter or annotation runs the pane's action.
    pub line_action: bool,
    pub select_lines: bool,
    pub search: bool,
    pub line_numbers: bool,
    /// Shows blame for the newer side, or the previous revision of a deleted file.
    pub blame: bool,
    /// Names the diff engine above the diff. Off, the name alone is not
    /// shown; a notice that explains a fallback or offers an action still is.
    pub engine_label: bool,
    /// Lines under the pane's header and under its engine notice.
    pub header_divider: bool,
}

impl Default for DiffPanePolicy {
    fn default() -> Self {
        Self {
            close_button: true,
            escape_clears_target: true,
            allow_edit: true,
            allow_stage: true,
            allow_annotate: true,
            file_navigation: true,
            line_action: true,
            select_lines: true,
            search: true,
            line_numbers: true,
            blame: false,
            engine_label: true,
            header_divider: true,
        }
    }
}

impl DiffPanePolicy {
    /// A pane that only shows the diff.
    pub fn read_only() -> Self {
        Self {
            close_button: false,
            escape_clears_target: false,
            allow_edit: false,
            allow_stage: false,
            allow_annotate: false,
            file_navigation: false,
            line_action: false,
            select_lines: false,
            search: false,
            ..Self::default()
        }
    }

    pub fn with_blame(mut self, blame: bool) -> Self {
        self.blame = blame;
        self
    }
}

/// Row backgrounds; `None` keeps the theme's.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
#[non_exhaustive]
pub struct DiffRowStyle {
    pub added_background: Option<Hsla>,
    pub removed_background: Option<Hsla>,
    pub context_background: Option<Hsla>,
}

impl DiffRowStyle {
    pub fn with_added_background(mut self, color: Hsla) -> Self {
        self.added_background = Some(color);
        self
    }

    pub fn with_removed_background(mut self, color: Hsla) -> Self {
        self.removed_background = Some(color);
        self
    }
}

/// A decoration on one line: a gutter mark and/or a tint over the row.
#[derive(Clone, Debug, Default, PartialEq)]
#[non_exhaustive]
pub struct DiffRowDecor {
    pub gutter: Option<SharedString>,
    pub tint: Option<Hsla>,
}

impl DiffRowDecor {
    pub fn gutter(mark: impl Into<SharedString>) -> Self {
        Self {
            gutter: Some(mark.into()),
            tint: None,
        }
    }

    pub fn with_tint(mut self, tint: Hsla) -> Self {
        self.tint = Some(tint);
        self
    }
}

/// Decorations by file line. Asked only for the rows being drawn.
pub type DiffRowDecorProvider = Rc<dyn Fn(DiffLineSide, u32) -> Option<DiffRowDecor>>;

/// A mark on one file line, drawn beside the row and on the scrollbar: its
/// glyph in its colour, or the colour alone filling the lane. The label is
/// its tooltip.
#[derive(Clone, Debug, PartialEq)]
#[non_exhaustive]
pub struct DiffAnnotation {
    pub color: Hsla,
    pub label: Option<SharedString>,
    pub glyph: Option<DiffGlyph>,
}

/// What a diff annotation draws in the lane beside its row.
#[derive(Clone, Debug, PartialEq, Eq, Hash)]
#[non_exhaustive]
pub enum DiffGlyph {
    /// A row glyph, as file lists and History draw it.
    Row(crate::RowGlyph),
    /// The people behind the mark, by name or login, most relevant first,
    /// as initials in the diff's comment column: the first two in their own
    /// colours, the rest as "+k". An empty list draws nothing and reserves
    /// no column; `with_people` never makes one.
    People(Arc<[SharedString]>),
}

impl DiffAnnotation {
    pub fn new(color: Hsla) -> Self {
        Self {
            color,
            label: None,
            glyph: None,
        }
    }

    pub fn with_label(mut self, label: impl Into<SharedString>) -> Self {
        self.label = Some(label.into());
        self
    }

    pub fn with_glyph(mut self, glyph: crate::RowGlyph) -> Self {
        self.glyph = Some(DiffGlyph::Row(glyph));
        self
    }

    /// Shows the people behind the mark as its glyph; with nobody, the glyph
    /// stays as it was.
    pub fn with_people(
        mut self,
        people: impl IntoIterator<Item = impl Into<SharedString>>,
    ) -> Self {
        let people: Arc<[SharedString]> = people.into_iter().map(Into::into).collect();
        if !people.is_empty() {
            self.glyph = Some(DiffGlyph::People(people));
        }
        self
    }
}

/// Annotations indexed by file line and replaced whole. A pane looks up
/// only the rows it draws and places scrollbar markers once per change,
/// never per frame.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct DiffAnnotations {
    lines: BTreeMap<(DiffLineSide, u32), DiffAnnotation>,
}

impl DiffAnnotations {
    pub fn new() -> Self {
        Self::default()
    }

    pub fn insert(&mut self, side: DiffLineSide, line: u32, annotation: DiffAnnotation) {
        self.lines.insert((side, line), annotation);
    }

    pub fn with(mut self, side: DiffLineSide, line: u32, annotation: DiffAnnotation) -> Self {
        self.insert(side, line, annotation);
        self
    }

    pub fn get(&self, side: DiffLineSide, line: u32) -> Option<&DiffAnnotation> {
        self.lines.get(&(side, line))
    }

    pub fn len(&self) -> usize {
        self.lines.len()
    }

    pub fn is_empty(&self) -> bool {
        self.lines.is_empty()
    }

    pub fn iter(&self) -> impl Iterator<Item = (DiffLineSide, u32, &DiffAnnotation)> {
        self.lines
            .iter()
            .map(|((side, line), annotation)| (*side, *line, annotation))
    }
}

/// One entry of a pane's legend: what a colour means.
#[derive(Clone, Debug, PartialEq)]
pub struct DiffLegendItem {
    pub label: SharedString,
    pub color: Hsla,
}

impl DiffLegendItem {
    pub fn new(label: impl Into<SharedString>, color: Hsla) -> Self {
        Self {
            label: label.into(),
            color,
        }
    }
}

/// Runs when the user clicks a line's gutter.
pub type DiffGutterAction = Rc<dyn Fn(DiffLineSide, u32, &mut App)>;

/// Runs a selection action on the selected lines.
pub type DiffSelectionRun = Rc<dyn Fn(DiffLineRange, &mut App)>;

/// A button shown while lines are selected; `run` gets the selection.
#[derive(Clone)]
pub struct DiffSelectionAction {
    pub label: SharedString,
    pub run: DiffSelectionRun,
}

impl DiffSelectionAction {
    pub fn new(
        label: impl Into<SharedString>,
        run: impl Fn(DiffLineRange, &mut App) + 'static,
    ) -> Self {
        Self {
            label: label.into(),
            run: Rc::new(run),
        }
    }
}

/// Rows shown after a file line that are not part of the file, such as a
/// review comment. Search, selection, copy, and reveal skip them.
#[derive(Clone, Debug, PartialEq)]
#[non_exhaustive]
pub struct DiffInset {
    pub side: DiffLineSide,
    pub line: u32,
    pub lines: Vec<SharedString>,
    /// The text colour; the theme's secondary text by default.
    pub color: Option<Hsla>,
    /// Runs when the user clicks one of the inset's rows.
    pub on_click: Option<crate::HostedAction>,
}

impl DiffInset {
    pub fn new(
        side: DiffLineSide,
        line: u32,
        lines: impl IntoIterator<Item = SharedString>,
    ) -> Self {
        Self {
            side,
            line,
            lines: lines.into_iter().collect(),
            color: None,
            on_click: None,
        }
    }

    pub fn with_color(mut self, color: Hsla) -> Self {
        self.color = Some(color);
        self
    }

    pub fn with_action(mut self, action: crate::HostedAction) -> Self {
        self.on_click = Some(action);
        self
    }
}

/// A view of the extension's own in a diff pane, at a line on one side; in a
/// split it draws in that side's column only. Its entity is what identifies
/// it: a pane shows an entity once, and keeps its state and measured size
/// across replacements.
///
/// The pane measures the view before it first draws it, and again when the
/// view notifies or when the text style or the row height changes; a block
/// or over view also when its column's width does, and a start-aligned over
/// view when the text start moves. `render` may so run twice in a frame, once
/// to measure and once to draw, and must have no side effects. A view whose
/// height follows a child view's should notify along with it. The view keeps
/// its own state while it is scrolled away. Its mouse presses are its own,
/// and the diff's shortcuts stand aside while it holds focus.
#[derive(Clone)]
pub struct DiffHostedView {
    anchor: DiffScrollAnchor,
    placement: DiffPlacement,
    view: AnyView,
    observe: ObserveView,
}

/// Where a [`DiffHostedView`] shows beside its anchor's line.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum DiffPlacement {
    /// Between lines, after its anchor's line. The pane reserves whole rows
    /// for it, as many as its height needs, after the line's insets, and holds
    /// it against sideways scrolling.
    Block,
    /// After the line's text, on the line's own row: the pane reserves no
    /// rows for it. It is measured at its natural width, centred on the row
    /// and clipped to its height, and scrolls sideways with the text. A
    /// wrapped line shows it on its last row, clipped there when the row is
    /// nearly full rather than given a row of its own. Views after the same
    /// line sit side by side in order.
    EndOfLine,
    /// Over the text beside the line: the pane reserves no rows for it. Its
    /// top is at the line's bottom, the bottom of its last row for a wrapped
    /// line, and it lines up with `align`'s edge of its column; it moves
    /// above the line when it would run past the pane's bottom, and stays
    /// below when it fits neither way. It is measured at its natural width,
    /// lined up with the start up to the room from the text start to the
    /// column's end, with the end up to the column's width. It holds still
    /// against sideways scrolling and is clipped to its column, over the rows
    /// and block views but under menus. Views over the same line overlap.
    Over { align: DiffAlign },
}

/// The edge of its column a [`DiffPlacement::Over`] view lines up with.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum DiffAlign {
    /// Where the column's text starts.
    Start,
    /// The column's end, short of its scrollbar.
    End,
}

/// Subscribes a callback to a view's notifies, without its type.
type ObserveView = Rc<dyn Fn(Box<dyn FnMut(&mut App)>, &mut App) -> Subscription>;

impl DiffHostedView {
    /// A view between lines, after `anchor`'s line.
    pub fn block<V: Render>(anchor: DiffScrollAnchor, view: Entity<V>) -> Self {
        Self::new(anchor, DiffPlacement::Block, view)
    }

    /// A view after the text of `anchor`'s line.
    pub fn end_of_line<V: Render>(anchor: DiffScrollAnchor, view: Entity<V>) -> Self {
        Self::new(anchor, DiffPlacement::EndOfLine, view)
    }

    /// A view over the text beside `anchor`'s line, lined up with `align`.
    pub fn over<V: Render>(anchor: DiffScrollAnchor, align: DiffAlign, view: Entity<V>) -> Self {
        Self::new(anchor, DiffPlacement::Over { align }, view)
    }

    fn new<V: Render>(anchor: DiffScrollAnchor, placement: DiffPlacement, view: Entity<V>) -> Self {
        let observed = view.downgrade();
        Self {
            anchor,
            placement,
            view: view.into(),
            observe: Rc::new(move |mut on_notify, cx| match observed.upgrade() {
                Some(view) => cx.observe(&view, move |_, cx| on_notify(cx)),
                None => Subscription::new(|| {}),
            }),
        }
    }

    pub fn placement(&self) -> DiffPlacement {
        self.placement
    }

    /// The line the view shows at.
    pub fn anchor(&self) -> DiffScrollAnchor {
        self.anchor
    }

    pub fn view(&self) -> &AnyView {
        &self.view
    }

    /// Runs `on_notify` whenever the view notifies, for as long as the
    /// subscription is kept.
    #[doc(hidden)]
    pub fn observe(&self, on_notify: impl FnMut(&mut App) + 'static, cx: &mut App) -> Subscription {
        (self.observe)(Box::new(on_notify), cx)
    }
}

impl std::fmt::Debug for DiffHostedView {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("DiffHostedView")
            .field("anchor", &self.anchor)
            .field("placement", &self.placement)
            .field("view", &self.view.entity_id())
            .finish()
    }
}

/// The presentation of the two sides; changing it preserves file-line anchors.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
#[non_exhaustive]
pub enum DiffLayout {
    /// The user's own choice in Global Settings > Diff, as History's diff shows it.
    /// The pane's toolbar can still switch it.
    #[default]
    Preferred,
    Inline,
    Split,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct DiffScrollAnchor {
    pub side: DiffLineSide,
    pub line: u32,
}

#[derive(Clone, Debug, PartialEq, Eq)]
#[non_exhaustive]
pub enum DiffPaneEvent {
    SelectionChanged(Option<DiffLineRange>),
    /// The echo of [`DiffPane::set_target`], or `None` once the pane's own
    /// file is closed.
    TargetChanged(Option<DiffTarget>),
    /// The user scrolled or stepped to another file of the list the pane
    /// follows ([`DiffPane::set_file_list`]). Never sent for
    /// [`DiffPane::set_target`].
    FileViewed(DiffTarget),
    Loaded,
    Error(SharedString),
    /// A file's change stops, once its rows are built and drawn, and again
    /// whenever their number or the one the cursor is on changes: the shown
    /// target's, or each stacked file's while the pane streams a list.
    /// Failed diff loads and snapshot panes send no change stops.
    ChangeStops(DiffChangeStops),
    /// The pane let go of the decoration it was given for this file, as the
    /// module documentation describes. Never sent for
    /// [`DiffPane::refresh_file`].
    FileReleased(DiffFile),
}

/// A file a pane decorates: a repository pane's target or a stacked file of
/// the list it streams, or a snapshot pane's one file.
#[derive(Clone, Debug, PartialEq, Eq)]
#[non_exhaustive]
pub enum DiffFile {
    Target(DiffTarget),
    Snapshot,
}

/// Everything one file's decoration has. Build with
/// `..DiffFileDecor::default()`; fields are added over time. The handlers
/// capture the file they were made for.
#[derive(Clone, Default)]
pub struct DiffFileDecor {
    pub annotations: Arc<DiffAnnotations>,
    /// Each shows after its line on its side.
    pub insets: Vec<DiffInset>,
    /// The extension's own views; an entity shows once, at its first place.
    pub views: Vec<DiffHostedView>,
    pub row_decor: Option<DiffRowDecorProvider>,
    pub on_gutter_click: Option<DiffGutterAction>,
    /// Runs instead of `on_gutter_click` when the user clicks a line's
    /// annotation. Both need [`DiffPanePolicy::line_action`].
    pub on_annotation_click: Option<DiffGutterAction>,
    pub selection_actions: Vec<DiffSelectionAction>,
    pub context_actions: Vec<DiffSelectionAction>,
}

/// Gives a file's decoration. It may make entities, and is never called
/// while a pane draws or while the owner is being updated.
pub type DiffFileDecorProvider = Rc<dyn Fn(&DiffFile, &mut App) -> DiffFileDecor>;

/// How the host draws a [`DiffHeaderButton`], from its theme.
#[derive(Clone, Copy, Debug, Default, Eq, PartialEq)]
pub enum DiffHeaderButtonStyle {
    /// Quiet, like the heading's own controls.
    #[default]
    Plain,
    /// The accent colour, for the heading's main action.
    Accent,
    /// A filled ground, for a state that is on.
    Selected,
    /// The danger colours, for an action that destroys something.
    Danger,
}

/// An action on the file named in a stream heading. The action's label
/// provides its tooltip and invoking it leaves the viewed file in place.
/// Use [`Self::with_label`] to show text beside the icon when space permits.
#[derive(Clone)]
#[non_exhaustive]
pub struct DiffHeaderButton {
    /// The owner's name for the button, unique within one heading. It keeps
    /// focus and a press on the same button while the list around it changes.
    pub id: SharedString,
    pub icon: &'static str,
    pub action: crate::HostedAction,
    pub label: Option<SharedString>,
    pub style: DiffHeaderButtonStyle,
    /// Why the button cannot run now; its tooltip while it is set.
    pub disabled_reason: Option<SharedString>,
}

impl DiffHeaderButton {
    pub fn new(
        id: impl Into<SharedString>,
        icon: &'static str,
        action: crate::HostedAction,
    ) -> Self {
        Self {
            id: id.into(),
            icon,
            action,
            label: None,
            style: DiffHeaderButtonStyle::Plain,
            disabled_reason: None,
        }
    }

    /// The icon and text form a single click target. A narrow heading or a
    /// blank label leaves just the icon, with the original action tooltip.
    pub fn with_label(mut self, label: impl Into<SharedString>) -> Self {
        let label = label.into();
        self.label = (!label.trim().is_empty()).then_some(label);
        self
    }

    pub fn with_style(mut self, style: DiffHeaderButtonStyle) -> Self {
        self.style = style;
        self
    }

    /// Disables the button while `reason` is given, and shows the reason
    /// as its tooltip.
    pub fn disabled_reason(mut self, reason: Option<impl Into<SharedString>>) -> Self {
        self.disabled_reason = reason.map(Into::into);
        debug_assert!(
            self.disabled_reason
                .as_ref()
                .is_none_or(|reason| !reason.trim().is_empty()),
            "a disabled action needs a reason to show"
        );
        self
    }
}

/// One entry after a stream heading's path.
#[derive(Clone)]
pub enum DiffHeaderItem {
    /// The owner's own button.
    Button(DiffHeaderButton),
    /// The host's view toggles, or its View menu in a narrow heading.
    ViewControls,
    /// The host's Stage or Unstage, for a file the pane's policy lets the
    /// user stage.
    StageToggle,
}

/// What a stream heading holds after its path, drawn in list order. A host
/// control or a button id shows once, at its first place. A host control
/// left out is hidden from the heading only: Stage and the view choices
/// move into the file's menu, and [`DiffPanePolicy`] still decides what the
/// user may do.
///
/// Called during drawing for regular and pinned headings and when the
/// file's menu opens, possibly more than once per target and before the
/// file has loaded. Keep this lookup cheap. The host defers a button's
/// action until after the click.
pub type DiffHeaderProvider = Rc<dyn Fn(&DiffTarget, &App) -> Vec<DiffHeaderItem>>;

/// The changes Down and F3 step through in `target`, as the pane draws them,
/// numbered from zero at the top. `count` is the total, and `current` is the
/// index of the stop the pane's cursor is on. A binary file can have no
/// stops. Opening a file shows its first change without putting the cursor
/// on it.
#[derive(Clone, Debug, PartialEq, Eq)]
#[non_exhaustive]
pub struct DiffChangeStops {
    pub target: DiffTarget,
    pub count: usize,
    pub current: Option<usize>,
}

impl DiffChangeStops {
    pub fn new(target: DiffTarget, count: usize, current: Option<usize>) -> Self {
        Self {
            target,
            count,
            current,
        }
    }
}

pub type DiffPaneEventHandler = Rc<dyn Fn(DiffPaneEvent, &mut App)>;

/// Build with `..DiffPaneOptions::default()`; fields are added over time.
#[derive(Clone, Default)]
pub struct DiffPaneOptions {
    pub engine_override: Option<gitcomet_core::diff_engine::DiffEngine>,
    pub file_navigation: DiffFileNavigation,
    pub layout: DiffLayout,
    /// Optional explicit width in logical pixels; otherwise follows its bounds.
    pub content_width: Option<f32>,
    pub on_event: Option<DiffPaneEventHandler>,
    pub policy: DiffPanePolicy,
    pub style: DiffRowStyle,
    /// Each loaded file's decoration; `None` decorates none.
    pub file_decor: Option<DiffFileDecorProvider>,
    /// What a hosted stream's headings hold after the path; `None` keeps
    /// the host's own controls.
    pub stream_header: Option<DiffHeaderProvider>,
    /// The bottom bar's place in the owner's list and its buttons.
    pub bar: DiffBar,
}

/// File navigation belongs to the pane's owner and its ordered file list.
#[derive(Clone, Default)]
pub struct DiffFileNavigation {
    pub previous: Option<crate::HostedAction>,
    pub next: Option<crate::HostedAction>,
}

/// Where the shown file sits in its owner's list: zero-based `index` of
/// `count`. The bar shows it as "3 of 43 files" and disables the file arrows
/// at either end.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
#[non_exhaustive]
pub struct DiffFilePosition {
    pub index: usize,
    pub count: usize,
}

impl DiffFilePosition {
    pub fn new(index: usize, count: usize) -> Self {
        Self { index, count }
    }

    /// The count's label, shared by the host and extension bars.
    pub fn label(self) -> String {
        match self.count {
            1 => "1 of 1 file".to_string(),
            n => format!("{} of {n} files", self.index + 1),
        }
    }
}

/// A toolbar action with the pane's selected file lines as its context.
/// Use `enabled_when` for selection-dependent or other contextual eligibility;
/// it takes the reason shown while the action is unavailable.
/// Rendering and deferred invocation are shared with the host's built-in actions.
pub type DiffBarItem = gitcomet_ui_kit::components::ActionButton<Option<DiffLineRange>>;
pub type DiffBarItemStyle = gitcomet_ui_kit::components::ActionButtonStyle;
pub type DiffBarRun = gitcomet_ui_kit::components::ActionRun<Option<DiffLineRange>>;

/// The pane's bottom bar, as its owner fills it: where the file sits in the
/// owner's list, and buttons for what the owner does with it. The host draws
/// the file arrows from [`DiffFileNavigation`] and its own format controls.
#[derive(Clone, Debug, Default)]
#[non_exhaustive]
pub struct DiffBar {
    pub position: Option<DiffFilePosition>,
    pub items: Vec<DiffBarItem>,
    /// Arbitrary owner-built controls, mounted after `items`; the host's own
    /// actions, such as a conflict's Save & stage, sit to their right.
    /// Their entity owns its state and redraws independently of the pane.
    pub content: Option<AnyView>,
}

impl DiffBar {
    pub fn new() -> Self {
        Self::default()
    }

    pub fn with_position(mut self, index: usize, count: usize) -> Self {
        self.position = Some(DiffFilePosition::new(index, count));
        self
    }

    pub fn with_item(mut self, item: DiffBarItem) -> Self {
        self.items.push(item);
        self
    }

    pub fn with_content(mut self, content: AnyView) -> Self {
        self.content = Some(content);
        self
    }
}

/// Two texts compared without a repository, such as the files a difftool
/// was handed. `path` only picks the syntax.
#[derive(Clone, Debug, Eq, PartialEq)]
#[non_exhaustive]
pub struct DiffSnapshot {
    pub path: PathBuf,
    pub old: Arc<str>,
    pub new: Arc<str>,
    pub patch: Option<Arc<gitcomet_core::domain::Diff>>,
}

impl DiffSnapshot {
    pub fn from_patch(path: impl Into<PathBuf>, patch: gitcomet_core::domain::Diff) -> Self {
        Self {
            path: path.into(),
            old: Arc::from(""),
            new: Arc::from(""),
            patch: Some(Arc::new(patch)),
        }
    }

    pub fn new(
        path: impl Into<PathBuf>,
        old: impl Into<Arc<str>>,
        new: impl Into<Arc<str>>,
    ) -> Self {
        Self {
            path: path.into(),
            old: old.into(),
            new: new.into(),
            patch: None,
        }
    }
}

/// What the host implements behind a [`DiffPane`].
///
/// A pane keeps the kind of source it was created with: a repository pane
/// ignores snapshots and a snapshot pane ignores targets and encodings.
#[doc(hidden)]
pub trait DiffPaneImpl {
    fn view(&self) -> AnyView;
    /// The repository target shown; `None` for a snapshot pane.
    fn target(&self, cx: &App) -> Option<DiffTarget>;
    fn set_target(&self, target: DiffTarget, cx: &mut App);
    fn prefetch_target(&self, _target: Option<DiffTarget>, _cx: &mut App) {}
    fn set_snapshot(&self, snapshot: DiffSnapshot, cx: &mut App);
    fn set_encoding(&self, encoding: Option<TextEncoding>, cx: &mut App);
    /// Whether the current target is still loading.
    fn is_loading(&self, cx: &App) -> bool;
    fn selection(&self, cx: &App) -> Option<DiffLineRange>;
    /// Scrolls `line` of `side` into view.
    fn reveal(&self, side: DiffLineSide, line: u32, cx: &mut App);
    /// Gives the pane the keyboard, now or once its diff is first drawn.
    fn focus(&self, window: &mut gitcomet_ui_kit::gpui::Window, cx: &mut App);
    /// Highlights rows containing `query`; empty clears it. Ignored when the
    /// policy disallows search.
    fn set_search(&self, query: SharedString, cx: &mut App);
    /// The number of rows matching the search.
    fn search_matches(&self, cx: &App) -> usize;
    fn set_legend(&self, legend: Vec<DiffLegendItem>, cx: &mut App);
    /// Asks the owner again for `file`'s decoration while the pane holds it.
    fn refresh_file(&self, file: &DiffFile, cx: &mut App);
    /// The selected file lines' text, one line each; insets never included.
    fn selected_text(&self, cx: &App) -> Option<String>;
    fn text_for_range(&self, range: DiffLineRange, cx: &App) -> Option<String>;
    /// Original file bytes for the selected whole lines, including line endings.
    fn selected_bytes(&self, cx: &App) -> Option<Arc<[u8]>>;
    fn set_policy(&self, policy: DiffPanePolicy, cx: &mut App);
    fn set_layout(&self, layout: DiffLayout, cx: &mut App);
    fn set_engine_override(
        &self,
        engine: Option<gitcomet_core::diff_engine::DiffEngine>,
        cx: &mut App,
    );
    fn set_content_width(&self, width: Option<f32>, cx: &mut App);
    fn scroll_anchor(&self, cx: &App) -> Option<DiffScrollAnchor>;
    fn restore_scroll_anchor(&self, anchor: DiffScrollAnchor, cx: &mut App);
    fn set_file_navigation(&self, navigation: DiffFileNavigation, cx: &mut App);
    /// Replaces the bottom bar's position and buttons.
    fn set_bar(&self, bar: DiffBar, cx: &mut App) {
        let _ = (bar, cx);
    }
    /// Follows `list`, or none.
    fn set_file_list(&self, list: Option<&FileList>, cx: &mut App) {
        let _ = (list, cx);
    }
}

/// An owning handle to a hosted diff pane. Mount [`DiffPane::view`] in a view
/// of your own.
#[derive(Clone)]
pub struct DiffPane(Rc<dyn DiffPaneImpl>);

impl DiffPane {
    pub fn text_for_range(&self, range: DiffLineRange, cx: &App) -> Option<String> {
        self.0.text_for_range(range, cx)
    }

    /// Has the pane follow `list`: while the user's "Scroll through all
    /// files" setting is on, the pane stacks every file of the list in one
    /// scroller, as the module documentation describes. `None` lets go of
    /// the list, and so does a list of another host or repository. A
    /// snapshot pane follows no list.
    pub fn set_file_list(&self, list: Option<&FileList>, cx: &mut App) {
        self.0.set_file_list(list, cx)
    }

    /// Asks the owner's [`DiffPaneOptions::file_decor`] again for `file`,
    /// the file the pane holds or is opening or a loaded stacked file, and
    /// replaces its decoration in place, as the module documentation
    /// describes. Any other file is left alone: it is asked for when the
    /// pane opens or loads it.
    pub fn refresh_file(&self, file: &DiffFile, cx: &mut App) {
        self.0.refresh_file(file, cx)
    }

    #[doc(hidden)]
    pub fn new(pane: Rc<dyn DiffPaneImpl>) -> Self {
        Self(pane)
    }

    pub fn view(&self) -> AnyView {
        self.0.view()
    }

    pub fn target(&self, cx: &App) -> Option<DiffTarget> {
        self.0.target(cx)
    }

    pub fn set_target(&self, target: DiffTarget, cx: &mut App) {
        self.0.set_target(target, cx)
    }

    /// Hint which file the owner expects to open next. The pane can prepare
    /// it in the background without changing the selection. A new hint
    /// replaces the previous one; `None` withdraws it.
    pub fn prefetch_target(&self, target: Option<DiffTarget>, cx: &mut App) {
        self.0.prefetch_target(target, cx);
    }

    pub fn set_snapshot(&self, snapshot: DiffSnapshot, cx: &mut App) {
        self.0.set_snapshot(snapshot, cx)
    }

    pub fn set_encoding(&self, encoding: Option<TextEncoding>, cx: &mut App) {
        self.0.set_encoding(encoding, cx)
    }

    pub fn is_loading(&self, cx: &App) -> bool {
        self.0.is_loading(cx)
    }

    pub fn selection(&self, cx: &App) -> Option<DiffLineRange> {
        self.0.selection(cx)
    }

    pub fn reveal(&self, side: DiffLineSide, line: u32, cx: &mut App) {
        self.0.reveal(side, line, cx)
    }

    /// Gives the pane the keyboard, as picking a file in History gives its
    /// diff: Up/Down then step between changes and on into the previous or
    /// next file, Alt+Up/Down between files, and the F-keys work as there.
    /// Keys bound in a context of the extension's view around the pane
    /// still reach it. Before the diff is first drawn, it takes the keyboard
    /// when it is.
    pub fn focus(&self, window: &mut gitcomet_ui_kit::gpui::Window, cx: &mut App) {
        self.0.focus(window, cx)
    }

    pub fn set_search(&self, query: impl Into<SharedString>, cx: &mut App) {
        self.0.set_search(query.into(), cx)
    }

    pub fn search_matches(&self, cx: &App) -> usize {
        self.0.search_matches(cx)
    }

    pub fn set_legend(&self, legend: Vec<DiffLegendItem>, cx: &mut App) {
        self.0.set_legend(legend, cx)
    }

    pub fn selected_text(&self, cx: &App) -> Option<String> {
        self.0.selected_text(cx)
    }
    pub fn selected_bytes(&self, cx: &App) -> Option<Arc<[u8]>> {
        self.0.selected_bytes(cx)
    }
    pub fn set_policy(&self, policy: DiffPanePolicy, cx: &mut App) {
        self.0.set_policy(policy, cx);
    }
    pub fn set_layout(&self, layout: DiffLayout, cx: &mut App) {
        self.0.set_layout(layout, cx);
    }

    pub fn set_engine_override(
        &self,
        engine: Option<gitcomet_core::diff_engine::DiffEngine>,
        cx: &mut App,
    ) {
        self.0.set_engine_override(engine, cx);
    }
    pub fn set_content_width(&self, width: Option<f32>, cx: &mut App) {
        self.0.set_content_width(width, cx);
    }
    pub fn scroll_anchor(&self, cx: &App) -> Option<DiffScrollAnchor> {
        self.0.scroll_anchor(cx)
    }
    pub fn restore_scroll_anchor(&self, anchor: DiffScrollAnchor, cx: &mut App) {
        self.0.restore_scroll_anchor(anchor, cx);
    }
    pub fn set_file_navigation(&self, navigation: DiffFileNavigation, cx: &mut App) {
        self.0.set_file_navigation(navigation, cx);
    }
    /// Replaces the bottom bar's position and buttons, as
    /// [`DiffPaneOptions::bar`] set them at creation.
    pub fn set_bar(&self, bar: DiffBar, cx: &mut App) {
        self.0.set_bar(bar, cx);
    }
}

/// How a file list arranges its files. A new list starts in the layout the
/// user set as the default for changed-file lists, not in this type's
/// `Default`; [`FileList::set_mode`] overrides it.
#[derive(Clone, Copy, Debug, Default, Eq, PartialEq)]
#[non_exhaustive]
pub enum FileListMode {
    /// Under their directories.
    #[default]
    Tree,
    /// One row per path.
    Flat,
    /// By change kind, or by the groups given to [`FileList::set_groups`],
    /// each group under a header that stays in view while its files scroll.
    Grouped,
}

/// Called when the user picks a file, with its diff target.
pub type FileSelected = Rc<dyn Fn(&CommitFileChange, DiffTarget, &mut App)>;

pub type FileListHeaderItem = gitcomet_ui_kit::components::ActionButton<()>;

/// What the host implements behind a [`FileList`].
#[doc(hidden)]
pub trait FileListImpl {
    fn view(&self) -> AnyView;
    fn observe(
        &self,
        _on_change: Rc<dyn Fn(&mut App)>,
        _cx: &mut App,
    ) -> Option<gitcomet_ui_kit::gpui::Subscription> {
        None
    }
    fn set_source(&self, source: ChangeSource, cx: &mut App);
    fn set_mode(&self, mode: FileListMode, cx: &mut App);
    fn set_sort(&self, sort: crate::FileListSort, cx: &mut App);
    fn set_kind_filter(&self, filter: crate::FileListFilter, cx: &mut App);
    fn set_marks(&self, marks: crate::FileListMarks, cx: &mut App);
    fn set_filter_chips(&self, chips: Vec<crate::FileListFilterChip>, cx: &mut App);
    fn filter_chip_active(&self, _label: &str, _cx: &App) -> bool {
        false
    }
    fn set_header_items(&self, items: Vec<FileListHeaderItem>, cx: &mut App);
    fn set_groups(&self, groups: Option<crate::FileListGroups>, cx: &mut App);
    fn set_visible(&self, visible: Option<crate::FileListVisible>, cx: &mut App);
    /// Shows only files whose path matches `query` as `options` say.
    fn set_filter(
        &self,
        query: SharedString,
        options: gitcomet_core::text_search::TextSearchOptions,
        cx: &mut App,
    );
    /// The files as shown: sorted, filtered.
    fn files(&self, cx: &App) -> Vec<CommitFileChange>;
    fn selected(&self, cx: &App) -> Option<CommitFileChange>;
    /// Selects `path` as if clicked; `false` when it is not shown.
    fn select_path(&self, path: &Path, cx: &mut App) -> bool;
    fn is_loading(&self, cx: &App) -> bool;
}

/// An owning handle to a hosted file list with its own filter, sort,
/// collapse, selection, and scroll.
///
/// Its top row carries the filter chips and the two controls every
/// changed-file list has: a layout icon in the current layout's shape (a
/// click steps to the next layout, a right click offers them all) and a sort
/// menu. The list starts from the user's default layout and sort;
/// [`Self::set_mode`] and [`Self::set_sort`] override those, and what the
/// user picks in the controls holds for the life of the list.
#[derive(Clone)]
pub struct FileList(Rc<dyn FileListImpl>);

impl FileList {
    pub fn set_header_items(&self, items: Vec<FileListHeaderItem>, cx: &mut App) {
        self.0.set_header_items(items, cx)
    }
    /// Observe list changes, including the user's sort, layout and filters.
    pub fn observe(
        &self,
        on_change: impl Fn(&mut App) + 'static,
        cx: &mut App,
    ) -> Option<gitcomet_ui_kit::gpui::Subscription> {
        self.0.observe(Rc::new(on_change), cx)
    }
    /// Orders the files. A worktree source's line counts and edits come from
    /// the status lane it lists, so the edit-size and
    /// [`Edits`](crate::FileListSort::Edits) sorts work there too.
    pub fn set_sort(&self, sort: crate::FileListSort, cx: &mut App) {
        self.0.set_sort(sort, cx)
    }
    pub fn set_kind_filter(&self, filter: crate::FileListFilter, cx: &mut App) {
        self.0.set_kind_filter(filter, cx)
    }
    pub fn set_marks(&self, marks: crate::FileListMarks, cx: &mut App) {
        self.0.set_marks(marks, cx)
    }
    pub fn set_filter_chips(&self, chips: Vec<crate::FileListFilterChip>, cx: &mut App) {
        self.0.set_filter_chips(chips, cx)
    }
    /// Whether a chip with this label is active in the current filter.
    /// The label still identifies a chip after its set of paths changes.
    pub fn filter_chip_active(&self, label: &str, cx: &App) -> bool {
        self.0.filter_chip_active(label, cx)
    }
    /// Groups the grouped mode shows instead of change kinds; `None` goes
    /// back to change kinds. A new set of labels expands every group.
    pub fn set_groups(&self, groups: Option<crate::FileListGroups>, cx: &mut App) {
        self.0.set_groups(groups, cx)
    }
    /// Shows only these paths (with the kind filter and query still
    /// applying); `None` shows every path.
    pub fn set_visible(&self, visible: Option<crate::FileListVisible>, cx: &mut App) {
        self.0.set_visible(visible, cx)
    }
    /// Paths in navigation order, including files inside collapsed directories.
    pub fn ordered_paths(&self, cx: &App) -> Vec<PathBuf> {
        self.0.files(cx).into_iter().map(|file| file.path).collect()
    }
    #[doc(hidden)]
    pub fn new(list: Rc<dyn FileListImpl>) -> Self {
        Self(list)
    }

    pub fn view(&self) -> AnyView {
        self.0.view()
    }

    pub fn set_source(&self, source: ChangeSource, cx: &mut App) {
        self.0.set_source(source, cx)
    }

    /// Arranges the files, in place of the user's default layout.
    pub fn set_mode(&self, mode: FileListMode, cx: &mut App) {
        self.0.set_mode(mode, cx)
    }

    /// Shows only files whose path matches `query`, matched as a quick
    /// search bar's match case, whole word and regex toggles say;
    /// `TextSearchOptions::default()` is a case-insensitive substring. A
    /// query that is not a valid regex shows no files. A filter chip's query
    /// replaces it, matched with the default options.
    pub fn set_filter(
        &self,
        query: impl Into<SharedString>,
        options: gitcomet_core::text_search::TextSearchOptions,
        cx: &mut App,
    ) {
        self.0.set_filter(query.into(), options, cx)
    }

    pub fn files(&self, cx: &App) -> Vec<CommitFileChange> {
        self.0.files(cx)
    }

    pub fn selected(&self, cx: &App) -> Option<CommitFileChange> {
        self.0.selected(cx)
    }

    pub fn select_path(&self, path: &Path, cx: &mut App) -> bool {
        self.0.select_path(path, cx)
    }

    pub fn is_loading(&self, cx: &App) -> bool {
        self.0.is_loading(cx)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn nobody_leaves_the_glyph_as_it_was() {
        let pin = crate::RowGlyph::Icon("icons/pin.svg".into());
        let annotation = DiffAnnotation::new(Hsla::default())
            .with_glyph(pin.clone())
            .with_people(Vec::<String>::new());
        assert_eq!(annotation.glyph, Some(DiffGlyph::Row(pin)));
        let annotation = annotation.with_people(["Ada Lovelace"]);
        assert_eq!(
            annotation.glyph,
            Some(DiffGlyph::People(Arc::from([SharedString::from(
                "Ada Lovelace"
            )])))
        );
    }
}

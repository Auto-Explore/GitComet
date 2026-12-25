//! Who wrote the lines of Local and Remote: a column beside their texts, and a
//! note on every card.

use super::buttons::{Placed, side_id};
use super::layout::PaneRow;
use super::paint::{Numbers, SELECTION_WIDTH};
use super::{MergeEvent, MergeView, Pane};
use crate::kit::LineGeometry;
use crate::kit::interaction::{
    ControlActivation, ControlInteractionExt as _, InteractionState, InteractionStyle,
};
use crate::theme::AppTheme;
use crate::ui_scale::UiScale;
use crate::view::conflict_resolver::document::{MergeInput, MergeSide};
use crate::view::date_time::format_relative_time;
use crate::view::rows::{blame_age_color, blame_failed_tooltip, blame_now, blame_time_range};
use crate::view::tooltip::{GitCometTooltipExt as _, RichTooltip, TooltipTone};
use gitcomet_core::domain::{CommitId, is_uncommitted_commit_id, short_commit_id};
use gitcomet_core::services::BlameLine;
use gitcomet_state::model::Loadable;
use gpui::prelude::*;
use gpui::{
    AnyElement, Bounds, Context, Div, Pixels, Rgba, SharedString, Stateful, div, point, px,
};
use rustc_hash::FxHashSet;
use std::ops::Range;
use std::sync::Arc;
use std::time::SystemTime;

/// The bar that shows how old a line is.
const BAR_WIDTH: Pixels = px(3.0);
/// The space between the parts of the column.
const GAP: f32 = 6.0;
/// The room for "11 months ago".
const DATE_WIDTH: f32 = 82.0;
/// The room for the initials of an author.
const INITIALS_WIDTH: f32 = 22.0;
/// How many lines of a commit's message a tooltip shows below the first one.
const MOST_MESSAGE_LINES: usize = 20;
/// How many commits the tooltip of a card lists.
const MOST_COMMITS: usize = 10;

const NOT_COMMITTED: &str = "Not committed";
const LOADING: &str = "Loading blame…";
const FAILED: &str = "No blame";

/// One entry for every line of a text.
type BlamedLines = Loadable<Arc<Vec<BlameLine>>>;

/// How much the column says.
#[derive(Clone, Copy, Debug, Default, Eq, PartialEq)]
pub(super) enum BlameColumn {
    #[default]
    Hidden,
    /// Only who wrote the lines, to leave the texts their room.
    Initials,
    /// When they were written, too.
    Dates,
}

impl BlameColumn {
    pub(super) fn width(self, scale: UiScale) -> Pixels {
        let label = match self {
            Self::Hidden => return px(0.0),
            Self::Initials => INITIALS_WIDTH,
            Self::Dates => DATE_WIDTH + GAP + INITIALS_WIDTH,
        };
        SELECTION_WIDTH + BAR_WIDTH + scale.px(GAP + label + GAP)
    }
}

/// What is known about the lines of a side.
pub(super) struct SideBlame {
    lines: BlamedLines,
    /// When the oldest of them was written, and the newest.
    range: Option<(i64, i64)>,
}

impl Default for SideBlame {
    fn default() -> Self {
        Self {
            lines: Loadable::NotLoaded,
            range: None,
        }
    }
}

/// Lines in view that came with one commit, directly below each other.
#[derive(Debug, PartialEq)]
struct Run {
    lines: Range<usize>,
    top: Pixels,
    bottom: Pixels,
}

/// The runs among the lines that are in `view` of a text.
fn runs_in(view: &Range<Pixels>, geometry: &LineGeometry, blame: &[BlameLine]) -> Vec<Run> {
    let mut runs: Vec<Run> = Vec::new();
    let shown = geometry.lines_in(view);
    for line in shown.take_while(|&line| line < blame.len()) {
        let bottom = geometry.line_bottom(line);
        let goes_on =
            |run: &Run| run.lines.end == line && blame[line - 1].commit_id == blame[line].commit_id;
        if let Some(run) = runs.last_mut().filter(|run| goes_on(run)) {
            run.lines.end = line + 1;
            run.bottom = bottom;
        } else {
            runs.push(Run {
                lines: line..line + 1,
                top: geometry.line_top(line),
                bottom,
            });
        }
    }
    runs
}

fn age_color(line: &BlameLine, range: Option<(i64, i64)>, theme: AppTheme) -> Rgba {
    if is_uncommitted_commit_id(&line.commit_id) {
        crate::theme::blame_local_change_color(theme.is_dark)
    } else {
        blame_age_color(line, range, theme.is_dark)
    }
}

/// Who wrote a line and when: "Ada Lovelace, 3 months ago".
fn authorship(line: &BlameLine, now: SystemTime) -> String {
    match line.author_time_unix {
        Some(time) => format!("{}, {}", line.author, format_relative_time(time, now)),
        None => line.author.to_string(),
    }
}

/// What a commit says about itself.
fn commit_tooltip(line: &BlameLine, now: SystemTime) -> RichTooltip {
    let tooltip = RichTooltip::default();
    if is_uncommitted_commit_id(&line.commit_id) {
        return tooltip.text("No commit has these lines", TooltipTone::Normal);
    }
    let about = format!(
        "{} · {}",
        authorship(line, now),
        short_commit_id(&line.commit_id)
    );
    let mut tooltip = tooltip
        .text(line.summary.to_string(), TooltipTone::Title)
        .line()
        .text(about, TooltipTone::Muted);
    let body = line.body.as_deref().unwrap_or_default().trim_end();
    if !body.is_empty() {
        // A line without text has no height.
        tooltip = tooltip.line().text(" ", TooltipTone::Normal);
    }
    let mut lines = body.lines();
    for text in lines.by_ref().take(MOST_MESSAGE_LINES) {
        let text = if text.is_empty() { " " } else { text };
        tooltip = tooltip.line().text(text.to_string(), TooltipTone::Normal);
    }
    if lines.next().is_some() {
        tooltip = tooltip.line().text("…", TooltipTone::Muted);
    }
    tooltip
}

/// The commits that some lines came with, each with the first line it wrote,
/// the newest one first.
pub(super) fn commits_of(blame: &[BlameLine], lines: &Range<usize>) -> Vec<usize> {
    let lines = lines.start.min(blame.len())..lines.end.min(blame.len());
    let mut known = FxHashSet::default();
    let starts_run =
        |&line: &usize| line == lines.start || blame[line - 1].commit_id != blame[line].commit_id;
    let mut commits: Vec<usize> = lines
        .clone()
        .filter(starts_run)
        .filter(|&line| known.insert(&blame[line].commit_id))
        .collect();
    commits.sort_by_key(|&line| std::cmp::Reverse(blame[line].author_time_unix));
    commits
}

/// The commits that the lines on a card came with, in the order of
/// [`commits_of`].
fn commits_tooltip(blame: &[BlameLine], commits: &[usize], now: SystemTime) -> RichTooltip {
    let mut tooltip = RichTooltip::default();
    for &line in commits.iter().take(MOST_COMMITS) {
        let line = &blame[line];
        tooltip = if is_uncommitted_commit_id(&line.commit_id) {
            tooltip.line().text(NOT_COMMITTED, TooltipTone::Normal)
        } else {
            tooltip
                .line()
                .text(line.summary.to_string(), TooltipTone::Normal)
                .text(format!("  {}", authorship(line, now)), TooltipTone::Muted)
        };
    }
    match commits.len().saturating_sub(MOST_COMMITS) {
        0 => tooltip,
        more => tooltip
            .line()
            .text(format!("and {more} more"), TooltipTone::Muted),
    }
}

impl MergeView {
    /// Follow what is known about who wrote the lines of a side.
    pub(in crate::view) fn set_blame(
        &mut self,
        side: MergeSide,
        lines: BlamedLines,
        cx: &mut Context<Self>,
    ) {
        let blame = &mut self.blames[side as usize];
        let is_same = match (&blame.lines, &lines) {
            // To compare all the lines of a long file takes a while.
            (Loadable::Ready(own), Loadable::Ready(lines)) => Arc::ptr_eq(own, lines),
            (own, lines) => own == lines,
        };
        if is_same {
            return;
        }
        blame.range = lines.ready().and_then(|lines| blame_time_range(lines));
        blame.lines = lines;
        for ((_, input), excerpt) in &mut self.excerpts {
            if *input == side.into() {
                excerpt.commits = None;
            }
        }
        cx.notify();
    }

    /// The bars that show how old the lines in view of a pane are. `left` is
    /// where the column starts.
    pub(super) fn blame_bars(&self, pane: Pane, left: Pixels) -> Vec<(Bounds<Pixels>, Rgba)> {
        let side = MergeSide::ALL
            .into_iter()
            .find(|&side| Pane::of_side(side) == pane)
            .filter(|_| self.blame_column != BlameColumn::Hidden);
        let (Some(side), Some(geometry)) = (side, self.placement.lines(pane)) else {
            return Vec::new();
        };
        let blame = &self.blames[side as usize];
        let Some(lines) = blame.lines.ready() else {
            return Vec::new();
        };
        let runs = runs_in(&self.text_in_view(pane), geometry, lines).into_iter();
        runs.map(|run| {
            let bar = Bounds::from_corners(
                point(left + SELECTION_WIDTH, self.window_y(pane, run.top)),
                point(
                    left + SELECTION_WIDTH + BAR_WIDTH,
                    self.window_y(pane, run.bottom),
                ),
            );
            let color = age_color(&lines[run.lines.start], blame.range, self.theme);
            (bar, color)
        })
        .collect()
    }

    /// What the column says about the lines in view, on top of a row of panes.
    pub(super) fn blame_labels(
        &self,
        row: &PaneRow,
        numbers: &Numbers,
        cx: &mut Context<Self>,
    ) -> Vec<Placed> {
        let mut placed = Vec::new();
        if self.blame_column == BlameColumn::Hidden {
            return placed;
        }
        let now = blame_now();
        let line_height = self.line_height(cx);
        for side in MergeSide::ALL {
            let pane = Pane::of_side(side);
            if !row.panes.contains(&pane) {
                continue;
            }
            let Some(geometry) = self.placement.lines(pane) else {
                continue;
            };
            let left = self.panes[pane.index()].scroll.bounds().left() - numbers.margin(pane)
                + SELECTION_WIDTH
                + BAR_WIDTH;
            let view = self.text_in_view(pane);
            let room = |top: Pixels, bottom: Pixels| {
                // What it says stays in view for as long as its lines do.
                let top = top.max(view.start).min(bottom - line_height);
                let place = point(left, self.window_y(pane, top));
                (place, bottom.min(view.end) - top)
            };
            let lines = match &self.blames[side as usize].lines {
                Loadable::Ready(lines) => lines,
                Loadable::NotLoaded | Loadable::Loading => {
                    let (place, height) = room(px(0.0), view.end);
                    let label =
                        self.column_label(side, 0, (LOADING.into(), "…".into()), height, cx);
                    let label = label.gitcomet_tooltip(self.theme, LOADING.into());
                    placed.push((place, label.into_any_element()));
                    continue;
                }
                Loadable::Error(reason) => {
                    let (place, height) = room(px(0.0), view.end);
                    let label = self.column_label(side, 0, (FAILED.into(), "?".into()), height, cx);
                    let reason = blame_failed_tooltip(reason).into();
                    let label = label.gitcomet_tooltip(self.theme, reason);
                    placed.push((place, label.into_any_element()));
                    continue;
                }
            };
            for run in runs_in(&view, geometry, lines) {
                let (place, height) = room(run.top, run.bottom);
                let first = run.lines.start;
                placed.push((place, self.run_label(side, lines, first, height, now, cx)));
            }
        }
        placed
    }

    /// Who wrote the lines from `first` on, and when. A click shows the commit.
    fn run_label(
        &self,
        side: MergeSide,
        lines: &Arc<Vec<BlameLine>>,
        first: usize,
        height: Pixels,
        now: SystemTime,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let line = &lines[first];
        let is_uncommitted = is_uncommitted_commit_id(&line.commit_id);
        let says = if is_uncommitted {
            (NOT_COMMITTED.into(), SharedString::default())
        } else {
            let mut labels = self.blame_labels.borrow_mut();
            let when = labels.when(line.author_time_unix, now);
            (when, labels.initials(&line.author))
        };
        let label = self.column_label(side, first, says, height, cx);
        let label = label.gitcomet_rich_tooltip(self.theme, {
            let lines = Arc::clone(lines);
            move |_| commit_tooltip(&lines[first], now)
        });
        self.linked_to_commit(label, line, cx).into_any_element()
    }

    /// Show the commit of a line in the history when this is clicked, if there
    /// is one and a history to show it in.
    fn linked_to_commit(
        &self,
        label: Stateful<Div>,
        line: &BlameLine,
        cx: &mut Context<Self>,
    ) -> Stateful<Div> {
        let has_history = self.display.is_some_and(|display| display.has_history);
        if !has_history || is_uncommitted_commit_id(&line.commit_id) {
            return label;
        }
        let commit = CommitId(Arc::clone(&line.commit_id));
        let style = InteractionStyle::link(self.theme);
        label
            .control_interaction(style, InteractionState::default())
            .on_activate(
                false,
                ControlActivation::PreserveFocus,
                cx.listener(move |_, _, _, cx| cx.emit(MergeEvent::ShowCommit(commit.clone()))),
            )
    }

    /// A part of the column that says when lines were written and by whom, on
    /// the first of the rows it is beside.
    fn column_label(
        &self,
        side: MergeSide,
        line: usize,
        (when, initials): (SharedString, SharedString),
        height: Pixels,
        cx: &mut Context<Self>,
    ) -> Stateful<Div> {
        let (theme, scale) = (self.theme, UiScale::current(cx));
        let id = SharedString::from(format!("merge_blame_{}_{line}", side_id(side)));
        let width = self.blame_column.width(scale) - SELECTION_WIDTH - BAR_WIDTH;
        let part = |width: f32, says: SharedString| {
            div()
                .flex_none()
                .w(scale.px(width))
                .overflow_hidden()
                .child(says)
        };
        let has_dates = self.blame_column == BlameColumn::Dates;
        let row = div()
            .h(self.line_height(cx))
            .px(scale.px(GAP))
            .flex()
            .items_center()
            .gap(scale.px(GAP))
            .children(has_dates.then(|| part(DATE_WIDTH, when).truncate()))
            .child(part(INITIALS_WIDTH, initials));
        div()
            .id(id.clone())
            .debug_selector(move || id.to_string())
            .w(width)
            .h(height)
            .overflow_hidden()
            .font(crate::font_preferences::current_ui_font(cx))
            .text_size(scale.ui_text(11.0))
            .text_color(theme.colors.foreground.secondary)
            .whitespace_nowrap()
            .child(row)
    }

    /// Who wrote the lines of a side that are on the card of a change.
    pub(super) fn card_blame(
        &self,
        side: MergeSide,
        index: usize,
        cx: &mut Context<Self>,
    ) -> Option<AnyElement> {
        if !self.display.is_some_and(|display| display.blame) {
            return None;
        }
        let excerpt = self.excerpts.get(&(index, MergeInput::from(side)))?;
        let (theme, now) = (self.theme, blame_now());
        let id = SharedString::from(format!("merge_card_blame_{}_{index}", side_id(side)));
        let note = |says: SharedString| {
            div()
                .id(id.clone())
                .debug_selector(move || id.to_string())
                .min_w(px(0.0))
                .truncate()
                .text_color(theme.colors.foreground.secondary)
                .child(format!("· {says}"))
        };
        let note = match &self.blames[side as usize].lines {
            Loadable::NotLoaded | Loadable::Loading => note(LOADING.into()),
            Loadable::Error(reason) => {
                note(FAILED.into()).gitcomet_tooltip(theme, blame_failed_tooltip(reason).into())
            }
            Loadable::Ready(lines) => {
                let commits = excerpt.commits.clone()?;
                let first = &lines[*commits.first()?];
                if commits.len() > 1 {
                    note(format!("{} commits", commits.len()).into()).gitcomet_rich_tooltip(
                        theme,
                        {
                            let lines = Arc::clone(lines);
                            move |_| commits_tooltip(&lines, &commits, now)
                        },
                    )
                } else {
                    let says = if is_uncommitted_commit_id(&first.commit_id) {
                        NOT_COMMITTED.into()
                    } else {
                        authorship(first, now).into()
                    };
                    let note = note(says).gitcomet_rich_tooltip(theme, {
                        let lines = Arc::clone(lines);
                        move |_| commit_tooltip(&lines[commits[0]], now)
                    });
                    self.linked_to_commit(note, first, cx)
                }
            }
        };
        Some(note.into_any_element())
    }

    /// Note which commits the lines on the cards came with, for those that were
    /// not on screen before.
    pub(super) fn note_commits(&mut self) {
        for (&(_, input), excerpt) in &mut self.excerpts {
            let side = MergeSide::ALL
                .into_iter()
                .find(|&side| MergeInput::from(side) == input);
            let lines = side.and_then(|side| self.blames[side as usize].lines.ready());
            if let Some(lines) = lines.filter(|_| excerpt.commits.is_none()) {
                excerpt.commits = Some(commits_of(lines, &excerpt.lines).into());
            }
        }
    }
}

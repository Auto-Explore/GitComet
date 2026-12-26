//! Which panes stand beside each other, and how much of the height they get.

use super::blame::BlameColumn;
use super::borders::Split;
use super::paint::Numbers;
use super::render::{gutter_width, map_width};
use super::scroll_map::PANES;
use super::{MergeEvent, MergeView, Pane};
use crate::ui_scale::UiScale;
use crate::view::components::{Scrollbar, content_header_height};
use crate::view::conflict_resolver::document::MergeInput;
use gpui::{App, Bounds, Context, Pixels, Window, point, px};

/// How many characters of a line every pane has room for, if there is a layout
/// that allows it.
const CHARACTERS: f32 = 40.0;

/// How the panes of a merge are arranged.
#[derive(Clone, Copy, Debug, Default, Eq, PartialEq)]
pub(in crate::view) enum MergeLayout {
    /// Local, Result and Remote beside each other, joined by connectors.
    #[default]
    Columns,
    /// Local and Remote beside each other, and the result below them.
    Stacked,
    /// Only the result, where every open conflict is a card with both sides.
    Cards,
}

impl MergeLayout {
    pub(in crate::view) const ALL: [Self; 3] = [Self::Columns, Self::Stacked, Self::Cards];

    pub(in crate::view) fn key(self) -> &'static str {
        match self {
            Self::Columns => "columns",
            Self::Stacked => "stacked",
            Self::Cards => "cards",
        }
    }

    pub(in crate::view) fn from_key(key: &str) -> Option<Self> {
        Self::ALL.into_iter().find(|layout| layout.key() == key)
    }

    pub(in crate::view) fn label(self) -> &'static str {
        match self {
            Self::Columns => "Three columns",
            Self::Stacked => "Result below",
            Self::Cards => "One column",
        }
    }

    pub(in crate::view) fn icon(self) -> &'static str {
        match self {
            Self::Columns => "icons/layout_columns.svg",
            Self::Stacked => "icons/layout_stacked.svg",
            Self::Cards => "icons/layout_cards.svg",
        }
    }
}

/// Panes beside each other, below a header of their own.
#[derive(Debug)]
pub(super) struct PaneRow {
    pub(super) panes: &'static [Pane],
    /// What says how wide each of several panes is.
    pub(super) split: Option<Split>,
    /// Whether connectors lead from one pane to the next, across a gutter that
    /// has the buttons too. Else the buttons are on top of the lines.
    pub(super) is_joined: bool,
}

const BASE: PaneRow = PaneRow {
    panes: &[Pane::Base],
    split: None,
    is_joined: false,
};
const TEXTS: PaneRow = PaneRow {
    panes: &[Pane::Local, Pane::Result, Pane::Remote],
    split: Some(Split::Texts),
    is_joined: true,
};
const SIDES: PaneRow = PaneRow {
    panes: &[Pane::Local, Pane::Remote],
    split: Some(Split::Sides),
    is_joined: false,
};
const SIDES_AND_BASE: PaneRow = PaneRow {
    panes: &[Pane::Local, Pane::Base, Pane::Remote],
    split: Some(Split::Inputs),
    is_joined: false,
};
const RESULT: PaneRow = PaneRow {
    panes: &[Pane::Result],
    split: None,
    is_joined: false,
};

/// The width of a digit, which is that of every character in a font for code.
fn character_width(numbers: &Numbers, window: &Window, cx: &App) -> Pixels {
    let size = crate::appearance::editor_size(window, cx);
    let text_system = window.text_system();
    let font = text_system.resolve_font(&gpui::font(numbers.font_family()));
    let advance = text_system.advance(font, size, '0');
    advance.map_or(size * 0.6, |advance| advance.width)
}

impl MergeView {
    /// How the panes are arranged now.
    pub(in crate::view) fn layout(&self) -> MergeLayout {
        self.layout
    }

    /// Arrange the panes as people chose, or else as the width allows.
    pub(super) fn fit_layout(&mut self, window: &Window, cx: &mut Context<Self>) {
        let Some(display) = self.display else {
            return;
        };
        let numbers = self.numbers(cx);
        // Without the column that says who wrote the lines. It takes what is
        // left, so nothing moves elsewhere when it comes and goes.
        let text = character_width(&numbers, window, cx) * CHARACTERS + numbers.width;
        let room = display.width - map_width(cx);
        let scale = UiScale::current(cx);
        let (gutter, buttons) = (gutter_width(scale), self.buttons_width(cx));
        let needed = |row: &PaneRow| {
            let beside = if row.is_joined { gutter } else { buttons };
            text * row.panes.len() as f32 + beside * 2.0
        };
        let layout = display.layout.unwrap_or_else(|| {
            if room >= needed(&TEXTS) {
                MergeLayout::Columns
            } else if room >= needed(&SIDES) {
                MergeLayout::Stacked
            } else {
                MergeLayout::Cards
            }
        });
        let previous = std::mem::replace(&mut self.layout, layout);
        let mut rows = self.pane_rows().iter();
        let sides = rows.find(|row| row.panes.contains(&Pane::Local));
        let dates = BlameColumn::Dates.width(scale) * 2.0;
        self.blame_column = match sides.filter(|_| display.blame) {
            Some(row) if room >= needed(row) + dates => BlameColumn::Dates,
            Some(_) => BlameColumn::Initials,
            None => BlameColumn::Hidden,
        };
        if previous != layout {
            self.panes_rearranged(cx);
            if [previous, layout].contains(&MergeLayout::Cards) {
                // A search finds something else among the cards.
                cx.emit(MergeEvent::Changed);
            }
        }
    }

    /// Whether the merge knows what the file said before both sides changed
    /// it.
    pub(in crate::view) fn has_base(&self) -> bool {
        self.document
            .as_ref()
            .is_some_and(|document| document.inputs().text(MergeInput::Base).is_some())
    }

    /// Whether all of the base is on screen: in a pane of its own, or with one
    /// column on the cards.
    pub(super) fn shows_base(&self) -> bool {
        self.has_base() && self.display.is_some_and(|display| display.base_pane)
    }

    /// Other panes are on screen now, or the same ones with another height.
    pub(super) fn panes_rearranged(&mut self, cx: &mut Context<Self>) {
        self.keep_place();
        // Every card follows the setting again.
        self.toggled_bases.clear();
        // Nobody may have seen the colours of the base yet.
        self.sync_syntax(Pane::Base, None, cx);
        self.lines_moved(cx);
    }

    /// Show the same place of the file again, once everything is placed anew:
    /// the change that people are at if it is in view, and else the first line.
    pub(super) fn keep_place(&mut self) {
        let selected = self.anchor();
        let first = self.first_line(Pane::Result);
        let apart = self.scrolls_apart();
        let aim = &mut self.scrolling.aim;
        let kept = if apart {
            // Showing the change would bring the other panes there too.
            selected.or(first)
        } else {
            aim.reveal = aim.reveal.or(selected.and(self.selected));
            first
        };
        aim.anchors = Default::default();
        aim.anchors[Pane::Result.index()] = kept;
    }

    /// The panes on screen, from the top row to the bottom one.
    pub(super) fn pane_rows(&self) -> &'static [PaneRow] {
        match (self.layout, self.shows_base()) {
            (MergeLayout::Columns, false) => &[TEXTS],
            (MergeLayout::Columns, true) => &[BASE, TEXTS],
            (MergeLayout::Stacked, false) => &[SIDES, RESULT],
            (MergeLayout::Stacked, true) => &[SIDES_AND_BASE, RESULT],
            (MergeLayout::Cards, _) => &[RESULT],
        }
    }

    /// The rows of panes with how much of the height each of them has.
    pub(super) fn rows_with_parts(&self) -> impl Iterator<Item = (&'static PaneRow, f32)> {
        let parts = self.borders().parts(self.row_split());
        self.pane_rows().iter().zip(parts)
    }

    /// What says how high each of the rows is, if there is more than one.
    pub(super) fn row_split(&self) -> Option<Split> {
        match (self.layout, self.shows_base()) {
            (MergeLayout::Columns, true) => Some(Split::BaseAndTexts),
            (MergeLayout::Stacked, _) => Some(Split::SidesAndResult),
            (MergeLayout::Columns, false) | (MergeLayout::Cards, _) => None,
        }
    }

    /// Which panes are on screen.
    pub(super) fn shown_panes(&self) -> [bool; PANES] {
        let rows = self.pane_rows();
        Pane::ALL.map(|pane| rows.iter().any(|row| row.panes.contains(&pane)))
    }

    /// The space for a scrollbar below every text. Wrapped ones need none.
    pub(super) fn strip(&self) -> Pixels {
        if self.wraps() {
            px(0.0)
        } else {
            Scrollbar::gutter()
        }
    }

    /// The space for a scrollbar at the right of every text that goes up and
    /// down on its own. The map beside all of them does for those that go
    /// together.
    pub(super) fn side_strip(&self) -> Pixels {
        if self.scrolls_apart() {
            Scrollbar::gutter()
        } else {
            px(0.0)
        }
    }

    /// Where a pane ends at the right, with its scrollbar.
    pub(super) fn right_end(&self, pane: Pane) -> Pixels {
        self.panes[pane.index()].scroll.bounds().right() + self.side_strip()
    }

    /// Where the space between two panes beside each other starts and ends.
    pub(super) fn gutter_between(
        &self,
        left: Pane,
        right: Pane,
        numbers: &Numbers,
    ) -> (Pixels, Pixels) {
        let next = self.panes[right.index()].scroll.bounds();
        (self.right_end(left), next.left() - numbers.margin(right))
    }

    /// The height of a pane's text in `body`, which has the headers of every
    /// row but the first in it.
    pub(super) fn pane_height(&self, pane: Pane, body: Bounds<Pixels>, cx: &App) -> Pixels {
        let header = content_header_height(UiScale::current(cx));
        let shared = body.size.height - header * (self.pane_rows().len() - 1) as f32;
        let total: f32 = self.rows_with_parts().map(|(_, part)| part).sum();
        let mut rows = self.rows_with_parts();
        let own = rows.find(|(row, _)| row.panes.contains(&pane));
        let own = own.map_or(0.0, |(_, part)| part / total);
        (shared * own - self.strip()).max(px(0.0))
    }

    /// The part of the window a row fills, with its line numbers and the
    /// scrollbars of its texts.
    pub(super) fn row_frame(&self, row: &PaneRow, numbers: &Numbers) -> Bounds<Pixels> {
        let (Some(&first), Some(&last)) = (row.panes.first(), row.panes.last()) else {
            return Bounds::default();
        };
        let bounds = |pane: Pane| self.panes[pane.index()].scroll.bounds();
        Bounds::from_corners(
            point(
                bounds(first).left() - numbers.margin(first),
                bounds(first).top(),
            ),
            point(self.right_end(last), bounds(last).bottom() + self.strip()),
        )
    }
}

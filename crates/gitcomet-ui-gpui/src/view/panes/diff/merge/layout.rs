//! Which panes stand beside each other, and how much of the height they get.

use super::paint::Numbers;
use super::render::{gutter_width, map_width};
use super::scroll_map::PANES;
use super::scrolling::{Anchor, Place};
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
    /// Its part of the height that the rows have together. A layout fills all
    /// of it only when the parts add up to one or more.
    pub(super) share: f32,
    /// Whether connectors lead from one pane to the next, across a gutter that
    /// has the buttons too. Else the buttons are on top of the lines.
    pub(super) is_joined: bool,
}

const BASE: PaneRow = PaneRow {
    panes: &[Pane::Base],
    share: 35.0,
    is_joined: false,
};
const TEXTS: PaneRow = PaneRow {
    panes: &[Pane::Local, Pane::Result, Pane::Remote],
    share: 65.0,
    is_joined: true,
};
const SIDES: PaneRow = PaneRow {
    panes: &[Pane::Local, Pane::Remote],
    share: 40.0,
    is_joined: false,
};
const SIDES_AND_BASE: PaneRow = PaneRow {
    panes: &[Pane::Local, Pane::Base, Pane::Remote],
    ..SIDES
};
const RESULT: PaneRow = PaneRow {
    panes: &[Pane::Result],
    share: 60.0,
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
        let layout = display.layout.unwrap_or_else(|| {
            let numbers = self.numbers(cx);
            let text = character_width(&numbers, window, cx) * CHARACTERS + numbers.width;
            let gutters = gutter_width(UiScale::current(cx)) * 2.0;
            let room = display.width - map_width(cx);
            if room >= text * 3.0 + gutters {
                MergeLayout::Columns
            } else if room >= (text + self.buttons_width(cx)) * 2.0 {
                MergeLayout::Stacked
            } else {
                MergeLayout::Cards
            }
        });
        let previous = std::mem::replace(&mut self.layout, layout);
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
        let view = self.text_in_view(Pane::Result);
        let at = self.selected.filter(|&change| {
            let span = self.placement.change(Pane::Result, change);
            span.is_some_and(|span| view.contains(&span.start))
        });
        self.scrolling.reveal = self.scrolling.reveal.or(at);
        self.scrolling.anchor = self.placement.lines(Pane::Result).map(|lines| {
            let line = lines.line_at(view.start);
            Anchor {
                place: Place::Line(line),
                below_top: lines.line_top(line) - view.start,
            }
        });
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

    /// Which panes are on screen.
    pub(super) fn shown_panes(&self) -> [bool; PANES] {
        let rows = self.pane_rows();
        Pane::ALL.map(|pane| rows.iter().any(|row| row.panes.contains(&pane)))
    }

    /// The height of a pane's text in `body`, which has the headers of every
    /// row but the first in it.
    pub(super) fn pane_height(&self, pane: Pane, body: Bounds<Pixels>, cx: &App) -> Pixels {
        let rows = self.pane_rows();
        let header = content_header_height(UiScale::current(cx));
        let shared = body.size.height - header * (rows.len() - 1) as f32;
        let total: f32 = rows.iter().map(|row| row.share).sum();
        let own = rows.iter().find(|row| row.panes.contains(&pane));
        let own = own.map_or(0.0, |row| row.share / total);
        (shared * own - Scrollbar::gutter()).max(px(0.0))
    }

    /// The part of the window a row fills, with its line numbers and the
    /// scrollbars below its texts.
    pub(super) fn row_frame(&self, row: &PaneRow, numbers: &Numbers) -> Bounds<Pixels> {
        let bounds = |pane: Option<&Pane>| {
            pane.map(|pane| self.panes[pane.index()].scroll.bounds())
                .unwrap_or_default()
        };
        let (first, last) = (bounds(row.panes.first()), bounds(row.panes.last()));
        Bounds::from_corners(
            point(first.left() - numbers.width, first.top()),
            point(last.right(), last.bottom() + Scrollbar::gutter()),
        )
    }
}

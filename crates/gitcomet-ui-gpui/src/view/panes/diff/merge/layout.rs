//! Which panes stand beside each other, and how much of the height they get.

use super::paint::Numbers;
use super::scroll_map::PANES;
use super::{MergeView, Pane};
use crate::view::components::{Scrollbar, content_header_height};
use crate::view::conflict_resolver::document::MergeInput;
use gpui::{App, Bounds, Context, Pixels, point, px};

/// Panes beside each other, below a header of their own.
#[derive(Debug)]
pub(super) struct PaneRow {
    pub(super) panes: &'static [Pane],
    /// Its part of the height that the rows have together. A layout fills all
    /// of it only when the parts add up to one or more.
    pub(super) share: f32,
}

const BASE: PaneRow = PaneRow {
    panes: &[Pane::Base],
    share: 35.0,
};
const TEXTS: PaneRow = PaneRow {
    panes: &[Pane::Local, Pane::Result, Pane::Remote],
    share: 65.0,
};

impl MergeView {
    /// Whether the merge knows what the file said before both sides changed
    /// it.
    pub(in crate::view) fn has_base(&self) -> bool {
        self.document
            .as_ref()
            .is_some_and(|document| document.inputs().text(MergeInput::Base).is_some())
    }

    /// Whether the base has a pane of its own now.
    pub(super) fn shows_base_pane(&self) -> bool {
        self.has_base() && self.display.is_some_and(|display| display.base_pane)
    }

    /// The pane of the base was opened or closed, so every pane has another
    /// height now.
    pub(super) fn base_pane_toggled(&mut self, cx: &mut Context<Self>) {
        // Nobody has seen its colours yet.
        self.sync_syntax(Pane::Base, None, cx);
        // Keep the change in view that people are at.
        let seen = self
            .placement
            .changes_in(Pane::Result, &self.text_in_view(Pane::Result));
        self.scrolling.reveal = self.selected.filter(|change| seen.contains(change));
    }

    /// The panes on screen, from the top row to the bottom one.
    pub(super) fn pane_rows(&self) -> &'static [PaneRow] {
        if self.shows_base_pane() {
            &[BASE, TEXTS]
        } else {
            &[TEXTS]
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
        let header = content_header_height(crate::ui_scale::UiScale::current(cx));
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

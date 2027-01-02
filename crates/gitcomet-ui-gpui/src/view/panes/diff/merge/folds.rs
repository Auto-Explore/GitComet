//! The rows in place of lines that no side changed. Every pane folds the same
//! ones, so what is left stays side by side.

use super::layout::PaneRow;
use super::paint::Numbers;
use super::pane::{GapKind, PaneGap};
use super::{MergeView, Pane};
use crate::kit::RowGap;
use crate::kit::interaction::{ControlActivation, ControlInteractionExt as _};
use crate::kit::rope::Rope;
use crate::theme::AppTheme;
use crate::ui_scale::UiScale;
use crate::view::components::inline_icon_button;
use crate::view::conflict_resolver::document::{Fold, FoldEdge};
use crate::view::tooltip::GitCometTooltipExt as _;
use gpui::prelude::*;
use gpui::{AnyElement, Context, Pixels, Point, Rgba, SharedString, Size, div, point, size};
use std::ops::Range;

/// What a fold has behind it, in the panes and between them.
pub(super) fn fold_background(theme: AppTheme) -> Rgba {
    let strength = if theme.is_dark { 0.10 } else { 0.07 };
    crate::theme::with_alpha(theme.colors.foreground.secondary, strength)
}

impl MergeView {
    fn collapses_unchanged(&self) -> bool {
        self.display
            .is_some_and(|display| display.collapse_unchanged)
    }

    /// Fold what is unchanged now, where the changes have these `lines` in the
    /// result. Returns what is hidden there.
    pub(super) fn fold_unchanged(
        &mut self,
        lines: &[Range<usize>],
        result: &Rope,
        cx: &mut Context<Self>,
    ) -> Vec<(PaneGap, RowGap)> {
        let mut folds = std::mem::take(&mut self.folds);
        let Some(document) = self.document.as_ref() else {
            return Vec::new();
        };
        if self.collapses_unchanged() {
            let editor = self.input(Pane::Result).read(cx);
            folds.update(document, result, lines, |index| {
                let gap = self.fold_gap(Pane::Result, index)?;
                Some(editor.row_gap(gap)?.line)
            });
        } else {
            folds.clear();
        }
        let height = self.card_sizes.line;
        let gap =
            |fold: &Fold, pane: Pane| RowGap::fold(fold.lines(document, pane.input()), height);
        for pane in Pane::ALL {
            if pane != Pane::Result {
                let gaps = folds.iter().map(|fold| gap(fold, pane)).collect();
                self.input(pane)
                    .update(cx, |input, cx| input.set_row_gaps(gaps, cx));
            }
        }
        let kind = GapKind::Fold;
        let owner = |fold: &Fold| PaneGap {
            change: fold.changes_above(),
            kind,
        };
        let hidden = folds
            .iter()
            .map(|fold| (owner(fold), gap(fold, Pane::Result)))
            .collect();
        self.folds = folds;
        hidden
    }

    /// Which gap of a pane's editor a fold is.
    pub(super) fn fold_gap(&self, pane: Pane, index: usize) -> Option<usize> {
        if pane == Pane::Result {
            self.fold_gaps.get(index).copied()
        } else {
            Some(index)
        }
    }

    /// Show the lines of a fold, or some of them at one end.
    fn open_fold(
        &mut self,
        pane: Pane,
        index: usize,
        edge: Option<FoldEdge>,
        cx: &mut Context<Self>,
    ) {
        match edge {
            Some(edge) => self.folds.open_edge(index, edge),
            None => self.folds.open(index),
        }
        // What is above the fold stays where it is.
        self.scrolling.leader = Some(pane);
        self.lines_moved(cx);
        cx.notify();
    }

    /// Show a line of a pane if a fold hides it, with some lines around it.
    pub(super) fn unfold_line(&mut self, pane: Pane, line: usize, cx: &mut Context<Self>) {
        if let Some(document) = &self.document
            && self.folds.open_line(document, pane.input(), line)
        {
            self.lines_moved(cx);
        }
    }

    /// The rows of the folds in view, on top of a row of panes.
    pub(super) fn fold_rows(
        &self,
        row: &PaneRow,
        numbers: &Numbers,
        cx: &mut Context<Self>,
    ) -> Vec<(Point<Pixels>, AnyElement)> {
        let mut rows = Vec::new();
        for &pane in row.panes {
            let bounds = self.panes[pane.index()].scroll.bounds();
            let margin = numbers.margin(pane);
            let left = bounds.left() - margin;
            for index in self.placement.folds_in(pane, &self.text_in_view(pane)) {
                let Some(span) = self.placement.fold(pane, index) else {
                    continue;
                };
                let size = size(bounds.right() - left, span.end - span.start);
                let origin = point(left, self.window_y(pane, span.start));
                rows.push((origin, self.fold_row(pane, index, size, margin, cx)));
            }
        }
        rows
    }

    /// Says how many lines a fold hides. A press shows all of them, and its
    /// arrows some more.
    fn fold_row(
        &self,
        pane: Pane,
        index: usize,
        size: Size<Pixels>,
        margin: Pixels,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let (theme, scale) = (self.theme, UiScale::current(cx));
        let fold = &self.folds[index];
        let changes = self.document.as_ref().map_or(0, |it| it.changes().len());
        let is_between = [
            (FoldEdge::Top, fold.changes_above() > 0),
            (FoldEdge::Bottom, fold.changes_above() < changes),
        ];
        let arrows: Vec<_> = is_between
            .into_iter()
            .filter(|(_, has_change)| *has_change && !fold.is_short())
            .map(|(edge, _)| self.fold_arrow(pane, index, edge, size.height, cx))
            .collect();
        let label: SharedString = format!("{} unchanged lines", fold.len()).into();
        let id = pane.fold_id();
        div()
            .id((id, index))
            .debug_selector(move || format!("{id}_{index}"))
            .w(size.width)
            .h(size.height)
            .flex()
            .items_center()
            .gap(scale.px(4.0))
            .cursor_pointer()
            .font(crate::font_preferences::current_ui_font(cx))
            .text_size(scale.ui_text(12.0))
            .text_color(theme.colors.foreground.secondary)
            .whitespace_nowrap()
            .child(
                div()
                    .flex()
                    .flex_none()
                    .justify_end()
                    .min_w(margin)
                    .children(arrows),
            )
            .child(label)
            .on_activate(
                false,
                ControlActivation::PreserveFocus,
                cx.listener(move |this, _, _, cx| this.open_fold(pane, index, None, cx)),
            )
            .gitcomet_tooltip(theme, "Show all of these lines".into())
            .into_any_element()
    }

    /// Shows more of the lines of a fold that are next to a change.
    fn fold_arrow(
        &self,
        pane: Pane,
        index: usize,
        edge: FoldEdge,
        height: Pixels,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let scale = UiScale::current(cx);
        let (id, icon, tooltip) = match edge {
            FoldEdge::Top => ("top", "icons/chevron_down.svg", "Show more lines above"),
            FoldEdge::Bottom => ("bottom", "icons/chevron_up.svg", "Show more lines below"),
        };
        let pane_id = pane.fold_id();
        inline_icon_button(
            id,
            self.theme,
            scale.px(18.0).min(height),
            icon,
            scale.px(10.0),
            self.theme.colors.accent.foreground,
            true,
        )
        .debug_selector(move || format!("{pane_id}_{index}_{id}"))
        .on_activate(
            false,
            ControlActivation::Nested,
            cx.listener(move |this, _, _, cx| this.open_fold(pane, index, Some(edge), cx)),
        )
        .gitcomet_tooltip(self.theme, tooltip.into())
        .into_any_element()
    }
}

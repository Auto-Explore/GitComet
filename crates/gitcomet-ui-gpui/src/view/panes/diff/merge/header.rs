//! The titles above the panes.

use super::buttons::side_name;
use super::layout::{MergeLayout, PaneRow};
use super::paint::Numbers;
use super::render::{divider, gutter_width};
use super::{MergeEvent, MergeView, Pane};
use crate::theme::AppTheme;
use crate::ui_scale::UiScale;
use crate::view::components::{Button, ButtonStyle, content_header_height};
use crate::view::conflict_resolver::document::MergeSide;
use crate::view::icons::svg_icon;
use gpui::prelude::*;
use gpui::{App, Context, Div, Pixels, SharedString, Stateful, div, px};

fn title(text: SharedString, theme: AppTheme) -> Div {
    div()
        .min_w(px(0.0))
        .truncate()
        .font_weight(gpui::FontWeight::SEMIBOLD)
        .text_color(theme.colors.foreground.primary)
        .child(text)
}

/// What a button does that uses one side everywhere.
pub(in crate::view) fn take_all_tooltip(side: MergeSide) -> SharedString {
    format!("Use {} for every conflict that is left", side_name(side)).into()
}

/// Give an element a name for the tests to find it by.
fn named(selector: &'static str, element: Div) -> Div {
    element.debug_selector(move || selector.into())
}

fn hint(text: SharedString, theme: AppTheme) -> Div {
    div()
        .flex_none()
        .text_color(theme.colors.foreground.secondary)
        .child(text)
}

/// What a header says about one pane.
fn cell(scale: UiScale) -> Div {
    div()
        .size_full()
        .flex()
        .items_center()
        .gap(scale.px(8.0))
        .px(scale.px(8.0))
}

/// Puts a cell above its pane, which has `part` of the width that the texts
/// share, and `more` beside its text.
fn above_pane(cell: Div, part: f32, more: Pixels) -> Div {
    div()
        .flex_grow(part)
        .flex_shrink(1.0)
        .flex_basis(more)
        .min_w(px(0.0))
        .h_full()
        .overflow_hidden()
        .child(cell)
}

impl MergeView {
    /// The header of a row of panes. `beside` is how much wider it is than they
    /// are, for what stands at their right.
    pub(super) fn header(&self, row: &PaneRow, beside: Pixels, cx: &mut Context<Self>) -> Div {
        let theme = self.theme;
        let scale = UiScale::current(cx);
        let header = div()
            .flex()
            .flex_none()
            .w_full()
            .h(content_header_height(scale))
            .border_b_1()
            .border_color(theme.colors.stroke.subtle)
            .bg(theme.colors.surface.panel)
            .text_size(scale.ui_text(13.0));
        let numbers = self.numbers(cx);
        let parts = self.borders().parts(row.split);
        if row.is_joined {
            return self.joined_header(header, parts, &numbers, beside, cx);
        }
        let last = row.panes.len() - 1;
        let mut header = header;
        for (position, (&pane, part)) in row.panes.iter().zip(parts).enumerate() {
            if position > 0 {
                header = header.child(divider(theme));
            }
            let more = if position == last { beside } else { px(0.0) };
            let cell = self.pane_header(pane, cell(scale), cx);
            let cell = cell.pr(scale.px(8.0) + more);
            header = header.child(above_pane(cell, part, numbers.margin(pane) + more));
        }
        header
    }

    /// The titles above panes that connectors join. What takes a whole side is
    /// next to the result.
    fn joined_header(
        &self,
        header: Div,
        [local, result, remote]: [f32; 3],
        numbers: &Numbers,
        beside: Pixels,
        cx: &mut Context<Self>,
    ) -> Div {
        let scale = UiScale::current(cx);
        let gutter = gutter_width(scale);
        let above_local = cell(scale)
            .child(self.side_header(MergeSide::Local, cx))
            .child(div().flex_1())
            .child(self.take_all(MergeSide::Local, cx));
        let above_result = self.pane_header(Pane::Result, cell(scale), cx);
        let above_remote = cell(scale)
            .child(self.take_all(MergeSide::Remote, cx))
            .child(div().flex_1())
            .child(self.side_header(MergeSide::Remote, cx));
        header
            .debug_selector(|| "merge_headers".into())
            .child(above_pane(
                above_local,
                local,
                numbers.margin(Pane::Local) + gutter,
            ))
            .child(above_pane(
                above_result,
                result,
                numbers.margin(Pane::Result),
            ))
            .child(above_pane(
                above_remote,
                remote,
                numbers.margin(Pane::Remote) + gutter + beside,
            ))
    }

    /// The title of a pane, in a `cell` of the header.
    fn pane_header(&self, pane: Pane, cell: Div, cx: &mut Context<Self>) -> Div {
        let side = match pane {
            Pane::Local => MergeSide::Local,
            Pane::Remote => MergeSide::Remote,
            Pane::Base => return self.base_header(cell, cx),
            Pane::Result => {
                let title = title("Result".into(), self.theme).flex_none();
                let hint = hint("type anywhere to edit".into(), self.theme);
                return cell
                    .child(named("merge_title_result", title))
                    .child(hint.flex_initial().min_w(px(0.0)).truncate());
            }
        };
        cell.child(self.side_header(side, cx))
            .child(div().flex_1())
            .child(self.take_all(side, cx))
    }

    fn base_header(&self, cell: Div, cx: &mut Context<Self>) -> Div {
        let theme = self.theme;
        let scale = UiScale::current(cx);
        let color = theme.colors.foreground.secondary;
        let icon = |path| svg_icon(path, color, scale.px(14.0)).flex_none();
        let close = Button::new("merge_base_hide", "")
            .style(ButtonStyle::Transparent)
            .start_slot(icon("icons/generic_close.svg"))
            .no_focus()
            .tooltip("Hide the base")
            .on_click(theme, cx, |_, _, _, cx| cx.emit(MergeEvent::HideBasePane));
        cell.debug_selector(|| "merge_base_header".into())
            .gap(scale.px(6.0))
            .child(icon("icons/layers.svg"))
            .child(named("merge_title_base", title("Base".into(), theme)))
            .child(
                div()
                    .flex_1()
                    .min_w(px(0.0))
                    .truncate()
                    .text_color(color)
                    .child("the version both sides started from, read-only"),
            )
            .child(close)
    }

    fn side_header(&self, side: MergeSide, cx: &App) -> Div {
        let selector = match side {
            MergeSide::Local => "merge_title_local",
            MergeSide::Remote => "merge_title_remote",
        };
        named(selector, self.side_title(side, cx))
    }

    /// The branch or commit a side comes from, and which side it is.
    pub(super) fn side_title(&self, side: MergeSide, cx: &App) -> Div {
        match self.names.of(side) {
            Some(name) => self
                .branch_title(name.clone(), cx)
                .child(hint(side_name(side).into(), self.theme)),
            None => self.branch_title(side_name(side).into(), cx),
        }
    }

    pub(super) fn branch_title(&self, name: SharedString, cx: &App) -> Div {
        let theme = self.theme;
        let scale = UiScale::current(cx);
        let icon = svg_icon(
            "icons/git_branch.svg",
            theme.colors.accent.foreground,
            scale.px(14.0),
        )
        .flex_none();
        div()
            .flex()
            .items_center()
            .min_w(px(0.0))
            .gap(scale.px(6.0))
            .child(icon)
            .child(title(name, theme))
    }

    /// Resolve every conflict that is left with one side.
    fn take_all(&self, side: MergeSide, cx: &mut Context<Self>) -> Stateful<Div> {
        let theme = self.theme;
        let scale = UiScale::current(cx);
        let is_done = self
            .document
            .as_ref()
            .is_none_or(|document| document.open_conflict_count() == 0);
        let icon = svg_icon(
            self.arrow_icon(side),
            theme.colors.foreground.secondary,
            scale.px(14.0),
        );
        let id = match side {
            MergeSide::Local => "merge_take_all_local",
            MergeSide::Remote => "merge_take_all_remote",
        };
        let button = Button::new(id, "Take all")
            .style(ButtonStyle::Transparent)
            .no_focus()
            .disabled_when(is_done, "No conflict is left to decide")
            .tooltip(take_all_tooltip(side));
        // The arrow is on the side of the button that it points to.
        let points_left = self.layout() == MergeLayout::Columns && side == MergeSide::Remote;
        let button = if points_left {
            button.start_slot(icon)
        } else {
            button.end_slot(icon)
        };
        button.on_click(theme, cx, move |this, _, _, cx| this.pick_all(side, cx))
    }
}

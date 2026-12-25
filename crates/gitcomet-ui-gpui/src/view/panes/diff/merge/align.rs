//! Putting lines beside each other by hand, where the comparison of the texts
//! found others.

use super::buttons::side_name;
use super::paint::MARK_WIDTH;
use super::{MergeView, Pane};
use crate::kit::components::secondary_shortcut;
use crate::ui_runtime::background_compute_with_priority;
use crate::ui_scale::UiScale;
use crate::view::components::{Button, ButtonStyle, content_header_height};
use crate::view::conflict_resolver::document::{MarkedLines, MergeDocument, MergeInput, MergeSide};
use crate::view::icons::svg_icon;
use gitcomet_core::merge::ManualAlignmentList;
use gpui::prelude::*;
use gpui::{Context, Div, Priority, SharedString, Task, div, px};
use std::ops::Range;

pub(super) const ALIGNED_ALREADY: &str = "These lines are beside each other already.";
const TOO_LARGE: &str = "These files are too large to be compared again.";

/// How far somebody is with aligning lines.
pub(super) enum Aligning {
    /// It was asked for without any lines selected.
    Asked,
    /// The lines of one text wait for those of another.
    Marked(MergeInput, Range<usize>),
    /// The texts are compared anew. Dropping the task stops that.
    Comparing {
        marked: MarkedLines,
        _task: Task<()>,
    },
    /// Nothing came of it, for this reason.
    Refused(&'static str),
}

fn input_name(input: MergeInput) -> &'static str {
    match input {
        MergeInput::Base => "Base",
        MergeInput::Local => side_name(MergeSide::Local),
        MergeInput::Remote => side_name(MergeSide::Remote),
    }
}

/// "line 4 of Local", or "lines 4–6 of Local".
fn lines_name(input: MergeInput, lines: &Range<usize>) -> String {
    let input = input_name(input);
    match lines.len() {
        1 => format!("line {} of {input}", lines.end),
        _ => format!("lines {}–{} of {input}", lines.start + 1, lines.end),
    }
}

impl MergeView {
    /// The lines of an input that are marked.
    pub(super) fn marked_lines(&self, input: MergeInput) -> Option<&Range<usize>> {
        match self.aligning.as_ref()? {
            Aligning::Marked(own, lines) => (*own == input).then_some(lines),
            Aligning::Comparing { marked, .. } => marked[input as usize].as_ref(),
            Aligning::Asked | Aligning::Refused(_) => None,
        }
    }

    /// What aligning the selected lines of a pane does next. `None` for the
    /// result, which is not compared with anything.
    pub(in crate::view) fn align_label(&self, pane: Pane) -> Option<String> {
        let input = pane.input()?;
        Some(match &self.aligning {
            Some(Aligning::Marked(marked, lines)) if *marked != input => {
                format!("Align with {}", lines_name(*marked, lines))
            }
            _ => "Align selected lines…".into(),
        })
    }

    /// Mark the selected lines, or put them beside those that are marked in
    /// another text.
    pub(in crate::view) fn align(&mut self, cx: &mut Context<Self>) {
        let selected = self.selected_lines(cx);
        let selected = selected.and_then(|(pane, lines)| Some((pane.input()?, lines)));
        let marked = match &self.aligning {
            Some(Aligning::Marked(input, lines)) => Some((*input, lines.clone())),
            _ => None,
        };
        self.aligning = match (marked, selected) {
            (Some((input, lines)), Some((other, others))) if input != other => {
                let mut marked = MarkedLines::default();
                marked[input as usize] = Some(lines);
                marked[other as usize] = Some(others);
                self.compare(marked, cx)
            }
            (_, Some((input, lines))) => Some(Aligning::Marked(input, lines)),
            (Some((input, lines)), None) => Some(Aligning::Marked(input, lines)),
            (None, None) => Some(Aligning::Asked),
        };
        cx.notify();
    }

    /// Returns whether somebody was aligning lines.
    pub(in crate::view) fn stop_aligning(&mut self, cx: &mut Context<Self>) -> bool {
        let was_aligning = self.aligning.take().is_some();
        if was_aligning {
            cx.notify();
        }
        was_aligning
    }

    pub(in crate::view) fn has_alignments(&self) -> bool {
        self.document
            .as_ref()
            .is_some_and(|document| !document.alignments().is_empty())
    }

    /// Compare the texts without anything that was aligned by hand.
    pub(in crate::view) fn clear_alignments(&mut self, cx: &mut Context<Self>) {
        self.aligning = None;
        if self.has_alignments() {
            self.aligning = self.compare(MarkedLines::default(), cx);
        }
        cx.notify();
    }

    /// Compare the texts anew, beside the main thread: with the marked lines
    /// beside each other, or without any alignment when there are none.
    fn compare(&self, marked: MarkedLines, cx: &mut Context<Self>) -> Option<Aligning> {
        let document = self.document.clone()?;
        let lines = marked.clone();
        let compare = move || {
            let alignments = if lines.iter().any(Option::is_some) {
                document.alignments_with(&lines)
            } else {
                ManualAlignmentList::new()
            };
            document.compared_with(alignments)
        };
        let lines = marked.clone();
        let task = cx.spawn(async move |view, cx| {
            let executor = cx.background_executor();
            let compared = background_compute_with_priority(executor, Priority::High, compare);
            let compared = compared.await;
            let _ = view.update(cx, |view, cx| view.show_comparison(&lines, compared, cx));
        });
        Some(Aligning::Comparing {
            marked,
            _task: task,
        })
    }

    /// Take over what a new comparison found where that is something else.
    fn show_comparison(
        &mut self,
        marked: &MarkedLines,
        compared: Option<(MergeDocument, String)>,
        cx: &mut Context<Self>,
    ) {
        cx.notify();
        self.aligning = None;
        let Some(document) = &self.document else {
            return;
        };
        let Some((compared, fresh)) = compared else {
            self.aligning = Some(Aligning::Refused(TOO_LARGE));
            return;
        };
        let is_marked = marked.iter().any(Option::is_some);
        if is_marked && document.compared() == compared.compared() {
            self.aligning = Some(Aligning::Refused(ALIGNED_ALREADY));
            return;
        }
        let result = self.input(Pane::Result).read(cx).text_snapshot().rope();
        let (document, result) = document.with_changes_of(&compared, &fresh, &result);
        let change = MergeInput::ALL.into_iter().find_map(|input| {
            let lines = marked[input as usize].as_ref()?;
            let mut changes = document.changes_in_lines(input, lines);
            changes.find(|&index| {
                let change = document.change(index);
                change.is_some_and(|change| !change.lines(input).is_empty())
            })
        });
        self.change_into(document, result, cx);
        if let Some(change) = change {
            self.show_change(change, cx);
        }
    }

    /// Says what to do next while somebody aligns lines.
    pub(super) fn aligning_hint(&self) -> Option<SharedString> {
        let texts = |except: Option<MergeInput>| {
            let names: Vec<_> = [MergeInput::Local, MergeInput::Base, MergeInput::Remote]
                .into_iter()
                .filter(|&input| Some(input) != except)
                .filter(|&input| input != MergeInput::Base || self.has_base())
                .map(input_name)
                .collect();
            match names.split_last() {
                Some((last, [])) => last.to_string(),
                Some((last, names)) => format!("{} or {last}", names.join(", ")),
                None => String::new(),
            }
        };
        let key = secondary_shortcut("Y");
        Some(match self.aligning.as_ref()? {
            Aligning::Asked => format!("Select lines in {}, then press {key}.", texts(None)).into(),
            Aligning::Marked(input, lines) => format!(
                "Marked {}. Select the matching lines in {}, then press {key}.",
                lines_name(*input, lines),
                texts(Some(*input))
            )
            .into(),
            Aligning::Comparing { .. } => "Comparing the texts again…".into(),
            Aligning::Refused(reason) => (*reason).into(),
        })
    }

    /// The line below the panes that [`Self::aligning_hint`] is on.
    pub(super) fn aligning_strip(&self, cx: &mut Context<Self>) -> Option<Div> {
        let hint = self.aligning_hint()?;
        let theme = self.theme;
        let scale = UiScale::current(cx);
        let icon = |path, color| svg_icon(path, color, scale.px(14.0)).flex_none();
        let close = Button::new("merge_aligning_stop", "")
            .style(ButtonStyle::Transparent)
            .start_slot(icon(
                "icons/generic_close.svg",
                theme.colors.foreground.secondary,
            ))
            .no_focus()
            .tooltip("Stop aligning lines")
            .on_click(theme, cx, |this, _, _, cx| {
                this.stop_aligning(cx);
            });
        Some(
            div()
                .debug_selector(|| "merge_aligning".into())
                .flex()
                .flex_none()
                .items_center()
                .w_full()
                .min_h(content_header_height(scale))
                .px(scale.px(8.0))
                .py(scale.px(4.0))
                .gap(scale.px(6.0))
                .border_t_1()
                .border_color(theme.colors.stroke.subtle)
                .bg(theme.colors.surface.panel)
                .text_size(scale.ui_text(13.0))
                .text_color(theme.colors.foreground.primary)
                .child(icon("icons/link.svg", theme.colors.accent.foreground))
                .child(div().flex_1().min_w(px(0.0)).child(hint))
                .child(close),
        )
    }

    /// The frame around marked lines among those of an excerpt.
    pub(super) fn excerpt_mark(&self, input: MergeInput, lines: &Range<usize>) -> Option<Div> {
        let marked = self.marked_lines(input)?;
        let start = marked.start.max(lines.start);
        let end = marked.end.min(lines.end);
        let height = |count: usize| self.card_sizes.line * count as f32;
        (start < end).then(|| {
            div()
                .debug_selector(|| "merge_marked_excerpt".into())
                .absolute()
                .left_0()
                .right_0()
                .top(height(start - lines.start))
                .h(height(end - start))
                .border(MARK_WIDTH)
                .border_dashed()
                .border_color(self.theme.colors.accent.solid)
        })
    }
}

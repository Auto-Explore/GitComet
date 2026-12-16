//! What extensions put on a sidebar row's one line: a contributed row's
//! parts, and a decoration's note and status on a built-in row.

use super::*;
use gitcomet_extension_api::{SidebarRow, SidebarSpan};

impl SidebarRowContext {
    /// A time as the sidebar's rows write it: "5m", "2d".
    pub(in crate::view) fn short_time(&self, at: std::time::SystemTime) -> SharedString {
        let secs = at
            .duration_since(std::time::UNIX_EPOCH)
            .map_or(0, |since| since.as_secs() as i64);
        date_time::format_relative_time_short(secs, self.now).into()
    }

    /// An extension's detail as a note on a row's line: a "·", then its
    /// spans, with texts and times run together into one text that is cut at
    /// its end. `None` when it has no spans. Callers let it give way.
    pub(in crate::view) fn extension_note(
        &self,
        spans: &[SidebarSpan],
        selector: String,
        cx: &gpui::Context<SidebarPaneView>,
    ) -> Option<gpui::Div> {
        self.extension_note_but(spans, None, selector, cx)
    }

    /// [`Self::extension_note`] leaving out span `skip`, such as a time drawn
    /// at the row's end.
    fn extension_note_but(
        &self,
        spans: &[SidebarSpan],
        skip: Option<usize>,
        selector: String,
        cx: &gpui::Context<SidebarPaneView>,
    ) -> Option<gpui::Div> {
        if spans.len() <= usize::from(skip.is_some()) {
            return None;
        }
        let theme = self.theme;
        let secondary = theme.colors.foreground.secondary;
        let mut parts: Vec<AnyElement> = vec![div().flex_none().child("\u{b7}").into_any_element()];
        let mut run = NoteRun::default();
        for (ix, span) in spans.iter().enumerate().filter(|(ix, _)| Some(*ix) != skip) {
            match span {
                SidebarSpan::Text { text, tone } => run.push(ix, text, tone_color(theme, *tone)),
                SidebarSpan::Time(at) => run.push(ix, &self.short_time(*at), secondary),
                span => {
                    parts.extend(run.take(self, &selector, cx));
                    parts.push(self.span(span, &selector, ix));
                }
            }
        }
        parts.extend(run.take(self, &selector, cx));
        Some(
            div()
                .debug_selector(move || selector.clone())
                .flex()
                .items_center()
                .gap(self.gap())
                .text_size(theme.ui_text(12.0))
                .text_color(secondary)
                .children(parts),
        )
    }

    /// `first`, then `then`, which gives way first, as one note; `gap` must
    /// be the line's own gap. Either alone is itself.
    pub(in crate::view) fn notes(
        &self,
        first: Option<gpui::Div>,
        then: Option<gpui::Div>,
        gap: Pixels,
    ) -> Option<gpui::Div> {
        match (first, then) {
            (Some(first), Some(then)) => Some(
                div()
                    .flex()
                    .items_center()
                    .gap(gap)
                    .child(first.min_w(px(0.0)).overflow_hidden())
                    .child(self.gives_way(then, gap)),
            ),
            (first, then) => first.or(then),
        }
    }

    /// A one-line row's `lead`, a name and its notes, then `status`: parts
    /// that stay whole and give way last first so the lead keeps `floor`.
    pub(in crate::view) fn status_line(
        &self,
        floor: gpui::Div,
        lead: gpui::Div,
        status: impl IntoIterator<Item = AnyElement>,
    ) -> gpui::Div {
        self.fitted_line(self.part_gap())
            .flex_1()
            .min_w(px(0.0))
            .h_full()
            .child(self.lead_box(floor, lead.flex().items_center().overflow_hidden()))
            .children(status)
    }

    /// The least room a row keeps for its name before its status goes.
    pub(in crate::view) fn label_floor(&self, name: &SharedString) -> gpui::Div {
        self.name_floor(name, ROW_NAME_FLOOR_PX)
    }

    /// `name` followed by a "·" note that gives way before it is cut.
    pub(in crate::view) fn name_and_note(
        &self,
        name: impl IntoElement,
        note: Option<gpui::Div>,
    ) -> gpui::Div {
        let gap = self.px(ROW_NOTE_GAP_PX);
        div()
            .flex()
            .items_center()
            .overflow_hidden()
            .gap(gap)
            .child(name)
            .children(note.map(|note| self.gives_way(note, gap)))
    }

    /// A contributed row's line after its icon: its label, its detail as a
    /// note, then its mark and trailing spans as status. Also returns the
    /// row's time, the first time span of the detail or else of the trailing
    /// spans, which the caller puts at the row's end instead.
    pub(in crate::view) fn contributed_line(
        &self,
        id: &str,
        row: &SidebarRow,
        cx: &gpui::Context<SidebarPaneView>,
    ) -> (gpui::Div, Option<std::time::SystemTime>) {
        let theme = self.theme;
        let line = &row.line;
        let detail = row.detail.as_ref().map_or(&[][..], |detail| &detail.spans);
        // The time ends the row, so its own spans leave it out.
        let (time, detail_skip, trailing_skip) = match time_span(detail) {
            Some((at, ix)) => (Some(at), Some(ix), None),
            None => match time_span(&line.trailing) {
                Some((at, ix)) => (Some(at), None, Some(ix)),
                None => (None, None, None),
            },
        };
        let label_selector = format!("{id}_label");
        let label = div()
            .debug_selector(move || label_selector.clone())
            .min_w(px(0.0))
            .overflow_hidden()
            .whitespace_nowrap()
            .text_ellipsis()
            .text_size(theme.ui_text(14.0))
            .text_color(theme.colors.foreground.primary)
            .child(line.label.clone());
        let note = self.extension_note_but(detail, detail_skip, format!("{id}_detail"), cx);
        let mark_selector = format!("{id}_mark");
        let mark = line.mark.as_ref().map(|mark| {
            div()
                .debug_selector(move || mark_selector.clone())
                .flex_none()
                .child(crate::view::hosted::row_mark(
                    mark,
                    ui_scale::UiScale::from_percent(self.ui_scale_percent)
                        .with_appearance(theme.metrics),
                ))
                .into_any_element()
        });
        let trailing = self
            .trailing_spans_but(&line.trailing, trailing_skip, format!("{id}_spans"))
            .map(IntoElement::into_any_element);
        let line = self.status_line(
            self.label_floor(&line.label),
            self.name_and_note(label, note),
            mark.into_iter().chain(trailing),
        );
        (line, time)
    }
}

/// Texts of a note that run together, each in its tone's colour.
#[derive(Default)]
struct NoteRun {
    /// The index of the run's first span, which names it.
    first: usize,
    text: String,
    colors: Vec<(std::ops::Range<usize>, gpui::Rgba)>,
}

impl NoteRun {
    fn push(&mut self, ix: usize, text: &str, color: gpui::Rgba) {
        if self.text.is_empty() {
            self.first = ix;
        } else {
            self.text.push(' ');
        }
        let start = self.text.len();
        self.text.push_str(text);
        self.colors.push((start..self.text.len(), color));
    }

    /// The run so far as one text that is cut at its end, and a new run.
    fn take(
        &mut self,
        ctx: &SidebarRowContext,
        note: &str,
        cx: &gpui::Context<SidebarPaneView>,
    ) -> Option<AnyElement> {
        if self.text.is_empty() {
            return None;
        }
        let secondary = ctx.theme.colors.foreground.secondary;
        let highlights: Vec<_> = self
            .colors
            .drain(..)
            .filter(|(_, color)| *color != secondary)
            .map(|(range, color)| {
                (
                    range,
                    gpui::HighlightStyle {
                        color: Some(color.into_color()),
                        ..Default::default()
                    },
                )
            })
            .collect();
        let text = std::mem::take(&mut self.text);
        let selector = format!("{note}_text_{}", self.first);
        Some(
            div()
                .debug_selector(move || selector)
                .min_w(px(0.0))
                .overflow_hidden()
                .child(
                    components::TruncatedText::new(text, ctx.theme.ui_text(12.0))
                        .highlights(highlights)
                        // Explicit: TruncatedText's deferred measure misses ancestor colours.
                        .text_color(secondary)
                        .render(cx),
                )
                .into_any_element(),
        )
    }
}

/// The first time span in `spans`, and where it is.
fn time_span(spans: &[SidebarSpan]) -> Option<(std::time::SystemTime, usize)> {
    spans.iter().enumerate().find_map(|(ix, span)| match span {
        SidebarSpan::Time(at) => Some((*at, ix)),
        _ => None,
    })
}

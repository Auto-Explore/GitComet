//! Some lines of a text in an editor of their own, to show them away from their
//! place in the file.

use super::paint::Numbers;
use super::pane::editor;
use super::{MergeView, Pane};
use crate::kit::click::PointerClickExt as _;
use crate::kit::{HighlightProvider, HighlightProviderResult, TextInput};
use crate::view::components::Scrollbar;
use crate::view::conflict_resolver::document::{InputText, MergeInput};
use gpui::prelude::*;
use gpui::{
    App, Context, Div, Entity, MouseButton, Pixels, Point, ScrollHandle, SharedString, div, px,
};
use std::ops::Range;
use std::rc::Rc;

/// What wrapped lines leave free at their end.
pub(super) const WRAP_MARGIN: Pixels = px(8.0);

pub(super) struct Excerpt {
    pub(super) input: Entity<TextInput>,
    pub(super) scroll: ScrollHandle,
    pub(super) lines: Range<usize>,
    /// Where they are in the whole text, without the end of the last one.
    bytes: Range<usize>,
    /// The commits they came with, each with the first line it wrote, once that
    /// is known.
    pub(super) commits: Option<Rc<[usize]>>,
}

/// `text` without the end of its last line.
pub(super) fn without_line_end(text: &str) -> &str {
    let text = text.strip_suffix('\n').unwrap_or(text);
    text.strip_suffix('\r').unwrap_or(text)
}

impl Excerpt {
    pub(super) fn new(text: &InputText, lines: Range<usize>, cx: &mut Context<MergeView>) -> Self {
        let own = without_line_end(text.slice(&lines));
        let start = text.bytes(&lines).start;
        let scroll = ScrollHandle::new();
        let input = editor(true, &scroll, cx);
        input.update(cx, |input, cx| {
            input.set_wrap_margin(WRAP_MARGIN, cx);
            input.set_text(own.to_string(), cx);
        });
        Self {
            input,
            scroll,
            lines,
            bytes: start..start + own.len(),
            commits: None,
        }
    }

    /// How many rows its lines wrap to, once they were laid out.
    pub(super) fn rows(&self, cx: &App) -> Option<usize> {
        let rows = self.input.read(cx).wrap_projection(self.lines.len());
        (rows.generation() > 0).then(|| rows.total_rows())
    }

    /// Where `bytes` of the whole text are in this one.
    pub(super) fn own_bytes(&self, bytes: Range<usize>) -> Range<usize> {
        let own = |offset: usize| offset.clamp(self.bytes.start, self.bytes.end) - self.bytes.start;
        own(bytes.start)..own(bytes.end)
    }

    /// Give the lines the colours they have in the whole text.
    pub(super) fn colour(&self, key: u64, whole: HighlightProvider, cx: &mut Context<MergeView>) {
        let own = self.bytes.clone();
        let length = own.len();
        let provider = HighlightProvider::with_pending(
            move |bytes: Range<usize>| {
                let there = own.start + bytes.start..own.start + bytes.end;
                let found = whole.resolve(there.clone());
                let highlights = found.highlights.into_iter().map(|(range, style)| {
                    let start = range.start.clamp(there.start, there.end) - own.start;
                    let end = range.end.clamp(there.start, there.end) - own.start;
                    (start..end.max(start), style)
                });
                HighlightProviderResult {
                    highlights: highlights.collect(),
                    pending: found.pending,
                }
            },
            || 0,
            || false,
        );
        self.input.update(cx, |input, cx| {
            input.set_highlight_provider_with_key(key, provider, length, cx);
        });
    }
}

/// Whether `handle` still follows a wheel that just moved it by `delta`.
fn follows_wheel(handle: &ScrollHandle, delta: Point<Pixels>) -> bool {
    let (offset, max) = (handle.offset(), handle.max_offset());
    let moved = |offset: Pixels, delta: Pixels, max: Pixels| {
        let within = |offset: Pixels| offset.clamp(-max.max(px(0.0)), px(0.0));
        within(offset) != within(offset - delta)
    };
    moved(offset.x, delta.x, max.x) || moved(offset.y, delta.y, max.y)
}

impl MergeView {
    /// Forget some excerpts. Whoever has the keyboard in one goes on in the
    /// result.
    pub(super) fn drop_excerpts(&mut self, excerpts: impl IntoIterator<Item = Excerpt>, cx: &App) {
        let focus = |excerpt: Excerpt| excerpt.input.read(cx).focus_handle();
        self.left_focus.extend(excerpts.into_iter().map(focus));
    }

    /// The excerpt of a change from `input` and its scrollbars, with `column` at
    /// its left that is `left` wide. The one below it takes `strip`, which is
    /// nothing when no line needs it.
    pub(super) fn excerpt_area(
        &self,
        (change, input): (usize, MergeInput),
        excerpt: &Excerpt,
        id: String,
        column: impl IntoElement,
        left: Pixels,
        strip: Pixels,
        numbers: &Numbers,
        cx: &mut Context<Self>,
    ) -> Div {
        let theme = self.theme;
        let selector = id.clone();
        let vertical = SharedString::from(format!("{id}_scrollbar"));
        let horizontal = SharedString::from(format!("{id}_hscrollbar"));
        let scroll = excerpt.scroll.clone();
        let lines = div()
            .id(SharedString::from(id))
            .debug_selector(move || selector)
            .flex_1()
            .min_w(px(0.0))
            .h_full()
            .overflow_scroll()
            .track_scroll(&excerpt.scroll)
            .flex()
            .flex_col()
            .items_start()
            // The menu is about this text, not about the result below it.
            .on_pointer_click(
                MouseButton::Right,
                cx.listener(move |this, event, window, cx| {
                    let pane = Pane::of_input(input);
                    this.ask_for_menu(pane, Some(change), event, window, cx);
                }),
            )
            .child(excerpt.input.clone())
            .children(self.excerpt_mark(input, &excerpt.lines));
        div()
            .relative()
            .font_family(numbers.font_family())
            .flex()
            // What is behind still scrolls, but only once this is at its end.
            .on_scroll_wheel(move |event, window, cx| {
                let delta = event.delta.pixel_delta(window.line_height());
                if follows_wheel(&scroll, delta) {
                    cx.stop_propagation();
                }
            })
            .child(column)
            .child(lines)
            .pb(strip)
            .child(Scrollbar::new(vertical, excerpt.scroll.clone()).render(theme))
            .when(strip > px(0.0), |area| {
                let bar = Scrollbar::horizontal(horizontal, excerpt.scroll.clone());
                area.child(
                    div()
                        .absolute()
                        .left(left)
                        .right(strip)
                        .bottom_0()
                        .h(strip)
                        .child(bar.render(theme)),
                )
            })
    }
}

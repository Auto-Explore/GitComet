//! Some lines of a text in an editor of their own, to show them away from their
//! place in the file.

use super::MergeView;
use super::pane::editor;
use crate::kit::{HighlightProvider, HighlightProviderResult, TextInput};
use crate::view::conflict_resolver::document::InputText;
use gpui::{Context, Entity, ScrollHandle};
use std::ops::Range;

pub(super) struct Excerpt {
    pub(super) input: Entity<TextInput>,
    pub(super) scroll: ScrollHandle,
    pub(super) lines: Range<usize>,
    /// Where they are in the whole text, without the end of the last one.
    bytes: Range<usize>,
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
            input.set_text(own.to_string(), cx);
            // No menu of the merge covers what is outside its panes.
            input.set_suppress_right_click(false);
        });
        Self {
            input,
            scroll,
            lines,
            bytes: start..start + own.len(),
        }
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

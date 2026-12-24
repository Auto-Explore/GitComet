//! Copying from the texts, and changing the result from its menu.

use super::{MergeView, Pane};
use crate::clipboard::{CopySource, cut_text};
use gpui::{App, Context, WindowId};

impl MergeView {
    pub(in crate::view) fn selected_text(&self, pane: Pane, cx: &App) -> Option<String> {
        self.input(pane).read(cx).selected_text()
    }

    /// Cut what is selected in the result, if it still says `text`.
    pub(in crate::view) fn cut(&mut self, text: String, window: WindowId, cx: &mut Context<Self>) {
        self.input(Pane::Result).clone().update(cx, |input, cx| {
            let is_selected = input.selected_text().as_ref() == Some(&text);
            cut_text(window, text, CopySource::ContextMenu, cx, |cx| {
                if is_selected {
                    input.replace_selection_utf8("", cx);
                }
                is_selected
            });
        });
    }

    /// Put `text` at the caret of the result, or in place of what is selected.
    pub(in crate::view) fn paste(&mut self, text: &str, cx: &mut Context<Self>) {
        self.input(Pane::Result).clone().update(cx, |input, cx| {
            input.replace_selection_utf8(text, cx);
        });
    }
}

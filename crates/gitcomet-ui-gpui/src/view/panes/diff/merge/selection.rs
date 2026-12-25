//! What is selected in the texts of a merge.

use super::{MergeView, Pane};
use crate::kit::TextInput;
use gpui::{App, Entity};
use std::ops::Range;

/// The lines with a selection in a text. One that ends where a line starts has
/// nothing of that line.
fn selected_lines(input: &TextInput) -> Option<Range<usize>> {
    let selected = input.selected_range();
    if selected.is_empty() {
        return None;
    }
    let text = input.text_snapshot().rope();
    let start = text.offset_to_point(selected.start).row as usize;
    let end = text.offset_to_point(selected.end);
    Some(start..end.row as usize + usize::from(end.column > 0))
}

impl MergeView {
    /// The texts on screen: whose each is, how many lines of it are above, and
    /// its editor.
    fn texts_on_screen(&self) -> impl Iterator<Item = (Pane, usize, &Entity<TextInput>)> {
        let shown = self.shown_panes();
        let panes = Pane::ALL.into_iter();
        let panes = panes
            .filter(move |pane| shown[pane.index()])
            .map(|pane| (pane, 0, self.input(pane)));
        let base = self.base_card.iter().filter_map(|card| card.text.as_ref());
        let base = base.map(|text| (Pane::Base, text));
        let cards = self.excerpts.iter();
        let cards = cards.map(|(&(_, input), text)| (Pane::of_input(input), text));
        let excerpts = base.chain(cards);
        panes.chain(excerpts.map(|(pane, text)| (pane, text.lines.start, &text.input)))
    }

    /// The selected text of a pane, or of what a card shows from it.
    pub(in crate::view) fn selected_text(&self, pane: Pane, cx: &App) -> Option<String> {
        self.texts_on_screen()
            .filter(|(own, ..)| *own == pane)
            .find_map(|(.., input)| input.read(cx).selected_text())
    }

    /// The lines that are selected, and whose they are. A window has only one
    /// selection.
    pub(super) fn selected_lines(&self, cx: &App) -> Option<(Pane, Range<usize>)> {
        self.texts_on_screen().find_map(|(pane, above, input)| {
            let lines = selected_lines(input.read(cx))?;
            Some((pane, above + lines.start..above + lines.end))
        })
    }
}

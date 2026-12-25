use super::highlight::*;
use super::row_gaps::RowGaps;
use super::shaping::*;
use super::state::*;
use super::wrap::*;
use super::*;
use crate::text_layout::TextLayoutExt as _;

mod chrome;
mod commit_message;
mod editing_history;
mod focus_events;
mod folds;
mod hard_wrap;
mod highlighting;
mod key_reports;
mod layout;
mod line_starts;
mod row_gaps;
mod scrolling;
mod selection_ime;
mod whitespace;

fn multiline_input(
    cx: &mut gpui::TestAppContext,
) -> (Entity<TextInput>, &mut gpui::VisualTestContext) {
    cx.add_window_view(|window, cx| {
        window.activate();
        let input = TextInput::new(
            TextInputOptions {
                multiline: true,
                ..Default::default()
            },
            cx,
        );
        window.focus(&input.focus_handle, cx);
        input
    })
}

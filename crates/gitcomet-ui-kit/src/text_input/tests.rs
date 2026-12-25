use super::highlight::*;
use super::shaping::*;
use super::state::*;
use super::wrap::*;
use super::*;
use crate::test_support::{TestWindows as _, VisualTestContext};

mod chrome;
mod commit_message;
mod editing_history;
mod focus_events;
mod hard_wrap;
mod highlighting;
mod key_reports;
mod layout;
mod line_starts;
mod scrolling;
mod selection_ime;

fn multiline_input(cx: &mut gpui::TestAppContext) -> (Entity<TextInput>, &mut VisualTestContext) {
    cx.open_view(|window, cx| {
        window.activate_window();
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

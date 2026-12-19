//! A commit message as two fields: the one-line summary and the body under it.
//! Callers read and write one message string; the split stays in here.

use super::*;
use gitcomet_core::commit_message::{self, CommitMessageParts};

/// How the two fields sit: inside a card that draws the border, or as two
/// bordered fields.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub(in crate::view) enum CommitMessageLayout {
    Card,
    Fields,
}

/// With the summary line above it, about the height of the old single box.
const BODY_MIN_LINES: u32 = 3;

pub(in crate::view) struct CommitMessageEditor {
    summary: Entity<components::TextInput>,
    body: Entity<components::TextInput>,
    layout: CommitMessageLayout,
    _subscriptions: [gpui::Subscription; 2],
}

impl CommitMessageEditor {
    /// The body scrolls inside its field up to `body_max_height` design px.
    pub(in crate::view) fn new(
        layout: CommitMessageLayout,
        body_scroll: ScrollHandle,
        body_max_height: f32,
        window: &mut Window,
        cx: &mut gpui::Context<Self>,
    ) -> Self {
        let chrome = match layout {
            CommitMessageLayout::Card => components::TextInputChrome::None,
            CommitMessageLayout::Fields => components::TextInputChrome::Field,
        };
        let summary = cx.new(|cx| {
            let mut input = components::TextInput::new(
                components::TextInputOptions {
                    placeholder: "Summary".into(),
                    chrome: chrome.clone(),
                    ..Default::default()
                },
                cx,
            );
            input.set_editor_font(cx);
            input.set_reports_paste_overflow(true);
            input
        });
        let body = cx.new(|cx| {
            let mut input = components::TextInput::new(
                components::TextInputOptions {
                    placeholder: "Description".into(),
                    multiline: true,
                    soft_wrap: true,
                    chrome,
                    min_lines: BODY_MIN_LINES,
                    ..Default::default()
                },
                cx,
            );
            input.set_scrollable(body_scroll, body_max_height, cx);
            input.set_editor_font(cx);
            input
        });
        let subscriptions = [
            cx.observe_in(&summary, window, Self::observe_summary),
            cx.observe_in(&body, window, Self::observe_body),
        ];
        Self {
            summary,
            body,
            layout,
            _subscriptions: subscriptions,
        }
    }

    #[cfg(test)]
    pub(in crate::view) fn summary_input(&self) -> &Entity<components::TextInput> {
        &self.summary
    }

    #[cfg(test)]
    pub(in crate::view) fn body_input(&self) -> &Entity<components::TextInput> {
        &self.body
    }

    pub(in crate::view) fn text(&self, cx: &App) -> String {
        commit_message::join(&CommitMessageParts {
            summary: self.summary.read(cx).text().to_string(),
            body: self.body.read(cx).text().to_string(),
        })
    }

    pub(in crate::view) fn set_text(
        &mut self,
        text: impl AsRef<str>,
        cx: &mut gpui::Context<Self>,
    ) {
        let CommitMessageParts { summary, body } = commit_message::split(text.as_ref());
        self.summary
            .update(cx, |input, cx| input.set_text(summary, cx));
        self.body.update(cx, |input, cx| input.set_text(body, cx));
        cx.notify();
    }

    pub(in crate::view) fn contains_focus(&self, window: &Window, cx: &App) -> bool {
        self.summary.read(cx).focus_handle().is_focused(window)
            || self.body.read(cx).focus_handle().is_focused(window)
    }

    /// Where focus goes when the message is focused as a whole.
    pub(in crate::view) fn focus_handle(&self, cx: &App) -> FocusHandle {
        self.summary.read(cx).focus_handle()
    }

    pub(in crate::view) fn set_read_only(&mut self, read_only: bool, cx: &mut gpui::Context<Self>) {
        for input in [&self.summary, &self.body] {
            input.update(cx, |input, cx| input.set_read_only(read_only, cx));
        }
    }

    pub(in crate::view) fn set_edit_disabled_reason(
        &mut self,
        reason: Option<&'static str>,
        cx: &mut gpui::Context<Self>,
    ) {
        for input in [&self.summary, &self.body] {
            input.update(cx, |input, cx| input.set_edit_disabled_reason(reason, cx));
        }
    }

    fn observe_summary(
        &mut self,
        summary: Entity<components::TextInput>,
        window: &mut Window,
        cx: &mut gpui::Context<Self>,
    ) {
        let (to_body, overflow) = summary.update(cx, |input, _| {
            let enter = input.take_enter_pressed();
            let down = input.take_arrow_down_pressed();
            (enter || down, input.take_paste_overflow())
        });
        if let Some(overflow) = overflow {
            let pasted = overflow.strip_prefix('\n').unwrap_or(&overflow);
            self.body.update(cx, |input, cx| {
                let body = match input.text() {
                    "" => pasted.to_string(),
                    existing => format!("{pasted}\n{existing}"),
                };
                input.set_text(body, cx);
                input.set_caret(pasted.len(), cx);
            });
            self.focus_body(window, cx);
        } else if to_body {
            self.body.update(cx, |input, cx| input.set_caret(0, cx));
            self.focus_body(window, cx);
        }
        cx.notify();
    }

    fn observe_body(
        &mut self,
        body: Entity<components::TextInput>,
        window: &mut Window,
        cx: &mut gpui::Context<Self>,
    ) {
        let to_summary = body.update(cx, |input, _| {
            let backspace = input.take_backspace_at_start_pressed();
            let up = input.take_arrow_up_at_top_pressed();
            backspace || up
        });
        if to_summary {
            self.summary.update(cx, |input, cx| {
                let end = input.text().len();
                input.set_caret(end, cx);
            });
            let focus = self.summary.read(cx).focus_handle();
            window.focus(&focus, cx);
        }
        cx.notify();
    }

    fn focus_body(&self, window: &mut Window, cx: &mut gpui::Context<Self>) {
        let focus = self.body.read(cx).focus_handle();
        window.focus(&focus, cx);
    }
}

impl Render for CommitMessageEditor {
    fn render(&mut self, _window: &mut Window, cx: &mut gpui::Context<Self>) -> impl IntoElement {
        let theme = AppTheme::current(cx);
        let fields = div().flex().flex_col().w_full().min_w(px(0.0));
        match self.layout {
            CommitMessageLayout::Card => fields
                .child(self.summary.clone())
                .child(div().my_1p5().h(px(1.0)).bg(theme.colors.stroke.subtle))
                .child(self.body.clone()),
            CommitMessageLayout::Fields => fields
                .gap_2()
                .child(self.summary.clone())
                .child(self.body.clone()),
        }
    }
}

#[cfg(test)]
mod tests;

//! A commit message as two fields: the one-line summary and the body under it.
//! Callers read and write one message string; the split stays in here.

use super::*;
use gitcomet_core::commit_message::{self, CommitMessageParts, LINE_LIMIT, SUMMARY_SOFT_LIMIT};
use palette::IntoColor;
use tab_width::{DEFAULT_TAB_WIDTH, char_columns};

/// How the two fields sit: inside a card that draws the border, or as two
/// bordered fields.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub(in crate::view) enum CommitMessageLayout {
    Card,
    Fields,
}

/// With the summary line above it, about the height of the old single box.
const BODY_MIN_LINES: u32 = 3;
/// Both fields count columns, and draw tabs, at the same width.
const TAB_SIZE: usize = DEFAULT_TAB_WIDTH as usize;
/// The body starts on the message's third line, under the blank one.
const BODY_FIRST_LINE: usize = 3;

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
enum MessageField {
    Summary,
    Body,
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
enum LimitSeverity {
    Warning,
    Danger,
}

/// The git limit a line runs past.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
struct LimitCrossed {
    limit: usize,
    severity: LimitSeverity,
}

/// The caret's line in the whole message and its column, both 1-based;
/// columns count tabs to the next tab stop.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub(in crate::view) struct CaretPosition {
    line: usize,
    column: usize,
    crossed: Option<LimitCrossed>,
}

/// A CRLF line's '\r' is no column.
fn without_carriage_return(line: &str) -> &str {
    line.strip_suffix('\r').unwrap_or(line)
}

fn columns(text: &str) -> usize {
    text.chars()
        .fold(0, |column, ch| column + char_columns(TAB_SIZE, ch, column))
}

/// The byte ranges of each line of `text` past `limit` columns.
fn past_limit(text: &str, limit: usize) -> Vec<std::ops::Range<usize>> {
    let mut ranges = Vec::new();
    let mut line_start = 0;
    for line in text.split('\n') {
        let content = without_carriage_return(line);
        let mut column = 0;
        for (offset, ch) in content.char_indices() {
            if column >= limit {
                ranges.push(line_start + offset..line_start + content.len());
                break;
            }
            column += char_columns(TAB_SIZE, ch, column);
        }
        line_start += line.len() + 1;
    }
    ranges
}

fn summary_crossed(summary: &str) -> Option<LimitCrossed> {
    let (limit, severity) = match columns(summary) {
        n if n > LINE_LIMIT => (LINE_LIMIT, LimitSeverity::Danger),
        n if n > SUMMARY_SOFT_LIMIT => (SUMMARY_SOFT_LIMIT, LimitSeverity::Warning),
        _ => return None,
    };
    Some(LimitCrossed { limit, severity })
}

fn body_line_crossed(line: &str) -> Option<LimitCrossed> {
    (columns(line) > LINE_LIMIT).then_some(LimitCrossed {
        limit: LINE_LIMIT,
        severity: LimitSeverity::Warning,
    })
}

fn caret_position(field: MessageField, text: &str, caret: usize) -> CaretPosition {
    let before = &text[..caret.min(text.len())];
    let line_start = before.rfind('\n').map_or(0, |offset| offset + 1);
    let line_end = text[line_start..]
        .find('\n')
        .map_or(text.len(), |offset| line_start + offset);
    let column = columns(&before[line_start..]) + 1;
    match field {
        MessageField::Summary => CaretPosition {
            line: 1,
            column,
            crossed: summary_crossed(text),
        },
        MessageField::Body => CaretPosition {
            line: BODY_FIRST_LINE + before.matches('\n').count(),
            column,
            crossed: body_line_crossed(without_carriage_return(&text[line_start..line_end])),
        },
    }
}

pub(in crate::view) struct CommitMessageEditor {
    summary: Entity<components::TextInput>,
    body: Entity<components::TextInput>,
    layout: CommitMessageLayout,
    /// The field the caret readout follows: the one focused last.
    active: MessageField,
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
            input.set_tab_size(TAB_SIZE, cx);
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
            // Git stores commit messages with LF line endings.
            input.set_line_ending("\n");
            input.set_editor_font(cx);
            input.set_tab_size(TAB_SIZE, cx);
            input.set_guide_column(Some(LINE_LIMIT), cx);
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
            active: MessageField::Summary,
            _subscriptions: subscriptions,
        }
    }

    pub(in crate::view) fn caret_position(&self, cx: &App) -> CaretPosition {
        let input = match self.active {
            MessageField::Summary => &self.summary,
            MessageField::Body => &self.body,
        };
        let input = input.read(cx);
        caret_position(self.active, input.text(), input.cursor_offset())
    }

    /// Tints what runs past git's limits: the summary past 50 and 72
    /// columns, body lines past 72.
    fn sync_limit_highlights(&self, cx: &mut gpui::Context<Self>) {
        let theme = AppTheme::current(cx);
        let tint = |color: gpui::Rgba| gpui::HighlightStyle {
            color: Some(color.into_color()),
            ..Default::default()
        };
        let warning = tint(theme.colors.status.warning.foreground);
        let danger = tint(theme.colors.status.danger.foreground);
        let summary = self.summary.read(cx).text();
        let summary_highlights = match (
            past_limit(summary, SUMMARY_SOFT_LIMIT).pop(),
            past_limit(summary, LINE_LIMIT).pop(),
        ) {
            (Some(soft), Some(hard)) => vec![(soft.start..hard.start, warning), (hard, danger)],
            (Some(soft), None) => vec![(soft, warning)],
            _ => Vec::new(),
        };
        let body_highlights = past_limit(self.body.read(cx).text(), LINE_LIMIT)
            .into_iter()
            .map(|range| (range, warning))
            .collect();
        self.summary
            .update(cx, |input, cx| input.set_highlights(summary_highlights, cx));
        self.body
            .update(cx, |input, cx| input.set_highlights(body_highlights, cx));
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

    /// Break description lines at git's 72 columns as they are typed.
    pub(in crate::view) fn set_auto_wrap(&mut self, auto_wrap: bool, cx: &mut gpui::Context<Self>) {
        self.body.update(cx, |input, cx| {
            input.set_hard_wrap_column(auto_wrap.then_some(LINE_LIMIT), cx)
        });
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
        if summary.read(cx).focus_handle().is_focused(window) {
            self.active = MessageField::Summary;
        }
        let (to_body, overflow) = summary.update(cx, |input, _| {
            let enter = input.take_enter_pressed();
            let down = input.take_arrow_down_pressed();
            (enter || down, input.take_paste_overflow())
        });
        if let Some(overflow) = overflow {
            let pasted = overflow.strip_prefix('\n').unwrap_or(&overflow);
            if !pasted.is_empty() {
                // An edit rather than a reset, so the body's undo takes it back.
                self.body.update(cx, |input, cx| {
                    let inserted = match input.text() {
                        "" => pasted.to_string(),
                        _ => format!("{pasted}\n"),
                    };
                    input.replace_utf8_range(0..0, &inserted, cx);
                    input.set_caret(pasted.len(), cx);
                });
            }
            self.focus_body(window, cx);
        } else if to_body {
            self.body.update(cx, |input, cx| input.set_caret(0, cx));
            self.focus_body(window, cx);
        }
        self.sync_limit_highlights(cx);
        cx.notify();
    }

    fn observe_body(
        &mut self,
        body: Entity<components::TextInput>,
        window: &mut Window,
        cx: &mut gpui::Context<Self>,
    ) {
        if body.read(cx).focus_handle().is_focused(window) {
            self.active = MessageField::Body;
            self.show_summary_start(cx);
        }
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
            self.active = MessageField::Summary;
        }
        self.sync_limit_highlights(cx);
        cx.notify();
    }

    fn focus_body(&mut self, window: &mut Window, cx: &mut gpui::Context<Self>) {
        let focus = self.body.read(cx).focus_handle();
        window.focus(&focus, cx);
        self.active = MessageField::Body;
        self.show_summary_start(cx);
    }

    /// A single line scrolls to its caret: show the summary's start while
    /// the description is being written.
    fn show_summary_start(&self, cx: &mut gpui::Context<Self>) {
        if self.summary.read(cx).cursor_offset() != 0 {
            self.summary.update(cx, |input, cx| input.set_caret(0, cx));
        }
    }
}

impl Render for CommitMessageEditor {
    fn render(&mut self, _window: &mut Window, cx: &mut gpui::Context<Self>) -> impl IntoElement {
        let theme = AppTheme::current(cx);
        let fields = div().flex().flex_col().w_full().min_w(px(0.0));
        let body = div()
            .debug_selector(|| "commit_message_body".to_string())
            .w_full()
            .min_w(px(0.0))
            .child(self.body.clone());
        match self.layout {
            CommitMessageLayout::Card => fields
                .child(self.summary.clone())
                .child(div().my_1p5().h(px(1.0)).bg(theme.colors.stroke.subtle))
                .child(body),
            CommitMessageLayout::Fields => fields.gap_2().child(self.summary.clone()).child(body),
        }
    }
}

/// The caret's line and column, and the git limit its line runs past, which
/// also colours it. Its own view, so a caret move repaints it alone.
pub(in crate::view) struct CommitMessageReadout {
    editor: Entity<CommitMessageEditor>,
    _subscription: gpui::Subscription,
}

impl CommitMessageReadout {
    pub(in crate::view) fn new(
        editor: Entity<CommitMessageEditor>,
        cx: &mut gpui::Context<Self>,
    ) -> Self {
        let subscription = cx.observe(&editor, |_, _, cx| cx.notify());
        Self {
            editor,
            _subscription: subscription,
        }
    }
}

impl Render for CommitMessageReadout {
    fn render(&mut self, _window: &mut Window, cx: &mut gpui::Context<Self>) -> impl IntoElement {
        let theme = AppTheme::current(cx);
        let position = self.editor.read(cx).caret_position(cx);
        let mut text = format!("Ln {}, Col {}", position.line, position.column);
        let color = match position.crossed {
            None => theme.colors.foreground.secondary,
            Some(crossed) => {
                text.push_str(&format!(" / {}", crossed.limit));
                match crossed.severity {
                    LimitSeverity::Warning => theme.colors.status.warning.foreground,
                    LimitSeverity::Danger => theme.colors.status.danger.foreground,
                }
            }
        };
        div()
            .debug_selector(|| "commit_message_readout".to_string())
            .flex_none()
            // Fixed-width digits keep the readout from shifting as they change.
            .font_family(crate::font_preferences::current_editor_font_family(cx))
            .text_size(theme.ui_text(12.0))
            .text_color(color)
            .child(text)
    }
}

#[cfg(test)]
mod tests;

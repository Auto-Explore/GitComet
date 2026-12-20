use super::preferences::CommitMessageLimits;
use super::*;
use gitcomet_core::commit_message::{self, CommitMessageParts};
use palette::IntoColor;
use tab_width::{DEFAULT_TAB_WIDTH, char_columns};

const TAB_SIZE: usize = DEFAULT_TAB_WIDTH as usize;

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
enum LimitSeverity {
    Warning,
    Danger,
}

impl LimitSeverity {
    fn color(self, theme: AppTheme) -> gpui::Rgba {
        const WARNING_MIX_TO_SECONDARY: f32 = 0.4;
        match self {
            Self::Warning => crate::theme::mix_colors(
                theme.colors.status.warning.foreground,
                theme.colors.foreground.secondary,
                WARNING_MIX_TO_SECONDARY,
            ),
            Self::Danger => theme.colors.status.danger.foreground,
        }
    }
}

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

fn summary_crossed(summary: &str, limits: CommitMessageLimits) -> Option<LimitCrossed> {
    let (limit, severity) = match columns(summary) {
        n if n > limits.line_limit => (limits.line_limit, LimitSeverity::Danger),
        n if n > limits.summary_warning => (limits.summary_warning, LimitSeverity::Warning),
        _ => return None,
    };
    Some(LimitCrossed { limit, severity })
}

fn body_line_crossed(line: &str, limits: CommitMessageLimits) -> Option<LimitCrossed> {
    (columns(line) > limits.line_limit).then_some(LimitCrossed {
        limit: limits.line_limit,
        severity: LimitSeverity::Warning,
    })
}

fn caret_position(text: &str, caret: usize, limits: CommitMessageLimits) -> CaretPosition {
    let before = &text[..caret.min(text.len())];
    let line_start = before.rfind('\n').map_or(0, |offset| offset + 1);
    let line_end = text[line_start..]
        .find('\n')
        .map_or(text.len(), |offset| line_start + offset);
    let column = columns(&before[line_start..]) + 1;
    let current_line = without_carriage_return(&text[line_start..line_end]);
    let (line, crossed) = if line_start == 0 {
        (1, summary_crossed(current_line, limits))
    } else {
        (
            2 + before.matches('\n').count(),
            body_line_crossed(current_line, limits),
        )
    };
    CaretPosition {
        line,
        column,
        crossed,
    }
}

pub(in crate::view) struct CommitMessageEditor {
    limits: CommitMessageLimits,
    input: Entity<components::TextInput>,
    _subscription: gpui::Subscription,
}

impl CommitMessageEditor {
    pub(in crate::view) fn new(
        chrome: components::TextInputChrome,
        scroll: ScrollHandle,
        max_height: f32,
        limits: CommitMessageLimits,
        auto_wrap: bool,
        cx: &mut gpui::Context<Self>,
    ) -> Self {
        let input = cx.new(|cx| {
            let mut input = components::TextInput::commit_message(chrome, cx);
            input.set_scrollable(scroll, max_height, cx);
            input.set_tab_size(TAB_SIZE, cx);
            input
        });
        let subscription = cx.observe(&input, |this, _, cx| {
            this.sync_limit_highlights(cx);
            cx.notify();
        });
        let mut editor = Self {
            limits,
            input,
            _subscription: subscription,
        };
        editor.set_guidance(limits, auto_wrap, cx);
        editor
    }

    pub(in crate::view) fn caret_position(&self, cx: &App) -> CaretPosition {
        let input = self.input.read(cx);
        caret_position(input.text(), input.cursor_offset(), self.limits)
    }

    fn sync_limit_highlights(&self, cx: &mut gpui::Context<Self>) {
        let theme = AppTheme::current(cx);
        let tint = |color: gpui::Rgba| gpui::HighlightStyle {
            color: Some(color.into_color()),
            ..Default::default()
        };
        let warning = tint(LimitSeverity::Warning.color(theme));
        let danger = tint(LimitSeverity::Danger.color(theme));
        let text = self.input.read(cx).text();
        let (summary, body) = text.split_once('\n').unwrap_or((text, ""));
        let limits = self.limits;
        let mut highlights = match (
            past_limit(summary, limits.summary_warning).pop(),
            past_limit(summary, limits.line_limit).pop(),
        ) {
            (Some(soft), Some(hard)) if soft.start < hard.start => {
                vec![(soft.start..hard.start, warning), (hard, danger)]
            }
            (_, Some(hard)) => vec![(hard, danger)],
            (Some(soft), None) => vec![(soft, warning)],
            _ => Vec::new(),
        };
        let start = summary.len() + 1;
        highlights.extend(
            past_limit(body, limits.line_limit)
                .into_iter()
                .map(|range| (start + range.start..start + range.end, warning)),
        );
        self.input
            .update(cx, |input, cx| input.set_highlights(highlights, cx));
    }

    #[cfg(test)]
    pub(in crate::view) fn input(&self) -> &Entity<components::TextInput> {
        &self.input
    }

    pub(in crate::view) fn text(&self, cx: &App) -> String {
        self.input.read(cx).commit_message_text()
    }

    pub(in crate::view) fn set_text(
        &mut self,
        text: impl AsRef<str>,
        cx: &mut gpui::Context<Self>,
    ) {
        let CommitMessageParts { mut summary, body } = commit_message::split(text.as_ref());
        let end = summary.len();
        if !body.is_empty() {
            summary.push('\n');
            summary.push_str(&body);
        }
        self.input.update(cx, |input, cx| {
            input.set_text(summary, cx);
            input.set_caret(end, cx);
        });
    }

    pub(in crate::view) fn contains_focus(&self, window: &Window, cx: &App) -> bool {
        self.focus_handle(cx).is_focused(window)
    }

    pub(in crate::view) fn focus_handle(&self, cx: &App) -> FocusHandle {
        self.input.read(cx).focus_handle()
    }

    pub(in crate::view) fn set_guidance(
        &mut self,
        limits: CommitMessageLimits,
        auto_wrap: bool,
        cx: &mut gpui::Context<Self>,
    ) {
        self.input.update(cx, |input, cx| {
            input.set_guide_column(Some(limits.line_limit), cx);
            input.set_hard_wrap_column(auto_wrap.then_some(limits.line_limit), cx);
        });
        if self.limits != limits {
            self.limits = limits;
            self.sync_limit_highlights(cx);
            cx.notify();
        }
    }

    pub(in crate::view) fn set_read_only(&mut self, read_only: bool, cx: &mut gpui::Context<Self>) {
        self.input
            .update(cx, |input, cx| input.set_read_only(read_only, cx));
    }

    pub(in crate::view) fn set_edit_disabled_reason(
        &mut self,
        reason: Option<&'static str>,
        cx: &mut gpui::Context<Self>,
    ) {
        self.input
            .update(cx, |input, cx| input.set_edit_disabled_reason(reason, cx));
    }
}

impl Render for CommitMessageEditor {
    fn render(&mut self, _: &mut Window, _: &mut gpui::Context<Self>) -> impl IntoElement {
        self.input.clone()
    }
}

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
                crossed.severity.color(theme)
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

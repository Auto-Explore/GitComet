use super::editing::{EditOrigin, EditSelection};
use super::{TextInput, TextInputChrome, TextInputOptions};
use crate::focus_order::{Direction, FocusNext, FocusPrevious, TabEntry};
use gpui::{App, Bounds, Context, PaintQuad, Pixels, TextAlign, Window, point, px, size};
use std::ops::Range;

impl TextInput {
    pub fn commit_message(chrome: TextInputChrome, cx: &mut Context<Self>) -> Self {
        let mut input = Self::new(
            TextInputOptions {
                chrome,
                multiline: true,
                soft_wrap: true,
                ..Default::default()
            },
            cx,
        );
        input.commit_message = true;
        input.set_line_ending("\n");
        input.set_editor_font(cx);
        input
    }

    pub(super) fn summary_gap(&self, window: &Window) -> Pixels {
        if self.commit_message {
            window.rem_size() * 0.75 + px(1.0)
        } else {
            Pixels::ZERO
        }
    }

    pub(super) fn description_top(&self, line_height: Pixels, gap: Pixels) -> Pixels {
        line_height * self.wrap.row_counts.first().copied().unwrap_or(1).max(1) as f32 + gap
    }

    pub(super) fn paint_commit_message(
        &self,
        bounds: Bounds<Pixels>,
        window: &mut Window,
        cx: &mut App,
    ) -> Pixels {
        let line_height = self.effective_line_height(window);
        let gap = self.summary_gap(window);
        let description = bounds.top() + self.description_top(line_height, gap);
        let divider = description - (gap + px(1.0)) / 2.0;
        window.paint_quad(
            PaintQuad::new(Bounds::new(
                point(bounds.left(), divider),
                size(bounds.size.width, px(1.0)),
            ))
            .background(self.style.menu_theme.colors.stroke.subtle),
        );
        let mut placeholder = |text: &'static str, y: Pixels| {
            let style = window.text_style();
            let mut run = style.to_run(text.len());
            run.color = self.style.placeholder;
            let line = window.text_system().shape_line(
                text.into(),
                style.font_size.to_pixels(window.rem_size()),
                &[run],
            );
            let _ = line.paint(
                point(bounds.left(), y),
                line_height,
                TextAlign::Left,
                None,
                window,
                cx,
            );
        };
        let (summary, body) = self.text().split_once('\n').unwrap_or((self.text(), ""));
        if summary.is_empty() {
            placeholder("Summary", bounds.top());
        }
        if body.is_empty() {
            placeholder("Description", description);
        }
        description
    }

    pub(super) fn in_summary(&self, offset: usize) -> bool {
        offset <= self.content.snapshot().line_range(0).end
    }

    pub fn commit_message_text(&self) -> String {
        self.commit_message_range(0..self.content.len())
    }

    pub(super) fn commit_message_range(&self, range: Range<usize>) -> String {
        let mut text = self.text()[range.clone()].to_owned();
        if self.in_summary(range.start)
            && let Some(end) = text.find('\n')
        {
            if end + 1 == text.len() && range.end == self.content.len() {
                text.truncate(end);
            } else {
                text.insert(end, '\n');
            }
        }
        text
    }

    pub(super) fn normalize_commit_insert(&self, range: &mut Range<usize>, text: &mut String) {
        if text.contains('\r') {
            *text = text.replace("\r\n", "\n").replace('\r', "\n");
        }
        let Some(first_break) = text.find('\n') else {
            return;
        };
        let content = self.content.snapshot();
        let summary_end = content.line_range(0).end;
        if range.start > summary_end {
            return;
        }
        if text[first_break..].starts_with("\n\n") {
            text.remove(first_break);
        }
        if first_break + 1 == text.len() && range.end <= summary_end {
            text.truncate(first_break);
            return;
        }
        if range.end < summary_end {
            text.insert_str(first_break, &content.slice(range.end..summary_end));
            range.end = summary_end;
        }
        if range.end == summary_end && content.len() == summary_end + 1 {
            range.end = content.len();
        }
    }

    pub(super) fn enter_commit_message(
        &mut self,
        entry: &TabEntry,
        _: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let end = self.content.snapshot().line_range(0).end;
        match entry.0 {
            Direction::Next if self.cursor_offset() > end => self.set_cursor_offset(end, cx),
            Direction::Previous if self.cursor_offset() <= end => self.move_to_description(cx),
            _ => {}
        }
    }

    pub(super) fn tab_to_description(
        &mut self,
        _: &FocusNext,
        _: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if self.in_summary(self.cursor_offset()) {
            self.move_to_description(cx);
        } else {
            cx.propagate();
        }
    }

    pub(super) fn shift_tab_to_summary(
        &mut self,
        _: &FocusPrevious,
        _: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let end = self.content.snapshot().line_range(0).end;
        if self.cursor_offset() > end {
            self.set_cursor_offset(end, cx);
        } else {
            cx.propagate();
        }
    }

    pub(super) fn move_to_description(&mut self, cx: &mut Context<Self>) {
        if let Some(end) = self.text().find('\n') {
            self.set_cursor_offset(end + 1, cx);
        } else if !self.read_only {
            let end = self.content.len();
            self.apply_edit(
                end..end,
                "\n",
                EditSelection::AfterInsertion,
                EditOrigin::Navigation,
                cx,
            );
        }
    }
}

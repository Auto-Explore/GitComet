//! Marks that show where the whitespace of a text is. They are painted on top of
//! the text, so nothing moves when they come and go, and a line wraps where it
//! did before.

use super::editor_line::EditorLine;
use super::highlight::text_run_for_style;
use crate::text_model::TextModelSnapshot;
use crate::text_runs::visible_whitespace;
use gpui::{
    App, Bounds, Font, Hsla, Pixels, Point, ShapedLine, ShapedText, SharedString, TextAlign,
    Window, point, size,
};
use smallvec::SmallVec;
use std::ops::Range;
use std::sync::Arc;

/// Where a mark belongs in a shaped line.
#[derive(Clone, Debug, PartialEq)]
pub(super) struct WhitespaceCell {
    mark: char,
    /// The row of a wrapped line.
    row: usize,
    x: Pixels,
}

/// The whitespace of a line, and what stands for it.
pub(super) fn marks_in(line: &str) -> Vec<(Range<usize>, char)> {
    let marks = line.char_indices().filter_map(|(start, character)| {
        let mark = visible_whitespace(character)?;
        Some((start..start + character.len_utf8(), mark))
    });
    marks.collect()
}

/// Find the place of every one of `marks` for `ranges` of a shaped line.
pub(super) fn cells(
    line: &ShapedText,
    ranges: &[Range<usize>],
    marks: &[char],
) -> Arc<[WhitespaceCell]> {
    let places = line.platform_layout.inline_geometry_for_ranges(ranges);
    let cells = marks.iter().zip(places).filter_map(|(&mark, place)| {
        let place = place.first()?;
        Some(WhitespaceCell {
            mark,
            row: place.visual_line_index,
            x: place.bounds.left(),
        })
    });
    cells.collect()
}

/// The marks of one frame.
pub(super) struct WhitespaceMarks {
    content: TextModelSnapshot,
    shaped: SmallVec<[(char, ShapedLine); 5]>,
}

impl WhitespaceMarks {
    pub(super) fn shape(
        content: TextModelSnapshot,
        font: &Font,
        font_size: Pixels,
        color: Hsla,
        window: &mut Window,
    ) -> Self {
        let marks = [' ', '\t', '\r', '\n', '\u{A0}'];
        let shaped = marks
            .into_iter()
            .filter_map(visible_whitespace)
            .map(|mark| {
                let run = text_run_for_style(font, color, mark.len_utf8(), None);
                let text = SharedString::from(mark.to_string());
                let line = window.text_system().shape_line(text, font_size, &[run]);
                (mark, line)
            });
        Self {
            content,
            shaped: shaped.collect(),
        }
    }

    /// Paint the marks of a line on top of it.
    pub(super) fn paint(
        &self,
        line_ix: usize,
        line: &EditorLine,
        origin: Point<Pixels>,
        line_height: Pixels,
        window: &mut Window,
        cx: &mut App,
    ) {
        for cell in line.whitespace.iter() {
            let at = origin + point(cell.x, line_height * cell.row);
            self.paint_mark(cell.mark, at, line_height, window, cx);
        }
        let Some(end) = line.position_for_index(line.len(), line_height) else {
            return;
        };
        let mut start = self.content.line_range(line_ix).end;
        // A shaped line leaves out the carriage return at its end as well.
        if self.content.reversed_chars_at(start).next() == Some('\r') {
            start -= 1;
        }
        let end_of_line = start..self.content.line_range_with_terminator(line_ix).end;
        let terminator = self.content.slice(end_of_line);
        let mut at = origin + end;
        for mark in terminator.chars().filter_map(visible_whitespace) {
            at.x += self.paint_mark(mark, at, line_height, window, cx);
        }
    }

    /// Paint one mark, and return its width.
    fn paint_mark(
        &self,
        mark: char,
        at: Point<Pixels>,
        line_height: Pixels,
        window: &mut Window,
        cx: &mut App,
    ) -> Pixels {
        let Some((_, shaped)) = self.shaped.iter().find(|(own, _)| *own == mark) else {
            return Pixels::ZERO;
        };
        let bounds = Bounds::new(at, size(shaped.width(), line_height));
        if window.content_mask().bounds.intersects(&bounds) {
            #[cfg(test)]
            PAINTED_MARKS.with(|painted| painted.borrow_mut().push((mark, at)));
            let _ = shaped.paint(at, line_height, TextAlign::Left, None, window, cx);
        }
        shaped.width()
    }
}

#[cfg(test)]
thread_local! {
    static PAINTED_MARKS: std::cell::RefCell<Vec<(char, Point<Pixels>)>> =
        const { std::cell::RefCell::new(Vec::new()) };
}

/// The marks that this thread painted since the last call.
#[cfg(test)]
pub(super) fn take_painted_marks() -> Vec<(char, Point<Pixels>)> {
    PAINTED_MARKS.with(|painted| painted.take())
}

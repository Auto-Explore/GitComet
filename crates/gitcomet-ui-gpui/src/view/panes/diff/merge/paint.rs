//! What is drawn behind the texts: the rows of every change, the line numbers,
//! and the connectors between the panes.

use super::tones::Tone;
use super::{MergeView, Pane};
use crate::theme::AppTheme;
use crate::view::conflict_resolver::document::{MergeSide, SideState};
use gpui::{
    App, Bounds, ContentMask, PaintQuad, PathBuilder, Pixels, Point, Rgba, ShapedLine,
    SharedString, TextAlign, TextRun, Window, checkerboard, point, px, size,
};
use palette::IntoColor as _;
use std::ops::Range;

/// How long the dashes around a decided change are, and the space between two.
const DASH: f32 = 3.0;
const LINE_WIDTH: Pixels = px(1.0);
/// The bar beside the selected change.
const SELECTION_WIDTH: Pixels = px(3.0);

/// How a change looks in one pane.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub(super) enum Mark {
    /// Filled: it needs a decision.
    Open,
    /// Outlined: it is decided.
    Decided,
}

/// One change across a pane, or from one pane to the next.
#[derive(Clone, Copy, Debug, PartialEq)]
struct Band {
    left: Pixels,
    right: Pixels,
    /// Its top and its bottom on the left, and on the right.
    from: (Pixels, Pixels),
    to: (Pixels, Pixels),
    tone: Tone,
    mark: Mark,
    /// Whether it has a line of its own above and below. Two changes that
    /// touch share one.
    has_line_above: bool,
    has_line_below: bool,
}

impl Band {
    fn is_level(&self) -> bool {
        self.from == self.to
    }

    fn is_empty(&self) -> bool {
        self.from.0 == self.from.1 && self.to.0 == self.to.1
    }
}

/// The column of line numbers beside every text.
#[derive(Clone)]
pub(super) struct Numbers {
    pub(super) width: Pixels,
    pub(super) font_family: SharedString,
}

/// Everything behind the texts, in window coordinates.
#[derive(Default)]
struct Backdrop {
    /// The pane that can be typed in.
    editable: Bounds<Pixels>,
    bands: Vec<Band>,
    selection: Vec<Bounds<Pixels>>,
    numbers: Vec<(Point<Pixels>, ShapedLine)>,
}

impl Backdrop {
    /// Add the next band of a pane, or of the space between two. Those from
    /// `first` on are above it there.
    fn push_band(&mut self, first: usize, mut band: Band) {
        if let Some(above) = self.bands[first..].last_mut()
            && above.from.1 == band.from.0
            && above.to.1 == band.to.0
        {
            // The one that is still open keeps its line.
            if band.mark == Mark::Open && above.mark == Mark::Decided {
                above.has_line_below = false;
            } else {
                band.has_line_above = false;
            }
        }
        self.bands.push(band);
    }
}

impl MergeView {
    /// How a change is marked in a pane, if it is there at all.
    pub(super) fn mark(&self, pane: Pane, change: usize) -> Option<Mark> {
        let document = self.document.as_ref()?;
        let origin = document.change(change)?.origin;
        let decision = document.decision(change)?;
        let mark = |open| if open { Mark::Open } else { Mark::Decided };
        let is_open = |side: MergeSide| !decision.edited && decision.side(side) == SideState::Open;
        match pane {
            Pane::Local | Pane::Remote => {
                let side = if pane == Pane::Local {
                    MergeSide::Local
                } else {
                    MergeSide::Remote
                };
                origin.includes(side).then(|| mark(is_open(side)))
            }
            Pane::Result => Some(mark(!decision.is_resolved())),
            Pane::Base => Some(Mark::Decided),
        }
    }

    /// Where a height in a pane's text is in the window now.
    pub(super) fn window_y(&self, pane: Pane, y: Pixels) -> Pixels {
        let scroll = &self.panes[pane.index()].scroll;
        scroll.bounds().top() + scroll.offset().y + y
    }

    /// The part of a pane's text that is in view.
    pub(super) fn text_in_view(&self, pane: Pane) -> Range<Pixels> {
        let scroll = &self.panes[pane.index()].scroll;
        let top = -scroll.offset().y;
        top..top + scroll.bounds().size.height
    }

    fn change_rows(&self, pane: Pane, change: usize) -> Option<(Pixels, Pixels)> {
        let span = self.placement.change(pane, change)?;
        Some((
            self.window_y(pane, span.start),
            self.window_y(pane, span.end),
        ))
    }

    fn backdrop(
        &self,
        body: Bounds<Pixels>,
        numbers: &Numbers,
        window: &mut Window,
        cx: &App,
    ) -> Backdrop {
        let mut backdrop = Backdrop::default();
        let Some(document) = &self.document else {
            return backdrop;
        };
        for pane in Pane::ALL {
            if !self.placement.is_shown(pane) {
                continue;
            }
            let bounds = self.panes[pane.index()].scroll.bounds();
            let (left, right) = (bounds.left() - numbers.width, bounds.right());
            if pane == Pane::Result {
                backdrop.editable =
                    Bounds::from_corners(point(left, body.top()), point(right, body.bottom()));
            }
            let first = backdrop.bands.len();
            for change in self.placement.changes_in(pane, &self.text_in_view(pane)) {
                let (Some(tone), Some(rows)) =
                    (Tone::of(document, change), self.change_rows(pane, change))
                else {
                    continue;
                };
                if let Some(mark) = self.mark(pane, change) {
                    backdrop.push_band(
                        first,
                        Band {
                            left,
                            right,
                            from: rows,
                            to: rows,
                            tone,
                            mark,
                            has_line_above: true,
                            has_line_below: true,
                        },
                    );
                }
                if self.selected == Some(change) {
                    let (top, bottom) = rows;
                    let height = (bottom - top).max(px(2.0));
                    backdrop
                        .selection
                        .push(Bounds::new(point(left, top), size(SELECTION_WIDTH, height)));
                }
            }
            self.shape_numbers(pane, left, numbers, &mut backdrop, window, cx);
        }
        for (left, right) in [(Pane::Local, Pane::Result), (Pane::Result, Pane::Remote)] {
            self.join(left, right, numbers.width, &mut backdrop);
        }
        backdrop
    }

    /// Join the rows of every change that is in view in `left` or in `right`.
    fn join(&self, left: Pane, right: Pane, numbers_width: Pixels, backdrop: &mut Backdrop) {
        let Some(document) = &self.document else {
            return;
        };
        let in_left = self.placement.changes_in(left, &self.text_in_view(left));
        let in_right = self.placement.changes_in(right, &self.text_in_view(right));
        let side = if left == Pane::Result { right } else { left };
        let edge = |pane: Pane| self.panes[pane.index()].scroll.bounds();
        let (start, end) = (edge(left).right(), edge(right).left() - numbers_width);
        if end <= start {
            return;
        }
        let first = backdrop.bands.len();
        // Changes are in the same order everywhere, so those between the two
        // ranges pass through the view on their way from one to the other.
        for change in in_left.start.min(in_right.start)..in_left.end.max(in_right.end) {
            let (Some(tone), Some(mark), Some(from), Some(to)) = (
                Tone::of(document, change),
                self.mark(side, change),
                self.change_rows(left, change),
                self.change_rows(right, change),
            ) else {
                continue;
            };
            backdrop.push_band(
                first,
                Band {
                    left: start,
                    right: end,
                    from,
                    to,
                    tone,
                    mark,
                    has_line_above: true,
                    has_line_below: true,
                },
            );
        }
    }

    fn shape_numbers(
        &self,
        pane: Pane,
        left: Pixels,
        numbers: &Numbers,
        backdrop: &mut Backdrop,
        window: &mut Window,
        cx: &App,
    ) {
        let width = numbers.width;
        let Some(lines) = self.placement.lines(pane).filter(|_| width > px(0.0)) else {
            return;
        };
        let color = self.theme.colors.editor.line_number;
        let font = gpui::font(numbers.font_family.clone());
        let font_size = crate::appearance::editor_size(window, cx);
        let view = self.text_in_view(pane);
        let padding = self.number_padding(cx);
        let input = pane.input().zip(self.document.as_ref());
        // Nobody can type below the final newline of a side.
        let count = input.map_or(lines.line_count(), |(input, document)| {
            let text = document.inputs().text(input);
            text.map_or(0, |text| text.line_count())
        });
        let mut above = None;
        for line in lines.line_at(view.start)..count.min(lines.line_at(view.end) + 1) {
            let top = lines.line_top(line);
            // The lines of a fold are all where the fold is.
            if above == Some(top) || lines.line_bottom(line) == top {
                continue;
            }
            above = Some(top);
            let text: SharedString = (line + 1).to_string().into();
            let run = TextRun {
                len: text.len(),
                font: font.clone(),
                color: color.into_color(),
                ..Default::default()
            };
            let number = window.text_system().shape_line(text, font_size, &[run]);
            let origin = point(
                left + width - padding - number.width,
                self.window_y(pane, top),
            );
            backdrop.numbers.push((origin, number));
        }
    }

    /// Draw everything that belongs behind the texts.
    pub(super) fn paint_backdrop(
        &self,
        body: Bounds<Pixels>,
        numbers: &Numbers,
        window: &mut Window,
        cx: &App,
    ) -> impl FnOnce(&mut Window, &mut App) + use<> {
        let backdrop = self.backdrop(body, numbers, window, cx);
        let theme = self.theme;
        let line_height = self.line_height(cx);
        move |window, cx| {
            window.with_content_mask(Some(clip_to(body)), |window| {
                paint_editable(backdrop.editable, theme, window);
                for band in &backdrop.bands {
                    paint_band(band, theme, window);
                }
                for bounds in backdrop.selection {
                    window.paint_quad(PaintQuad::new(bounds).background(theme.colors.accent.solid));
                }
                for (origin, number) in backdrop.numbers {
                    let _ = number.paint(origin, line_height, TextAlign::Left, None, window, cx);
                }
            });
        }
    }
}

/// Draw nothing outside `bounds`.
pub(super) fn clip_to(bounds: Bounds<Pixels>) -> ContentMask<Pixels> {
    ContentMask {
        bounds,
        ..Default::default()
    }
}

/// Set the pane that can be typed in apart from those that cannot.
fn paint_editable(bounds: Bounds<Pixels>, theme: AppTheme, window: &mut Window) {
    window.paint_quad(PaintQuad::new(bounds).background(editable_tint(theme)));
    for left in [bounds.left(), bounds.right() - LINE_WIDTH] {
        let edge = Bounds::new(
            point(left, bounds.top()),
            size(LINE_WIDTH, bounds.size.height),
        );
        window.paint_quad(PaintQuad::new(edge).background(theme.colors.stroke.subtle));
    }
}

/// What the background of the result has on top of that of the sides.
pub(super) fn editable_tint(theme: AppTheme) -> Rgba {
    crate::theme::with_alpha(theme.colors.accent.solid, 0.05)
}

fn paint_band(band: &Band, theme: AppTheme, window: &mut Window) {
    if band.mark == Mark::Open {
        paint_filling(band, band.tone.row(theme), window);
    }
    // The lines are inside the rows, so that those of two changes with a line
    // between them never touch.
    if band.has_line_above {
        paint_line(band, band.from.0, band.to.0, theme, window);
    }
    if band.has_line_below && !band.is_empty() {
        paint_line(
            band,
            (band.from.1 - LINE_WIDTH).max(band.from.0),
            (band.to.1 - LINE_WIDTH).max(band.to.0),
            theme,
            window,
        );
    }
}

fn paint_filling(band: &Band, color: Rgba, window: &mut Window) {
    let &Band {
        left,
        right,
        from,
        to,
        ..
    } = band;
    if band.is_level() {
        let bounds = Bounds::from_corners(point(left, from.0), point(right, from.1));
        window.paint_quad(PaintQuad::new(bounds).background(color));
        return;
    }
    let middle = left + (right - left) / 2.0;
    let mut path = PathBuilder::fill();
    path.move_to(point(left, from.0));
    path.cubic_bezier_to(
        point(right, to.0),
        point(middle, from.0),
        point(middle, to.0),
    );
    path.line_to(point(right, to.1));
    path.cubic_bezier_to(
        point(left, from.1),
        point(middle, to.1),
        point(middle, from.1),
    );
    path.close();
    if let Ok(path) = path.build() {
        window.paint_path(path, color);
    }
}

/// Draw the line whose top is at `start` on the left and at `end` on the
/// right.
fn paint_line(band: &Band, start: Pixels, end: Pixels, theme: AppTheme, window: &mut Window) {
    let color = band.tone.line(theme);
    if start == end {
        let bounds = Bounds::from_corners(
            point(band.left, start),
            point(band.right, start + LINE_WIDTH),
        );
        let line = PaintQuad::new(bounds);
        window.paint_quad(match band.mark {
            Mark::Open => line.background(color),
            // The squares are taller than the line, so one row of them shows.
            // Their size is in device pixels.
            Mark::Decided => line.background(checkerboard(color, DASH * window.scale_factor())),
        });
        return;
    }
    let mut curve = PathBuilder::stroke(LINE_WIDTH);
    if band.mark == Mark::Decided {
        curve = curve.dash_array(&[px(DASH), px(DASH)]);
    }
    let (start, end) = (start + LINE_WIDTH / 2.0, end + LINE_WIDTH / 2.0);
    let middle = band.left + (band.right - band.left) / 2.0;
    curve.move_to(point(band.left, start));
    curve.cubic_bezier_to(
        point(band.right, end),
        point(middle, start),
        point(middle, end),
    );
    if let Ok(path) = curve.build() {
        window.paint_path(path, color);
    }
}

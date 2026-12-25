//! What is drawn behind the texts: the rows of every change, the line numbers,
//! and the connectors between the panes.

use super::folds::fold_background;
use super::layout::PaneRow;
use super::tones::Tone;
use super::{MergeView, Pane};
use crate::kit::LineGeometry;
use crate::theme::AppTheme;
use crate::view::conflict_resolver::document::{InputText, MergeSide, SideState};
use gpui::{
    App, BorderStyle, Bounds, ContentMask, PaintQuad, PathBuilder, Pixels, Point, Rgba, ShapedLine,
    SharedString, TextAlign, TextRun, Window, checkerboard, point, px, size,
};
use palette::IntoColor as _;
use std::ops::Range;

/// How long the dashes around a decided change are, and the space between two.
const DASH: f32 = 3.0;
pub(super) const LINE_WIDTH: Pixels = px(1.0);
/// The frame around lines that are being aligned by hand.
pub(super) const MARK_WIDTH: Pixels = px(2.0);
/// The bar beside the selected change.
pub(super) const SELECTION_WIDTH: Pixels = px(3.0);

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
    /// What kind of change it is, or `None` for the row of a fold.
    tone: Option<Tone>,
    mark: Mark,
    /// Whether it has a line of its own above and below. Two changes that
    /// touch share one.
    has_line_above: bool,
    has_line_below: bool,
}

impl Band {
    /// A fold across a pane, or from one pane to the next.
    fn fold(across: Range<Pixels>, from: &Range<Pixels>, to: &Range<Pixels>) -> Self {
        Self {
            left: across.start,
            right: across.end,
            from: (from.start, from.end),
            to: (to.start, to.end),
            tone: None,
            mark: Mark::Open,
            has_line_above: false,
            has_line_below: false,
        }
    }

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
    /// The column beside that of a side, which says who wrote the lines.
    blame_width: Pixels,
    /// The space between a number and its text.
    padding: Pixels,
    font_family: SharedString,
    color: Rgba,
}

/// A line number, and where it goes.
type PlacedNumber = (Point<Pixels>, ShapedLine);

impl Numbers {
    /// The space at the left of a pane's text.
    pub(super) fn margin(&self, pane: Pane) -> Pixels {
        match pane {
            Pane::Local | Pane::Remote => self.blame_width + self.width,
            Pane::Result | Pane::Base => self.width,
        }
    }

    pub(super) fn font_family(&self) -> SharedString {
        self.font_family.clone()
    }

    /// The numbers of the first `count` lines of a text that are in `view`.
    /// `origin` is where the column and the text start in the window, and
    /// `first` how many lines the file has above them.
    pub(super) fn shape(
        &self,
        lines: &LineGeometry,
        count: usize,
        first: usize,
        view: &Range<Pixels>,
        origin: Point<Pixels>,
        window: &mut Window,
        cx: &App,
    ) -> Vec<PlacedNumber> {
        if self.width <= px(0.0) {
            return Vec::new();
        }
        let font = gpui::font(self.font_family.clone());
        let font_size = crate::appearance::editor_size(window, cx);
        let mut shaped = Vec::new();
        for line in lines.lines_in(view).take_while(|&line| line < count) {
            let top = lines.line_top(line);
            let text: SharedString = (first + line + 1).to_string().into();
            let run = TextRun {
                len: text.len(),
                font: font.clone(),
                color: self.color.into_color(),
                ..Default::default()
            };
            let number = window.text_system().shape_line(text, font_size, &[run]);
            let left = origin.x + self.width - self.padding - number.width;
            shaped.push((point(left, origin.y + top), number));
        }
        shaped
    }
}

pub(super) fn paint_numbers(
    numbers: Vec<PlacedNumber>,
    line_height: Pixels,
    window: &mut Window,
    cx: &mut App,
) {
    for (origin, number) in numbers {
        let _ = number.paint(origin, line_height, TextAlign::Left, None, window, cx);
    }
}

/// Everything behind the texts of one row of panes, in window coordinates.
#[derive(Default)]
struct Backdrop {
    frame: Bounds<Pixels>,
    /// The pane that can be typed in.
    editable: Option<Bounds<Pixels>>,
    bands: Vec<Band>,
    /// How old the lines of the sides are.
    ages: Vec<(Bounds<Pixels>, Rgba)>,
    selection: Vec<Bounds<Pixels>>,
    /// Lines that are being aligned by hand.
    marked: Vec<Bounds<Pixels>>,
    numbers: Vec<PlacedNumber>,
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
        if !self.is_marked(change) {
            return None;
        }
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
            Pane::Result | Pane::Base => Some(mark(!decision.is_resolved())),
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
        let span = self.placement.rows(pane, change)?;
        Some((
            self.window_y(pane, span.start),
            self.window_y(pane, span.end),
        ))
    }

    pub(super) fn numbers(&self, cx: &mut App) -> Numbers {
        let scale = crate::ui_scale::UiScale::current(cx);
        let is_shown = self.display.is_none_or(|display| display.line_numbers);
        let lines = Pane::ALL
            .into_iter()
            .map(|pane| self.input(pane).read(cx).text_snapshot().line_count())
            .max();
        Numbers {
            width: crate::view::documents::editor::gutter_width(
                lines.unwrap_or(1),
                is_shown,
                scale,
            ),
            blame_width: self.blame_column.width(scale),
            padding: scale.px(8.0),
            font_family: crate::font_preferences::current_editor_font_family(cx).into(),
            color: self.theme.colors.editor.line_number,
        }
    }

    fn backdrop(
        &self,
        row: &PaneRow,
        numbers: &Numbers,
        window: &mut Window,
        cx: &App,
    ) -> Backdrop {
        let mut backdrop = Backdrop {
            frame: self.row_frame(row, numbers),
            ..Default::default()
        };
        let Some(document) = &self.document else {
            return backdrop;
        };
        for &pane in row.panes {
            let bounds = self.panes[pane.index()].scroll.bounds();
            let (left, right) = (bounds.left() - numbers.margin(pane), bounds.right());
            if pane == Pane::Result {
                backdrop.editable = Some(Bounds::from_corners(
                    point(left, backdrop.frame.top()),
                    point(right, backdrop.frame.bottom()),
                ));
            }
            let first = backdrop.bands.len();
            for change in self.placement.changes_in(pane, &self.text_in_view(pane)) {
                let (Some(tone), Some(rows)) =
                    (Tone::of(document, change), self.change_rows(pane, change))
                else {
                    continue;
                };
                // A card has the colours of its change itself.
                let is_card = pane == Pane::Result && self.is_card(change);
                if let Some(mark) = self.mark(pane, change).filter(|_| !is_card) {
                    backdrop.push_band(
                        first,
                        Band {
                            left,
                            right,
                            from: rows,
                            to: rows,
                            tone: Some(tone),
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
            for fold in self.placement.folds_in(pane, &self.text_in_view(pane)) {
                if let Some(rows) = self.fold_in_window(pane, fold) {
                    backdrop.bands.push(Band::fold(left..right, &rows, &rows));
                }
            }
            backdrop.ages.extend(self.blame_bars(pane, left));
            if let Some(lines) = self.placement.lines(pane) {
                if let Some(marked) = pane.input().and_then(|input| self.marked_lines(input)) {
                    let span = lines.lines_span(marked);
                    let at = |x, y| point(x, self.window_y(pane, y));
                    let bounds = Bounds::from_corners(at(left, span.start), at(right, span.end));
                    backdrop.marked.push(bounds);
                }
                // Nobody can type below the final newline of a side.
                let text = pane.input().map(|input| document.inputs().text(input));
                let count = match text {
                    Some(text) => text.map_or(0, InputText::line_count),
                    None => lines.line_count(),
                };
                let origin = point(bounds.left() - numbers.width, self.window_y(pane, px(0.0)));
                let view = self.text_in_view(pane);
                let shaped = numbers.shape(lines, count, 0, &view, origin, window, cx);
                backdrop.numbers.extend(shaped);
            }
        }
        if row.is_joined {
            for beside in row.panes.windows(2) {
                self.connect(beside[0], beside[1], numbers, &mut backdrop);
            }
        }
        backdrop
    }

    /// Join the rows of every change that is in view in `left` or in `right`.
    fn connect(&self, left: Pane, right: Pane, numbers: &Numbers, backdrop: &mut Backdrop) {
        let Some(document) = &self.document else {
            return;
        };
        let in_left = self.placement.changes_in(left, &self.text_in_view(left));
        let in_right = self.placement.changes_in(right, &self.text_in_view(right));
        let side = if left == Pane::Result { right } else { left };
        let edge = |pane: Pane| self.panes[pane.index()].scroll.bounds();
        let (start, end) = (
            edge(left).right(),
            edge(right).left() - numbers.margin(right),
        );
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
                    tone: Some(tone),
                    mark,
                    has_line_above: true,
                    has_line_below: true,
                },
            );
        }
        let in_left = self.placement.folds_in(left, &self.text_in_view(left));
        let in_right = self.placement.folds_in(right, &self.text_in_view(right));
        for fold in in_left.start.min(in_right.start)..in_left.end.max(in_right.end) {
            let rows = |pane| self.fold_in_window(pane, fold);
            if let (Some(from), Some(to)) = (rows(left), rows(right)) {
                backdrop.bands.push(Band::fold(start..end, &from, &to));
            }
        }
    }

    fn fold_in_window(&self, pane: Pane, fold: usize) -> Option<Range<Pixels>> {
        let span = self.placement.fold(pane, fold)?;
        Some(self.window_y(pane, span.start)..self.window_y(pane, span.end))
    }

    /// Draw everything that belongs behind the texts.
    pub(super) fn paint_backdrop(
        &self,
        numbers: &Numbers,
        window: &mut Window,
        cx: &App,
    ) -> impl FnOnce(&mut Window, &mut App) + use<> {
        let backdrops: Vec<_> = self
            .pane_rows()
            .iter()
            .map(|row| self.backdrop(row, numbers, window, cx))
            .collect();
        let (theme, strip) = (self.theme, self.strip());
        let line_height = self.line_height(cx);
        move |window, cx| {
            for backdrop in backdrops {
                window.with_content_mask(Some(clip_to(backdrop.frame)), |window| {
                    if let Some(bounds) = backdrop.editable {
                        paint_editable(bounds, backdrop.frame, theme, window);
                    }
                    for band in &backdrop.bands {
                        paint_band(band, theme, window);
                    }
                    for (bar, color) in backdrop.ages {
                        window.paint_quad(PaintQuad::new(bar).background(color));
                    }
                    let accent = theme.colors.accent.solid;
                    for bounds in backdrop.selection {
                        window.paint_quad(PaintQuad::new(bounds).background(accent));
                    }
                    for bounds in backdrop.marked {
                        window.paint_quad(
                            PaintQuad::new(bounds)
                                .border_widths(MARK_WIDTH)
                                .border_color(accent)
                                .border_style(BorderStyle::Dashed),
                        );
                    }
                });
                // They end where the texts do, above the scrollbars.
                let mut texts = backdrop.frame;
                texts.size.height -= strip;
                window.with_content_mask(Some(clip_to(texts)), |window| {
                    paint_numbers(backdrop.numbers, line_height, window, cx);
                });
            }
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

/// Set the pane that can be typed in apart from those that cannot. It has a
/// line towards each of its neighbours in the row that fills `frame`.
fn paint_editable(
    bounds: Bounds<Pixels>,
    frame: Bounds<Pixels>,
    theme: AppTheme,
    window: &mut Window,
) {
    window.paint_quad(PaintQuad::new(bounds).background(editable_tint(theme)));
    let left = (bounds.left() > frame.left()).then_some(bounds.left());
    let right = (bounds.right() < frame.right()).then_some(bounds.right() - LINE_WIDTH);
    for left in left.into_iter().chain(right) {
        let edge = Bounds::new(
            point(left, bounds.top()),
            size(LINE_WIDTH, bounds.size.height),
        );
        window.paint_quad(PaintQuad::new(edge).background(theme.colors.stroke.subtle));
    }
}

/// What the background of the result has on top of that of the sides.
fn editable_tint(theme: AppTheme) -> Rgba {
    crate::theme::with_alpha(theme.colors.accent.solid, 0.05)
}

/// The background of the result, for what stands on top of its text.
pub(super) fn result_background(theme: AppTheme) -> Rgba {
    crate::theme::composite_over(theme.colors.editor.background, editable_tint(theme))
}

fn paint_band(band: &Band, theme: AppTheme, window: &mut Window) {
    let Some(tone) = band.tone else {
        paint_filling(band, fold_background(theme), window);
        return;
    };
    if band.mark == Mark::Open {
        paint_filling(band, tone.row(theme), window);
    }
    let color = tone.line(theme);
    // The lines are inside the rows, so that those of two changes with a line
    // between them never touch.
    if band.has_line_above {
        paint_line(band, band.from.0, band.to.0, color, window);
    }
    if band.has_line_below && !band.is_empty() {
        paint_line(
            band,
            (band.from.1 - LINE_WIDTH).max(band.from.0),
            (band.to.1 - LINE_WIDTH).max(band.to.0),
            color,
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
fn paint_line(band: &Band, start: Pixels, end: Pixels, color: Rgba, window: &mut Window) {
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

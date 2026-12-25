//! Scrolls the panes together: whichever the user moves, the others follow.

use super::scroll_map::{PANES, PerPane};
use super::search::SoughtMatch;
use super::{MergeView, Pane};
use gpui::{App, Bounds, Context, Pixels, Point, ScrollHandle, Window, point, px};

/// Clamping a pane to its text moves it by less than this.
const TOLERANCE: Pixels = px(0.5);
/// How many lines stay in view around a change that is shown.
const MARGIN_LINES: f32 = 2.0;

/// A place in a pane.
#[derive(Clone, Copy, Debug)]
pub(super) enum Place {
    Change(usize),
    Line(usize),
}

/// A place in a pane, and how far below the top of the view it started with
/// the last frame.
#[derive(Clone, Copy, Debug)]
pub(super) struct Anchor {
    pub(super) pane: Pane,
    pub(super) place: Place,
    pub(super) below_top: Pixels,
}

/// What the next frame is to have in view.
#[derive(Clone, Default)]
pub(super) struct Aim {
    /// The change to bring into view.
    pub(super) reveal: Option<usize>,
    /// Bring the card below it into view, also when the change is too high to
    /// be seen with it.
    pub(super) reveal_card: bool,
    /// What to keep where it was, while everything is placed anew.
    pub(super) anchor: Option<Anchor>,
    /// The match that a search goes to.
    pub(super) sought: Option<SoughtMatch>,
}

#[derive(Default)]
pub(super) struct Scrolling {
    pub(super) aim: Aim,
    /// What the frame that is being drawn was to have in view.
    aimed: Aim,
    /// The pane that was scrolled last. The others follow it, also when the
    /// text around them changes.
    pub(super) leader: Option<Pane>,
    /// Where the view is in the file, in the shared measure.
    shared: f64,
    /// How far every pane was scrolled with the last frame.
    placed: [Point<Pixels>; PANES],
}

fn differ(a: Point<Pixels>, b: Point<Pixels>) -> bool {
    (a.x - b.x).abs() > TOLERANCE || (a.y - b.y).abs() > TOLERANCE
}

/// Where a pane ends up when it is scrolled to `offset`.
fn within_text(handle: &ScrollHandle, offset: Point<Pixels>) -> Point<Pixels> {
    let max = handle.max_offset();
    point(
        offset.x.clamp(-max.x.max(px(0.0)), px(0.0)),
        offset.y.clamp(-max.y.max(px(0.0)), px(0.0)),
    )
}

impl Scrolling {
    /// The pane that was moved since the last frame.
    fn moved(&self, offsets: &[Point<Pixels>; PANES]) -> Option<Pane> {
        let moved = |pane: &Pane| {
            let index = pane.index();
            differ(offsets[index], self.placed[index])
        };
        self.leader
            .filter(moved)
            .or_else(|| Pane::ALL.into_iter().find(moved))
    }
}

impl MergeView {
    fn scroll_offsets(&self) -> [Point<Pixels>; PANES] {
        Pane::ALL.map(|pane| self.panes[pane.index()].scroll.offset())
    }

    /// The pane that the others follow: the one that was moved since the last
    /// frame, or else before.
    fn leader(&mut self) -> Pane {
        let moved = self.scrolling.moved(&self.scroll_offsets());
        self.scrolling.leader = moved.or(self.scrolling.leader);
        let shown = self.shown_panes();
        let leader = self.scrolling.leader;
        leader
            .filter(|pane| shown[pane.index()])
            .unwrap_or(Pane::Result)
    }

    /// Bring every pane to the same place in the file, before they are laid
    /// out in `body`.
    pub(super) fn scroll_together(
        &mut self,
        body: Bounds<Pixels>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let shown = self.shown_panes();
        let heights = Pane::ALL.map(|pane| self.pane_height(pane, body, cx));
        let is_placed = if self.wraps() {
            self.place_rows(&heights, window, cx)
        } else {
            self.place(shown, window, cx)
        };
        if is_placed || self.mapped_pane() != self.marked_pane {
            self.mark_changes();
        }
        self.map.clone().autoscroll(self, window, cx);
        self.scroll_to_anchor();
        self.scroll_to_sought(&heights, window, cx);
        let viewport: PerPane = heights.map(f64::from);

        let offsets = self.scroll_offsets();
        let moved = self.scrolling.moved(&offsets);
        let leader = self.leader();
        let top_of = |pane: Pane| -f64::from(offsets[pane.index()].y);

        let to_card = std::mem::take(&mut self.scrolling.aim.reveal_card);
        let reveal = self.scrolling.aim.reveal.take().filter(|&change| {
            !(self.is_in_view(change, &viewport)
                || to_card && self.is_card_in_view(change, &viewport))
        });
        let margin = MARGIN_LINES * self.line_height(cx);
        let target = reveal.and_then(|change| {
            let start = self.placement.map().change_top(change)?;
            let mut span = self.placement.change(Pane::Result, change)?;
            if to_card {
                // The end of the change will do when there is no room for all.
                let room = heights[Pane::Result.index()] - 2.0 * margin;
                span.start = span.start.max(span.end - room);
            }
            Some((start, f64::from(span.start)..f64::from(span.end)))
        });

        let near = self.scrolling.shared;
        let positions = self.placement.positions(viewport);
        let is_revealed = target.is_some();
        let shared = match target {
            Some((start, span)) => positions.reveal(
                Pane::Result.index(),
                start,
                span,
                viewport[Pane::Result.index()],
                f64::from(margin),
            ),
            None => positions.shared_at(leader.index(), top_of(leader), near),
        };
        let tops = Pane::ALL.map(|pane| positions.top_at(pane.index(), shared));
        self.scrolling.shared = shared;

        for pane in Pane::ALL {
            let index = pane.index();
            if !shown[index] || (pane == leader && !is_revealed) {
                continue;
            }
            let x = if moved.is_some() {
                offsets[leader.index()].x
            } else {
                offsets[index].x
            };
            let top = window.pixel_snap(px(tops[index] as f32));
            self.panes[index].scroll.set_offset(point(x, -top));
        }
        self.scrolling.placed = self.scroll_offsets();
    }

    /// Place wrapped text. The lines near the view get their rows now, so that
    /// everything is where they are when they are laid out. The first line in
    /// view stays, whatever becomes of the rows above it.
    fn place_rows(
        &mut self,
        heights: &[Pixels; PANES],
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> bool {
        let shown = self.shown_panes();
        let first = self.first_line_in_view();
        for pane in Pane::ALL.into_iter().filter(|pane| shown[pane.index()]) {
            let (top, height) = (self.text_in_view(pane).start, heights[pane.index()]);
            self.input(pane).clone().update(cx, |input, cx| {
                input.measure_rows_in(top - height..top + height * 2.0, window, cx);
            });
        }
        let is_placed = self.place(shown, window, cx);
        if is_placed {
            let anchor = &mut self.scrolling.aim.anchor;
            *anchor = anchor.or(first);
        }
        is_placed
    }

    /// Follow the texts once they are laid out, which can give wrapped lines
    /// other rows than they seemed to have. Returns whether it did.
    pub(super) fn follow_rows(&mut self, window: &Window, cx: &App) -> bool {
        let has_new_rows = self.wraps() && self.place(self.shown_panes(), window, cx);
        if has_new_rows {
            self.mark_changes();
        }
        has_new_rows
    }

    /// Bring into view with the next frame what this one was to have there, now
    /// that more is known about the rows. It keeps its `first` line if it had
    /// nothing to do but stay where it was.
    pub(super) fn aim_again(&mut self, first: Option<Anchor>, window: &mut Window) {
        let mut aim = std::mem::take(&mut self.scrolling.aimed);
        aim.anchor = aim.anchor.or(first);
        self.scrolling.aim = aim;
        window.request_animation_frame();
    }

    /// The selected change with its place in the view, if it is in view.
    pub(super) fn anchor(&self) -> Option<Anchor> {
        let pane = Pane::Result;
        let change = self.selected?;
        let top = self.placement.change(pane, change)?.start;
        let view = self.text_in_view(pane);
        view.contains(&top)
            .then(|| self.anchor_at(pane, Place::Change(change), top))
    }

    /// A place that starts there in a pane, as it is with the last frame.
    pub(super) fn anchor_at(&self, pane: Pane, place: Place, start: Pixels) -> Anchor {
        Anchor {
            pane,
            place,
            below_top: start + self.scrolling.placed[pane.index()].y,
        }
    }

    /// The first line in view of the pane that the others follow.
    pub(super) fn first_line_in_view(&mut self) -> Option<Anchor> {
        let leader = self.leader();
        self.first_line(leader)
    }

    /// The first line in view of a pane, with its place there.
    pub(super) fn first_line(&self, pane: Pane) -> Option<Anchor> {
        let lines = self.placement.lines(pane)?;
        let line = lines.line_at(self.text_in_view(pane).start);
        Some(self.anchor_at(pane, Place::Line(line), lines.line_top(line)))
    }

    fn scroll_to_anchor(&mut self) {
        let offsets = self.scroll_offsets();
        let anchor = self.scrolling.aim.anchor.map(|anchor| {
            // What was scrolled since the last frame moves it too.
            let pane = anchor.pane.index();
            let scrolled = offsets[pane].y - self.scrolling.placed[pane].y;
            Anchor {
                below_top: anchor.below_top + scrolled,
                ..anchor
            }
        });
        self.scrolling.aim.anchor = anchor;
        self.scrolling.aimed = self.scrolling.aim.clone();
        let Some(anchor) = self.scrolling.aim.anchor.take() else {
            return;
        };
        let pane = anchor.pane;
        let start = match anchor.place {
            Place::Change(change) => self.placement.change(pane, change).map(|span| span.start),
            Place::Line(line) => self.placement.lines(pane).map(|lines| lines.line_top(line)),
        };
        if let Some(start) = start {
            let scroll = &self.panes[pane.index()].scroll;
            let top = (start - anchor.below_top).max(px(0.0));
            scroll.set_offset(point(scroll.offset().x, -top));
            self.scrolling.leader = Some(pane);
        }
    }

    /// Take over what became of the offsets while the panes were laid out: an
    /// editor scrolls to its caret then, and the others follow in the next
    /// frame.
    pub(super) fn note_scroll_offsets(&mut self, window: &Window) {
        for (index, shown) in self.shown_panes().into_iter().enumerate() {
            let handle = &self.panes[index].scroll;
            let offset = handle.offset();
            let expected = within_text(handle, self.scrolling.placed[index]);
            if shown && differ(offset, expected) {
                self.scrolling.placed[index] = expected;
                window.request_animation_frame();
            } else {
                self.scrolling.placed[index] = offset;
            }
        }
    }

    /// Whether a change can be seen as a whole in every pane, where the panes
    /// were with the last frame.
    fn is_in_view(&self, change: usize, viewport: &PerPane) -> bool {
        Pane::ALL.into_iter().all(|pane| {
            if !self.placement.is_shown(pane) {
                return true;
            }
            let (Some(span), Some(lines)) = (
                self.placement.change(pane, change),
                self.placement.lines(pane),
            ) else {
                return false;
            };
            let index = pane.index();
            let margin = MARGIN_LINES * lines.line_height();
            let top = -self.panes[index].scroll.offset().y;
            let bottom = top + px(viewport[index] as f32);
            // Nothing is above the first line or below the last one.
            (span.start - margin).max(px(0.0)) >= top
                && (span.end + margin).min(lines.height()) <= bottom
        })
    }

    /// Whether the card below a change can be seen as a whole.
    fn is_card_in_view(&self, change: usize, viewport: &PerPane) -> bool {
        let pane = Pane::Result;
        let top = -self.panes[pane.index()].scroll.offset().y;
        let bottom = top + px(viewport[pane.index()] as f32);
        let span = self.placement.change(pane, change);
        let rows = self.placement.rows(pane, change);
        span.zip(rows)
            .is_some_and(|(span, rows)| rows.end >= top && span.end <= bottom)
    }

    /// Scroll a pane with a wheel that turns beside its text.
    pub(super) fn scroll_beside(
        &mut self,
        pane: Pane,
        event: &gpui::ScrollWheelEvent,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let handle = &self.panes[pane.index()].scroll;
        let delta = event.delta.pixel_delta(window.line_height());
        let offset = handle.offset();
        let next = within_text(handle, point(offset.x, offset.y + delta.y));
        if next.y != offset.y {
            handle.set_offset(next);
            cx.notify();
        }
        cx.stop_propagation();
    }
}

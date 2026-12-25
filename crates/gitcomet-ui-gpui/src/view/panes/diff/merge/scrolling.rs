//! Scrolls the panes together: whichever the user moves, the others follow.

use super::scroll_map::{PANES, PerPane};
use super::search::SoughtMatch;
use super::{MergeView, Pane};
use gpui::{Bounds, Context, Pixels, Point, ScrollHandle, Window, point, px};

/// Clamping a pane to its text moves it by less than this.
const TOLERANCE: Pixels = px(0.5);
/// How many lines stay in view around a change that is shown.
const MARGIN_LINES: f32 = 2.0;

/// A place in the result.
#[derive(Clone, Copy, Debug)]
pub(super) enum Place {
    Change(usize),
    Line(usize),
}

/// A place of the result, and how far below the top of the view it starts.
#[derive(Clone, Copy, Debug)]
pub(super) struct Anchor {
    pub(super) place: Place,
    pub(super) below_top: Pixels,
}

#[derive(Default)]
pub(super) struct Scrolling {
    /// The change to bring into view with the next frame.
    pub(super) reveal: Option<usize>,
    /// Bring the card below it into view, also when the change is too high to
    /// be seen with it.
    pub(super) reveal_card: bool,
    /// What to keep where it was, while everything is placed anew.
    pub(super) anchor: Option<Anchor>,
    /// The match that a search goes to.
    pub(super) sought: Option<SoughtMatch>,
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

    /// Bring every pane to the same place in the file, before they are laid
    /// out in `body`.
    pub(super) fn scroll_together(
        &mut self,
        body: Bounds<Pixels>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let shown = self.shown_panes();
        if self.place(shown, window, cx) || self.mapped_pane() != self.marked_pane {
            self.mark_changes();
        }
        self.map.clone().autoscroll(self, window, cx);
        self.scroll_to_anchor();
        let heights = Pane::ALL.map(|pane| self.pane_height(pane, body, cx));
        self.scroll_to_sought(&heights, window, cx);
        let viewport: PerPane = heights.map(f64::from);

        let offsets = self.scroll_offsets();
        let moved = self.scrolling.moved(&offsets);
        if moved.is_some() {
            self.scrolling.leader = moved;
        }
        let leader = self.scrolling.leader;
        let leader = leader.filter(|pane| shown[pane.index()]);
        let leader = leader.unwrap_or(Pane::Result);
        let top_of = |pane: Pane| -f64::from(offsets[pane.index()].y);

        let to_card = std::mem::take(&mut self.scrolling.reveal_card);
        let reveal = self.scrolling.reveal.take().filter(|&change| {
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

    /// The selected change with its place in the view, if it is in view.
    pub(super) fn anchor(&self) -> Option<Anchor> {
        let change = self.selected?;
        let top = self.placement.change(Pane::Result, change)?.start;
        let view = self.text_in_view(Pane::Result);
        view.contains(&top).then(|| Anchor {
            place: Place::Change(change),
            below_top: top - view.start,
        })
    }

    fn scroll_to_anchor(&mut self) {
        let Some(anchor) = self.scrolling.anchor.take() else {
            return;
        };
        let pane = Pane::Result;
        let start = match anchor.place {
            Place::Change(change) => self.placement.change(pane, change).map(|span| span.start),
            Place::Line(line) => self.placement.lines(pane).map(|lines| lines.line_top(line)),
        };
        if let Some(start) = start {
            let scroll = &self.panes[pane.index()].scroll;
            let top = (start - anchor.below_top).max(px(0.0));
            scroll.set_offset(point(scroll.offset().x, -top));
            self.scrolling.leader = Some(Pane::Result);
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

    /// Scroll the result with a wheel that turns beside the panes.
    pub(super) fn scroll_beside(
        &mut self,
        event: &gpui::ScrollWheelEvent,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let handle = &self.panes[Pane::Result.index()].scroll;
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

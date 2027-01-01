use gpui::{Bounds, Pixels, Point, point, px, size};
use std::ops::Range;

const EDGE: f32 = 12.;
const MIN_FRAME: f32 = 24.;
const TICK_SPACING: f32 = 4.;
const EDGE_SCROLL_ZONE: f32 = 24.;
const MAX_VIEWPORTS_PER_SECOND: f32 = 6.;

#[derive(Clone, Copy, Debug, PartialEq)]
pub(in crate::view::panes::diff) struct Projection {
    pub bounds: Bounds<Pixels>,
    pub start: Pixels,
    pub span: Pixels,
    pub viewport: Pixels,
    pub track: Bounds<Pixels>,
    pub spacing: Pixels,
}

impl Projection {
    pub fn new(
        bounds: Bounds<Pixels>,
        available: Range<Pixels>,
        limit: Option<Pixels>,
        top: Pixels,
        viewport: Pixels,
        previous: Option<Self>,
    ) -> Option<Self> {
        let height = bounds.size.height - px(EDGE * 2.);
        if height < px(TICK_SPACING) || viewport <= px(0.) || available.end <= available.start {
            return None;
        }
        let track = Bounds::new(
            point(bounds.left(), bounds.top() + px(EDGE)),
            size(bounds.size.width, height),
        );
        let mut span =
            (available.end - available.start).min(viewport * (height / px(MIN_FRAME).min(height)));
        if let Some(limit) = limit {
            span = span.min(limit.max(viewport));
        }
        let travel = (span - viewport).max(px(0.));
        // A scroll that leaves the viewport on the old map, however fast,
        // slides the map; a jump past it centers the new place.
        let desired = match previous {
            Some(old)
                if old.span == span
                    && old.bounds == bounds
                    && old.viewport == viewport
                    && top + viewport > old.start
                    && top < old.end() =>
            {
                old.start.clamp(top - travel * 0.75, top - travel * 0.25)
            }
            _ => top - travel * 0.5,
        };
        let start = desired.clamp(available.start, (available.end - span).max(available.start));
        let spacing = height / (height / px(TICK_SPACING)).floor();
        Some(Self {
            bounds,
            start,
            span,
            viewport,
            track,
            spacing,
        })
    }

    pub fn end(self) -> Pixels {
        self.start + self.span
    }

    pub fn y(self, offset: Pixels) -> Pixels {
        self.track.top() + self.track.size.height * ((offset - self.start) / self.span)
    }

    pub fn offset(self, y: Pixels) -> Pixels {
        self.start + self.span * ((y - self.track.top()) / self.track.size.height).clamp(0., 1.)
    }

    pub fn frame(self, top: Pixels) -> Bounds<Pixels> {
        let height = self.track.size.height * (self.viewport / self.span).min(1.);
        let y = self.y(top).clamp(
            self.track.top(),
            (self.track.bottom() - height).max(self.track.top()),
        );
        Bounds::new(
            point(self.bounds.left() + px(1.), y),
            size(self.bounds.size.width - px(2.), height),
        )
    }

    pub fn tick(self, y: Pixels) -> Pixels {
        let band = ((y - self.track.top()) / self.spacing).floor().max(0.);
        (self.track.top() + self.spacing * (band + 0.5))
            .min(self.track.bottom() - self.spacing * 0.5)
    }

    pub fn center(self, y: Pixels) -> Pixels {
        self.offset(y) - self.viewport * 0.5
    }

    pub fn drag_inset(self, initial: Pixels, delta: Pixels) -> Pixels {
        (initial + self.span * (delta / self.track.size.height))
            .clamp(px(0.), (self.span - self.viewport).max(px(0.)))
    }

    pub fn edge_velocity(self, inset: Pixels) -> Pixels {
        let travel = self.span - self.viewport;
        if travel <= px(0.) {
            return px(0.);
        }
        let zone = (self.span * (px(EDGE_SCROLL_ZONE) / self.track.size.height)).min(travel * 0.25);
        let up = (1. - inset / zone).max(0.);
        let down = (1. - (travel - inset) / zone).max(0.);
        self.viewport * (MAX_VIEWPORTS_PER_SECOND * (down - up))
    }

    pub fn bounded(mut self, max_offset: Pixels) -> Self {
        let travel = (self.span - self.viewport).max(px(0.));
        self.start = self.start.clamp(px(0.), (max_offset - travel).max(px(0.)));
        self
    }

    pub fn edge(self, below: bool) -> Pixels {
        if below {
            self.bounds.bottom() - px(EDGE / 2.)
        } else {
            self.bounds.top() + px(EDGE / 2.)
        }
    }

    pub fn dot_hit(self, at: Point<Pixels>) -> bool {
        at.x >= self.bounds.center().x && self.bounds.contains(&at) && !self.track.contains(&at)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn bounds(h: f32) -> Bounds<Pixels> {
        Bounds::new(point(px(300.), px(50.)), size(px(20.), px(h)))
    }

    #[test]
    fn the_local_frame_scales_and_round_trips_at_large_offsets() {
        let top = px(10_000_000.);
        let available = px(9_000_000.)..px(10_800_000.);
        let map =
            Projection::new(bounds(824.), available.clone(), None, top, px(800.), None).unwrap();
        let frame = map.frame(top);
        assert!((frame.size.height - px(24.)).abs() < px(0.01));
        assert!((map.center(frame.center().y) - top).abs() <= px(1.));
        let shifted = Projection::new(
            bounds(824.),
            available,
            None,
            top + px(200.),
            px(800.),
            Some(map),
        )
        .unwrap();
        assert_eq!(map, shifted);
        assert!((map.y(top + px(32. * 20.)) - map.y(top) - px(19.2)).abs() < px(0.1));
        let inset = top - map.start;
        assert_eq!(map.drag_inset(inset, px(24.)), inset + px(800.));
        assert_eq!(map.drag_inset(inset, px(-2000.)), px(0.));
        assert_eq!(map.drag_inset(inset, px(2000.)), map.span - px(800.));
    }

    #[test]
    fn a_long_frame_move_slides_the_map_and_a_limit_fixes_its_span() {
        let all = px(0.)..px(100_000.);
        let limit = Some(px(3200.));
        let map = Projection::new(
            bounds(824.),
            all.clone(),
            limit,
            px(20_000.),
            px(800.),
            None,
        )
        .unwrap();
        assert_eq!(map.span, px(3200.));
        // A fling moves the viewport past the frame's band in one frame: the
        // map keeps the frame at the edge of the band instead of recentering.
        let next = map.start + px(3000.);
        let moved =
            Projection::new(bounds(824.), all.clone(), limit, next, px(800.), Some(map)).unwrap();
        assert_eq!(moved.span, px(3200.));
        assert_eq!(moved.start, next - px(2400.) * 0.75);
        // A jump past the whole map centers the new place.
        let far = px(60_000.);
        let jumped = Projection::new(bounds(824.), all, limit, far, px(800.), Some(map)).unwrap();
        assert_eq!(jumped.start, far - px(2400.) * 0.5);
    }

    #[test]
    fn a_short_map_fits_its_files_and_tiny_panes_are_safe() {
        let local = px(200.)..px(2000.);
        let map =
            Projection::new(bounds(624.), local.clone(), None, px(400.), px(600.), None).unwrap();
        assert_eq!(map.start, px(200.));
        assert_eq!(map.end(), px(2000.));
        assert_eq!(map.frame(px(400.)).size.height, px(200.));
        assert_eq!(map.offset(map.track.top()), map.start);
        assert_eq!(map.offset(map.track.bottom()), map.end());
        assert!(
            Projection::new(bounds(24.), local.clone(), None, px(400.), px(20.), None).is_none()
        );
        let tiny = Projection::new(bounds(32.), local, None, px(400.), px(32.), None).unwrap();
        assert_eq!(tiny.frame(px(400.)).size.height, px(8.));
        assert_eq!(tiny.drag_inset(px(0.), px(4.)), px(0.));
        assert_eq!(tiny.edge_velocity(px(0.)), px(0.));
    }
}

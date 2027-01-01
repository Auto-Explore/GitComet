//! Where the stream's scrollbar thumb sits. Unloaded files have estimated
//! heights, so the list's length changes as files load; the thumb holds
//! still through those corrections and only scrolling moves it.

use gpui::{Pixels, px};

/// A monotonic map from scroll offset to thumb position through
/// `(0, 0)`, `(offset, fraction)` and `(max, 1)`.
#[derive(Clone, Copy, Debug, PartialEq)]
pub(super) struct ThumbTrack {
    offset: Pixels,
    fraction: f32,
    max: Pixels,
}

impl ThumbTrack {
    /// Keeps the thumb at `fraction` with the viewport at `offset` of
    /// `max`. The ends always sit at the ends of the track.
    pub(super) fn new(fraction: f32, offset: Pixels, max: Pixels) -> Self {
        let fraction = if offset <= px(0.) {
            0.
        } else if offset >= max {
            1.
        } else {
            fraction.clamp(0., 1.)
        };
        Self {
            offset,
            fraction,
            max,
        }
    }

    pub(super) fn exact(offset: Pixels, max: Pixels) -> Self {
        let fraction = if max > px(0.) { offset / max } else { 0. };
        Self::new(fraction, offset, max)
    }

    pub(super) fn max(self) -> Pixels {
        self.max
    }

    pub(super) fn fraction(self, offset: Pixels) -> f32 {
        if offset <= px(0.) {
            0.
        } else if offset >= self.max {
            1.
        } else if offset <= self.offset {
            self.fraction * (offset / self.offset)
        } else {
            self.fraction
                + (1. - self.fraction) * ((offset - self.offset) / (self.max - self.offset))
        }
    }

    pub(super) fn offset(self, fraction: f32) -> Pixels {
        let fraction = fraction.clamp(0., 1.);
        if fraction <= self.fraction {
            if self.fraction <= 0. {
                return px(0.);
            }
            self.offset * (fraction / self.fraction)
        } else {
            self.offset
                + (self.max - self.offset) * ((fraction - self.fraction) / (1. - self.fraction))
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn close(a: f32, b: f32) -> bool {
        (a - b).abs() < 1e-4
    }

    #[test]
    fn a_longer_list_keeps_the_thumb_where_it_was() {
        let before = ThumbTrack::exact(px(3000.), px(12000.));
        let thumb = before.fraction(px(3000.));
        assert!(close(thumb, 0.25));
        // A file below the viewport loaded taller than its estimate.
        let after = ThumbTrack::new(thumb, px(3000.), px(13000.));
        assert!(close(after.fraction(px(3000.)), 0.25));
        // A file above it loaded shorter: the content stays, the offset moves.
        let after = ThumbTrack::new(thumb, px(2846.), px(12846.));
        assert!(close(after.fraction(px(2846.)), 0.25));
    }

    #[test]
    fn scrolling_moves_the_thumb_steadily_to_both_ends() {
        let track = ThumbTrack::new(0.25, px(2846.), px(13000.));
        let mut previous = 0.;
        for step in 0..=130 {
            let at = track.fraction(px(100. * step as f32));
            assert!(at >= previous, "{step}: {at} < {previous}");
            previous = at;
        }
        assert_eq!(track.fraction(px(0.)), 0.);
        assert_eq!(track.fraction(px(13000.)), 1.);
    }

    #[test]
    fn the_ends_override_a_held_thumb() {
        assert_eq!(ThumbTrack::new(0.4, px(0.), px(9000.)).fraction(px(0.)), 0.);
        let bottom = ThumbTrack::new(0.97, px(9000.), px(9000.));
        assert_eq!(bottom.fraction(px(9000.)), 1.);
        // The list grew while the viewport sat at the end: the thumb stays
        // at the bottom and leaves it only on the way up.
        let grown = ThumbTrack::new(bottom.fraction(px(9000.)), px(9000.), px(9600.));
        assert_eq!(grown.fraction(px(9300.)), 1.);
        assert!(grown.fraction(px(8000.)) < 1.);
    }

    #[test]
    fn a_dragged_thumb_lands_on_the_offset_it_draws() {
        let track = ThumbTrack::new(0.25, px(2846.), px(13000.));
        for fraction in [0., 0.1, 0.25, 0.6, 1.] {
            assert!(close(track.fraction(track.offset(fraction)), fraction));
        }
        assert_eq!(track.offset(0.25), px(2846.));
        let empty = ThumbTrack::exact(px(0.), px(0.));
        assert_eq!(empty.fraction(px(0.)), 0.);
        assert_eq!(empty.offset(0.5), px(0.));
    }
}

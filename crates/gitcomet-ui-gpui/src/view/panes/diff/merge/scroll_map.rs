//! Keeps the panes of a merge level with each other.
//!
//! Every pane shows a text of its own length, so one place in the file is at
//! another height in each of them. The panes share one measure of the file: in
//! every stretch it is as long as the pane that needs the most room there.
//! Where the view stands in that measure says where every pane is scrolled to,
//! whichever of them the user scrolls.

use gpui::{Pixels, px};
use std::ops::Range;

/// How many panes a merge can show: Local, Result, Remote and Base.
pub(super) const PANES: usize = 4;

/// One height in pixels for every pane. Those of a hidden pane are zero.
pub(super) type PerPane = [f64; PANES];

/// The level the panes agree on, from the top of the view, away from the ends
/// of the file.
const ANCHOR: f64 = 1.0 / 3.0;
/// The same level in a file that hardly scrolls.
const ANCHOR_IN_SHORT_FILE: f64 = 1.0 / 2.0;
/// A pane with a shorter side of a change passes it at most this many times
/// slower than the longest one, as long as there is unchanged text to share.
const LARGEST_SPEED: f64 = 4.0;
/// How many lines around a change may be out of level to keep to that speed.
const LEVELLING_LINES: f64 = 6.0;
/// Scroll offsets are rounded to device pixels.
const ROUNDING: f64 = 0.5;
/// A pane rests where such a rounding could mean places this far apart.
const RESTING: f64 = 4.0 * ROUNDING;

/// Where one change starts and ends in every pane.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub(super) struct ChangeSpan {
    pub(super) top: PerPane,
    pub(super) bottom: PerPane,
}

impl ChangeSpan {
    pub(super) fn in_pane(&self, pane: usize) -> Range<Pixels> {
        px(self.top[pane] as f32)..px(self.bottom[pane] as f32)
    }
}

/// One place in the file: in the shared measure and in every pane.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
struct Place {
    shared: f64,
    panes: PerPane,
}

impl Place {
    /// The place at `share` of the way from `self` to `other`.
    fn towards(&self, other: &Self, share: f64) -> Self {
        Self {
            shared: mix(self.shared, other.shared, share),
            panes: std::array::from_fn(|pane| mix(self.panes[pane], other.panes[pane], share)),
        }
    }

    fn at_shared(&self, other: &Self, shared: f64) -> Self {
        self.towards(other, share_of(self.shared, other.shared, shared))
    }
}

fn mix(from: f64, to: f64, share: f64) -> f64 {
    from + (to - from) * share
}

/// How far `at` is between `from` and `to`, from 0 to 1.
fn share_of(from: f64, to: f64, at: f64) -> f64 {
    if to > from {
        ((at - from) / (to - from)).clamp(0.0, 1.0)
    } else {
        0.0
    }
}

/// Which place in every pane belongs to which place in the file.
#[derive(Clone, Debug, Default, PartialEq)]
pub(super) struct ScrollMap {
    /// From the top of the file to its end. Between two places every pane
    /// moves at its own even speed.
    places: Vec<Place>,
    /// The top of every change in the shared measure.
    changes: Vec<f64>,
}

impl ScrollMap {
    /// `end` is the height of every pane's text. Only the panes in `shown`
    /// count.
    pub(super) fn new(
        changes: &[ChangeSpan],
        end: PerPane,
        shown: [bool; PANES],
        line_height: f64,
    ) -> Self {
        let mut exact = Vec::with_capacity(changes.len() * 2 + 2);
        exact.push(Place::default());
        let mut push = |panes: PerPane| {
            let previous: &Place = exact.last().expect("the top of the file");
            let height = (0..PANES)
                .filter(|&pane| shown[pane])
                .map(|pane| panes[pane] - previous.panes[pane])
                .fold(0.0, f64::max);
            let shared = previous.shared + height;
            exact.push(Place { shared, panes });
        };
        for change in changes {
            push(change.top);
            push(change.bottom);
        }
        push(end);

        let mut places = Vec::with_capacity(exact.len());
        places.push(exact[0]);
        for around in exact.windows(4).step_by(2) {
            let [before, top, bottom, after] = around else {
                unreachable!("windows of four");
            };
            let heights = (0..PANES)
                .filter(|&pane| shown[pane])
                .map(|pane| bottom.panes[pane] - top.panes[pane]);
            let shortest = heights.fold(f64::INFINITY, f64::min).max(0.0);
            let longest = bottom.shared - top.shared;
            let levelling = ((longest - LARGEST_SPEED * shortest) / (2.0 * (LARGEST_SPEED - 1.0)))
                .clamp(0.0, LEVELLING_LINES * line_height);
            // Two neighbouring changes share the text between them.
            let above = levelling.min((top.shared - before.shared) / 2.0);
            let below = levelling.min((after.shared - bottom.shared) / 2.0);
            places.push(before.at_shared(top, top.shared - above));
            places.push(bottom.at_shared(after, bottom.shared + below));
        }
        places.push(*exact.last().expect("the end of the file"));
        Self {
            places,
            changes: exact[1..exact.len() - 1]
                .iter()
                .step_by(2)
                .map(|place| place.shared)
                .collect(),
        }
    }

    /// The top of the change `index` in the shared measure.
    pub(super) fn change_top(&self, index: usize) -> Option<f64> {
        self.changes.get(index).copied()
    }

    /// Where every pane is scrolled to at every place, in a view as high as
    /// `viewport` in each of them.
    pub(super) fn positions(&self, viewport: PerPane) -> ScrollPositions {
        let (Some(first), Some(end)) = (self.places.first(), self.places.last()) else {
            return ScrollPositions::default();
        };
        let anchor = Anchor::new(end.shared, viewport.into_iter().fold(0.0, f64::max));
        let mut positions = ScrollPositions::default();
        let mut push = |place: &Place| {
            let level = anchor.level(place.shared);
            let previous = positions.tops.last().copied().unwrap_or_default();
            positions.shared.push(place.shared);
            positions.tops.push(std::array::from_fn(|pane| {
                let last: f64 = (end.panes[pane] - viewport[pane]).max(0.0);
                // A pane never scrolls back while the view moves on.
                (place.panes[pane] - level * viewport[pane])
                    .clamp(0.0, last)
                    .max(previous[pane])
            }));
        };
        push(first);
        for pair in self.places.windows(2) {
            for bend in anchor.bends() {
                if pair[0].shared < bend && bend < pair[1].shared {
                    push(&pair[0].at_shared(&pair[1], bend));
                }
            }
            push(&pair[1]);
        }
        positions
    }
}

/// The level at which the panes agree. It is the top of the view at the top of
/// the file and the bottom at its end, so every pane reaches both.
struct Anchor {
    end: f64,
    /// How much of the file each end takes to reach the usual level.
    ramp: f64,
    usual: f64,
}

impl Anchor {
    fn new(end: f64, viewport: f64) -> Self {
        let shortness = ((4.0 * viewport - end) / (3.0 * viewport)).clamp(0.0, 1.0);
        Self {
            end,
            ramp: (2.0 * viewport).min(end / 2.0),
            usual: if viewport > 0.0 {
                mix(ANCHOR, ANCHOR_IN_SHORT_FILE, shortness)
            } else {
                ANCHOR
            },
        }
    }

    fn bends(&self) -> [f64; 2] {
        [self.ramp, self.end - self.ramp]
    }

    fn level(&self, shared: f64) -> f64 {
        if self.ramp <= 0.0 {
            0.0
        } else if shared < self.ramp {
            self.usual * shared / self.ramp
        } else {
            let left = ((self.end - shared) / self.ramp).clamp(0.0, 1.0);
            mix(1.0, self.usual, left)
        }
    }
}

/// Where every pane is scrolled to at every place in the file.
#[derive(Clone, Debug, Default, PartialEq)]
pub(super) struct ScrollPositions {
    shared: Vec<f64>,
    tops: Vec<PerPane>,
}

impl ScrollPositions {
    /// The place in the file that `pane` shows when it is scrolled to `top`.
    /// Several places can: a pane rests while the view passes lines that only
    /// other panes have. Then it is the one closest to `near`.
    pub(super) fn shared_at(&self, pane: usize, top: f64, near: f64) -> f64 {
        let (Some(last), Some(end)) = (self.tops.last(), self.shared.last()) else {
            return 0.0;
        };
        // The end of any pane is the end of all of them.
        if top <= ROUNDING {
            return 0.0;
        }
        if top >= last[pane] - ROUNDING {
            return *end;
        }
        let above = self.crossing(pane, top - ROUNDING);
        let below = self.crossing(pane, top + ROUNDING);
        if below - above > RESTING {
            near.clamp(above, below)
        } else {
            self.crossing(pane, top)
        }
    }

    /// The first place where `pane` is scrolled as far as `top`.
    fn crossing(&self, pane: usize, top: f64) -> f64 {
        let last = self.tops.len() - 1;
        let at = self
            .tops
            .partition_point(|tops| tops[pane] < top)
            .clamp(1, last);
        let share = share_of(self.tops[at - 1][pane], self.tops[at][pane], top);
        mix(self.shared[at - 1], self.shared[at], share)
    }

    /// How far `pane` is scrolled at `shared`.
    pub(super) fn top_at(&self, pane: usize, shared: f64) -> f64 {
        let Some(last) = self.shared.len().checked_sub(1).filter(|last| *last > 0) else {
            return 0.0;
        };
        let after = self
            .shared
            .partition_point(|at| *at <= shared)
            .clamp(1, last);
        let share = share_of(self.shared[after - 1], self.shared[after], shared);
        mix(self.tops[after - 1][pane], self.tops[after][pane], share)
    }

    /// The place that shows a change starting at `start`, which `pane` has at
    /// `span`. The change starts at the level the panes agree on, or higher up
    /// when it would not fit below that.
    pub(super) fn reveal(
        &self,
        pane: usize,
        start: f64,
        span: Range<f64>,
        viewport: f64,
        margin: f64,
    ) -> f64 {
        let highest = span.start - margin;
        let whole = (span.end + margin - viewport).min(highest);
        if whole > self.top_at(pane, start) {
            self.shared_at(pane, whole, start)
        } else {
            start
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const LINE: f64 = 20.0;
    const VIEW: f64 = 40.0 * LINE;

    fn shown(count: usize) -> [bool; PANES] {
        std::array::from_fn(|pane| pane < count)
    }

    fn lines<const N: usize>(lines: [usize; N]) -> PerPane {
        std::array::from_fn(|pane| lines.get(pane).map_or(0.0, |lines| *lines as f64 * LINE))
    }

    /// A file of `end` lines per pane with changes at the given lines.
    fn map<const N: usize>(changes: &[([usize; N], [usize; N])], end: [usize; N]) -> ScrollMap {
        let changes: Vec<_> = changes
            .iter()
            .map(|(top, bottom)| ChangeSpan {
                top: lines(*top),
                bottom: lines(*bottom),
            })
            .collect();
        ScrollMap::new(&changes, lines(end), shown(N), LINE)
    }

    fn view(panes: usize) -> PerPane {
        std::array::from_fn(|pane| if pane < panes { VIEW } else { 0.0 })
    }

    #[test]
    fn equal_texts_scroll_together() {
        let positions = map(&[], [500, 500, 500]).positions(view(3));
        for top in [1.0, 77.0, 1234.0, 5000.0, 9199.0] {
            let shared = positions.shared_at(0, top, 0.0);
            for pane in 0..3 {
                assert!((positions.top_at(pane, shared) - top).abs() < 0.01);
            }
        }
    }

    #[test]
    fn every_pane_reaches_its_top_and_its_end() {
        let map = map(
            &[
                ([0, 0, 0], [30, 0, 2]),
                ([130, 100, 102], [130, 190, 102]),
                ([400, 460, 372], [440, 460, 372]),
            ],
            [440, 460, 372],
        );
        let positions = map.positions(view(3));
        for driver in 0..3 {
            let end = [440.0, 460.0, 372.0].map(|lines| lines * LINE - VIEW);
            let top = positions.shared_at(driver, 0.0, 3000.0);
            let bottom = positions.shared_at(driver, end[driver], 3000.0);
            for (pane, end) in end.into_iter().enumerate() {
                assert_eq!(positions.top_at(pane, top), 0.0);
                assert!((positions.top_at(pane, bottom) - end).abs() < 0.01);
            }
        }
    }

    #[test]
    fn unchanged_lines_below_a_change_are_level() {
        // Local has two lines where the result has one and Remote three.
        let map = map(&[([200, 200, 200], [202, 201, 203])], [600, 599, 601]);
        let positions = map.positions(view(3));
        let line = 300.0 * LINE;
        let shared = positions.shared_at(1, line, 0.0);
        assert!((positions.top_at(0, shared) - (line + LINE)).abs() < 0.01);
        assert!((positions.top_at(2, shared) - (line + 2.0 * LINE)).abs() < 0.01);
        // Above the change nothing is moved.
        let shared = positions.shared_at(1, 120.0 * LINE, 0.0);
        assert!((positions.top_at(0, shared) - 120.0 * LINE).abs() < 0.01);
    }

    #[test]
    fn a_long_addition_passes_quickly_and_without_a_jump() {
        let map = map(&[([300, 300], [800, 300])], [1300, 800]);
        let positions = map.positions(view(2));
        let mut previous = 0.0;
        let mut steps: Vec<f64> = Vec::new();
        for top in 0..(760 * LINE as usize) {
            let shared = positions.shared_at(1, top as f64, previous);
            let other = positions.top_at(0, shared);
            steps.push(other - positions.top_at(0, previous));
            previous = shared;
        }
        assert!(steps.iter().all(|step| (0.0..45.0).contains(step)));
        // The other way the shorter pane slows down and never stops.
        let mut previous = 0.0;
        for top in 1..(1260 * LINE as usize) {
            let shared = positions.shared_at(0, top as f64, previous);
            assert!(positions.top_at(1, shared) > positions.top_at(1, previous));
            previous = shared;
        }
    }

    #[test]
    fn a_change_of_similar_length_leaves_the_lines_around_it_level() {
        let map = map(&[([300, 300], [303, 301])], [1000, 998]);
        // Only a change four times as long as its other side needs room.
        assert_eq!(map.places[1].panes, lines([300, 300]));
        assert_eq!(map.places[2].panes, lines([303, 301]));
    }

    #[test]
    fn the_panes_keep_their_places_when_another_one_is_scrolled() {
        let mut random = 0x9e37_79b9_7f4a_7c15_u64;
        let mut next = |below: usize| {
            random ^= random << 13;
            random ^= random >> 7;
            random ^= random << 17;
            (random % below as u64) as usize
        };
        for _ in 0..60 {
            let mut at = [0usize; 3];
            let mut changes = Vec::new();
            for _ in 0..next(30) {
                let unchanged = next(40);
                let top = at.map(|line| line + unchanged);
                let bottom = top.map(|line| line + [0, 1, 2, 5, 60][next(5)]);
                changes.push((top, bottom));
                at = bottom;
            }
            let rest = next(300);
            let end = at.map(|line| line + rest);
            let positions = map(&changes, end).positions(view(3));
            for driver in 0..3 {
                let last = (end[driver] as f64 * LINE - VIEW).max(0.0);
                let mut previous = 0.0;
                for step in 0..=50 {
                    let top = last * step as f64 / 50.0;
                    let shared = positions.shared_at(driver, top, previous);
                    assert!(shared >= previous - 0.01, "the view moved back");
                    let moved = (positions.top_at(driver, shared) - top).abs();
                    assert!(moved <= ROUNDING + 0.01, "{moved}");
                    // Reading the place back from another pane finds it again,
                    // or another place where every pane stands as it does now.
                    for other in 0..3 {
                        let found =
                            positions.shared_at(other, positions.top_at(other, shared), shared);
                        let top = positions.top_at(other, shared);
                        let end = end[other] as f64 * LINE - VIEW;
                        if top > ROUNDING && top < end - ROUNDING {
                            assert!((found - shared).abs() <= ROUNDING);
                        }
                    }
                    previous = shared;
                }
            }
        }
    }

    #[test]
    fn a_change_is_revealed_level_in_every_pane() {
        let changes = [
            ([200, 190, 195], [202, 191, 198]),
            ([560, 548, 555], [590, 578, 585]),
        ];
        let end = [600, 588, 595];
        let map = map(&changes, end);
        let positions = map.positions(view(3));
        let show = |change: usize| {
            let (top, bottom) = changes[change];
            let span = top[1] as f64 * LINE..bottom[1] as f64 * LINE;
            let start = map.change_top(change).unwrap();
            positions.reveal(1, start, span, VIEW, 2.0 * LINE)
        };

        let shared = show(0);
        let levels: Vec<f64> = (0..3)
            .map(|pane| changes[0].0[pane] as f64 * LINE - positions.top_at(pane, shared))
            .collect();
        for level in &levels {
            assert!((level - VIEW / 3.0).abs() < 0.01, "{levels:?}");
        }

        // The last change is higher up, so that all of it is in view.
        let shared = show(1);
        for (pane, last) in end.into_iter().enumerate() {
            let top = positions.top_at(pane, shared);
            assert!(changes[1].0[pane] as f64 * LINE >= top);
            assert!(changes[1].1[pane] as f64 * LINE <= top + VIEW);
            assert!(top <= last as f64 * LINE - VIEW + 0.01);
        }
    }

    #[test]
    fn a_text_that_fits_does_not_scroll() {
        let positions = map(&[([3, 3], [5, 3])], [20, 18]).positions(view(2));
        for shared in [0.0, 100.0, 400.0] {
            assert_eq!(positions.top_at(0, shared), 0.0);
            assert_eq!(positions.top_at(1, shared), 0.0);
        }
        assert_eq!(ScrollMap::default().positions(view(2)).top_at(0, 10.0), 0.0);
    }

    #[test]
    fn a_hidden_pane_takes_no_room() {
        let change = ChangeSpan {
            top: lines([10, 10, 10, 10]),
            bottom: lines([11, 11, 11, 90]),
        };
        let end = lines([100, 100, 100, 179]);
        let with_base = ScrollMap::new(&[change], end, [true; PANES], LINE);
        let without = ScrollMap::new(&[change], end, shown(3), LINE);
        assert_eq!(with_base.places.last().unwrap().shared, 179.0 * LINE);
        assert_eq!(without.places.last().unwrap().shared, 100.0 * LINE);
    }
}

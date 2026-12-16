use crate::ui_scale::UiScale;
use gpui::{Pixels, px};

const DIVIDER_PX: f32 = 6.;
const MINIMUM_SHARE: f32 = 0.8;

#[derive(Default)]
pub(super) struct Geometry {
    pub(super) divider: Pixels,
    pub(super) widths: Vec<Pixels>,
    pub(super) canvas: Pixels,
    pub(super) minimum: Pixels,
}

impl Geometry {
    pub(super) fn new(
        space: Pixels,
        scale: UiScale,
        preferred: &[Option<u32>],
        split_count: usize,
    ) -> Self {
        let space = space.max(px(0.));
        let count = preferred.len();
        let columns = (count + 1) as f32;
        let divider = px(DIVIDER_PX).min(space / columns / 2.);
        let available = space - divider * split_count;
        let share = available / columns;
        let minimum = scale
            .px(crate::view::MAIN_MIN_PX)
            .min(share * MINIMUM_SHARE);
        let saved_width = |width: u32| scale.px(width.max(1) as f32);
        let mut remaining = available;
        let mut automatic = 1;
        for width in preferred {
            if let Some(width) = width {
                remaining -= saved_width(*width);
            } else {
                automatic += 1;
            }
        }
        let default_width = (remaining / automatic as f32).max(minimum);
        let mut widths: Vec<_> = preferred
            .iter()
            .map(|width| width.map_or(default_width, saved_width))
            .collect();
        let total = widths.iter().fold(px(0.), |sum, width| sum + *width);
        let mut canvas = available - total;
        if canvas < minimum {
            let reserved: Pixels = widths.iter().map(|&w| w.min(minimum)).sum();
            let factor = (available - minimum - reserved) / (total - reserved);
            for width in &mut widths {
                if *width > minimum {
                    *width = minimum + (*width - minimum) * factor;
                }
            }
            canvas = minimum;
        }
        Self {
            divider,
            widths,
            canvas,
            minimum,
        }
    }

    pub(super) fn resize(&mut self, index: usize, start: Pixels, delta: Pixels) -> bool {
        let previous = self.widths[index];
        let maximum = previous + (self.canvas - self.minimum);
        let width = (start + delta).max(self.minimum.min(start)).min(maximum);
        if width == previous {
            return false;
        }
        self.widths[index] = width;
        self.canvas = self.minimum + (maximum - width);
        true
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn geometry(width: f32, preferences: &[Option<u32>]) -> Geometry {
        Geometry::new(
            px(width),
            UiScale::from_percent(100),
            preferences,
            preferences.len(),
        )
    }

    #[test]
    fn side_panels_start_even_and_leave_the_rest_to_the_canvas() {
        let single = geometry(578., &[None]);
        assert_eq!(single.widths, [px(286.)]);
        assert_eq!(single.canvas, px(286.));
        let three = geometry(912., &[None, None]);
        assert_eq!(three.widths, [px(300.), px(300.)]);
        assert_eq!(three.canvas, px(300.));
        let saved = geometry(1212., &[Some(380), Some(500)]);
        assert_eq!(saved.widths, [px(380.), px(500.)]);
        assert_eq!(saved.canvas, px(320.));
    }

    #[test]
    fn only_canvas_splits_reserve_space_for_their_dividers() {
        let scale = UiScale::from_percent(100);
        let edges = Geometry::new(px(900.), scale, &[None, None], 0);
        let mixed = Geometry::new(px(906.), scale, &[None, None], 1);
        for layout in [edges, mixed] {
            assert_eq!(layout.widths, [px(300.), px(300.)]);
            assert_eq!(layout.canvas, px(300.));
            assert_eq!(layout.divider, px(6.));
        }
    }

    #[test]
    fn widths_chosen_in_a_narrow_window_stay_put_when_the_canvas_grows() {
        let mut wide = geometry(1212., &[Some(236), None]);
        assert_eq!(wide.widths, [px(236.), px(482.)]);
        assert_eq!(wide.canvas, px(482.));
        assert!(wide.resize(0, px(236.), px(4.)));
        assert_eq!(wide.widths[0], px(240.));
        assert!(wide.resize(0, px(236.), px(0.)));
        assert_eq!(wide.widths[0], px(236.));
        let crowded = geometry(1212., &[Some(236), Some(900)]);
        assert_eq!(crowded.widths, [px(236.), px(684.)]);
        assert_eq!(crowded.canvas, px(280.));
    }

    #[test]
    fn unsized_panels_share_the_space_left_by_saved_widths_with_the_canvas() {
        let layout = geometry(1212., &[Some(600), None]);
        assert_eq!(layout.widths, [px(600.), px(300.)]);
        assert_eq!(layout.canvas, px(300.));
        let layout = geometry(1212., &[None, Some(340)]);
        assert_eq!(layout.widths, [px(430.), px(340.)]);
        assert_eq!(layout.canvas, px(430.));
    }

    #[test]
    fn only_the_dragged_panel_and_canvas_change_width() {
        let mut layout = geometry(1212., &[Some(380), Some(500)]);
        assert!(layout.resize(0, px(380.), px(220.)));
        assert_eq!(layout.widths, [px(420.), px(500.)]);
        assert_eq!(layout.canvas, px(280.));
        assert!(layout.resize(1, px(500.), px(-450.)));
        assert_eq!(layout.widths, [px(420.), px(280.)]);
        assert_eq!(layout.canvas, px(500.));
    }

    #[test]
    fn a_drag_blocked_by_the_canvas_minimum_preserves_the_saved_width() {
        let mut layout = geometry(560., &[Some(460), None]);
        let start = layout.widths[0];
        assert_eq!(layout.canvas, layout.minimum);
        assert!(!layout.resize(0, start, px(42.)));
        assert_eq!(layout.widths[0], start);
        assert!(layout.resize(0, start, px(-42.)));
        assert_eq!(layout.widths[0], start - px(42.));
    }

    #[test]
    fn constrained_columns_stay_resizable_without_overflow_at_every_zoom() {
        for percent in [75, 100, 150, 200] {
            for space in [0., 10., 260., 578., 1530.] {
                let layout = Geometry::new(
                    px(space),
                    UiScale::from_percent(percent),
                    &[Some(550), Some(320), None],
                    3,
                );
                let used = layout
                    .widths
                    .iter()
                    .fold(layout.canvas, |width, next| width + layout.divider + *next);
                assert!((used - px(space)).abs() < px(0.001));
                if space > 0. {
                    assert!(layout.canvas > px(0.));
                    assert!(layout.widths.iter().all(|w| *w > px(0.)));
                }
            }
        }
        let zoomed = Geometry::new(px(1906.), UiScale::from_percent(150), &[Some(400)], 1);
        assert_eq!(zoomed.widths, [px(600.)]);
    }
}

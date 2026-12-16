use crate::ui_scale::UiScale;
use gpui::{Pixels, px};

const DIVIDER_PX: f32 = 6.;
const MINIMUM_SHARE: f32 = 0.8;

#[derive(Default)]
pub(super) struct Geometry {
    pub(super) divider: Pixels,
    pub(super) widths: Vec<Pixels>,
    pub(super) canvas: Pixels,
    minimum: Pixels,
}

impl Geometry {
    pub(super) fn new(space: Pixels, scale: UiScale, preferred: &[Option<u32>]) -> Self {
        let space = space.max(px(0.));
        let count = preferred.len();
        let columns = (count + 1) as f32;
        let divider = px(DIVIDER_PX).min(space / columns / 2.);
        let available = space - divider * count;
        let share = available / columns;
        let minimum = scale
            .px(crate::view::MAIN_MIN_PX)
            .min(share * MINIMUM_SHARE);
        let saved_width = |width: u32| scale.px(width as f32).max(minimum);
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
            let excess = total - minimum * count;
            let factor = (available - minimum * columns) / excess;
            for width in &mut widths {
                *width = minimum + (*width - minimum) * factor;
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

    pub(super) fn resize(&mut self, index: usize, requested: Pixels) -> bool {
        let previous = self.widths[index];
        let available = self.canvas + previous;
        let width = requested.max(self.minimum).min(available - self.minimum);
        if width == previous {
            return false;
        }
        self.widths[index] = width;
        self.canvas = available - width;
        true
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn geometry(width: f32, preferences: &[Option<u32>]) -> Geometry {
        Geometry::new(px(width), UiScale::from_percent(100), preferences)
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
        assert!(layout.resize(0, px(600.)));
        assert_eq!(layout.widths, [px(420.), px(500.)]);
        assert_eq!(layout.canvas, px(280.));
        assert!(layout.resize(1, px(50.)));
        assert_eq!(layout.widths, [px(420.), px(280.)]);
        assert_eq!(layout.canvas, px(500.));
    }

    #[test]
    fn constrained_columns_stay_resizable_without_overflow_at_every_zoom() {
        for percent in [75, 100, 150, 200] {
            for space in [0., 10., 260., 578., 1530.] {
                let layout = Geometry::new(
                    px(space),
                    UiScale::from_percent(percent),
                    &[Some(550), Some(320), None],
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
        let zoomed = Geometry::new(px(1906.), UiScale::from_percent(150), &[Some(400)]);
        assert_eq!(zoomed.widths, [px(600.)]);
    }
}

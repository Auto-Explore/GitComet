use crate::image_preview::resample::{Backing, TILE};
use crate::image_preview::{Camera, Preferences, Source, Span, TileKey, filter};
use gpui::{Bounds, Pixels, point, size};
use std::ops::Range;

pub(super) fn device_bounds(bounds: Bounds<Pixels>, dpr: f32) -> Bounds<f64> {
    let snap = |p: Pixels| f64::from((f32::from(p) * dpr).round());
    Bounds::from_corners(bounds.origin.map(snap), bounds.bottom_right().map(snap))
}

pub(super) fn span_mask(view: Bounds<f64>, span: Span) -> Bounds<f64> {
    let (from, to) = span.range();
    let edge = |fraction| view.left() + (view.size.width * f64::from(fraction)).round();
    Bounds::from_corners(
        point(edge(from), view.top()),
        point(edge(to), view.bottom()),
    )
}

pub(super) struct VisibleImage {
    pub bounds: Bounds<f64>,
    pub clip: Bounds<f64>,
    columns: Range<u32>,
    rows: Range<u32>,
}

impl VisibleImage {
    pub fn new(source: &Source, camera: Camera, view: Bounds<f64>, span: Span) -> Self {
        let scale = |extent| {
            (f64::from(extent) * camera.scale)
                .round()
                .clamp(1., f64::from(u32::MAX))
        };
        let (x, y) = camera.origin((view.size.width, view.size.height));
        let bounds = Bounds::new(
            view.origin + point(x, y),
            size(scale(source.dimensions.0), scale(source.dimensions.1)),
        );
        let clip = span_mask(view, span).intersect(&bounds);
        let tiles = |start: f64, length: f64| {
            if length <= 0. {
                return 0..0;
            }
            start as u32 / TILE..((start + length) as u32).div_ceil(TILE)
        };
        Self {
            bounds,
            clip,
            columns: tiles(clip.left() - bounds.left(), clip.size.width),
            rows: tiles(clip.top() - bounds.top(), clip.size.height),
        }
    }

    pub fn tile_count(&self) -> usize {
        self.columns.len() * self.rows.len()
    }

    pub fn tile_bounds(&self, key: TileKey) -> Bounds<f64> {
        let origin =
            self.bounds.origin + point(f64::from(key.column * TILE), f64::from(key.row * TILE));
        Bounds::new(origin, size(f64::from(TILE), f64::from(TILE))).intersect(&self.bounds)
    }

    pub fn keys(
        &self,
        source: &Source,
        frame: usize,
        prefs: Preferences,
        backing: Option<Backing>,
        limit: usize,
    ) -> Vec<TileKey> {
        if self.tile_count() == 0 || limit == 0 {
            return Vec::new();
        }
        let output = (
            self.bounds.size.width as u32,
            self.bounds.size.height as u32,
        );
        let scale = (self.bounds.size.width / f64::from(source.dimensions.0))
            .min(self.bounds.size.height / f64::from(source.dimensions.1));
        let sampling = if source.vector {
            filter::Sampling::Nearest
        } else {
            filter::sampling(prefs.mode, prefs.filter, scale)
        };
        let mut keys = Vec::with_capacity(self.tile_count());
        for row in self.rows.clone() {
            for column in self.columns.clone() {
                keys.push(TileKey {
                    source: source.id,
                    frame,
                    output,
                    sampling,
                    backing,
                    column,
                    row,
                });
            }
        }
        if keys.len() > limit {
            let center = self.clip.origin - self.bounds.origin
                + point(self.clip.size.width / 2., self.clip.size.height / 2.);
            let distance = |key: &TileKey| {
                let x = f64::from(key.column * TILE + TILE / 2) - center.x;
                let y = f64::from(key.row * TILE + TILE / 2) - center.y;
                x * x + y * y
            };
            keys.select_nth_unstable_by(limit, |a, b| {
                distance(a)
                    .total_cmp(&distance(b))
                    .then_with(|| (a.row, a.column).cmp(&(b.row, b.column)))
            });
            keys[..limit].sort_unstable_by_key(|key| (key.row, key.column));
        }
        keys
    }
}

#[cfg(test)]
mod tests {
    use super::{Bounds, Camera, Preferences, Span, VisibleImage, filter, size};
    use crate::image_preview::tests::source;
    #[test]
    fn swipe_spans_meet_on_a_device_pixel_without_a_gap() {
        use super::super::content_mask;
        use super::{device_bounds, span_mask};
        use gpui::{point, px};

        let bounds = Bounds::new(point(px(10.3), px(4.0)), size(px(333.3), px(200.0)));
        for dpr in [1.0, 1.1, 1.25, 1.33333, 1.5, 1.75, 2.0, 2.25] {
            let view = device_bounds(bounds, dpr);
            assert_eq!(span_mask(view, Span::Full), view);
            for step in 0..=1000 {
                let divider = step as f32 / 1000.;
                let before = span_mask(view, Span::Before(divider));
                let after = span_mask(view, Span::After(divider));
                assert_eq!(before.left(), view.left());
                assert_eq!(after.right(), view.right());
                assert_eq!(before.right(), after.left());
                if !before.is_empty() && !after.is_empty() {
                    let end = content_mask(before, dpr).bounds.right();
                    let start = content_mask(after, dpr).bounds.left();
                    assert_eq!(
                        (f32::from(end) * dpr).ceil(),
                        (f32::from(start) * dpr).floor(),
                        "GPUI rounds masks out at dpr {dpr}, divider {divider}"
                    );
                }
            }
        }
    }

    #[test]
    fn detailed_and_preview_tiles_cover_a_large_swipe_span_exactly_once() {
        let source = source(128, 68);
        let camera = Camera {
            fit: false,
            scale: 64.,
            center: (64., 34.),
        };
        let view = Bounds::new(Default::default(), size(7680., 4320.));
        let image = VisibleImage::new(&source, camera, view, Span::After(0.35));
        let keys = image.keys(&source, 0, Preferences::default(), None, 32);
        assert!(keys.len() > 32);
        let mut area = 0.;
        let mut previous = Vec::new();
        for (index, key) in keys.into_iter().enumerate() {
            let tile = image.tile_bounds(key).intersect(&image.clip);
            assert!(!tile.is_empty());
            assert!(
                previous
                    .iter()
                    .all(|other| tile.intersect(other).is_empty())
            );
            if tile.contains(&gpui::point(5184., 2160.)) {
                assert!(index < 32, "the middle of the visible span gets detail");
            }
            area += tile.size.width * tile.size.height;
            previous.push(tile);
        }
        assert_eq!(area, (7680. - 2688.) * 4320.);
    }

    #[test]
    fn native_scale_is_independent_of_dpr_and_only_visible_tiles_are_requested() {
        let source = source(1200, 800);
        let camera = Camera {
            fit: false,
            scale: 1.0,
            center: (600.0, 400.0),
        };
        for dpr in [1.0, 1.5, 2.0] {
            let view = Bounds::new(Default::default(), size(400.0 * dpr, 300.0 * dpr));
            let image = VisibleImage::new(&source, camera, view, Span::Full);
            let keys = image.keys(&source, 0, Preferences::default(), None, 64);
            assert!(keys.len() <= 6);
            assert!(keys.iter().all(|k| k.output == (1200, 800)));
        }
        let camera = Camera {
            scale: 64.0,
            ..camera
        };
        let view = Bounds::new(Default::default(), size(400.0, 300.0));
        let image = VisibleImage::new(&source, camera, view, Span::Full);
        let keys = image.keys(&source, 0, Preferences::default(), None, 64);
        assert!(keys.len() <= 4);
        assert!(keys.iter().all(|k| k.sampling == filter::Sampling::Nearest));
    }
}

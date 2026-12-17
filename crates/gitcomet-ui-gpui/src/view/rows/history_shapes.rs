use gpui::{BorderStyle, Bounds, Pixels, Rgba, Window, point, px, size};

/// Whole device pixels, halves up and at least one. gpui rounds halves toward
/// zero, which thins a 1.5px stroke to 1px at 1x.
pub(super) fn device_px(value: Pixels, scale_factor: f32) -> Pixels {
    px((f32::from(value) * scale_factor).round().max(1.0) / scale_factor)
}

/// History's circles and pills are SDF quads. gpui snaps a quad's edges to
/// device pixels but keeps its radius, so a circle whose bounds fall between
/// pixels paints as a lens or a rounded square: snap first, then fit the radius.
pub(super) fn paint_rounded_rect(
    bounds: Bounds<Pixels>,
    radius: Pixels,
    background: Rgba,
    border_width: Pixels,
    border_color: Rgba,
    window: &mut Window,
) {
    let snapped = Bounds::from_corners(
        window.pixel_snap_point(bounds.origin),
        window.pixel_snap_point(bounds.bottom_right()),
    );
    if snapped.is_empty() {
        return;
    }
    let half = snapped.size.width.min(snapped.size.height) * 0.5;
    // A fully round shape stays fully round when snapping grows it.
    let radius = if radius * 2.0 >= bounds.size.width.min(bounds.size.height) {
        half
    } else {
        radius.max(px(0.0)).min(half)
    };
    window.paint_quad(
        gpui::PaintQuad::new(snapped)
            .corner_radii(radius)
            .background(background)
            .border_widths(border_width)
            .border_color(border_color)
            .border_style(BorderStyle::Solid),
    );
}

pub(super) const LANE_DASH: f32 = 8.0;
const LANE_GAP: f32 = 5.0;
const DASH_FIT_EPSILON: f32 = 0.0001;
pub(super) const LANE_PERIOD: f32 = LANE_DASH + LANE_GAP;
/// Rings: shorter, so a small circle keeps enough dashes to read round.
const RING_DASH: (f32, f32) = (2.0, 1.5);
/// Straight segments approximating each dash of a ring's arc.
const RING_DASH_ARC_STEPS: usize = 3;

/// How `pattern` spreads over `length` for a stroke `width`: the dash count, a
/// whole multiple of `multiple`, the pitch that spaces them evenly, and each
/// dash's length.
fn dash_layout(
    length: f32,
    width: Pixels,
    (dash, gap): (f32, f32),
    multiple: usize,
) -> (usize, f32, f32) {
    let pitches = length / f32::from(width * (dash + gap));
    let count = (pitches / multiple as f32).round().max(1.0) as usize * multiple;
    let spacing = length / count as f32;
    (count, spacing, spacing * dash / (dash + gap))
}

/// A filled circle with a dashed ring on its stroke's centre line. Dashes come
/// in fours, one centred on the top, so the ring stays symmetric; one path.
pub(super) fn paint_dashed_circle(
    bounds: Bounds<Pixels>,
    fill: Rgba,
    width: Pixels,
    color: Rgba,
    window: &mut Window,
) {
    paint_rounded_rect(
        bounds,
        bounds.size.width * 0.5,
        fill,
        px(0.0),
        color,
        window,
    );
    let center = bounds.center();
    let radius = f32::from(bounds.size.width.min(bounds.size.height) - width) * 0.5;
    if radius <= 0.0 || width <= px(0.0) {
        return;
    }
    let (count, spacing, dash) = dash_layout(std::f32::consts::TAU * radius, width, RING_DASH, 4);
    let (pitch_angle, half_dash_angle) = (spacing / radius, dash * 0.5 / radius);
    let mut path = gpui::PathBuilder::stroke(width);
    for index in 0..count {
        gitcomet_core::history_perf::record(gitcomet_core::history_perf::Work::PaintSegmentQuad);
        let start = index as f32 * pitch_angle - half_dash_angle;
        for step in 0..=RING_DASH_ARC_STEPS {
            let angle = start + 2.0 * half_dash_angle * step as f32 / RING_DASH_ARC_STEPS as f32;
            let at = point(
                center.x + px(radius * angle.sin()),
                center.y - px(radius * angle.cos()),
            );
            if step == 0 {
                path.move_to(at);
            } else {
                path.line_to(at);
            }
        }
    }
    if let Ok(path) = path.build() {
        gitcomet_core::history_perf::record(gitcomet_core::history_perf::Work::PaintPath);
        window.paint_path(path, color);
    }
}

/// A dashed vertical lane run, the common case: pixel-snapped quads, with no
/// path and no allocation.
pub(super) fn paint_dashed_vertical(
    x: Pixels,
    from: Pixels,
    to: Pixels,
    width: Pixels,
    origin: Pixels,
    color: Rgba,
    window: &mut Window,
) {
    let length = f32::from(to - from);
    if length <= 0.0 || width <= px(0.0) {
        return;
    }
    let half_width = width * 0.5;
    let offset = f32::from(from - origin);
    if length >= LANE_PERIOD && window.scale_factor().fract() == 0.0 {
        let phase = offset.rem_euclid(LANE_PERIOD);
        let next = window.pixel_snap(from + px(LANE_PERIOD - phase));
        let top = next - px(LANE_PERIOD);
        let periods = (f32::from(to - top) / LANE_PERIOD).ceil();
        let height = px(periods * LANE_PERIOD - LANE_GAP);
        let left = x - half_width;
        let bounds = Bounds::new(point(left, top), size(width, height));
        let mask = gpui::ContentMask {
            bounds: Bounds::new(point(left, from), size(width, to - from)),
            ..Default::default()
        };
        let quad = gpui::PaintQuad::new(bounds)
            .border_color(color)
            .border_widths(width)
            .border_style(BorderStyle::Dashed)
            .border_dashed_length(LANE_DASH / f32::from(width))
            .border_dashed_gap((LANE_GAP - DASH_FIT_EPSILON) / f32::from(width));
        gitcomet_core::history_perf::record(gitcomet_core::history_perf::Work::PaintSegmentQuad);
        window.with_content_mask(Some(mask), |window| window.paint_quad(quad));
        return;
    }
    for (start, end) in lane_dashes(length, offset) {
        let bounds = Bounds::from_corners(
            window.pixel_snap_point(point(x - half_width, from + px(start))),
            window.pixel_snap_point(point(x + half_width, from + px(end))),
        );
        if bounds.size.height > px(0.0) {
            gitcomet_core::history_perf::record(
                gitcomet_core::history_perf::Work::PaintSegmentQuad,
            );
            window.paint_quad(gpui::PaintQuad::new(bounds).background(color));
        }
    }
}

pub(super) fn lane_dashes(length: f32, offset: f32) -> impl ExactSizeIterator<Item = (f32, f32)> {
    let phase = offset.rem_euclid(LANE_PERIOD);
    let first = if phase < LANE_DASH {
        -phase
    } else {
        LANE_PERIOD - phase
    };
    let count = ((length - first) / LANE_PERIOD).ceil() as usize;
    (0..count).map(move |index| {
        let start = first + index as f32 * LANE_PERIOD;
        (start.max(0.0), (start + LANE_DASH).min(length))
    })
}

/// A circle takes a whole device-pixel diameter before its position snaps, so
/// it stays round and a dotted line keeps one dot size. Returns what it painted.
pub(super) fn paint_disc(
    bounds: Bounds<Pixels>,
    color: Rgba,
    window: &mut Window,
) -> Bounds<Pixels> {
    let diameter = device_px(bounds.size.width, window.scale_factor());
    let center = bounds.center();
    let disc = Bounds::new(
        window.pixel_snap_point(point(center.x - diameter * 0.5, center.y - diameter * 0.5)),
        size(diameter, diameter),
    );
    paint_rounded_rect(disc, diameter * 0.5, color, px(0.0), color, window);
    disc
}

#[cfg(test)]
pub(super) fn vertical_ink(q: &gpui::Quad) -> Vec<(f32, f32)> {
    let clip = q.content_mask.bounds.intersect(&q.bounds);
    if q.border_style == BorderStyle::Solid {
        return vec![(clip.top().0, clip.bottom().0)];
    }
    let width = q.border_widths.left.0;
    let dash = q.border_dashed_length * width;
    let gap = q.border_dashed_gap * width;
    let span = q.bounds.size.height.0 - dash;
    let repeats = (span / (dash + gap)).floor();
    let pitch = span / repeats.max(1.);
    (0..=repeats as usize)
        .filter_map(|index| {
            let start = q.bounds.top().0 + index as f32 * pitch;
            let top = start.max(clip.top().0);
            let bottom = (start + dash).min(clip.bottom().0);
            (top < bottom).then_some((top, bottom))
        })
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;
    use gpui::Styled;
    use std::rc::Rc;

    const DEVICE_SCALES: [f32; 4] = [1.0, 1.25, 1.5, 2.0];

    struct PaintView(Rc<dyn Fn(&mut Window)>);

    impl gpui::Render for PaintView {
        fn render(
            &mut self,
            _: &mut Window,
            _: &mut gpui::Context<Self>,
        ) -> impl gpui::IntoElement {
            let paint = self.0.clone();
            gpui::canvas(|_, _, _| (), move |_, (), window, _| paint(window)).size_full()
        }
    }

    fn painted(
        cx: &mut gpui::VisualTestContext,
        view: &gpui::Entity<PaintView>,
        scale_factor: f32,
        paint: impl Fn(&mut Window) + 'static,
    ) -> Vec<gpui::Quad> {
        cx.update(|window, app| {
            window.set_scale_factor(scale_factor);
            view.update(app, |view, cx| {
                view.0 = Rc::new(paint);
                cx.notify();
            });
            let _ = window.draw(app);
            window.painted_quads()
        })
    }

    fn assert_whole(value: f32, what: &str) {
        assert!((value - value.round()).abs() < 1e-3, "{what} = {value}");
    }

    /// A pill or circle whose bounds fall between device pixels must still be
    /// one quad whose radius fits its snapped size, or its arcs overlap.
    #[gpui::test]
    fn fractional_shapes_paint_quads_whose_radius_fits_the_snapped_size(
        cx: &mut gpui::TestAppContext,
    ) {
        let (view, cx) = cx.add_window_view(|_, _| PaintView(Rc::new(|_| {})));
        for scale_factor in DEVICE_SCALES {
            for (width, height) in [(21.43, 21.43), (7.0, 7.0), (60.75, 17.3)] {
                let quads = painted(cx, &view, scale_factor, move |window| {
                    paint_rounded_rect(
                        Bounds::new(point(px(40.3), px(20.45)), size(px(width), px(height))),
                        px(height * 0.5),
                        gpui::rgba(0x202020ff),
                        px(1.0),
                        gpui::rgba(0xabcdefff),
                        window,
                    );
                });
                assert_eq!(quads.len(), 1, "scale={scale_factor} size={width}x{height}");
                let quad = &quads[0];
                let bounds = quad.bounds;
                for (edge, what) in [
                    (bounds.left(), "left"),
                    (bounds.top(), "top"),
                    (bounds.right(), "right"),
                    (bounds.bottom(), "bottom"),
                ] {
                    assert_whole(edge.0, what);
                }
                let half = bounds.size.width.0.min(bounds.size.height.0) * 0.5;
                let radius = quad.corner_radii.top_left.0;
                assert!(
                    (radius - half).abs() < 1e-3,
                    "scale={scale_factor} size={width}x{height}: radius {radius} for half size {half}",
                );
            }
        }
    }

    /// A dotted leader's dots share one round device size wherever they land.
    #[gpui::test]
    fn dots_share_one_device_size_and_stay_round(cx: &mut gpui::TestAppContext) {
        let (view, cx) = cx.add_window_view(|_, _| PaintView(Rc::new(|_| {})));
        for (scale_factor, expected) in [(1.0, 2.0), (1.25, 2.0), (1.5, 2.0), (2.0, 3.0)] {
            let quads = painted(cx, &view, scale_factor, |window| {
                for index in 0..6 {
                    let dot = Bounds::new(
                        point(px(50.3 + index as f32 * 3.7), px(20.45)),
                        size(px(1.5), px(1.5)),
                    );
                    paint_disc(dot, gpui::rgba(0xabcdefff), window);
                }
            });
            assert_eq!(quads.len(), 6, "scale={scale_factor}");
            for quad in &quads {
                let bounds = quad.bounds;
                assert!(
                    (bounds.size.width.0 - expected).abs() < 1e-3,
                    "scale={scale_factor}"
                );
                assert!(
                    (bounds.size.height.0 - expected).abs() < 1e-3,
                    "scale={scale_factor}"
                );
                assert_whole(bounds.left().0, "dot left");
                assert_whole(bounds.top().0, "dot top");
                assert!((quad.corner_radii.top_left.0 * 2.0 - expected).abs() < 1e-3);
            }
        }
    }

    #[gpui::test]
    fn one_clipped_quad_carries_a_local_lane_on_whole_pixel_scales(cx: &mut gpui::TestAppContext) {
        let (view, cx) = cx.add_window_view(|_, _| PaintView(Rc::new(|_| {})));
        let ink = gpui::rgb(0x71e555);
        for (scale, width) in [(1., 2.), (2., 1.), (2., 2.), (2., 3.)] {
            let quads = painted(cx, &view, scale, move |window| {
                paint_dashed_vertical(px(20.), px(18.), px(58.), px(width), px(0.), ink, window);
            });
            assert_eq!(quads.len(), 1);
            let q = &quads[0];
            assert_eq!(q.border_style, BorderStyle::Dashed);
            assert_eq!(q.border_color, ink.into());
            assert!(q.background.is_transparent());
            assert_eq!(q.bounds.size.width.0, width * scale);
            assert_eq!(q.bounds.top().0, 13. * scale);
            assert_eq!(q.bounds.bottom().0, 60. * scale);
            assert_eq!(q.content_mask.bounds.top().0, 18. * scale);
            assert_eq!(q.content_mask.bounds.bottom().0, 58. * scale);
            assert_eq!(q.border_widths.left.0, width * scale);
            let period = q.border_dashed_length + q.border_dashed_gap;
            let velocity = 1. / period / q.border_widths.left.0;
            let repeats = q.bounds.size.height.0 * velocity - q.border_dashed_length / period;
            assert_eq!(repeats.floor(), 3., "scale {scale}, width {width}");
            assert_eq!(q.border_dashed_length * width, 8.);
            assert!((q.border_dashed_gap * width - 5.).abs() < 0.001);
        }
    }

    #[gpui::test]
    fn fractional_scales_snap_each_dash_independently(cx: &mut gpui::TestAppContext) {
        let (view, cx) = cx.add_window_view(|_, _| PaintView(Rc::new(|_| {})));
        for scale in [1.25, 1.5] {
            let quads = painted(cx, &view, scale, move |window| {
                paint_dashed_vertical(
                    px(20.),
                    px(18.),
                    px(58.),
                    px(2. / scale),
                    px(0.),
                    gpui::rgb(0x71e555),
                    window,
                );
            });
            assert_eq!(quads.len(), 4);
            cx.update(|window, _| {
                for (q, (top, bottom)) in
                    quads
                        .iter()
                        .zip([(18., 21.), (26., 34.), (39., 47.), (52., 58.)])
                {
                    let snap = |y| (f32::from(window.pixel_snap(px(y))) * scale).round();
                    assert_eq!(q.border_style, BorderStyle::Solid);
                    assert_eq!(q.bounds.top().0, snap(top));
                    assert_eq!(q.bounds.bottom().0, snap(bottom));
                }
            });
        }
    }

    /// A dashed lane run, painted on every scrolled row, is evenly spaced
    /// pixel-snapped quads and no path.
    #[gpui::test]
    fn dashed_vertical_lane_is_quads_without_a_path(cx: &mut gpui::TestAppContext) {
        use gitcomet_core::history_perf::{self, Work};
        let (view, cx) = cx.add_window_view(|_, _| PaintView(Rc::new(|_| {})));
        let _capture = history_perf::capture();
        let quads = painted(cx, &view, 1.0, |window| {
            paint_dashed_vertical(
                px(20.0),
                px(0.0),
                px(65.0),
                px(2.0),
                px(0.0),
                gpui::rgba(0xabcdefff),
                window,
            );
        });
        let runs = quads.iter().flat_map(vertical_ink).collect::<Vec<_>>();
        assert_eq!(runs.len(), 5);
        assert!(quads.iter().all(|q| q.bounds.size.width.0 == 2.0));
        for (ix, (top, bottom)) in runs.into_iter().enumerate() {
            assert_eq!(bottom - top, 8.0);
            assert_eq!(top, 13.0 * ix as f32);
        }
        assert_eq!(history_perf::count(Work::PaintPath), 0);
    }

    #[gpui::test]
    fn normal_row_halves_keep_eight_pixel_dashes_and_five_pixel_spaces(
        cx: &mut gpui::TestAppContext,
    ) {
        let (view, cx) = cx.add_window_view(|_, _| PaintView(Rc::new(|_| {})));
        let quads = painted(cx, &view, 1.0, |window| {
            for top in (0..120).step_by(20) {
                paint_dashed_vertical(
                    px(20.0),
                    px(top as f32),
                    px(top as f32 + 20.0),
                    px(2.0),
                    px(0.0),
                    gpui::rgba(0xabcdefff),
                    window,
                );
            }
        });
        let runs = quads.iter().flat_map(vertical_ink).collect::<Vec<_>>();
        for y in 0..120 {
            let covered = runs
                .iter()
                .any(|&(top, bottom)| top <= y as f32 && bottom > y as f32);
            assert_eq!(covered, y % 13 < 8, "pixel {y}");
        }
    }

    /// A dashed ring is its fill quad and one path of dashes.
    #[gpui::test]
    fn dashed_circle_is_one_path_over_its_fill(cx: &mut gpui::TestAppContext) {
        use gitcomet_core::history_perf::{self, Work};
        let (view, cx) = cx.add_window_view(|_, _| PaintView(Rc::new(|_| {})));
        let _capture = history_perf::capture();
        let quads = painted(cx, &view, 1.0, |window| {
            paint_dashed_circle(
                Bounds::new(point(px(40.0), px(20.0)), size(px(22.0), px(22.0))),
                gpui::rgba(0x202020ff),
                px(2.0),
                gpui::rgba(0xabcdefff),
                window,
            );
        });
        assert_eq!(quads.len(), 1, "only the fill is a quad");
        assert_eq!(history_perf::count(Work::PaintPath), 1);
        // A whole number of fours: 2π·10 at a 7px pitch rounds to 8 dashes.
        assert_eq!(history_perf::count(Work::PaintSegmentQuad), 8);
    }
}

use gpui::{BorderStyle, Bounds, Pixels, Point, Rgba, Window, point, px, size};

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

pub(super) fn paint_history_outline(
    bounds: Bounds<Pixels>,
    radius: Pixels,
    background: Rgba,
    width: Pixels,
    color: Rgba,
    dotted: bool,
    window: &mut Window,
) {
    if !dotted || width <= px(0.0) {
        paint_rounded_rect(bounds, radius, background, width, color, window);
        return;
    }

    paint_rounded_rect(bounds, radius, background, px(0.0), color, window);
    // Trace the snapped shape the fill quad paints, so the dots stay on its edge.
    let fully_round = radius * 2.0 >= bounds.size.width.min(bounds.size.height);
    let bounds = Bounds::from_corners(
        window.pixel_snap_point(bounds.origin),
        window.pixel_snap_point(bounds.bottom_right()),
    );
    let radius = if fully_round {
        bounds.size.width.min(bounds.size.height) * 0.5
    } else {
        radius
    };
    // Dots sit on the stroke's centre line, where a solid border would be.
    let inset = width * 0.5;
    let left = bounds.left() + inset;
    let right = bounds.right() - inset;
    let top = bounds.top() + inset;
    let bottom = bounds.bottom() - inset;
    let r = (radius - inset)
        .max(px(0.0))
        .min((right - left) * 0.5)
        .min((bottom - top) * 0.5);
    if right <= left || bottom <= top {
        return;
    }

    const ARC_STEPS: usize = 8;
    let corners = [
        (point(right - r, top + r), -0.5),
        (point(right - r, bottom - r), 0.0),
        (point(left + r, bottom - r), 0.5),
        (point(left + r, top + r), 1.0),
    ];
    // Start at top centre so the dots mirror across both axes.
    let mut outline = Vec::with_capacity(corners.len() * (ARC_STEPS + 1) + 1);
    outline.push(point((left + right) * 0.5, top));
    for (center, start_turns) in corners {
        for step in 0..=ARC_STEPS {
            let angle = std::f32::consts::PI * (start_turns + 0.5 * step as f32 / ARC_STEPS as f32);
            outline.push(point(
                center.x + r * angle.cos(),
                center.y + r * angle.sin(),
            ));
        }
    }
    paint_dashed_polyline(&outline, true, width, color, window);
}

/// Dash and gap lengths along a dashed line, in stroke widths.
const DASH_LENGTH: f32 = 2.0;
const DASH_GAP: f32 = 1.5;

/// Dashes spread evenly along a polyline, so straight runs, curves and
/// outlines share one pattern. A closed line takes a multiple of four dashes
/// centred from its seam, so a symmetric outline gets a symmetric pattern.
/// Axis-aligned dashes are pixel-snapped quads; the rest share one stroke path.
pub(super) fn paint_dashed_polyline(
    points: &[Point<Pixels>],
    closed: bool,
    width: Pixels,
    color: Rgba,
    window: &mut Window,
) {
    let seam = closed
        .then(|| points.last().copied().zip(points.first().copied()))
        .flatten();
    let segments: Vec<_> = points
        .windows(2)
        .map(|pair| (pair[0], pair[1]))
        .chain(seam)
        .filter(|(a, b)| a != b)
        .collect();
    let length: f32 = segments.iter().map(|(a, b)| segment_length(*a, *b)).sum();
    if length <= 0.0 || width <= px(0.0) {
        return;
    }
    let pitches = length / f32::from(width * (DASH_LENGTH + DASH_GAP));
    let count = if closed {
        ((pitches / 4.0).round().max(1.0) * 4.0) as usize
    } else {
        pitches.round().max(1.0) as usize
    };
    let spacing = length / count as f32;
    let dash = spacing * DASH_LENGTH / (DASH_LENGTH + DASH_GAP);
    let point_at = |distance: f32| {
        let mut walked = 0.0;
        for &(a, b) in &segments {
            let segment = segment_length(a, b);
            if distance <= walked + segment {
                let t = ((distance - walked) / segment).clamp(0.0, 1.0);
                return point(a.x + (b.x - a.x) * t, a.y + (b.y - a.y) * t);
            }
            walked += segment;
        }
        segments.last().map_or(points[0], |(_, b)| *b)
    };
    // The polyline's own vertices inside `from..to`, so a dash bends with it.
    let dash_points = |from: f32, to: f32| {
        let mut out = vec![point_at(from)];
        let mut walked = 0.0;
        for &(a, b) in &segments {
            walked += segment_length(a, b);
            if walked > from && walked < to {
                out.push(b);
            }
        }
        out.push(point_at(to));
        out
    };

    let mut curved = gpui::PathBuilder::stroke(width);
    let mut has_curved = false;
    for index in 0..count {
        // Closed lines centre a dash on the seam; open ones centre each dash in its pitch.
        let center = if closed {
            index as f32 * spacing
        } else {
            (index as f32 + 0.5) * spacing
        };
        let (from, to) = (center - dash * 0.5, center + dash * 0.5);
        let pieces: Vec<(f32, f32)> = if from < 0.0 {
            vec![(length + from, length), (0.0, to)]
        } else {
            vec![(from, to.min(length))]
        };
        for (from, to) in pieces {
            let run = dash_points(from, to);
            let (first, last) = (run[0], run[run.len() - 1]);
            let vertical = run.iter().all(|p| (p.x - first.x).abs() < px(0.01));
            let horizontal = run.iter().all(|p| (p.y - first.y).abs() < px(0.01));
            gitcomet_core::history_perf::record(
                gitcomet_core::history_perf::Work::PaintSegmentQuad,
            );
            if vertical || horizontal {
                let half = width * 0.5;
                let (top_left, bottom_right) = if vertical {
                    (
                        point(first.x - half, first.y.min(last.y)),
                        point(first.x + half, first.y.max(last.y)),
                    )
                } else {
                    (
                        point(first.x.min(last.x), first.y - half),
                        point(first.x.max(last.x), first.y + half),
                    )
                };
                let bounds = Bounds::from_corners(
                    window.pixel_snap_point(top_left),
                    window.pixel_snap_point(bottom_right),
                );
                window.paint_quad(gpui::PaintQuad::new(bounds).background(color));
            } else {
                curved.move_to(first);
                for p in &run[1..] {
                    curved.line_to(*p);
                }
                has_curved = true;
            }
        }
    }
    if has_curved && let Ok(path) = curved.build() {
        gitcomet_core::history_perf::record(gitcomet_core::history_perf::Work::PaintPath);
        window.paint_path(path, color);
    }
}

fn segment_length(a: Point<Pixels>, b: Point<Pixels>) -> f32 {
    f32::from(b.x - a.x).hypot(f32::from(b.y - a.y))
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

    /// A dashed circle is one stroke path of dashes over its fill quad, not a
    /// row of pixel-snapped dots.
    #[gpui::test]
    fn dashed_outline_is_one_path_over_the_fill(cx: &mut gpui::TestAppContext) {
        use gitcomet_core::history_perf::{self, Work};
        let (view, cx) = cx.add_window_view(|_, _| PaintView(Rc::new(|_| {})));
        let _capture = history_perf::capture();
        let quads = painted(cx, &view, 1.0, |window| {
            paint_history_outline(
                Bounds::new(point(px(40.0), px(20.0)), size(px(22.0), px(22.0))),
                px(11.0),
                gpui::rgba(0x202020ff),
                px(2.0),
                gpui::rgba(0xabcdefff),
                true,
                window,
            );
        });
        assert_eq!(quads.len(), 1, "only the fill is a quad");
        assert_eq!(quads[0].border_widths.top.0, 0.0);
        assert_eq!(history_perf::count(Work::PaintPath), 1);
    }
}

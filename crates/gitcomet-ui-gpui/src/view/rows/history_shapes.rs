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

/// Dash and gap lengths along a dashed line, in stroke widths.
/// Lanes: long dashes with wide gaps, so a lane on no remote reads at a glance.
const LANE_DASH: (f32, f32) = (4.0, 3.0);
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
    color: Rgba,
    window: &mut Window,
) {
    let length = f32::from(to - from);
    if length <= 0.0 || width <= px(0.0) {
        return;
    }
    let (count, spacing, dash) = dash_layout(length, width, LANE_DASH, 1);
    let half_width = width * 0.5;
    for index in 0..count {
        gitcomet_core::history_perf::record(gitcomet_core::history_perf::Work::PaintSegmentQuad);
        let center = from + px((index as f32 + 0.5) * spacing);
        let bounds = Bounds::from_corners(
            window.pixel_snap_point(point(x - half_width, center - px(dash * 0.5))),
            window.pixel_snap_point(point(x + half_width, center + px(dash * 0.5))),
        );
        window.paint_quad(gpui::PaintQuad::new(bounds).background(color));
    }
}

/// A polyline segment's ends and length.
type DashSegment = (Point<Pixels>, Point<Pixels>, f32);

/// Dashes spread evenly along an open polyline, such as a lane's elbow, each
/// centred in its pitch and bending with the line. Axis-aligned dashes are
/// pixel-snapped quads; the rest share one stroke path. Points stay on the
/// stack for the short polylines lanes draw.
pub(super) fn paint_dashed_polyline(
    points: &[Point<Pixels>],
    width: Pixels,
    color: Rgba,
    window: &mut Window,
) {
    let segments: smallvec::SmallVec<[DashSegment; 16]> = points
        .windows(2)
        .filter(|pair| pair[0] != pair[1])
        .map(|pair| (pair[0], pair[1], segment_length(pair[0], pair[1])))
        .collect();
    let length: f32 = segments.iter().map(|(_, _, len)| len).sum();
    if length <= 0.0 || width <= px(0.0) {
        return;
    }
    let (count, spacing, dash) = dash_layout(length, width, LANE_DASH, 1);
    let lerp = |a: Point<Pixels>, b: Point<Pixels>, t: f32| {
        let t = t.clamp(0.0, 1.0);
        point(a.x + (b.x - a.x) * t, a.y + (b.y - a.y) * t)
    };
    let half_width = width * 0.5;
    let mut curved: Option<gpui::PathBuilder> = None;
    for index in 0..count {
        let center = (index as f32 + 0.5) * spacing;
        let (from, to) = (center - dash * 0.5, (center + dash * 0.5).min(length));
        // The dash's ends and the polyline's own vertices between them.
        let mut run: smallvec::SmallVec<[Point<Pixels>; 16]> = smallvec::SmallVec::new();
        let mut walked = 0.0;
        for &(a, b, len) in &segments {
            let end = walked + len;
            if end > from && walked < to {
                if run.is_empty() {
                    run.push(lerp(a, b, (from - walked) / len));
                }
                run.push(if end < to {
                    b
                } else {
                    lerp(a, b, (to - walked) / len)
                });
            }
            walked = end;
            if walked >= to {
                break;
            }
        }
        let (Some(&first), Some(&last)) = (run.first(), run.last()) else {
            continue;
        };
        gitcomet_core::history_perf::record(gitcomet_core::history_perf::Work::PaintSegmentQuad);
        let vertical = run.iter().all(|p| (p.x - first.x).abs() < px(0.01));
        let horizontal = run.iter().all(|p| (p.y - first.y).abs() < px(0.01));
        if vertical || horizontal {
            let (top_left, bottom_right) = if vertical {
                (
                    point(first.x - half_width, first.y.min(last.y)),
                    point(first.x + half_width, first.y.max(last.y)),
                )
            } else {
                (
                    point(first.x.min(last.x), first.y - half_width),
                    point(first.x.max(last.x), first.y + half_width),
                )
            };
            let bounds = Bounds::from_corners(
                window.pixel_snap_point(top_left),
                window.pixel_snap_point(bottom_right),
            );
            window.paint_quad(gpui::PaintQuad::new(bounds).background(color));
        } else {
            let path = curved.get_or_insert_with(|| gpui::PathBuilder::stroke(width));
            path.move_to(first);
            for &p in &run[1..] {
                path.line_to(p);
            }
        }
    }
    if let Some(path) = curved
        && let Ok(path) = path.build()
    {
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
                px(70.0),
                px(2.0),
                gpui::rgba(0xabcdefff),
                window,
            );
        });
        // 70px at a 14px pitch (4 + 3 stroke widths) is five 8px dashes.
        assert_eq!(quads.len(), 5);
        for (ix, quad) in quads.iter().enumerate() {
            let bounds = quad.bounds;
            assert_eq!((bounds.size.width.0, bounds.size.height.0), (2.0, 8.0));
            assert_eq!(bounds.top().0, 3.0 + 14.0 * ix as f32);
        }
        assert_eq!(history_perf::count(Work::PaintPath), 0);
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

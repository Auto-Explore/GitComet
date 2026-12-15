use super::{
    GraphGrid, Point, SmallVec, Window, paint_lane_vertical, paint_straight_connector, point,
    same_x, tangent_length,
};
use gpui::{Pixels, Rgba};

struct Turn {
    x: Pixels,
    color: Rgba,
    dotted: bool,
    selected: bool,
}

pub(super) struct HalfRow {
    node: Point<Pixels>,
    boundary: Pixels,
    grid: GraphGrid,
    verticals: SmallVec<[Pixels; 16]>,
    turns: SmallVec<[Turn; 4]>,
}

impl HalfRow {
    pub(super) fn new(node: Point<Pixels>, boundary: Pixels, grid: GraphGrid) -> Self {
        Self {
            node,
            boundary,
            grid,
            verticals: SmallVec::new(),
            turns: SmallVec::new(),
        }
    }

    pub(super) fn vertical(&mut self, x: Pixels, color: Rgba, dotted: bool, window: &mut Window) {
        self.verticals.push(x);
        paint_lane_vertical(
            x,
            self.node.y.min(self.boundary),
            self.node.y.max(self.boundary),
            self.grid.stroke_width,
            color,
            dotted,
            window,
        );
    }

    pub(super) fn turn(&mut self, x: Pixels, color: Rgba, dotted: bool, selected: bool) {
        let turn = Turn {
            x,
            color,
            dotted,
            selected,
        };
        let index = self.turns.partition_point(|other| other.x < x);
        if let Some(other) = self.turns.get_mut(index).filter(|other| other.x == x) {
            if selected || !other.selected {
                *other = turn;
            }
        } else {
            self.turns.insert(index, turn);
        }
    }

    fn path_builder(&self) -> gpui::PathBuilder {
        let stroke = gpui::StrokeOptions::tolerance(0.25 / self.grid.scale_factor)
            .with_line_width(self.grid.stroke_width.into());
        gpui::PathBuilder::default().with_style(gpui::PathStyle::Stroke(stroke))
    }

    pub(super) fn paint(self, background: Rgba, window: &mut Window) {
        let left = self.turns.partition_point(|turn| turn.x < self.node.x);
        let right = self.turns.partition_point(|turn| turn.x <= self.node.x);
        let width = self.grid.stroke_width;
        let mut start = 0;
        for group in self.turns.chunk_by(|a, b| a.color == b.color) {
            let mut path = None;
            for (offset, turn) in group.iter().enumerate() {
                let i = start + offset;
                let end = point(turn.x, self.boundary);
                if same_x(self.node.x, turn.x) {
                    if turn.dotted {
                        paint_lane_vertical(
                            turn.x,
                            self.node.y.min(end.y),
                            self.node.y.max(end.y),
                            width,
                            turn.color,
                            true,
                            window,
                        );
                    } else {
                        paint_straight_connector(self.node, end, width, turn.color, window);
                    }
                    continue;
                }
                let (rank, count) = if i < left {
                    (left - i - 1, left)
                } else {
                    (i - right, self.turns.len() - right)
                };
                let curve = Curve::new(self.node, end, self.grid.tangent_length, rank, count);
                for &x in &self.verticals {
                    if let Some(y) = curve.crossing(x) {
                        let radius = width * 1.5;
                        let bounds = gpui::Bounds::from_corners(
                            point(x - radius, y - radius),
                            point(x + radius, y + radius),
                        );
                        super::super::history_shapes::paint_disc(bounds, background, window);
                    }
                }
                curve.append(
                    path.get_or_insert_with(|| self.path_builder()),
                    width,
                    turn.dotted,
                );
            }
            start += group.len();
            if let Some(path) = path
                && let Ok(path) = path.build()
            {
                gitcomet_core::history_perf::record(gitcomet_core::history_perf::Work::PaintPath);
                window.paint_path(path, group[0].color);
            }
        }
    }
}

const DASH_STEPS: usize = 11;

struct Curve {
    node: Point<Pixels>,
    near: Point<Pixels>,
    far: Point<Pixels>,
    end: Point<Pixels>,
}

impl Curve {
    fn new(
        node: Point<Pixels>,
        end: Point<Pixels>,
        handle: Pixels,
        rank: usize,
        count: usize,
    ) -> Self {
        let spread = if count < 2 {
            0.5
        } else {
            (rank as f32 / (count - 1) as f32).powi(2)
        };
        let dx = end.x - node.x;
        let dy = end.y - node.y;
        let tangent = tangent_length(handle, dx, dy.abs() * 0.5);
        let height = (dy.abs() - tangent) * f32::from(dy).signum();
        Self {
            node,
            near: point(node.x + dx / 3.0, node.y + height * (0.90 - 0.84 * spread)),
            far: point(end.x, node.y + height * (1.0 - 0.72 * spread)),
            end,
        }
    }

    fn at(&self, t: f32) -> Point<Pixels> {
        let u = 1.0 - t;
        let x = self.node.x + (self.end.x - self.node.x) * (t + u * t * t);
        let y = self.node.y * (u * u * u)
            + self.near.y * (3.0 * u * u * t)
            + self.far.y * (3.0 * u * t * t)
            + self.end.y * (t * t * t);
        point(x, y)
    }

    fn crossing(&self, x: Pixels) -> Option<Pixels> {
        if x <= self.node.x.min(self.end.x) || x >= self.node.x.max(self.end.x) {
            return None;
        }
        let fraction = (x - self.node.x) / (self.end.x - self.node.x);
        let (mut low, mut high) = (0.0, 1.0);
        for _ in 0..8 {
            let t = (low + high) * 0.5;
            if t + (1.0 - t) * t * t < fraction {
                low = t;
            } else {
                high = t;
            }
        }
        Some(self.at((low + high) * 0.5).y)
    }

    fn dash_points(&self) -> [Point<Pixels>; DASH_STEPS + 1] {
        std::array::from_fn(|i| {
            let u = (DASH_STEPS - i) as f32 / DASH_STEPS as f32;
            self.at(1.0 - u * u.sqrt())
        })
    }

    fn append(&self, path: &mut gpui::PathBuilder, width: Pixels, dotted: bool) {
        if dotted {
            super::super::history_shapes::append_dashed_curve(path, &self.dash_points(), width);
        } else {
            path.move_to(self.node);
            path.cubic_bezier_to(self.end, self.near, self.far);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use gpui::px;

    #[test]
    fn coincident_turns_keep_the_selected_color_and_dash_pattern() {
        let grid = GraphGrid::for_scale(1.0, crate::ui_scale::UiScale::from_percent(100));
        let selected = gpui::rgb(0x67acbe);
        let other = gpui::rgb(0xabcdef);
        for selected_first in [true, false] {
            for dotted in [true, false] {
                let mut half = HalfRow::new(point(px(16.0), px(20.0)), px(0.0), grid);
                for chosen in [selected_first, !selected_first] {
                    if chosen {
                        half.turn(px(86.0), selected, dotted, true);
                    } else {
                        half.turn(px(86.0), other, !dotted, false);
                    }
                }
                assert_eq!(half.turns.len(), 1);
                assert_eq!(half.turns[0].color, selected);
                assert_eq!(half.turns[0].dotted, dotted);
            }
        }
    }

    #[test]
    fn solid_curves_use_fewer_vertices_at_lower_pixel_densities() {
        let start = point(px(0.0), px(20.0));
        let end = point(px(364.0), px(0.0));
        let curve = Curve::new(start, end, px(6.0), 0, 1);
        let vertices = |mut builder: gpui::PathBuilder| {
            curve.append(&mut builder, px(2.0), false);
            builder.build().unwrap().vertices.len()
        };
        let default = vertices(gpui::PathBuilder::stroke(px(2.0)));
        let at_scale = |device| {
            let grid = GraphGrid::for_scale(device, crate::ui_scale::UiScale::from_percent(100));
            let builder = HalfRow::new(start, end.y, grid).path_builder();
            let gpui::PathStyle::Stroke(stroke) = &builder.style else {
                panic!("expected a stroked lane");
            };
            assert!((stroke.tolerance * device - 0.25).abs() <= f32::EPSILON);
            assert_eq!(stroke.line_width, f32::from(grid.stroke_width));
            vertices(builder)
        };
        let counts = [1.0, 1.25, 1.5, 2.0, 2.5].map(at_scale);
        assert!(counts.windows(2).all(|pair| pair[0] < pair[1]));
        assert!(counts[0] < default);
        assert!(counts[4] >= default);
    }

    #[test]
    fn dashes_follow_the_curve_to_a_quarter_pixel_at_standard_scale() {
        let start = point(px(0.0), px(0.0));
        for dx in [10.0, 14.0, 20.0, 56.0, 112.0, 364.0] {
            for rank in 0..=6 {
                let curve = Curve::new(start, point(px(dx), px(20.0)), px(6.0), rank, 7);
                let samples = curve.dash_points();
                for i in 1..256 {
                    let p = curve.at(i as f32 / 256.0);
                    let end = samples.partition_point(|s| s.x < p.x);
                    let a = samples[end - 1];
                    let ab = samples[end] - a;
                    let ap = p - a;
                    let cross =
                        f32::from(ab.x) * f32::from(ap.y) - f32::from(ab.y) * f32::from(ap.x);
                    let error = cross.abs() / f32::from(ab.x).hypot(f32::from(ab.y));
                    assert!(error <= 0.25, "dx {dx}, rank {rank}, error {error}");
                }
            }
        }
    }

    #[test]
    fn curves_meet_the_lane_vertically_and_stay_inside_their_half_row() {
        let node = point(px(28.0), px(60.0));
        for dx in [-260.0, -2.0, 10.0, 100.0] {
            for dy in [-20.0, -4.0, 8.0, 24.0] {
                let end = point(node.x + px(dx), node.y + px(dy));
                let curve = Curve::new(node, end, px(6.0), 0, 1);
                assert_eq!(curve.at(0.0), node);
                assert_eq!(curve.at(1.0), end);
                assert_eq!(curve.far.x, end.x);
                assert_ne!(curve.far.y, end.y);
                let mut last = node;
                for step in 1..=64 {
                    let p = curve.at(step as f32 / 64.0);
                    assert!((p.x - last.x) * dx > px(0.0));
                    assert!((p.y - last.y) * dy > px(0.0));
                    last = p;
                }
            }
        }
    }

    #[test]
    fn the_seven_way_fan_keeps_its_order_on_both_sides_of_the_node() {
        let node = point(px(200.0), px(0.0));
        for direction in [-1.0, 1.0] {
            for height in [-20.0, 20.0] {
                let mut previous = None::<Curve>;
                for rank in 0..6 {
                    let dx = direction * (rank + 1) as f32 * 28.0;
                    let end = point(node.x + px(dx), px(height));
                    let curve = Curve::new(node, end, px(6.0), rank, 6);
                    assert!(curve.crossing(node.x).is_none());
                    assert!(curve.crossing(end.x).is_none());
                    if let Some(inner) = previous {
                        for offset in 4..(dx.abs() as i32 - 28) {
                            let x = node.x + px(direction * offset as f32);
                            let distance =
                                inner.crossing(x).unwrap().abs() - curve.crossing(x).unwrap().abs();
                            assert!(
                                distance > px(0.0),
                                "crossed at {offset} for {rank} in {direction}x{height}"
                            );
                            if offset >= 40 {
                                assert!(distance > px(2.0), "overlap at {offset} for {rank}");
                            }
                        }
                    }
                    previous = Some(curve);
                }
            }
        }
    }
}

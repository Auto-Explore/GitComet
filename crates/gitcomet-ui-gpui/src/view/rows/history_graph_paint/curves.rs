use super::super::history_shapes::{LANE_DASH, lane_dashes};
use super::{
    GraphGrid, Point, SmallVec, Window, paint_lane_vertical, paint_straight_connector, point,
    same_x, tangent_length,
};
use gpui::{Path, Pixels, Rgba, px};

struct Turn {
    x: Pixels,
    color: Rgba,
    dotted: bool,
    selected: bool,
}

#[derive(PartialEq)]
struct Vertical {
    x: Pixels,
    color: Rgba,
    dotted: bool,
}

struct Gap {
    x: Pixels,
    from: Pixels,
    to: Pixels,
}

type Gaps = SmallVec<[Gap; 12]>;

pub(super) struct HalfRow {
    node: Point<Pixels>,
    boundary: Pixels,
    grid: GraphGrid,
    verticals: SmallVec<[Vertical; 16]>,
    turns: SmallVec<[Turn; 4]>,
}

impl HalfRow {
    pub(super) fn pair(
        node: Point<Pixels>,
        top: Pixels,
        bottom: Pixels,
        grid: GraphGrid,
    ) -> (Self, Self) {
        let half = |boundary| Self {
            node,
            boundary,
            grid,
            verticals: SmallVec::new(),
            turns: SmallVec::new(),
        };
        (half(top), half(bottom))
    }

    pub(super) fn clear_node(
        &self,
        radius: Pixels,
        color: Rgba,
        dotted: bool,
        window: &mut Window,
    ) {
        let inset = radius + self.grid.snap(px(4.0));
        let (from, to) = if self.boundary < self.node.y {
            (self.boundary, self.node.y - inset)
        } else {
            (self.node.y + inset, self.boundary)
        };
        if from < to {
            paint_lane_vertical(self.node.x, from, to, self.grid, color, dotted, window);
        }
    }

    pub(super) fn vertical(&mut self, x: Pixels, color: Rgba, dotted: bool) {
        let line = Vertical { x, color, dotted };
        if self.verticals.last().is_some_and(|last| last.x > x) {
            let index = self.verticals.partition_point(|other| other.x < x);
            self.verticals.insert(index, line);
        } else {
            self.verticals.push(line);
        }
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

    pub(super) fn paint(above: &Self, below: &Self, window: &mut Window) {
        let mut gaps = Gaps::new();
        for half in [above, below] {
            if !half.turns.is_empty() {
                half.paint_turns(&mut gaps, window);
            }
        }
        gaps.sort_unstable_by(|a, b| f32::from(a.from).total_cmp(&f32::from(b.from)));
        let grid = above.grid;
        let mut draw = |line: &Vertical, mut from: Pixels, end: Pixels| {
            let Vertical { x, color, dotted } = *line;
            for gap in &gaps {
                if x != gap.x || gap.to <= from || gap.from >= end {
                    continue;
                }
                if from < gap.from {
                    paint_lane_vertical(x, from, gap.from, grid, color, dotted, window);
                }
                from = gap.to;
            }
            if from < end {
                paint_lane_vertical(x, from, end, grid, color, dotted, window);
            }
        };
        let center = above.node.y;
        let mut lower = below.verticals.iter().peekable();
        for upper in &above.verticals {
            while let Some(line) = lower.next_if(|line| line.x < upper.x) {
                draw(line, center, below.boundary);
            }
            let end = if lower.next_if_eq(&upper).is_some() {
                below.boundary
            } else {
                center
            };
            draw(upper, above.boundary, end);
        }
        for line in lower {
            draw(line, center, below.boundary);
        }
    }

    fn paint_turns(&self, gaps: &mut Gaps, window: &mut Window) {
        let left = self.turns.partition_point(|turn| turn.x < self.node.x);
        let right = self.turns.partition_point(|turn| turn.x <= self.node.x);
        let width = self.grid.stroke_width;
        let mut start = 0;
        let mut segments = Segments::new();
        for group in self.turns.chunk_by(|a, b| a.color == b.color) {
            segments.clear();
            for (offset, turn) in group.iter().enumerate() {
                let i = start + offset;
                let end = point(turn.x, self.boundary);
                if same_x(self.node.x, turn.x) {
                    if turn.dotted {
                        paint_lane_vertical(
                            turn.x,
                            self.node.y.min(end.y),
                            self.node.y.max(end.y),
                            self.grid,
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
                for vertical in &self.verticals {
                    if let Some(gap) = curve.gap(vertical.x, self.grid) {
                        gaps.push(gap);
                    }
                }
                curve.append(&mut segments, self.grid, turn.dotted);
            }
            start += group.len();
            if !segments.is_empty() {
                let path = stroke_path(self.node, self.grid, &segments);
                gitcomet_core::history_perf::record(gitcomet_core::history_perf::Work::PaintPath);
                window.paint_path(path, group[0].color);
            }
        }
    }
}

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
        let direction = f32::from(dy).signum();
        let height = dy.abs() - tangent;
        let radius = f32::from(handle) / 3.0;
        let min_tangent = px((f32::from(dx.abs()) * radius).sqrt() * (2.0 / 3.0));
        let far_height = height * (1.0 - 0.72 * spread);
        let far = far_height.min((dy.abs() - min_tangent).max(px(0.0)));
        let near_height = (height + (far_height - far)).min(dy.abs());
        let near = near_height * (0.90 - 0.84 * spread);
        Self {
            node,
            near: point(node.x + dx / 3.0, node.y + near * direction),
            far: point(end.x, node.y + far * direction),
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

    fn parameter_at_x(&self, x: Pixels) -> Option<f32> {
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
        Some((low + high) * 0.5)
    }

    fn gap(&self, x: Pixels, grid: GraphGrid) -> Option<Gap> {
        let t = self.parameter_at_x(x)?;
        let section = self.section(t, px(1.0));
        let radius = (grid.stroke_width * 0.5 + px(2.0)).max(px(3.0));
        let half = radius / f32::from(section.offset.y.abs());
        Some(Gap {
            x,
            from: grid.snap(section.center.y - half),
            to: grid.snap(section.center.y + half),
        })
    }

    #[cfg(test)]
    fn crossing(&self, x: Pixels) -> Option<Pixels> {
        self.parameter_at_x(x).map(|t| self.at(t).y)
    }

    fn samples(&self, scale: f32) -> impl ExactSizeIterator<Item = f32> {
        let width = f32::from((self.end.x - self.node.x).abs());
        let height = f32::from((self.end.y - self.node.y).abs());
        let rise = 3.0 * f32::from(self.near.y - self.node.y);
        let bend = (rise - f32::from(self.far.y - self.node.y)).abs();
        let initial_bend = 4.0 * bend * width / (width * width + rise * rise).sqrt();
        let detail = (width * 0.5 + height * 2.0).max(initial_bend);
        let node_bias = initial_bend / (3.0 * detail);
        let steps = (detail * scale).sqrt().ceil().clamp(6.0, 48.0) as usize;
        (0..steps + 1).map(move |i| {
            let u = (steps - i) as f32 / steps as f32;
            let t = 1.0 - u * u.sqrt();
            t - node_bias * t * (1.0 - t).powi(2)
        })
    }

    fn section(&self, t: f32, radius: Pixels) -> Section {
        let u = 1.0 - t;
        let dx = f32::from(self.end.x - self.node.x) * u * (1.0 + 3.0 * t);
        let dy = 3.0
            * (f32::from(self.near.y - self.node.y) * u * u
                + f32::from(self.far.y - self.near.y) * 2.0 * u * t
                + f32::from(self.end.y - self.far.y) * t * t);
        let scale = radius / (dx * dx + dy * dy).sqrt();
        Section {
            center: self.at(t),
            offset: point(scale * dy, scale * -dx),
        }
    }

    fn append(&self, segments: &mut Segments, grid: GraphGrid, dotted: bool) {
        if self.node.y == self.end.y {
            return;
        }
        let radius = grid.stroke_width * 0.5 + px(1.0 / grid.scale_factor);
        let mut sections = self
            .samples(grid.scale_factor)
            .map(|t| self.section(t, radius));
        if dotted {
            let phase = f32::from(self.end.y - grid.dash_origin);
            let end_phase = if self.node.y > self.end.y {
                LANE_DASH - phase
            } else {
                phase
            };
            append_dashes(segments, sections, end_phase);
        } else if let Some(mut prev) = sections.next() {
            for section in sections {
                segments.push((prev, section));
                prev = section;
            }
        }
    }
}

#[derive(Clone, Copy)]
struct Section {
    center: Point<Pixels>,
    offset: Point<Pixels>,
}

impl Section {
    fn lerp(self, other: Self, t: f32) -> Self {
        Self {
            center: self.center + (other.center - self.center) * t,
            offset: self.offset + (other.offset - self.offset) * t,
        }
    }
}

type Segments = SmallVec<[(Section, Section); 64]>;
const VERTICES_PER_SEGMENT: usize = 12;

fn stroke_path(
    node: Point<Pixels>,
    grid: GraphGrid,
    segments: &[(Section, Section)],
) -> Path<Pixels> {
    let mut path = Path::new(node);
    path.vertices.reserve(segments.len() * VERTICES_PER_SEGMENT);
    let edge = |inset: f32| point(inset / 32.0, inset);
    let inside = edge(f32::from(grid.stroke_width) * grid.scale_factor * 0.5);
    let outside = edge(-1.0);
    for &(a, b) in segments {
        for sign in [-1.0, 1.0] {
            let left = a.center + a.offset * sign;
            let right = b.center + b.offset * sign;
            path.push_triangle((a.center, left, b.center), (inside, outside, inside));
            path.push_triangle((b.center, left, right), (inside, outside, outside));
        }
    }
    path
}

fn append_dashes(
    output: &mut Segments,
    sections: impl IntoIterator<Item = Section>,
    end_phase: f32,
) {
    let mut samples = SmallVec::<[(Section, f32); 32]>::new();
    let mut length = 0.0;
    for section in sections {
        if let Some(&(prev, _)) = samples.last() {
            let delta = section.center - prev.center;
            let dx = f32::from(delta.x);
            let dy = f32::from(delta.y);
            let distance = (dx * dx + dy * dy).sqrt();
            if distance == 0.0 {
                continue;
            }
            length += distance;
        }
        samples.push((section, length));
    }
    if length <= 0.0 {
        return;
    }
    let mut segments = samples.windows(2).peekable();
    for (from, to) in lane_dashes(length, end_phase - length) {
        if to - from < 0.001 {
            continue;
        }
        while let Some(&&[(a, start), (b, end)]) = segments.peek() {
            if end > from {
                let at = |s: f32| a.lerp(b, ((s - start) / (end - start)).clamp(0.0, 1.0));
                output.push((at(from), at(to)));
                if end >= to {
                    break;
                }
            }
            segments.next();
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn draw(curve: &Curve, grid: GraphGrid, dotted: bool) -> Path<Pixels> {
        let mut segments = Segments::new();
        curve.append(&mut segments, grid, dotted);
        stroke_path(curve.node, grid, &segments)
    }

    #[test]
    fn shallow_strokes_supply_continuous_edge_coverage() {
        let start = point(px(119.0), px(0.0));
        let end = point(px(0.0), px(20.0));
        let curve = Curve::new(start, end, px(6.6), 0, 1);
        for dotted in [false, true] {
            let grid = GraphGrid::for_scale(1.0, crate::ui_scale::UiScale::from_percent(110));
            let path = draw(&curve, grid, dotted);
            let (triangles, remainder) = path.vertices.as_chunks::<3>();
            assert!(!triangles.is_empty() && remainder.is_empty());
            for triangle in triangles {
                let [a, b, c] = triangle.each_ref().map(|v| v.st_position);
                assert!(
                    a.x != b.x || a.x != c.x,
                    "solid-fill triangle, dotted={dotted}"
                );
                for p in [a, b, c] {
                    assert!(p.x.is_finite() && p.y.is_finite());
                }
                let distances = [a, b, c].map(|p| p.x * p.x - p.y);
                assert!(distances.iter().any(|d| *d < 0.0));
                assert!(distances.iter().any(|d| *d > 0.0));
            }
        }
    }

    #[test]
    fn coincident_turns_keep_the_selected_color_and_dash_pattern() {
        let grid = GraphGrid::for_scale(1.0, crate::ui_scale::UiScale::from_percent(100));
        let selected = gpui::rgb(0x67acbe);
        let other = gpui::rgb(0xabcdef);
        for selected_first in [true, false] {
            for dotted in [true, false] {
                let (mut half, _) =
                    HalfRow::pair(point(px(16.0), px(20.0)), px(0.0), px(40.0), grid);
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
    fn a_shared_parent_sizes_its_vertex_buffer_to_the_visible_segments() {
        let grid = GraphGrid::for_scale(1.0, crate::ui_scale::UiScale::from_percent(100));
        let node = point(px(0.0), px(18.0));
        for (count, mixed) in [(7, false), (13, false), (7, true), (13, true)] {
            let mut segments = Segments::new();
            let mut separate = Vec::new();
            for rank in 0..count {
                let end = point(grid.gap_x(rank) - grid.margin_x, px(0.0));
                let curve = Curve::new(node, end, grid.tangent_length, rank, count);
                let dotted = mixed && rank % 2 == 0;
                curve.append(&mut segments, grid, dotted);
                separate.extend(draw(&curve, grid, dotted).vertices);
            }
            let path = stroke_path(node, grid, &segments);
            assert_eq!(
                path.vertices.capacity(),
                path.vertices.len(),
                "{count} turns"
            );
            assert_eq!(path.vertices.len(), separate.len());
            for (a, b) in path.vertices.iter().zip(&separate) {
                assert_eq!(a.xy_position, b.xy_position);
                assert_eq!(a.st_position, b.st_position);
            }
        }
    }

    #[test]
    fn short_turns_limit_the_vertex_cost_of_edge_coverage() {
        let grid = GraphGrid::for_scale(1.0, crate::ui_scale::UiScale::from_percent(110));
        let node = point(px(0.0), px(0.0));
        for (dx, budget) in [(31.0, 96), (62.0, 108), (119.0, 120)] {
            let curve = Curve::new(node, point(px(dx), px(20.0)), grid.tangent_length, 0, 1);
            let path = draw(&curve, grid, false);
            assert!(
                path.vertices.len() <= budget,
                "dx {dx}, vertices {}",
                path.vertices.len()
            );
        }
    }

    #[test]
    fn a_collapsed_half_row_emits_no_degenerate_triangles() {
        let grid = GraphGrid::for_scale(1.0, crate::ui_scale::UiScale::from_percent(100));
        let node = point(px(0.0), px(0.0));
        let curve = Curve::new(node, point(px(28.0), px(0.0)), grid.tangent_length, 0, 1);
        for dotted in [false, true] {
            let path = draw(&curve, grid, dotted);
            assert!(path.vertices.is_empty());
        }
    }

    #[test]
    fn long_dashed_turns_reserve_for_dash_breaks() {
        let grid = GraphGrid::for_scale(1.0, crate::ui_scale::UiScale::from_percent(100));
        let node = point(px(0.0), px(0.0));
        for dx in [112.0, 364.0] {
            let curve = Curve::new(node, point(px(dx), px(18.0)), grid.tangent_length, 0, 1);
            let path = draw(&curve, grid, true);
            let segments = curve.samples(1.0).len() - 1;
            assert!(path.vertices.len() > segments * VERTICES_PER_SEGMENT);
            assert_eq!(path.vertices.capacity(), path.vertices.len());
        }
    }

    #[test]
    fn solid_curves_use_fewer_vertices_at_lower_pixel_densities() {
        let start = point(px(0.0), px(20.0));
        let end = point(px(364.0), px(0.0));
        let curve = Curve::new(start, end, px(6.0), 0, 1);
        let mut builder = gpui::PathBuilder::stroke(px(2.0));
        builder.move_to(start);
        builder.cubic_bezier_to(end, curve.near, curve.far);
        let default = builder.build().unwrap().vertices.len();
        let at_scale = |device| {
            let grid = GraphGrid::for_scale(device, crate::ui_scale::UiScale::from_percent(100));
            let path = draw(&curve, grid, false);
            let outer = path.vertices.last().unwrap();
            let center = &path.vertices[path.vertices.len() - 3];
            assert_eq!(center.xy_position, end);
            assert_eq!(outer.xy_position.y, end.y);
            let half = f32::from(grid.stroke_width) * device * 0.5;
            let radius = f32::from((outer.xy_position.x - end.x).abs()) * device;
            assert!((radius - half - 1.0).abs() < 0.001);
            let at = |distance: f32| {
                let t = (distance + half) / radius;
                let a = center.st_position;
                let b = outer.st_position;
                let x = a.x + t * (b.x - a.x);
                let y = a.y + t * (b.y - a.y);
                let gradient = (2.0 * x * (b.x - a.x) - (b.y - a.y)) / radius;
                0.5 - (x * x - y) / gradient.abs()
            };
            for distance in [-0.5, -0.25, 0.0, 0.25, 0.5] {
                assert!((at(distance) - (0.5 - distance)).abs() < 0.001);
            }
            path.vertices.len()
        };
        let counts = [1.0, 1.25, 1.5, 2.0, 2.5].map(at_scale);
        assert!(counts.windows(2).all(|pair| pair[0] < pair[1]));
        assert!(counts[0] < default, "{counts:?}, default={default}");
        assert!(counts[4] >= default, "{counts:?}, default={default}");
    }

    #[test]
    fn both_lane_styles_follow_the_curve_to_a_quarter_device_pixel() {
        let start = point(px(0.0), px(0.0));
        for (dy, handle) in [(12.0, 4.8), (20.0, 6.0), (32.0, 6.0), (40.0, 12.0)] {
            for dx in [10.0, 14.0, 20.0, 56.0, 112.0, 364.0] {
                for rank in 0..=6 {
                    let curve = Curve::new(start, point(px(dx), px(dy)), px(handle), rank, 7);
                    for scale in [1.0, 1.25, 1.5, 2.0, 2.5] {
                        let samples: Vec<_> = curve.samples(scale).map(|t| curve.at(t)).collect();
                        for i in 1..256 {
                            let p = curve.at(i as f32 / 256.0);
                            let end = samples.partition_point(|s| s.x < p.x);
                            let a = samples[end - 1];
                            let ab = samples[end] - a;
                            let ap = p - a;
                            let cross = f32::from(ab.x) * f32::from(ap.y)
                                - f32::from(ab.y) * f32::from(ap.x);
                            let error =
                                scale * cross.abs() / f32::from(ab.x).hypot(f32::from(ab.y));
                            assert!(
                                error <= 0.25,
                                "dx {dx}, dy {dy}, rank {rank}, scale {scale}, error {error}"
                            );
                        }
                    }
                }
            }
        }
    }

    #[test]
    fn dash_phase_matches_the_vertical_at_both_ends_of_a_scrolled_row() {
        for (scale, height) in [(1.0, 40.0), (1.25, 40.0), (1.25, 38.4), (2.0, 40.0)] {
            let grid = GraphGrid::for_scale(scale, crate::ui_scale::UiScale::from_percent(110));
            for top in [0.0, 127.5, 219.0] {
                let bounds =
                    gpui::Bounds::new(point(px(0.0), px(top)), gpui::size(px(200.0), px(height)));
                let tenths = (height * 10.0).round() as usize;
                for row in 10_000_000..10_000_013 {
                    let grid = grid.at_row(row, bounds);
                    let (start, center, end) = grid.row_ys(bounds);
                    for (boundary, inside) in [
                        (start, row * tenths - tenths / 2),
                        (end, row * tenths + tenths / 2 - 1),
                    ] {
                        let curve = Curve::new(
                            point(px(16.0), center),
                            point(px(140.0), boundary),
                            grid.tangent_length,
                            0,
                            1,
                        );
                        let mut segments = Segments::new();
                        curve.append(&mut segments, grid, true);
                        let last = segments.last().unwrap().1.center;
                        let touches = (last.y - boundary).abs() < px(0.001);
                        assert_eq!(
                            touches,
                            inside % 130 < 80,
                            "row {row}, top {top}, end {boundary:?}, scale {scale}"
                        );
                    }
                }
            }
        }
    }

    #[test]
    fn uneven_curve_samples_do_not_skip_or_connect_dashes() {
        let sections = [0.0, 3.0, 6.0, 6.0, 12.0, 22.0, 26.0, 62.0, 65.0].map(|x| Section {
            center: point(px(x), px(0.0)),
            offset: point(px(0.0), px(2.0)),
        });
        let grid = GraphGrid::for_scale(1.0, crate::ui_scale::UiScale::from_percent(100));
        let mut segments = Segments::new();
        append_dashes(&mut segments, sections, 65.0);
        let path = stroke_path(sections[0].center, grid, &segments);
        let mut ranges = [(f32::INFINITY, f32::NEG_INFINITY); 5];
        let (triangles, remainder) = path.vertices.as_chunks::<3>();
        assert!(remainder.is_empty());
        for triangle in triangles {
            let dash = (f32::from(triangle[0].xy_position.x) / 13.0) as usize;
            for vertex in triangle {
                let x = f32::from(vertex.xy_position.x);
                assert_eq!((x / 13.0) as usize, dash);
                ranges[dash].0 = ranges[dash].0.min(x);
                ranges[dash].1 = ranges[dash].1.max(x);
            }
        }
        for (dash, (start, end)) in ranges.into_iter().enumerate() {
            assert!((start - 13.0 * dash as f32).abs() < 0.001);
            assert!((end - start - 8.0).abs() < 0.001);
        }
    }

    #[test]
    fn wide_bends_leave_room_for_the_stroke_at_the_vertical_join() {
        let start = point(px(0.0), px(20.0));
        for width in [94.0, 155.0, 364.0] {
            for rank in 0..4 {
                let end = point(px(width), px(0.0));
                let curve = Curve::new(start, end, px(6.0), rank, 4);
                let tangent = f32::from(curve.end.y - curve.far.y);
                let radius = 9.0 * tangent * tangent / (4.0 * width);
                assert!(radius >= 2.0 - 0.001, "width={width}, radius={radius}");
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
    fn a_four_way_fan_keeps_the_two_middle_turns_distinct() {
        let node = point(px(0.0), px(0.0));
        let grid = GraphGrid::for_scale(1.0, crate::ui_scale::UiScale::from_percent(110));
        let turns = [93.0, 155.0, 171.0, 217.0]
            .into_iter()
            .enumerate()
            .map(|(rank, x)| Curve::new(node, point(px(x), px(20.0)), px(6.6), rank, 4))
            .collect::<Vec<_>>();
        for pair in turns.windows(2) {
            for x in 40..(f32::from(pair[0].end.x) as i32) {
                let at = px(x as f32);
                let gap = pair[0].crossing(at).unwrap() - pair[1].crossing(at).unwrap();
                assert!(gap >= px(2.5), "gap {gap:?} at {x}");
            }
        }
        let mut segments = Segments::new();
        for turn in turns {
            turn.append(&mut segments, grid, false);
        }
        assert!(!segments.spilled());
        let path = stroke_path(node, grid, &segments);
        assert!(
            path.vertices.len() <= 600,
            "vertices {}",
            path.vertices.len()
        );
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

use super::{DiffChangeSide, DiffChangeSides, Guide, MapView, Section};
use gpui::{Bounds, PaintQuad, Pixels, Rgba, point, px, size};

fn rect(x: Pixels, y: Pixels, width: f32, height: f32, color: Rgba) -> PaintQuad {
    PaintQuad::new(Bounds::new(point(x, y), size(px(width), px(height)))).background(color)
}

impl<V: MapView> Guide<'_, V> {
    pub(super) fn ticks(&self, mut emit: impl FnMut(Pixels, DiffChangeSides)) {
        let map = self.projection;
        let mut pending: Option<(Pixels, DiffChangeSides)> = None;
        for ix in self.view.map_sections(map.start, map.end()) {
            let Section { body, edits, .. } = self.view.map_section(ix);
            let first = edits.partition_point(|edit| edit.bottom <= map.start - body);
            for edit in &edits[first..] {
                if edit.top >= map.end() - body {
                    break;
                }
                let tick = map.tick(map.y(body + edit.top));
                if let Some((previous, sides)) = pending {
                    if tick == previous {
                        pending = Some((previous, sides.union(edit.sides)));
                        continue;
                    }
                    emit(previous, sides);
                }
                pending = Some((tick, edit.sides));
            }
        }
        if let Some((y, sides)) = pending {
            emit(y, sides);
        }
    }

    pub(super) fn paint(&self, mut draw: impl FnMut(PaintQuad)) {
        let map = self.projection;
        let theme = self.view.map_theme();
        let colors = theme.colors;
        let x = map.bounds.center().x;
        draw(PaintQuad::new(map.bounds).background(colors.surface.panel));
        let mut divider = colors.foreground.primary;
        divider.alpha = 0.22;
        let boundaries = self.view.map_sections(map.start, map.end());
        let mut previous = map.track.top() - px(4.);
        for ix in boundaries {
            let section = self.view.map_section(ix);
            let Some(boundary) = section.boundary else {
                continue;
            };
            if let Some(side) = section.block {
                let top = map.y(section.body.max(map.start));
                let bottom = map.y(boundary.min(map.end()));
                if bottom > top {
                    let mut color = match side {
                        DiffChangeSide::Added => colors.diff.added.foreground,
                        DiffChangeSide::Removed => colors.diff.removed.foreground,
                    };
                    color.alpha = 0.3;
                    draw(rect(x - px(6.), top, 12., (bottom - top).into(), color));
                }
            }
            if boundary > map.end() {
                break;
            }
            let y = map.y(boundary).min(map.track.bottom() - px(1.));
            if y - previous >= px(4.) {
                draw(rect(x - px(9.), y, 18., 1., divider));
                previous = y;
            }
        }

        let mut outline = colors.foreground.primary;
        outline.alpha = if theme.is_dark { 0.6 } else { 0.5 };
        let mut shade = outline;
        shade.alpha = if theme.is_dark { 0.1 } else { 0.07 };
        draw(
            PaintQuad::new(map.frame(self.top))
                .background(shade)
                .border_widths(1.)
                .border_color(outline),
        );

        let mut added = colors.diff.added.foreground;
        let mut removed = colors.diff.removed.foreground;
        added.alpha = 0.85;
        removed.alpha = 0.85;
        self.ticks(|y, sides| {
            let left = if sides.removed { removed } else { added };
            let right = if sides.added { added } else { removed };
            draw(rect(x - px(6.), y - px(1.), 6., 2., left));
            draw(rect(x, y - px(1.), 6., 2., right));
        });

        let total = self.total;
        for (below, continues) in [(false, map.start > px(0.)), (true, map.end() < total)] {
            if !continues {
                continue;
            }
            let cy = map.edge(below);
            let mut arrow = colors.foreground.primary;
            arrow.alpha = 0.3;
            let edit = self.edge_edit(below);
            let center = if edit.is_some() { x - px(4.) } else { x };
            for step in -2i32..=2 {
                let dy = (step.abs() - 1) as f32 * if below { -1. } else { 1. };
                draw(rect(
                    center + px(step as f32) - px(1.),
                    cy + px(dy),
                    2.,
                    1.,
                    arrow,
                ));
            }
            if let Some(edit) = edit {
                let color = match (edit.sides.added, edit.sides.removed) {
                    (true, false) => added,
                    (false, true) => removed,
                    _ => colors.accent.foreground,
                };
                draw(rect(x + px(2.5), cy - px(2.5), 5., 5., color).corner_radii(px(2.5)));
            }
        }
    }
}

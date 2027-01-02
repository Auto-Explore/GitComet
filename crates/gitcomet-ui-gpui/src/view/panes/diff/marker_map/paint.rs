use super::{DiffChangeSide, Guide, MapView, Tick, Tone};
use crate::theme::AppTheme;
use gpui::{Bounds, PaintQuad, Pixels, Rgba, point, px, size};

fn rect(x: Pixels, y: Pixels, width: f32, height: f32, color: Rgba) -> PaintQuad {
    PaintQuad::new(Bounds::new(point(x, y), size(px(width), px(height)))).background(color)
}

struct Palette {
    theme: AppTheme,
    added: Rgba,
    removed: Rgba,
    accent: Rgba,
}

impl Palette {
    fn new(theme: AppTheme) -> Self {
        let colors = theme.colors;
        let tint = |mut color: Rgba, alpha| {
            color.alpha = alpha;
            color
        };
        Self {
            theme,
            added: tint(colors.diff.added.foreground, 0.85),
            removed: tint(colors.diff.removed.foreground, 0.85),
            accent: colors.accent.foreground,
        }
    }

    fn halves(&self, tick: Tick) -> (Rgba, Rgba) {
        match tick {
            Tick::Source(sides) => (
                if sides.removed {
                    self.removed
                } else {
                    self.added
                },
                if sides.added {
                    self.added
                } else {
                    self.removed
                },
            ),
            // The colours of the rows themselves.
            Tick::Merge(tone) => (tone.line(self.theme), tone.line(self.theme)),
        }
    }

    fn dot(&self, tick: Tick) -> Rgba {
        let (left, right) = self.halves(tick);
        if left == right { left } else { self.accent }
    }
}

impl<V: MapView> Guide<'_, V> {
    pub(super) fn ticks(&self, mut emit: impl FnMut(Pixels, Tick)) {
        let map = self.projection;
        let mut pending: Option<(Pixels, Tick)> = None;
        for ix in self.view.map_sections(map.start, map.end()) {
            let section = self.view.map_section(ix);
            for (_, edit, color) in section.visible(map.start, map.end()) {
                let tick = map.tick(map.y(section.body + edit.top));
                if let Some((previous, mark)) = pending {
                    if tick == previous {
                        pending = Some((previous, mark.combine(color)));
                        continue;
                    }
                    emit(previous, mark);
                }
                pending = Some((tick, color));
            }
        }
        if let Some((y, mark)) = pending {
            emit(y, mark);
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

        let palette = Palette::new(theme);
        self.ticks(|y, mark| {
            let (left, right) = palette.halves(mark);
            if mark == Tick::Merge(Tone::Conflict) {
                draw(rect(x - px(7.), y - px(1.5), 14., 3., left));
            } else {
                draw(rect(x - px(6.), y - px(1.), 6., 2., left));
                draw(rect(x, y - px(1.), 6., 2., right));
            }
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
            if let Some((_, edit)) = edit {
                let color = palette.dot(edit.tick());
                draw(rect(x + px(2.5), cy - px(2.5), 5., 5., color).corner_radii(px(2.5)));
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn every_tone_of_a_merge_has_a_mark_of_its_own() {
        for theme in [AppTheme::gitcomet_dark(), AppTheme::gitcomet_light()] {
            let palette = Palette::new(theme);
            let mut dots = Tone::ALL.map(|tone| {
                let dot = palette.dot(Tick::Merge(tone));
                assert!(dot.alpha > 0.);
                [dot.red, dot.green, dot.blue].map(f32::to_bits)
            });
            dots.sort_unstable();
            assert!(dots.windows(2).all(|pair| pair[0] != pair[1]));
        }
    }
}

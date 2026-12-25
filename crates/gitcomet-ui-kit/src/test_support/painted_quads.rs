//! What a test sees of the quads a window painted.

use gpui::{Bounds, Edges, Quad, ScaledPixels, Window};

/// The quads of the last frame, in drawing order, as they were painted.
///
/// GPUI draws a quad with a border or round corners as its interior and up to
/// four strips around it, each clipped to its part, and
/// [`Window::painted_quads`] returns those parts.
pub fn painted_quads(window: &Window) -> Vec<Quad> {
    let mut whole: Vec<Parts> = Vec::new();
    for part in window.painted_quads() {
        match whole.iter_mut().rev().find(|quad| quad.lacks(&part)) {
            Some(quad) => quad.0.push(part),
            None => whole.push(Parts(vec![part])),
        }
    }
    whole.into_iter().map(Parts::join).collect()
}

/// The parts of one quad, which share its bounds and tile them.
struct Parts(Vec<Quad>);

impl Parts {
    fn lacks(&self, part: &Quad) -> bool {
        let visible = |quad: &Quad| quad.content_mask.bounds.intersect(&quad.bounds);
        self.0.iter().all(|known| {
            known.bounds == part.bounds
                && known.border_color == part.border_color
                && known.border_style == part.border_style
                && visible(known).intersect(&visible(part)).is_empty()
        })
    }

    fn join(self) -> Quad {
        let mask = self.0[1..]
            .iter()
            .fold(self.0[0].content_mask.bounds, |mask, part| {
                mask.union(&part.content_mask.bounds)
            });
        // The strips of a border that is not plain are the whole quad, clipped.
        let whole = self
            .0
            .iter()
            .find(|part| {
                part.border_widths != Edges::default() || part.corner_radii != Default::default()
            })
            .cloned();
        let mut quad = whole.unwrap_or_else(|| self.join_plain_border());
        quad.content_mask.bounds = mask;
        quad
    }

    /// The strips of a plain border are filled with its color.
    fn join_plain_border(self) -> Quad {
        let border = self.0[0].border_color;
        let is_strip = |part: &Quad| {
            !border.is_transparent()
                && part.background == border.into()
                && part.content_mask.bounds.intersect(&part.bounds) != part.bounds
        };
        let mut widths = Edges::default();
        for part in self.0.iter().filter(|part| is_strip(part)) {
            add_strip(&mut widths, part.content_mask.bounds, part.bounds);
        }
        let interior = self.0.iter().find(|part| !is_strip(part));
        let mut quad = interior.unwrap_or(&self.0[0]).clone();
        if interior.is_none() {
            quad.background = gpui::transparent_black().into();
        }
        quad.border_widths = widths;
        quad
    }
}

/// The strips above and below reach from side to side.
fn add_strip(
    widths: &mut Edges<ScaledPixels>,
    strip: Bounds<ScaledPixels>,
    quad: Bounds<ScaledPixels>,
) {
    if strip.size.width == quad.size.width {
        if strip.top() == quad.top() {
            widths.top = strip.size.height;
        } else {
            widths.bottom = strip.size.height;
        }
    } else if strip.left() == quad.left() {
        widths.left = strip.size.width;
    } else {
        widths.right = strip.size.width;
    }
}

//! Geometry shared by hover cards anchored to a history row.
use gpui::{Anchor, Bounds, Pixels, Point, Size, point, px};

#[derive(Clone, Copy, Debug)]
pub(super) struct HoverLayout {
    pub(super) anchor: Point<Pixels>,
    pub(super) anchor_corner: Anchor,
    pub(super) panel_w: Pixels,
    pub(super) max_panel_h: Pixels,
}

/// Prefer below on a tie, including when both sides fit a full card.
pub(super) fn place(
    source: Bounds<Pixels>,
    source_pointer_x: Pixels,
    window_size: Size<Pixels>,
    preferred: Size<Pixels>,
    pointer_inset: Pixels,
    gap: Pixels,
    margin: Pixels,
) -> HoverLayout {
    let horizontal_margin = margin.min(window_size.width * 0.5);
    let min_x = horizontal_margin;
    let max_right = (window_size.width - horizontal_margin).max(min_x);
    let available_w = (max_right - min_x).max(px(0.0));
    let panel_w = preferred.width.min(available_w);
    let max_x = (max_right - panel_w).max(min_x);
    let pointer_inset = pointer_inset.min(panel_w * 0.5).max(px(0.0));

    let mut preferred_x = source.left();
    if source_pointer_x < preferred_x + pointer_inset {
        preferred_x = source_pointer_x - pointer_inset;
    } else if source_pointer_x > preferred_x + panel_w - pointer_inset {
        preferred_x = source_pointer_x - panel_w + pointer_inset;
    }
    let anchor_x = preferred_x.max(min_x).min(max_x);

    let vertical_margin = margin.min(window_size.height * 0.5);
    let min_y = vertical_margin;
    let max_y = (window_size.height - vertical_margin).max(min_y);
    let below_anchor_y = (source.bottom() + gap).max(min_y).min(max_y);
    let above_anchor_y = (source.top() - gap).max(min_y).min(max_y);
    let below_h = preferred.height.min((max_y - below_anchor_y).max(px(0.0)));
    let above_h = preferred.height.min((above_anchor_y - min_y).max(px(0.0)));

    if above_h > below_h {
        HoverLayout {
            anchor: point(anchor_x, above_anchor_y),
            anchor_corner: Anchor::BottomLeft,
            panel_w,
            max_panel_h: above_h,
        }
    } else {
        HoverLayout {
            anchor: point(anchor_x, below_anchor_y),
            anchor_corner: Anchor::TopLeft,
            panel_w,
            max_panel_h: below_h,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::{Anchor, Bounds, place, point, px};
    use gpui::size;

    #[test]
    fn small_viewports_and_outside_pointers_keep_the_card_inside() {
        for (w, h) in [(0., 0.), (1., 9.), (16., 16.), (18., 19.), (300., 180.)] {
            for x in [-20., 0., w, w + 20.] {
                let card = place(
                    Bounds::new(point(px(23.), px(-90.)), size(px(30.), px(10.))),
                    px(x),
                    size(px(w), px(h)),
                    size(px(160.), px(120.)),
                    px(16.),
                    px(4.),
                    px(8.),
                );
                assert!(card.panel_w >= px(0.) && card.max_panel_h >= px(0.));
                assert!(card.anchor.x >= px(0.) && card.anchor.x + card.panel_w <= px(w));
                assert_eq!(card.anchor_corner, Anchor::TopLeft);
                assert!(card.anchor.y >= px(0.) && card.anchor.y + card.max_panel_h <= px(h));
            }
        }
    }

    #[test]
    fn equal_space_prefers_below_and_preserves_the_gap() {
        let row = Bounds::new(point(px(20.), px(90.)), size(px(100.), px(20.)));
        let card = place(
            row,
            px(30.),
            size(px(250.), px(200.)),
            size(px(100.), px(300.)),
            px(16.),
            px(4.),
            px(8.),
        );
        assert_eq!(card.anchor_corner, Anchor::TopLeft);
        assert_eq!(card.anchor, point(px(14.), px(114.)));
        assert_eq!(card.max_panel_h, px(78.));
    }
}

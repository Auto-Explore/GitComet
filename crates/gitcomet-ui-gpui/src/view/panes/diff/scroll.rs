//! Reveals, paging and restores of the diff list's columns (`diff_scroll` and
//! `diff_split_right_scroll`), so a host that owns the vertical scroll can take
//! them over. `render_guards` lists every other use of the two handles and why.

use super::*;

/// The share of the list's height that PageUp and PageDown move.
const PAGE_FRACTION: f32 = 0.9;

/// Which of the list's columns a reveal moves.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub(in crate::view) enum RevealColumns {
    /// The primary column; a split's other column follows by scroll sync.
    Primary,
    /// Both columns of a split diff.
    Both,
}

impl DiffRenderer {
    /// Scrolls list row `row` into view.
    pub(in crate::view) fn reveal_diff_list_row(
        &self,
        row: usize,
        strategy: gpui::ScrollStrategy,
        columns: RevealColumns,
    ) {
        self.diff_scroll.scroll_to_item_strict(row, strategy);
        if columns == RevealColumns::Both && self.diff_view == DiffViewMode::Split {
            self.diff_split_right_scroll
                .scroll_to_item_strict(row, strategy);
        }
    }

    /// The primary column's offset.
    pub(in crate::view) fn diff_list_offset(&self) -> Point<Pixels> {
        self.diff_scroll.0.borrow().base_handle.offset()
    }

    /// Puts both columns at `offset`.
    pub(in crate::view) fn restore_diff_list_offset(&self, offset: Point<Pixels>) {
        for handle in [&self.diff_scroll, &self.diff_split_right_scroll] {
            handle.0.borrow().base_handle.set_offset(offset);
        }
    }

    /// Moves both columns a page up or down; each keeps its sideways offset.
    pub(in crate::view) fn page_diff_list(&self, up: bool) {
        let primary = self.diff_scroll.0.borrow().base_handle.clone();
        let y = paged_offset_y(&primary, up);
        for handle in [&self.diff_scroll, &self.diff_split_right_scroll] {
            let scroll = handle.0.borrow().base_handle.clone();
            scroll.set_offset(point(scroll.offset().x, y));
        }
    }
}

/// `scroll`'s vertical offset one page up or down, kept in range.
pub(super) fn paged_offset_y(scroll: &ScrollHandle, up: bool) -> Pixels {
    let direction = if up { 1.0 } else { -1.0 };
    (scroll.offset().y + scroll.bounds().size.height * PAGE_FRACTION * direction)
        .max(-scroll.max_offset().y)
        .min(px(0.0))
}

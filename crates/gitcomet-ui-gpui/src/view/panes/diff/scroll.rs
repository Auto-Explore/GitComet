//! Reveals, paging and restores of the diff list's columns (`diff_scroll` and
//! `diff_split_right_scroll`), so a host that owns the vertical scroll can take
//! them over. `render_guards` lists every other use of the two handles and why.

use super::helpers::state::DiffHorizontalScrollColumn;
use super::{DiffRenderer, DiffViewMode};
use gpui::{Pixels, Point, ScrollHandle, UniformListScrollHandle, point, px};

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

/// A vertical move a stream section leaves to the stream that scrolls it.
#[derive(Clone, Copy, Debug, PartialEq)]
pub(in crate::view) enum StreamScrollRequest {
    Reveal {
        row: usize,
        strategy: gpui::ScrollStrategy,
    },
    Page {
        up: bool,
    },
}

impl DiffRenderer {
    pub(super) fn diff_list_handles(&self) -> [&UniformListScrollHandle; 2] {
        [&self.diff_scroll, &self.diff_split_right_scroll]
    }

    pub(super) fn diff_column_scroll(
        &self,
        column: DiffHorizontalScrollColumn,
    ) -> &UniformListScrollHandle {
        self.diff_list_handles()[column.index()]
    }

    /// The move this section asked its stream for since the stream last took one.
    pub(in crate::view) fn take_stream_scroll_request(&mut self) -> Option<StreamScrollRequest> {
        self.stream.scroll_request.take()
    }

    /// Scrolls list row `row` into view.
    pub(in crate::view) fn reveal_diff_list_row(
        &mut self,
        row: usize,
        strategy: gpui::ScrollStrategy,
        columns: RevealColumns,
    ) {
        self.cancel_history_viewport();
        if self.is_stream_section() {
            self.stream.scroll_request = Some(StreamScrollRequest::Reveal { row, strategy });
            return;
        }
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

    /// Puts both columns at `offset`. A stream section keeps no offset of its
    /// own: the stream anchors its position.
    pub(in crate::view) fn restore_diff_list_offset(&self, offset: Point<Pixels>) {
        if self.is_stream_section() {
            return;
        }
        for handle in self.diff_list_handles() {
            handle.0.borrow().base_handle.set_offset(offset);
        }
    }

    /// Moves both columns a page up or down; each keeps its sideways offset.
    pub(in crate::view) fn page_diff_list(&mut self, up: bool) {
        self.cancel_history_viewport();
        if self.is_stream_section() {
            self.stream.scroll_request = Some(StreamScrollRequest::Page { up });
            return;
        }
        let primary = self.diff_scroll.0.borrow().base_handle.clone();
        let y = paged_offset_y(&primary, up);
        for handle in self.diff_list_handles() {
            let scroll = handle.0.borrow().base_handle.clone();
            scroll.set_offset(point(scroll.offset().x, y));
        }
    }
}

/// `scroll`'s vertical offset one page up or down, kept in range.
pub(super) fn paged_offset_y(scroll: &ScrollHandle, up: bool) -> Pixels {
    page_destination(scroll, up)
        .max(-scroll.max_offset().y)
        .min(px(0.0))
}

pub(super) fn page_destination(scroll: &ScrollHandle, up: bool) -> Pixels {
    let direction = if up { 1.0 } else { -1.0 };
    scroll.offset().y + scroll.bounds().size.height * PAGE_FRACTION * direction
}

mod merge;

use super::super::helpers::state::{DiffFocusedChangeBlock, DiffHorizontalScrollColumn};
use super::super::scroll::RevealColumns;
use super::super::{ConflictResolverViewMode, DiffRenderer, DiffViewMode, ThreeWayColumn};
use super::{EditIndex, EditSpan, Layout, MapView, MarkerMap, MergeIndex, Section};
use crate::kit::{MINIMAP_COLUMN_WIDTH_PX, Scrollbar, ScrollbarAxis};
use crate::theme::AppTheme;
use crate::view::{markdown_preview::MarkdownPreviewDiff, rows::MarkdownDocumentContext};
use gpui::{
    App, Context, Pixels, ScrollHandle, ScrollStrategy, UniformListScrollHandle, Window, px,
};
use std::rc::Rc;

#[derive(Clone, Copy, PartialEq)]
enum Surface {
    Text(DiffViewMode, bool),
    Markdown(DiffViewMode, u32),
    Merge(ConflictResolverViewMode, bool),
    Compare,
}

#[derive(Clone, Copy)]
pub(in crate::view::panes::diff) enum Lane {
    Source(DiffHorizontalScrollColumn),
    Merge(ThreeWayColumn),
}

pub(in crate::view::panes::diff) struct PaneMaps {
    surface: Surface,
    revision: u64,
    drawn: bool,
    index: EditIndex,
    merge: MergeIndex,
    drivers: [Option<Rc<MarkerMap<DiffRenderer>>>; 3],
}

impl PaneMaps {
    fn new(surface: Surface, cx: &Context<DiffRenderer>) -> Self {
        let lanes = match surface {
            Surface::Merge(mode, synced) => [
                Some(Lane::Merge(ThreeWayColumn::Base)),
                (!synced && mode == ConflictResolverViewMode::ThreeWay)
                    .then_some(Lane::Merge(ThreeWayColumn::Ours)),
                (!synced).then_some(Lane::Merge(ThreeWayColumn::Theirs)),
            ],
            _ => [
                Some(Lane::Source(DiffHorizontalScrollColumn::Primary)),
                matches!(surface, Surface::Text(DiffViewMode::Split, false))
                    .then_some(Lane::Source(DiffHorizontalScrollColumn::SplitRight)),
                None,
            ],
        };
        Self {
            surface,
            revision: 0,
            drawn: false,
            index: EditIndex::default(),
            merge: MergeIndex::default(),
            drivers: lanes
                .map(|lane| lane.map(|lane| Rc::new(MarkerMap::new(cx.weak_entity(), lane)))),
        }
    }

    fn reset(&self) {
        for driver in self.drivers.iter().flatten() {
            driver.reset();
        }
    }
}

impl DiffRenderer {
    #[cfg(test)]
    pub(in crate::view) fn marker_spans(&self) -> Option<&[EditSpan]> {
        self.marker_maps
            .as_ref()
            .map(|maps| maps.index.spans.as_slice())
    }

    #[cfg(test)]
    pub(in crate::view) fn assert_source_map_allocations(&self) {
        let maps = self.marker_maps.as_ref().unwrap();
        let Some(Layout::Source { pitch, .. }) = maps.index.layout else {
            panic!()
        };
        let mut probe = EditIndex::default();
        assert!(probe.measure_source(self, pitch));
        assert_eq!(maps.index.spans, probe.spans);
        for map in maps.drivers.iter().flatten() {
            map.assert_allocations(self, |_| assert!(!probe.measure_source(self, pitch)));
        }
    }

    pub(in crate::view::panes::diff) fn clear_marker_map(&mut self) {
        if let Some(maps) = self.marker_maps.take() {
            maps.reset();
            if let Surface::Markdown(view, _) = maps.surface {
                self.diff_markdown.layout(view).clear_change_offsets();
            }
        }
    }

    pub(in crate::view) fn finish_marker_frame(&mut self) {
        if let Some(maps) = &mut self.marker_maps
            && !std::mem::take(&mut maps.drawn)
        {
            self.clear_marker_map();
        }
    }

    pub(in crate::view::panes::diff) fn invalidate_marker_rows(&mut self) {
        if let Some(maps) = &mut self.marker_maps {
            maps.index.clear();
        }
    }

    pub(in crate::view) fn prepare_text_map(&mut self, cx: &mut Context<Self>) {
        let surface = Surface::Text(self.diff_view, self.diff_scroll_sync.includes_vertical());
        self.prepare_pane_maps(surface, self.diff_visible_cache_len > 0, cx);
    }

    fn prepare_pane_maps(&mut self, surface: Surface, eligible: bool, cx: &Context<Self>) {
        if !eligible
            || self.is_stream_section()
            || (matches!(surface, Surface::Text(..) | Surface::Markdown(..))
                && self.one_sided_layout())
            || !crate::session_ui::show_marker_map(cx)
        {
            self.clear_marker_map();
            return;
        }
        if self
            .marker_maps
            .as_ref()
            .is_none_or(|maps| maps.surface != surface)
        {
            self.clear_marker_map();
            self.marker_maps = Some(Box::new(PaneMaps::new(surface, cx)));
        }
    }

    pub(in crate::view) fn measure_text_map(&mut self, window: &Window, cx: &App) {
        let Some(mut maps) = self.marker_maps.take() else {
            return;
        };
        let pitch = self.diff_list_built.pitch().expect("laid out text rows");
        if maps.index.measure_source(self, pitch) {
            maps.reset();
            maps.revision = maps.revision.wrapping_add(1);
        }
        self.advance_marker_maps(maps, window, cx);
    }

    pub(in crate::view) fn markdown_map_scrollbar(
        &mut self,
        scale: u32,
        cx: &Context<Self>,
    ) -> (ScrollHandle, Pixels, Option<Scrollbar>) {
        if let Some(stream) = self.stream_scroll() {
            return (stream.clone(), px(0.), None);
        }
        self.prepare_pane_maps(Surface::Markdown(self.diff_view, scale), true, cx);
        let scroll = self.map_handle(Lane::Source(DiffHorizontalScrollColumn::Primary));
        let gutter = Scrollbar::visible_gutter(scroll.clone(), ScrollbarAxis::Vertical);
        let shown = self.marker_maps.is_some() && gutter > px(0.);
        let id = "diff_markdown_preview_scrollbar";
        let bar = Scrollbar::new(id, scroll.clone()).always_visible();
        (
            scroll,
            self.lane_gutter(0, shown, gutter),
            Some(self.attach_marker_map(bar, id, 0, shown)),
        )
    }

    pub(in crate::view) fn measure_markdown_map(
        &mut self,
        diff: &MarkdownPreviewDiff,
        context: &MarkdownDocumentContext,
        edge: Pixels,
        window: &Window,
        cx: &App,
    ) {
        let Some(mut maps) = self.marker_maps.take() else {
            return;
        };
        if !maps.index.reuse_markdown(self, true, true) {
            maps.reset();
            maps.index.clear();
            context.record_changes(
                diff,
                self.diff_view == DiffViewMode::Split,
                edge,
                &mut |top, bottom, row, flags| {
                    maps.index.record_markdown(top, bottom, row, flags);
                },
            );
            maps.index.layout = Some(Layout::Markdown {
                revision: self.markdown_edit_layout(),
                indexed: true,
            });
            maps.revision = maps.revision.wrapping_add(1);
        }
        self.advance_marker_maps(maps, window, cx);
    }

    fn advance_marker_maps(&mut self, mut maps: Box<PaneMaps>, window: &Window, cx: &App) {
        maps.drawn = true;
        self.marker_maps = Some(maps);
        if let Some(maps) = &self.marker_maps {
            for driver in maps.drivers.iter().flatten() {
                driver.autoscroll(self, window, cx);
            }
        }
    }

    fn text_map_shown(&self, handle: &UniformListScrollHandle) -> bool {
        self.marker_maps
            .as_ref()
            .is_some_and(|maps| matches!(maps.surface, Surface::Text(..)))
            && handle.0.borrow().last_item_size.is_some()
            && handle.0.borrow().base_handle.max_offset().y > px(0.)
    }

    pub(in crate::view) fn diff_vertical_scrollbar_gutter_for_column(
        &self,
        column: DiffHorizontalScrollColumn,
    ) -> Pixels {
        let shown = self.text_map_shown(self.diff_column_scroll(column));
        self.lane_gutter(
            column.index(),
            shown,
            Scrollbar::gutter(ScrollbarAxis::Vertical),
        )
    }

    pub(in crate::view) fn text_scrollbar(
        &self,
        id: &'static str,
        column: DiffHorizontalScrollColumn,
    ) -> Scrollbar {
        let handle = self.diff_column_scroll(column);
        let bar = Scrollbar::new(id, handle.clone()).always_visible();
        self.attach_marker_map(bar, id, column.index(), self.text_map_shown(handle))
    }

    /// Lane `slot`'s map when `shown`; outside the stream it takes the
    /// scrollbar's place.
    fn lane_map(&self, slot: usize, shown: bool) -> Option<&Rc<MarkerMap<DiffRenderer>>> {
        self.marker_maps
            .as_ref()
            .filter(|_| shown)
            .and_then(|maps| maps.drivers[slot].as_ref())
    }

    fn lane_gutter(&self, slot: usize, shown: bool, scrollbar: Pixels) -> Pixels {
        if self.lane_map(slot, shown).is_some() {
            px(MINIMAP_COLUMN_WIDTH_PX)
        } else {
            scrollbar
        }
    }

    fn attach_marker_map(
        &self,
        mut bar: Scrollbar,
        _id: &'static str,
        slot: usize,
        shown: bool,
    ) -> Scrollbar {
        if let Some(map) = self.lane_map(slot, shown) {
            bar = bar
                .minimap_instead_of_track(px(MINIMAP_COLUMN_WIDTH_PX), map.clone())
                .focus_on_press(self.diff_panel_focus_handle.clone());
        }
        #[cfg(test)]
        let bar = bar.debug_selector(_id);
        bar
    }

    pub(in crate::view::panes::diff) fn focus_map_edit(&mut self, edit: EditSpan) -> usize {
        let (rows, sides) = edit.source();
        let anchor = self.diff_visual_ix_for_source_visible_ix(edit.first);
        self.clear_diff_text_selection();
        self.diff_selection_range = None;
        self.diff_selection_anchor = Some(anchor);
        self.diff_focused_change_block =
            (!self.is_markdown_preview_active()).then(|| DiffFocusedChangeBlock {
                anchor,
                rows,
                sides,
                layout: self.diff_visible_layout_key(),
            });
        anchor
    }
}

impl MapView for DiffRenderer {
    type Lane = Lane;

    fn map_handle(&self, lane: Self::Lane) -> ScrollHandle {
        let handle = match lane {
            Lane::Source(column) => self.diff_column_scroll(column),
            Lane::Merge(column) => self.merge_map_scroll(column),
        };
        handle.0.borrow().base_handle.clone()
    }

    fn map_theme(&self) -> AppTheme {
        self.theme
    }

    fn map_len(&self) -> usize {
        usize::from(self.marker_maps.is_some())
    }

    fn map_section(&self, _: usize) -> Section<'_> {
        let maps = self.marker_maps.as_ref().unwrap();
        Section {
            revision: maps.revision,
            body: px(0.),
            boundary: None,
            block: None,
            edits: &maps.index.spans,
            merge: Some(&maps.merge),
        }
    }

    fn map_pressed(&mut self) {
        self.diff_autoscroll_pending = false;
        self.diff_wrap_pending_scroll = None;
        self.markdown_interaction.reveal.clear();
    }

    fn map_jump(&mut self, _: usize, edit: EditSpan, cx: &mut Context<Self>) {
        if let Some(maps) = &self.marker_maps {
            match maps.surface {
                Surface::Compare => {
                    self.reveal_diff_list_row(
                        edit.first,
                        ScrollStrategy::Center,
                        RevealColumns::Primary,
                    );
                    cx.notify();
                    return;
                }
                Surface::Merge(..) => return self.jump_merge_marker(edit, cx),
                _ => {}
            }
        }
        self.diff_stage_advance = None;
        let anchor = self.focus_map_edit(edit);
        self.scroll_diff_to_item_strict(anchor, ScrollStrategy::Center);
        cx.notify();
    }
}

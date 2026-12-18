use super::super::helpers::state::{DiffFocusedChangeBlock, DiffHorizontalScrollColumn};
use super::super::{DiffRenderer, DiffViewMode};
use super::{EditIndex, EditSpan, MapView, MarkerMap, Section};
use crate::kit::{MINIMAP_COLUMN_WIDTH_PX, Scrollbar};
use crate::theme::AppTheme;
use gpui::{
    App, Context, Pixels, ScrollHandle, ScrollStrategy, UniformListScrollHandle, Window, px,
};
use std::rc::Rc;

#[derive(Clone, Copy, PartialEq)]
enum Surface {
    Text(DiffViewMode, bool),
}

pub(in crate::view::panes::diff) struct PaneMaps {
    surface: Surface,
    revision: u64,
    drawn: bool,
    index: EditIndex,
    drivers: [Option<Rc<MarkerMap<DiffRenderer>>>; 2],
}

impl PaneMaps {
    fn new(surface: Surface, cx: &Context<DiffRenderer>) -> Self {
        let map = |lane| Rc::new(MarkerMap::new(cx.weak_entity(), lane));
        let independent = matches!(surface, Surface::Text(DiffViewMode::Split, false));
        Self {
            surface,
            revision: 0,
            drawn: false,
            index: EditIndex::default(),
            drivers: [
                Some(map(DiffHorizontalScrollColumn::Primary)),
                independent.then(|| map(DiffHorizontalScrollColumn::SplitRight)),
            ],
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
        let Some(super::Layout::Source { pitch, .. }) = maps.index.layout else {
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
        if self.is_stream_section()
            || self.diff_visible_cache_len == 0
            || self.one_sided_layout()
            || !crate::session_ui::show_marker_map(cx)
        {
            self.clear_marker_map();
            return;
        }
        let surface = Surface::Text(self.diff_view, self.diff_scroll_sync.includes_vertical());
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
        maps.drawn = true;
        self.marker_maps = Some(maps);
        self.advance_marker_maps(window, cx);
    }

    fn advance_marker_maps(&self, window: &Window, cx: &App) {
        if let Some(maps) = &self.marker_maps {
            for driver in maps.drivers.iter().flatten() {
                driver.autoscroll(self, window, cx);
            }
        }
    }

    pub(in crate::view::panes::diff) fn text_map_width(
        &self,
        handle: &UniformListScrollHandle,
    ) -> Pixels {
        if self
            .marker_maps
            .as_ref()
            .is_some_and(|maps| matches!(maps.surface, Surface::Text(..)))
            && handle.0.borrow().last_item_size.is_some()
            && handle.0.borrow().base_handle.max_offset().y > px(0.)
        {
            px(MINIMAP_COLUMN_WIDTH_PX)
        } else {
            px(0.)
        }
    }

    fn text_map_scroll(&self, column: DiffHorizontalScrollColumn) -> &UniformListScrollHandle {
        match column {
            DiffHorizontalScrollColumn::Primary => &self.diff_scroll,
            DiffHorizontalScrollColumn::SplitRight => &self.diff_split_right_scroll,
        }
    }

    pub(in crate::view) fn text_scrollbar(
        &self,
        id: &'static str,
        column: DiffHorizontalScrollColumn,
    ) -> Scrollbar {
        let handle = self.text_map_scroll(column);
        let width = self.text_map_width(handle);
        let mut bar = Scrollbar::new(id, handle.clone()).always_visible();
        if width > px(0.)
            && let Some(maps) = &self.marker_maps
        {
            let slot = usize::from(column == DiffHorizontalScrollColumn::SplitRight);
            if let Some(map) = &maps.drivers[slot] {
                bar = bar
                    .minimap(width, map.clone())
                    .focus_on_press(self.diff_panel_focus_handle.clone());
            }
        }
        #[cfg(test)]
        let bar = bar.debug_selector(id);
        bar
    }

    pub(in crate::view::panes::diff) fn focus_map_edit(&mut self, edit: EditSpan) {
        let anchor = self.diff_visual_ix_for_source_visible_ix(edit.first);
        self.clear_diff_text_selection();
        self.diff_selection_range = None;
        self.diff_selection_anchor = Some(anchor);
        self.diff_focused_change_block = Some(DiffFocusedChangeBlock {
            anchor,
            rows: edit.first..edit.end,
            sides: edit.sides,
            layout: self.diff_visible_layout_key(),
        });
    }
}

impl MapView for DiffRenderer {
    type Lane = DiffHorizontalScrollColumn;

    fn map_handle(&self, lane: Self::Lane) -> ScrollHandle {
        self.text_map_scroll(lane).0.borrow().base_handle.clone()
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
        }
    }

    fn map_pressed(&mut self) {
        self.diff_autoscroll_pending = false;
        self.diff_wrap_pending_scroll = None;
    }

    fn map_jump(&mut self, _: usize, edit: EditSpan, cx: &mut Context<Self>) {
        self.diff_stage_advance = None;
        self.focus_map_edit(edit);
        self.scroll_diff_to_item_strict(
            self.diff_visual_ix_for_source_visible_ix(edit.first),
            ScrollStrategy::Center,
        );
        cx.notify();
    }
}

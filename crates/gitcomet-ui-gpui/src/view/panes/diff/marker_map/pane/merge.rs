use super::super::EditTarget;
use super::{
    DiffHorizontalScrollColumn, DiffRenderer, EditSpan, Layout, PaneMaps, Surface, ThreeWayColumn,
};
use crate::kit::{Scrollbar, ScrollbarAxis};
use crate::view::conflict_resolver::{
    self, ConflictResolverViewMode, MergeMarker, MergeMarkerKind,
};
use gpui::{Context, Pixels, UniformListScrollHandle, Window, px};

impl PaneMaps {
    fn measure_merge(&mut self, pane: &DiffRenderer, pitch: Pixels) -> bool {
        let state = &pane.conflict_resolver;
        let layout = Layout::Merge {
            projection: state.visible_projection_rev,
            source: state.source_hash,
            pitch,
        };
        if self.index.layout.as_ref() == Some(&layout) {
            return false;
        }
        self.index.clear();
        self.merge.clear();
        let mut record = |marker: MergeMarker| {
            self.merge
                .push(&mut self.index.spans, EditSpan::merge(marker, pitch));
        };
        if self.surface != Surface::Compare
            && (state.view_mode == ConflictResolverViewMode::ThreeWay
                || state.two_way_uses_aligned_rows())
        {
            conflict_resolver::visit_aligned_markers(
                &state.three_way_aligned,
                state.three_way_visible_projection(),
                &state.three_way_conflict_ranges[ThreeWayColumn::Ours],
                &state.marker_segments,
                &state.nav_targets,
                record,
            );
        } else if let Some(projection) = state.two_way_split_projection() {
            conflict_resolver::visit_split_markers(
                projection,
                &state.marker_segments,
                &state.nav_targets,
                &mut record,
            );
        }
        self.index.layout = Some(layout);
        true
    }
}

impl DiffRenderer {
    pub(in crate::view) fn prepare_merge_maps(
        &mut self,
        rows: usize,
        window: &Window,
        cx: &mut Context<Self>,
    ) {
        let surface = Surface::Merge(
            self.conflict_resolver.view_mode,
            self.diff_scroll_sync.includes_vertical(),
        );
        self.prepare_pane_maps(surface, rows != 0, cx);
        self.measure_merge_maps(rows, window, cx);
    }

    fn measure_merge_maps(&mut self, rows: usize, window: &Window, cx: &mut Context<Self>) {
        let Some(mut maps) = self.marker_maps.take() else {
            return;
        };
        let pitch = self
            .list_built_now(rows, window, cx)
            .pitch()
            .expect("laid out merge rows");
        if maps.measure_merge(self, pitch) {
            maps.reset();
            maps.revision = maps.revision.wrapping_add(1);
        }
        self.advance_marker_maps(maps, window, cx);
    }

    pub(in crate::view) fn merge_map_scroll(
        &self,
        column: ThreeWayColumn,
    ) -> &UniformListScrollHandle {
        match column {
            ThreeWayColumn::Base => &self.conflict_resolver_diff_scroll,
            ThreeWayColumn::Ours => &self.conflict_preview_ours_scroll,
            ThreeWayColumn::Theirs => &self.conflict_preview_theirs_scroll,
        }
    }

    fn merge_map_shown(&self, handle: &UniformListScrollHandle) -> bool {
        self.marker_maps
            .as_ref()
            .is_some_and(|maps| matches!(maps.surface, Surface::Merge(..) | Surface::Compare))
            && handle.0.borrow().base_handle.max_offset().y > px(0.)
    }

    pub(in crate::view) fn merge_scrollbar_gutter(&self, column: ThreeWayColumn) -> Pixels {
        let handle = self.merge_map_scroll(column);
        self.lane_gutter(
            column.side_index(),
            self.merge_map_shown(handle),
            Scrollbar::visible_gutter(handle.clone(), ScrollbarAxis::Vertical),
        )
    }

    pub(in crate::view) fn merge_scrollbar(
        &self,
        id: &'static str,
        column: ThreeWayColumn,
    ) -> Scrollbar {
        let handle = self.merge_map_scroll(column);
        let bar = Scrollbar::new(id, handle.clone()).always_visible();
        self.attach_marker_map(bar, id, column.side_index(), self.merge_map_shown(handle))
    }

    pub(in crate::view) fn conflict_compare_scrollbar(
        &mut self,
        two_sided: bool,
        window: &Window,
        cx: &mut Context<Self>,
    ) -> (Scrollbar, Pixels) {
        let rows = self.conflict_resolver.two_way_split_visible_len();
        self.prepare_pane_maps(Surface::Compare, two_sided && rows != 0, cx);
        self.measure_merge_maps(rows, window, cx);
        let handle = self.diff_column_scroll(DiffHorizontalScrollColumn::Primary);
        let shown = self.merge_map_shown(handle);
        let gutter = self.lane_gutter(
            0,
            shown,
            Scrollbar::visible_gutter(handle.clone(), ScrollbarAxis::Vertical),
        );
        let id = "conflict_compare_scrollbar";
        let bar = Scrollbar::new(id, handle.clone()).always_visible();
        (self.attach_marker_map(bar, id, 0, shown), gutter)
    }

    pub(super) fn jump_merge_marker(&mut self, edit: EditSpan, cx: &mut Context<Self>) {
        match edit.target {
            EditTarget::Navigation(index, kind) => {
                if !self.conflict_resolver.select_nav_target(index) {
                    return;
                }
                if matches!(
                    kind,
                    MergeMarkerKind::Resolved | MergeMarkerKind::Unresolved
                ) {
                    let target = &self.conflict_resolver.nav_targets[index];
                    self.reveal_conflict_output(target.display_conflict_index, Some(target), cx);
                }
            }
            EditTarget::Display(display, _) => {
                if !self.conflict_resolver.select_display_conflict(display) {
                    self.conflict_resolver.nav_anchor = None;
                    self.conflict_resolver.active_conflict = Some(display);
                }
                self.reveal_conflict_output(Some(display), None, cx);
            }
            EditTarget::Change(_) => {
                self.conflict_resolver.nav_anchor = None;
                self.conflict_resolver.active_conflict = None;
            }
            EditTarget::Source { .. } => unreachable!("expected a merge target"),
        }
        self.conflict_resolver_reveal_all_columns(edit.first);
        cx.notify();
    }

    #[cfg(test)]
    pub(in crate::view) fn assert_merge_map_allocations(&self) {
        let maps = self.marker_maps.as_ref().unwrap();
        let Some(Layout::Merge { pitch, .. }) = maps.index.layout else {
            panic!()
        };
        let mut probe = PaneMaps {
            surface: maps.surface,
            revision: 0,
            drawn: false,
            index: Default::default(),
            merge: Default::default(),
            drivers: [None, None, None],
        };
        assert!(probe.measure_merge(self, pitch));
        assert_eq!(probe.index.spans, maps.index.spans);
        assert_eq!(probe.merge, maps.merge);
        for map in maps.drivers.iter().flatten() {
            map.assert_allocations(self, |_| assert!(!probe.measure_merge(self, pitch)));
        }
    }
}

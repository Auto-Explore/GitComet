use super::*;
use crate::perf_alloc::measure_allocations;
use gpui::App;
use std::hint::black_box;

impl DiffStreamView {
    pub(in crate::view) fn map_window(&self) -> Option<(Pixels, Pixels)> {
        self.minimap.window()
    }

    pub(in crate::view) fn assert_markdown_minimap_allocations(&mut self, cx: &mut App) {
        let section = &mut self.sections[0];
        let layout = section
            .renderer()
            .unwrap()
            .read(cx)
            .markdown_diff_layout()
            .clone();
        assert!(section.edits().len() >= 2);
        let measure = |section: &mut super::super::StreamSection, height, cx: &mut App| {
            layout.record_block_height(0, px(height));
            layout.record_block_height(1, px(100. - height));
            section.measure_markdown(true, cx);
        };
        measure(section, 30., cx);
        let first = section.edits()[0];
        let last = *section.edits().last().unwrap();
        let _ = measure_allocations(|| {});
        let (_, costs) = measure_allocations(|| {
            for _ in 0..100 {
                measure(section, 50., cx);
                assert_eq!(section.edits()[0].bottom, first.bottom + px(20.));
                assert_eq!(section.edits().last(), Some(&last));
                measure(section, 30., cx);
                assert_eq!(section.edits()[0], first);
            }
        });
        assert_eq!(costs.alloc_ops, 0, "{costs:?}");
        assert_eq!(costs.realloc_ops, 0, "{costs:?}");
    }

    pub(in crate::view) fn assert_source_index_allocations(&mut self, cx: &App) {
        let pitch = self.dimensions.unwrap().0;
        let section = &mut self.sections[0];
        let offset = section.edits().last().unwrap().top;
        assert!(offset > px(0.));
        let mut anchor = Some(super::super::geometry::Anchor::at(
            None, section, offset, pitch, cx,
        ));
        let _ = measure_allocations(|| {});
        let pane = section.renderer().unwrap().read(cx);
        pane.take_change_builds();
        let (_, costs) = measure_allocations(|| {
            for i in 0..1000 {
                let live = section.live.as_mut().unwrap();
                if i % 2 == 0 {
                    live.edits.clear();
                }
                live.edits
                    .measure_source(black_box(live.renderer.read(cx)), black_box(pitch));
                let at = super::super::geometry::Anchor::at(
                    anchor.take(),
                    section,
                    black_box(offset),
                    pitch,
                    cx,
                );
                assert_eq!(at.offset(section, pitch, cx), offset);
                anchor = Some(at);
            }
        });
        assert_eq!(costs.alloc_ops, 0, "{costs:?}");
        assert_eq!(costs.realloc_ops, 0, "{costs:?}");
        assert_eq!(pane.take_change_builds(), (0, 0));
        let stops = pane.diff_nav_entries();
        assert_eq!(pane.take_change_builds(), (0, 1));
        assert!(
            stops.iter().copied().eq(section
                .edits()
                .iter()
                .map(|edit| { pane.diff_visual_ix_for_source_visible_ix(edit.first) }))
        );
    }

    pub(in crate::view) fn assert_minimap_allocations(&self, cx: &App) {
        let current = self.map_current(self.placed, self.scroll.handle().bounds().size.height);
        let section = &self.sections[current];
        let pitch = self.dimensions.unwrap().0;
        let mut anchor = None;
        self.minimap.assert_allocations(self, |at| {
            anchor = Some(super::super::geometry::Anchor::at(
                anchor.take(),
                section,
                at - self.tops[current],
                pitch,
                cx,
            ));
            black_box(anchor.as_ref().unwrap().offset(section, pitch, cx));
        });
    }
}

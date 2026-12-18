use super::*;
use crate::perf_alloc::measure_allocations;
use std::hint::black_box;

impl DiffStreamView {
    pub(in crate::view) fn assert_minimap_allocations(&self, cx: &App) {
        let map = self.minimap.projection.get().unwrap();
        let top = self.placed;
        let guide = self.guide(map).unwrap();
        let mut tick = None;
        guide.ticks(|y, _| tick = Some(y));
        let at = point(map.bounds.center().x, tick.unwrap());
        assert!(matches!(guide.hit(at), Hit::Edit { .. }));
        assert!(guide.edge_edit(true).is_some());
        assert!(guide.edge_edit(false).is_some());
        let section = &self.sections[guide.current];
        let pitch = self.dimensions.unwrap().0;
        let mut anchor = None;
        let mut exercise = || {
            let available = self.available(black_box(top), map.viewport);
            let current =
                Projection::new(map.bounds, available, top, map.viewport, Some(map)).unwrap();
            let guide = self.guide(current).unwrap();
            guide.paint(|quad| {
                black_box(quad);
            });
            black_box(guide.hit(at));
            black_box(guide.hit(point(at.x, current.track.top() + px(30.))));
            black_box(guide.hit(point(at.x + px(5.), current.edge(true))));
            let into = current.drag(top, px(26.)) - self.tops[guide.current];
            anchor = Some(super::super::geometry::Anchor::at(
                anchor.take(),
                section,
                into,
                pitch,
                cx,
            ));
            black_box(anchor.as_ref().unwrap().offset(section, pitch, cx));
        };
        exercise();
        let _ = measure_allocations(|| {});
        let (_, costs) = measure_allocations(|| {
            for _ in 0..1000 {
                exercise();
            }
        });
        assert_eq!(costs.alloc_ops, 0, "{costs:?}");
        assert_eq!(costs.realloc_ops, 0, "{costs:?}");
        assert_eq!(costs.alloc_bytes, 0, "{costs:?}");
    }
}

use super::*;
use crate::perf_alloc::measure_allocations;
use std::hint::black_box;

#[test]
fn slow_edge_scroll_accumulates_fractional_steps_in_large_diffs() {
    let bounds = Bounds::new(point(px(0.), px(0.)), gpui::size(px(20.), px(624.)));
    let max = px(20_000_000.);
    let map = Projection::new(bounds, px(0.)..max, px(10_000_000.), px(600.), None).unwrap();
    let start = px(10_000_000.);
    let mut top = start;
    let now = Instant::now();
    let inset = map.span - map.viewport - px(596.);
    let mut drag = FrameDrag::at(map, inset, None, now);
    for frame in 1..=125 {
        let at = now + Duration::from_millis(frame * 8);
        drag = FrameDrag::at(map, inset, Some(drag), at);
        let (next, moving) = drag.advance(top, at, max);
        assert!(moving);
        top = next;
    }
    assert!(drag.velocity > px(20.));
    assert!((top - start - drag.velocity).abs() <= px(1.));
}

#[test]
fn edge_scroll_tracks_time_and_stops_at_the_stream_limits() {
    let bounds = Bounds::new(point(px(0.), px(0.)), gpui::size(px(20.), px(624.)));
    let map = Projection::new(bounds, px(0.)..px(60_000.), px(30_000.), px(600.), None).unwrap();
    let travel = map.span - map.viewport;
    assert_eq!(map.edge_velocity(travel / 2.), px(0.));
    assert_eq!(map.edge_velocity(px(0.)), -map.edge_velocity(travel));
    let start = map.start + travel;
    let mut top = start;
    let now = Instant::now();
    let mut drag = FrameDrag::at(map, travel, None, now);
    let max = px(60_000.) - map.viewport;
    for frame in 1..=4 {
        let (next, moving) = drag.advance(top, now + Duration::from_millis(frame * 10), max);
        assert!(moving);
        top = next;
    }
    let distance = top - start;
    assert!((distance - drag.velocity * 0.04).abs() <= px(0.01));
    let (before_pause, moving) = drag.advance(top, now + Duration::from_millis(80), max);
    assert!(moving);
    assert!((before_pause - top - distance).abs() <= px(0.01));
    let (after_pause, moving) = drag.advance(before_pause, now + Duration::from_secs(2), max);
    assert!(moving);
    assert!((after_pause - before_pause - drag.velocity * 0.05).abs() <= px(0.01));
    let end = now + Duration::from_secs(3);
    assert_eq!(drag.advance(max - px(1.), end, max), (max, false));
    drag = FrameDrag::at(map, px(0.), Some(drag), end);
    assert_eq!(
        drag.advance(px(1.), end + Duration::from_millis(16), max),
        (px(0.), false)
    );
}

impl<V: MapView> MarkerMap<V> {
    pub(in crate::view::panes::diff) fn assert_allocations(
        &self,
        view: &V,
        mut extra: impl FnMut(Pixels),
    ) {
        let map = self.projection.get().unwrap();
        let handle = view.map_handle(self.lane);
        let top = -handle.offset().y;
        let max = handle.max_offset().y;
        let total = max + map.viewport;
        let guide = Guide::new(view, map, top, total);
        let mut tick = None;
        guide.ticks(|y, _| tick = Some(y));
        let at = point(map.bounds.center().x, tick.unwrap());
        assert!(matches!(guide.hit(at), Hit::Edit { .. }));
        assert!(guide.edge_edit(true).is_some());
        assert!(guide.edge_edit(false).is_some());
        let now = Instant::now();
        let mut exercise = || {
            let available = view.map_available(black_box(top), map.viewport, total);
            let current =
                Projection::new(map.bounds, available, top, map.viewport, Some(map)).unwrap();
            let guide = Guide::new(view, current, top, total);
            guide.paint(|quad| {
                black_box(quad);
            });
            black_box(guide.hit(at));
            black_box(guide.hit(point(at.x, current.track.top() + px(30.))));
            black_box(guide.hit(point(at.x + px(5.), current.edge(true))));
            let moving = current.bounded(max);
            let inset = moving.drag_inset(top - moving.start, black_box(moving.track.size.height));
            let mut drag = FrameDrag::at(moving, inset, None, now);
            black_box(drag.advance(
                moving.start + drag.inset,
                now + Duration::from_millis(16),
                max,
            ));
            extra(current.start + current.drag_inset(top - current.start, px(26.)));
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

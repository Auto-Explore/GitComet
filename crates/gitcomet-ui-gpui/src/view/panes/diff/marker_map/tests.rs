use super::*;
use crate::perf_alloc::measure_allocations;
use std::hint::black_box;

#[test]
fn slow_edge_scroll_accumulates_fractional_steps_in_large_diffs() {
    let bounds = Bounds::new(point(px(0.), px(0.)), gpui::size(px(20.), px(624.)));
    let max = px(20_000_000.);
    let map = Projection::new(bounds, px(0.)..max, None, px(10_000_000.), px(600.), None).unwrap();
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
    let map = Projection::new(
        bounds,
        px(0.)..px(60_000.),
        None,
        px(30_000.),
        px(600.),
        None,
    )
    .unwrap();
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
    /// The content the map last drew: its start and its span.
    pub(in crate::view::panes::diff) fn window(&self) -> Option<(Pixels, Pixels)> {
        self.projection.get().map(|map| (map.start, map.span))
    }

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
            let current = Projection::new(
                map.bounds,
                px(0.)..black_box(total),
                view.map_span(map.viewport),
                top,
                map.viewport,
                Some(map),
            )
            .unwrap();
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

#[test]
fn edit_spans_stay_compact() {
    assert!(std::mem::size_of::<EditSpan>() <= 32);
}

#[derive(Default)]
struct Merge {
    edits: Vec<EditSpan>,
    merge: MergeIndex,
}

impl Merge {
    fn push(&mut self, row: usize, kind: MergeMarkerKind) {
        let marker = MergeMarker {
            visible: row..row + 1,
            kind,
            target: MergeMarkerTarget::Navigation(self.edits.len()),
        };
        self.merge
            .push(&mut self.edits, EditSpan::merge(marker, px(20.)));
    }
}

impl MapView for Merge {
    type Lane = ();
    fn map_handle(&self, _: ()) -> ScrollHandle {
        unreachable!()
    }
    fn map_theme(&self) -> AppTheme {
        AppTheme::gitcomet_dark()
    }
    fn map_len(&self) -> usize {
        1
    }
    fn map_section(&self, _: usize) -> Section<'_> {
        Section {
            revision: 1,
            body: px(0.),
            boundary: None,
            block: None,
            edits: &self.edits,
            merge: Some(&self.merge),
        }
    }
    fn map_jump(&mut self, _: usize, _: EditSpan, _: &mut Context<Self>) {
        unreachable!()
    }
    fn map_pressed(&mut self) {
        unreachable!()
    }
}

#[test]
fn edge_dots_prefer_the_closest_unresolved_conflict_in_each_direction() {
    use MergeMarkerKind::*;
    let rows = [
        (0, Unresolved),
        (30, Unresolved),
        (31, Local),
        (150, Remote),
        (151, Unresolved),
        (200, Unresolved),
    ];
    let mut view = Merge::default();
    for (row, kind) in rows {
        view.push(row, kind);
    }
    let bounds = Bounds::new(point(px(0.), px(0.)), gpui::size(px(20.), px(224.)));
    let map = Projection::new(bounds, px(0.)..px(4400.), None, px(1800.), px(200.), None).unwrap();
    let verify = |view: &Merge, above: usize, below: usize| {
        let guide = Guide::new(view, map, px(1800.), px(4400.));
        for (down, index) in [(false, above), (true, below)] {
            let at = point(px(15.), map.edge(down));
            assert_eq!(guide.hit(at), guide.target(0, index, view.edits[index]));
        }
    };
    verify(&view, 1, 4);
    view.merge.clear();
    for edit in &mut view.edits {
        if let EditTarget::Navigation(index, Unresolved) = edit.target {
            edit.target = EditTarget::Navigation(index, Resolved);
        }
    }
    verify(&view, 2, 3);
}

#[test]
fn shared_ticks_paint_and_hit_the_highest_priority_target_even_when_rows_coincide() {
    use MergeMarkerKind::*;
    let mut view = Merge::default();
    for kind in [Remote, Unresolved, Resolved, Local] {
        view.push(10, kind);
    }
    let bounds = Bounds::new(point(px(0.), px(0.)), gpui::size(px(20.), px(224.)));
    let map = Projection::new(bounds, px(0.)..px(4400.), None, px(0.), px(200.), None).unwrap();
    let guide = Guide::new(&view, map, px(0.), px(4400.));
    let mut ticks = Vec::new();
    guide.ticks(|y, mark| ticks.push((y, mark)));
    assert_eq!(ticks.len(), 1);
    assert_eq!(ticks[0].1, Tick::Merge(Unresolved));
    assert_eq!(
        guide.hit(point(px(10.), ticks[0].0)),
        guide.target(0, 1, view.edits[1])
    );
}

#[test]
fn a_long_fold_is_one_paint_and_hit_candidate_and_retains_directional_targets() {
    use MergeMarkerKind::*;
    let mut view = Merge::default();
    view.push(0, Local);
    for _ in 0..10_000 {
        view.push(100, Local);
        view.push(100, Remote);
    }
    view.push(120, Resolved);
    view.push(120, Unresolved);
    view.push(120, Unresolved);
    view.push(120, Remote);
    view.push(160, Local);
    let section = view.map_section(0);
    let mut visible = section.visible(px(2_000.), px(2_400.));
    assert_eq!(visible.next(), Some((1, view.edits[1], Tick::Merge(Both))));
    assert!(visible.next().is_none());
    let mut clipped = section.visible(px(2_020.), px(4_000.));
    assert_eq!(
        clipped.next(),
        Some((20_002, view.edits[20_002], Tick::Merge(Unresolved)))
    );
    assert_eq!(
        clipped.next(),
        Some((20_005, view.edits[20_005], Tick::Merge(Local)))
    );
    assert!(clipped.next().is_none());
    let bounds = Bounds::new(point(px(0.), px(0.)), gpui::size(px(20.), px(224.)));
    for (top, below, index) in [(0., true, 20_002), (4_000., false, 20_003)] {
        let map =
            Projection::new(bounds, px(0.)..px(4400.), None, px(top), px(200.), None).unwrap();
        let guide = Guide::new(&view, map, px(top), px(4400.));
        assert_eq!(guide.edge_edit(below), Some((index, view.edits[index])));
    }
}

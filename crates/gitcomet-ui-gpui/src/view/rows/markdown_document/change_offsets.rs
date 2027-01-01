use super::{MarkdownBoxKind, MarkdownRowBoxes};
use gpui::{Bounds, Pixels, px};
use std::ops::Range;

#[derive(Default)]
pub(super) struct ChangeOffsets {
    pub(super) diagrams: Vec<usize>,
    changes: Vec<BlockChange>,
    partial: Vec<RowChange>,
    dirty: usize,
}

struct BlockChange {
    item: usize,
    fraction: Range<f32>,
    before: Pixels,
    within: Pixels,
}

struct RowChange {
    index: usize,
    rows: Range<usize>,
    gap: Pixels,
    height: Pixels,
    adjustment: Range<Pixels>,
    measured: Option<Range<Pixels>>,
}

impl RowChange {
    fn include(&mut self, row: usize, top: Pixels, bottom: Pixels) {
        if let Some(previous) = &mut self.measured {
            previous.end = previous.end.max(bottom);
        } else if row == self.rows.start {
            self.measured = Some(top..bottom);
        }
    }

    fn finish(&mut self, height: Pixels, change: &BlockChange) {
        self.height = height;
        let content = height - self.gap;
        self.measured = Some(match self.measured.take() {
            Some(range) => {
                (range.start - content * change.fraction.start)
                    ..(range.end - content * change.fraction.end)
            }
            None => px(0.)..px(0.),
        });
    }
}

impl ChangeOffsets {
    pub(super) fn record_rows(&mut self, rows: Range<usize>, gap: Pixels) {
        self.partial.push(RowChange {
            index: self.changes.len(),
            rows,
            gap,
            height: px(0.),
            adjustment: px(0.)..px(0.),
            measured: None,
        });
    }

    pub(super) fn measure_rows(
        &mut self,
        flow: Range<usize>,
        items: &[Bounds<Pixels>],
        boxes: &MarkdownRowBoxes,
    ) -> bool {
        let item = |change: &RowChange| self.changes[change.index].item;
        let bounds = |change: &RowChange| items[item(change) - flow.start];
        let first = self
            .partial
            .partition_point(|change| item(change) < flow.start);
        let last = self
            .partial
            .partition_point(|change| item(change) < flow.end);
        let changes = &mut self.partial[first..last];
        if changes
            .iter()
            .all(|change| change.height == bounds(change).size.height)
        {
            return false;
        }
        for (row_bounds, hit) in boxes.0.boxes.borrow().iter() {
            let MarkdownBoxKind::Row(row) = hit.kind else {
                continue;
            };
            let ix = changes.partition_point(|change| change.rows.end <= row);
            let Some(change) = changes.get_mut(ix) else {
                continue;
            };
            if row < change.rows.start {
                continue;
            }
            let block = bounds(change);
            if change.height == block.size.height {
                continue;
            }
            let y = block.top() + change.gap;
            change.include(row, row_bounds.top() - y, row_bounds.bottom() - y);
        }
        let mut changed = false;
        for group in changes.chunk_by_mut(|a, b| item(a) == item(b)) {
            let height = bounds(&group[0]).size.height;
            if group[0].height == height {
                continue;
            }
            let mut last = px(0.);
            let ordered = group.iter().all(|change| {
                let Some(range) = &change.measured else {
                    return false;
                };
                let valid = range.start >= last && range.end > range.start;
                last = range.end;
                valid
            });
            for change in group {
                if !ordered {
                    change.measured = None;
                }
                change.finish(height, &self.changes[change.index]);
                if change.measured.as_ref() != Some(&change.adjustment) {
                    self.dirty = self.dirty.min(change.index);
                    changed = true;
                } else {
                    change.measured = None;
                }
            }
        }
        changed
    }

    pub(super) fn record(&mut self, item: usize, fraction: Range<f32>) {
        self.changes.push(BlockChange {
            item,
            fraction,
            before: px(0.),
            within: px(0.),
        });
        self.dirty = self.changes.len();
    }

    pub(super) fn record_diagram(&mut self, item: usize) {
        if self.diagrams.last() != Some(&item) {
            self.diagrams.push(item);
        }
    }

    pub(super) fn shift(&mut self, item: usize, delta: Pixels) {
        if delta == px(0.) {
            return;
        }
        let first = self.changes.partition_point(|change| change.item < item);
        let Some(change) = self.changes.get_mut(first) else {
            return;
        };
        if change.item == item {
            change.within += delta;
        } else {
            change.before += delta;
        }
        self.dirty = self.dirty.min(first);
    }

    pub(super) fn apply(&mut self, mut shift: impl FnMut(usize, Pixels, Pixels)) {
        let mut partial = self
            .partial
            .partition_point(|change| change.index < self.dirty);
        let mut before = px(0.);
        let mut within = px(0.);
        let mut item = None;
        for (ix, change) in self.changes.iter_mut().enumerate().skip(self.dirty) {
            if item != Some(change.item) {
                before += within + std::mem::take(&mut change.before);
                within = std::mem::take(&mut change.within);
                item = Some(change.item);
            }
            let mut top = before + within * change.fraction.start;
            let mut bottom = before + within * change.fraction.end;
            if let Some(rows) = self.partial.get_mut(partial)
                && rows.index == ix
            {
                if let Some(measured) = rows.measured.take() {
                    top += measured.start - rows.adjustment.start;
                    bottom += measured.end - rows.adjustment.end;
                    rows.adjustment = measured;
                }
                partial += 1;
            }
            shift(ix, top, bottom);
        }
        self.dirty = self.changes.len();
    }
}

#[cfg(test)]
mod tests {
    use super::ChangeOffsets;
    use gpui::px;

    #[test]
    fn modified_rows_use_the_first_column_that_reveals_them() {
        use super::super::{DiffTextRegion, MarkdownBoxHit, MarkdownBoxKind, MarkdownRowBoxes};
        use gpui::{Bounds, point, size};

        let mut offsets = ChangeOffsets::default();
        offsets.record_rows(1..2, px(10.));
        offsets.record(0, 0.5..1.);
        let boxes = MarkdownRowBoxes::default();
        let bounds = |y, h| Bounds::new(point(px(0.), px(y)), size(px(100.), px(h)));
        let items = [bounds(10., 110.)];
        for (y, region) in [
            (100., DiffTextRegion::SplitLeft),
            (40., DiffTextRegion::SplitRight),
        ] {
            boxes.0.boxes.borrow_mut().push((
                bounds(y, 20.),
                MarkdownBoxHit {
                    kind: MarkdownBoxKind::Row(1),
                    region,
                },
            ));
        }
        assert!(offsets.measure_rows(0..1, &items, &boxes));
        let mut shifts = Vec::new();
        offsets.apply(|_, top, bottom| shifts.push((top, bottom)));
        assert_eq!(shifts, [(px(30.), px(0.))]);
        assert!(!offsets.measure_rows(0..1, &items, &boxes));
    }

    #[test]
    fn conflicting_column_positions_preserve_order_within_a_band() {
        use super::super::{DiffTextRegion, MarkdownBoxHit, MarkdownBoxKind, MarkdownRowBoxes};
        use gpui::{Bounds, point, size};

        let mut offsets = ChangeOffsets::default();
        offsets.record_rows(1..2, px(0.));
        offsets.record(0, 0.25..0.5);
        offsets.record_rows(3..4, px(0.));
        offsets.record(0, 0.75..1.);
        let boxes = MarkdownRowBoxes::default();
        let bounds = |y, h| Bounds::new(point(px(0.), px(y)), size(px(100.), px(h)));
        let items = [bounds(0., 100.)];
        for (row, y, region) in [
            (1, 70., DiffTextRegion::SplitLeft),
            (3, 40., DiffTextRegion::SplitRight),
        ] {
            boxes.0.boxes.borrow_mut().push((
                bounds(y, 20.),
                MarkdownBoxHit {
                    kind: MarkdownBoxKind::Row(row),
                    region,
                },
            ));
        }
        assert!(!offsets.measure_rows(0..1, &items, &boxes));
        offsets.apply(|_, _, _| panic!("the marks stay in document order"));
    }

    #[test]
    fn separate_edits_in_a_single_block_share_its_height_change() {
        let mut offsets = ChangeOffsets::default();
        offsets.record(1, 0.0..0.25);
        offsets.record(1, 0.75..1.0);
        offsets.record(4, 0.0..1.0);
        offsets.shift(0, px(10.));
        offsets.shift(1, px(80.));
        offsets.shift(2, px(-10.));
        let mut updates = Vec::new();
        offsets.apply(|_, top, bottom| updates.push(top..bottom));
        assert_eq!(
            updates,
            [px(10.)..px(30.), px(70.)..px(90.), px(80.)..px(80.)]
        );
    }

    #[test]
    fn block_height_changes_move_only_the_affected_edges() {
        let mut offsets = ChangeOffsets::default();
        offsets.record(2, 0.0..1.0);
        offsets.record(6, 0.0..1.0);
        offsets.record(8, 0.0..1.0);
        offsets.shift(11, px(-30.));
        offsets.shift(5, px(-30.));
        offsets.shift(6, px(-20.));
        offsets.shift(5, px(20.));
        offsets.shift(7, px(30.));
        offsets.shift(8, px(20.));
        let mut updates = Vec::new();
        offsets.apply(|ix, top, bottom| updates.push((ix, top, bottom)));
        assert_eq!(updates, [(1, px(-10.), px(-30.)), (2, px(0.), px(20.))]);
        offsets.apply(|_, _, _| panic!("the offsets were already applied"));
        offsets.shift(6, px(15.));
        offsets.apply(|ix, top, bottom| {
            assert_eq!(top, if ix == 1 { px(0.) } else { px(15.) });
            assert_eq!(bottom, px(15.));
        });
    }
}

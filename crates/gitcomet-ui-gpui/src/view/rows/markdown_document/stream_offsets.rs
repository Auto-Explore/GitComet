use gpui::{Pixels, px};

#[derive(Default)]
pub(super) struct StreamOffsets {
    pub(super) diagrams: Vec<usize>,
    changes: Vec<BlockChange>,
    dirty: usize,
}

struct BlockChange {
    item: usize,
    before: Pixels,
    within: Pixels,
}

impl StreamOffsets {
    pub(super) fn record(&mut self, item: usize) {
        self.changes.push(BlockChange {
            item,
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
        let mut delta = px(0.);
        for (ix, change) in self.changes.iter_mut().enumerate().skip(self.dirty) {
            delta += std::mem::take(&mut change.before);
            let top = delta;
            delta += std::mem::take(&mut change.within);
            shift(ix, top, delta);
        }
        self.dirty = self.changes.len();
    }
}

#[cfg(test)]
mod tests {
    use super::StreamOffsets;
    use gpui::px;

    #[test]
    fn block_height_changes_move_only_the_affected_edges() {
        let mut offsets = StreamOffsets::default();
        offsets.record(2);
        offsets.record(6);
        offsets.record(8);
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

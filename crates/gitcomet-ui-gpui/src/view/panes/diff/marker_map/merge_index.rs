use super::{EditSpan, MergeMarkerKind, Section, Tick};
use gpui::Pixels;

#[derive(Debug, Default, PartialEq)]
pub(in crate::view::panes::diff) struct MergeIndex {
    unresolved: Vec<usize>,
    folds: Vec<Fold>,
}

#[derive(Debug, PartialEq)]
struct Fold {
    first: usize,
    end: usize,
    preferred: usize,
    mark: Tick,
}

impl MergeIndex {
    pub(super) fn clear(&mut self) {
        self.unresolved.clear();
        self.folds.clear();
    }

    pub(super) fn push(&mut self, edits: &mut Vec<EditSpan>, edit: EditSpan) {
        let index = edits.len();
        let mark = edit.tick();
        if mark == Tick::Merge(MergeMarkerKind::Unresolved) {
            self.unresolved.push(index);
        }
        if let Some(previous) = edits.last()
            && previous.first == edit.first
            && previous.bottom == edit.bottom
        {
            if self.folds.last().is_none_or(|fold| fold.end != index) {
                self.folds.push(Fold {
                    first: index - 1,
                    end: index,
                    preferred: index - 1,
                    mark: previous.tick(),
                });
            }
            let fold = self.folds.last_mut().unwrap();
            if mark.priority() > fold.mark.priority() {
                fold.preferred = index;
            }
            fold.mark = fold.mark.combine(mark);
            fold.end = index + 1;
        }
        edits.push(edit);
    }
}

impl Section<'_> {
    pub(super) fn unresolved(&self) -> &[usize] {
        self.merge.map_or(&[], |index| &index.unresolved)
    }

    pub(super) fn visible(
        &self,
        start: Pixels,
        end: Pixels,
    ) -> impl Iterator<Item = (usize, EditSpan, Tick)> {
        let edits = self.edits;
        let mut i = edits.partition_point(|edit| edit.bottom <= start - self.body);
        let end = end - self.body;
        let folds = self.merge.map_or(&[][..], |index| &index.folds);
        let mut folds = &folds[folds.partition_point(|fold| fold.first < i)..];
        std::iter::from_fn(move || {
            let edit = *edits.get(i)?;
            if edit.top >= end {
                return None;
            }
            if let Some((fold, remaining)) = folds.split_first()
                && fold.first == i
            {
                i = fold.end;
                folds = remaining;
                return Some((fold.preferred, edits[fold.preferred], fold.mark));
            }
            let index = i;
            i += 1;
            Some((index, edit, edit.tick()))
        })
    }
}

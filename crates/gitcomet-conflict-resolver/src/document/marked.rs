//! Which changes of a document the conflicts became that its file marks. With
//! that, a place in one merge of the file can be found in another one.

use super::{MergeChange, MergeDocument};
use std::ops::Range;

/// The conflicts marked in the text that a document was opened with. Tools do
/// not agree on which lines belong together, so some of them at a time are
/// about some of its changes.
#[derive(Clone, Debug, Default, Eq, PartialEq)]
pub struct MarkedConflicts(Vec<Marked>);

#[derive(Clone, Debug, Eq, PartialEq)]
struct Marked {
    /// Counted from the top of the file.
    conflicts: Range<usize>,
    changes: Range<usize>,
}

impl MarkedConflicts {
    /// From the conflicts that belong together and the changes they are about,
    /// in order.
    pub(super) fn new(marked: impl Iterator<Item = (Range<usize>, Range<usize>)>) -> Self {
        let marked = marked.map(|(conflicts, changes)| Marked { conflicts, changes });
        Self(marked.collect())
    }

    /// The marks of a document that was made from them alone.
    pub(super) fn all_of(document: &MergeDocument) -> Self {
        let one = |index| (index..index + 1, index..index + 1);
        Self::new((0..document.changes().len()).map(one))
    }

    /// Where the byte `offset` of the result of `before` is in that of `now`,
    /// which was opened with the text of `before` and shows it between the
    /// conflicts. `None` within an open conflict.
    pub fn place(
        &self,
        before: &MergeDocument,
        now: &MergeDocument,
        offset: usize,
    ) -> Option<usize> {
        let next = before.changes_in_result(offset..offset).start;
        if before.is_open_conflict(next) && before.result_range(next)?.start < offset {
            return None;
        }
        // Only open conflicts are marked in a text.
        let above = before.open_conflicts_before(next);
        let marked = self.0.partition_point(|own| own.conflicts.start < above);
        let (start_before, start) = match marked.checked_sub(1) {
            None if above == 0 => (0, 0),
            None => return None,
            Some(last) => {
                let last = self.0.get(last)?;
                if last.conflicts.end != above {
                    return None;
                }
                let conflict = before.open_conflict(above - 1)?;
                let last = now.result_range(last.changes.end.checked_sub(1)?)?;
                (before.result_range(conflict)?.end, last.end)
            }
        };
        let end = match self.0.get(marked) {
            Some(next) => now.result_range(next.changes.start)?.start,
            None => now.result_len(),
        };
        let place = start + offset.checked_sub(start_before)?;
        (place <= end).then_some(place)
    }

    /// The change of `now` that a conflict of `before` became, or the first of
    /// them.
    pub fn change(
        &self,
        before: &MergeDocument,
        now: &MergeDocument,
        index: usize,
    ) -> Option<usize> {
        if before.is_open_conflict(index) {
            let own = before.open_conflicts_before(index);
            let marked = self.0.partition_point(|marked| marked.conflicts.end <= own);
            let marked = self.0.get(marked)?;
            let mut changes = marked.changes.clone();
            return changes
                .find(|&change| now.is_open_conflict(change))
                .or(Some(marked.changes.start))
                .filter(|_| marked.conflicts.contains(&own));
        }
        let own = before.result_range(index)?;
        let place = self.place(before, now, own.start)?;
        let mut changes = now.changes_in_result(place..place + own.len());
        changes.find(|&change| now.change(change).is_some_and(MergeChange::is_conflict))
    }
}

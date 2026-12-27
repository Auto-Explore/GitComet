//! What became of a file with conflict markers in a document. With that, a
//! place in one merge of the file can be found in another one.

use super::{MarkerStyle, MergeChange, MergeDocument};
use std::ops::Range;

/// A conflict that a file marks.
#[derive(Clone, Debug, Eq, PartialEq)]
pub(super) struct Mark {
    /// Where it is in the file, with its markers.
    pub(super) bytes: Range<usize>,
    /// The changes of the document that it is about. Tools do not agree on
    /// which lines belong together, so there may be more, and other marks can
    /// be about the same ones. Or none, when it is just some text.
    pub(super) changes: Range<usize>,
}

/// Text of the file that the document has, too.
#[derive(Clone, Debug, Eq, PartialEq)]
pub(super) struct KeptText {
    pub(super) bytes: Range<usize>,
    /// Where it is in the result.
    pub(super) start: usize,
}

/// The conflicts marked in the text that a document was opened with, and the
/// rest of that text.
#[derive(Clone, Debug, Default, Eq, PartialEq)]
pub struct MarkedConflicts {
    marks: Vec<Mark>,
    kept: Vec<KeptText>,
    style: Option<MarkerStyle>,
}

impl MarkedConflicts {
    pub(super) fn new(marks: Vec<Mark>, kept: Vec<KeptText>, style: Option<MarkerStyle>) -> Self {
        Self { marks, kept, style }
    }

    /// How they are marked, if there are any.
    pub fn style(&self) -> Option<&MarkerStyle> {
        self.style.as_ref()
    }

    /// Where the byte `offset` of the result of `before` is in the document
    /// that was opened with the text of `before`. `None` within an open
    /// conflict, and where that document has other text.
    pub fn place(&self, before: &MergeDocument, offset: usize) -> Option<usize> {
        let next = before.changes_in_result(offset..offset).start;
        if before.is_open_conflict(next) && before.result_range(next)?.start < offset {
            return None;
        }
        // Only the open conflicts are marked in that text.
        if before.open_conflict_count() != self.marks.len() {
            return None;
        }
        let in_file = match before.open_conflicts_before(next).checked_sub(1) {
            Some(above) => {
                let own = before.result_range(before.open_conflict(above)?)?;
                self.marks.get(above)?.bytes.end + offset.checked_sub(own.end)?
            }
            None => offset,
        };
        let kept = self.kept.partition_point(|kept| kept.bytes.end < in_file);
        let kept = self.kept.get(kept)?;
        Some(kept.start + in_file.checked_sub(kept.bytes.start)?)
    }

    /// The change of `now`, which was opened with the text of `before`, that a
    /// conflict of `before` became, or the first of them.
    pub fn change(
        &self,
        before: &MergeDocument,
        now: &MergeDocument,
        index: usize,
    ) -> Option<usize> {
        if before.is_open_conflict(index) {
            let mark = self.marks.get(before.open_conflicts_before(index))?;
            let mut changes = mark.changes.clone();
            let open = changes.clone().find(|&change| now.is_open_conflict(change));
            return open.or_else(|| changes.next());
        }
        let own = before.result_range(index)?;
        let place = self.place(before, own.start)?;
        // Somebody may have typed right there, too.
        let mut changes = now.changes_in_result(place..place + own.len().max(1));
        changes.find(|&change| now.change(change).is_some_and(MergeChange::is_conflict))
    }
}

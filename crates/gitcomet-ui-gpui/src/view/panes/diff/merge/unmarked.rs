//! Changes without a mark. The options of the diff view can leave out what they
//! do: some other whitespace, or upper case for lower case.

use super::MergeView;
use crate::view::conflict_resolver::document::{MergeChange, MergeDocument};
use gitcomet_core::merge::IgnoredDifferences;
use gpui::Context;
use rustc_hash::FxHashSet;
use std::sync::Arc;

#[derive(Clone, Default)]
pub(super) struct Unmarked {
    pub(super) ignored: IgnoredDifferences,
    /// What `found` was looked for in.
    changes: Option<Arc<[MergeChange]>>,
    /// The changes that only do what is ignored.
    found: Arc<FxHashSet<usize>>,
}

impl Unmarked {
    /// Look again if `document` has other changes now, or something else is
    /// `ignored`.
    fn update(&mut self, document: Option<&MergeDocument>, ignored: IgnoredDifferences) {
        let changes = document.map(MergeDocument::changes);
        let is_known = match (&self.changes, changes) {
            (Some(own), Some(changes)) => Arc::ptr_eq(own, changes),
            (own, changes) => own.is_none() && changes.is_none(),
        };
        if is_known && self.ignored == ignored {
            return;
        }
        let only_ignored = |document: &MergeDocument| {
            let changes = 0..document.changes().len();
            changes
                .filter(|&index| document.changes_only(index, ignored))
                .collect()
        };
        let found = document
            .filter(|_| ignored != IgnoredDifferences::default())
            .map(only_ignored);
        *self = Self {
            ignored,
            changes: changes.cloned(),
            found: Arc::new(found.unwrap_or_default()),
        };
    }

    /// Whether a change has no mark. What is left to decide always has one, and
    /// so has a conflict that was decided.
    pub(super) fn contains(&self, document: &MergeDocument, index: usize) -> bool {
        self.found.contains(&index)
            && !document.needs_decision(index)
            && !document
                .change(index)
                .is_some_and(|change| change.is_conflict())
    }
}

impl MergeView {
    pub(super) fn is_marked(&self, change: usize) -> bool {
        let document = self.document.as_ref();
        document.is_some_and(|document| !self.unmarked.contains(document, change))
    }

    /// Mark the changes as the options say. Nothing is done with one that has
    /// no mark, so it is not selected either.
    pub(super) fn update_marks(&mut self, cx: &mut Context<Self>) {
        let ignored = self.display.map(|display| display.ignored);
        self.unmarked
            .update(self.document.as_ref(), ignored.unwrap_or_default());
        self.selected = self.selected.filter(|&change| self.is_marked(change));
        let card = self.base_card.as_ref().map(|card| card.change);
        if card.is_some_and(|change| !self.is_marked(change)) {
            self.drop_base_card(cx);
        }
    }
}

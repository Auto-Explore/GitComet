//! Resolving the conflicts that need no choice between the sides, when somebody
//! asks for it.

use super::MergeView;
use crate::ui_runtime::background_compute_with_priority;
use crate::view::conflict_resolver::document::{MergeAction, MergeState, SimpleMerges, SimpleRule};
use gpui::{Context, Priority, Task};
use std::cell::RefCell;
use std::sync::Arc;

/// How many conflicts each rule can resolve, in the order of
/// [`SimpleRule::ALL`].
pub(in crate::view) type SimpleCounts = [usize; SimpleRule::ALL.len()];

/// What a button says that resolves one conflict this way.
pub(super) const BOTH_EDITS: &str =
    "The sides changed different things here. This puts the edits of both into the result.";

/// What the button says that does so for every conflict it can.
pub(in crate::view) const MERGE_SIMPLE: &str =
    "Resolve the conflicts where the sides changed different words, with the edits of both";

pub(in crate::view) fn merge_simple_label(count: usize) -> String {
    match count {
        0 => "Merge simple".to_string(),
        count => format!("Merge simple ({count})"),
    }
}

#[derive(Default)]
pub(super) struct Simple {
    merges: Option<SimpleMerges>,
    job: Option<Task<()>>,
    /// The counts, and the decisions they are about.
    counts: RefCell<Option<(Arc<MergeState>, SimpleCounts)>>,
}

impl MergeView {
    /// Find out which conflicts are simple ones, beside the main thread. The
    /// changes of the merge may be others now.
    pub(super) fn find_simple(&mut self, cx: &mut Context<Self>) {
        let Some(document) = &self.document else {
            return;
        };
        let known = self.simple.merges.as_ref();
        if known.is_some_and(|merges| merges.is_about(document)) {
            return;
        }
        self.simple = Simple::default();
        if document.conflict_count() == 0 {
            return;
        }
        let document = document.clone();
        self.simple.job = Some(cx.spawn(async move |view, cx| {
            let executor = cx.background_executor();
            let find = move || SimpleMerges::find(&document);
            let found = background_compute_with_priority(executor, Priority::Medium, find).await;
            let _ = view.update(cx, |view, cx| {
                view.simple = Simple {
                    merges: Some(found),
                    ..Simple::default()
                };
                cx.notify();
            });
        }));
    }

    /// How many of the conflicts that nobody has decided each rule can resolve.
    pub(in crate::view) fn simple_counts(&self) -> SimpleCounts {
        let (Some(merges), Some(document), Some(state)) =
            (&self.simple.merges, &self.document, &self.recorded)
        else {
            return SimpleCounts::default();
        };
        let mut known = self.simple.counts.borrow_mut();
        match &*known {
            Some((decisions, counts)) if Arc::ptr_eq(decisions, state) => *counts,
            _ => {
                let counts = SimpleRule::ALL.map(|rule| merges.actions(rule, document).count());
                *known = Some((Arc::clone(state), counts));
                counts
            }
        }
    }

    /// Resolve every conflict that nobody has decided and that `rule` can, as
    /// one step to undo. Goes on to the next conflict when the selected one was
    /// among them.
    pub(in crate::view) fn merge_simple(&mut self, rule: SimpleRule, cx: &mut Context<Self>) {
        let (Some(merges), Some(document)) = (&self.simple.merges, &self.document) else {
            return;
        };
        let actions: Vec<_> = merges
            .actions(rule, document)
            .map(|(index, action)| (index, action.clone()))
            .collect();
        let selected = self.selected;
        let is_selected = actions.iter().any(|(index, _)| Some(*index) == selected);
        if self.decide_all(actions, cx) && is_selected && self.advances() {
            self.show_next_open(cx);
        }
    }

    /// How a conflict can be resolved with the edits of both sides, when they
    /// are not about the same text.
    pub(in crate::view) fn both_edits(&self, index: usize) -> Option<&MergeAction> {
        let merges = self.simple.merges.as_ref()?;
        [SimpleRule::Words, SimpleRule::List]
            .into_iter()
            .find_map(|rule| merges.action(rule, index))
    }
}

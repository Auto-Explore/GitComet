//! The rebase choice **Use author dates as commit dates**, worded the same in
//! the Rebase dialog and the interactive rebase view.

use gitcomet_core::services::CommitterDate;

pub(in crate::view) const LABEL: &str = "Use author dates as commit dates";
pub(in crate::view) const EFFECTS: &str =
    "Rewrites every commit in the range. Commits can end up dated before the ones they sit on.";

pub(in crate::view) fn toggle(date: &mut CommitterDate) {
    *date = match date {
        CommitterDate::Now => CommitterDate::FromAuthor,
        CommitterDate::FromAuthor => CommitterDate::Now,
    };
}

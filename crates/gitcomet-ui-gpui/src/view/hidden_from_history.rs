//! The words for hiding a remote, a branch or a folder of branches from the
//! history graph.

pub(super) const HIDE_FROM_HISTORY: &str = "Hide from history graph";
pub(super) const SHOW_IN_HISTORY: &str = "Show in history graph";

/// Names what the user hid, whose own menu shows it again.
pub(super) fn hidden_from_history_note(hidden: &str) -> String {
    format!("{hidden} is hidden from the history graph.")
}

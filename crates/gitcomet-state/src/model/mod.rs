use std::sync::Arc;

mod app;
mod auto_fetch;
mod conflict_blame;
mod diff;
mod diff_stream;
mod git_flow;
mod hidden_history_refs;
mod history;
mod linked_commit;
mod loads;
mod navigation;
mod operations;
mod repo_tabs;
mod repository;
mod repository_preferences;
mod reword;
mod signature_map;
mod stash;
mod tracking;
mod watch;
mod worktree_removal;

pub use app::*;
pub use auto_fetch::*;
pub use conflict_blame::ConflictBlame;
pub use diff::*;
pub use diff_stream::*;
pub use git_flow::*;
pub use hidden_history_refs::*;
pub use history::*;
pub use linked_commit::*;
pub use loads::*;
pub use navigation::*;
pub use operations::*;
pub use repo_tabs::{RepoTabGroup, RepoTabMode, RepoTabNode};
pub use repository::*;
pub use repository_preferences::*;
pub use reword::*;
pub use signature_map::CommitSignatureMap;
pub use stash::{LoadedStashes, StashKey, StashTarget};
pub use tracking::*;
pub use watch::{RepoWatchCoverage, WatchDisabledReason};
pub use worktree_removal::{WorktreeRemovalRecord, WorktreeRemovalStatus, WorktreeRemovals};

pub type Shared<T> = Arc<T>;

pub use gitcomet_base::Loadable;

/// The entries of a feedback queue appended after entry number `after`.
///
/// Notifications, diagnostics and command results are numbered from 1 in the
/// order they are queued, and `seq` is the newest entry's number. The store
/// drops entries from the front once the window acknowledges them, so a
/// queue's length says nothing about which entries are new. An `after` past
/// `seq` predates a restart of the numbering (a new repository lifetime), so
/// every queued entry is newer.
fn feedback_after<T>(entries: &[T], seq: u64, after: u64) -> &[T] {
    let newer = usize::try_from(seq.wrapping_sub(after))
        .unwrap_or(usize::MAX)
        .min(entries.len());
    &entries[entries.len() - newer..]
}

/// Drops the entries numbered `through` or lower, keeping any queued after the
/// acknowledgement was sent.
fn acknowledge_feedback<T>(entries: &mut Vec<T>, seq: u64, through: u64) {
    let unacknowledged = feedback_after(entries, seq, through).len();
    entries.drain(..entries.len() - unacknowledged);
}

#[cfg(test)]
mod tests;

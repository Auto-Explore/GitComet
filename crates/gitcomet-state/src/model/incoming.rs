use gitcomet_core::domain::HeadTracking;
use std::time::SystemTime;

#[derive(Clone, Debug, Eq, PartialEq)]
pub struct RepoIncomingSnapshot {
    pub tracking: HeadTracking,
    pub checked_at: SystemTime,
}

#[derive(Clone, Debug, Default, Eq, PartialEq)]
pub enum RepoIncomingState {
    #[default]
    Unknown,
    Current(RepoIncomingSnapshot),
    Stale(RepoIncomingSnapshot),
}

/// Where a tab stands in its window's sweep of unselected tabs.
#[derive(Clone, Copy, Debug, Default, Eq, PartialEq)]
pub(crate) enum TabRead {
    #[default]
    Idle,
    Queued,
    Reading,
}

/// A window's sweep of its unselected tabs. One batch is out at a time, and
/// a pass ends before the next begins, so no tab waits behind repeats.
#[derive(Clone, Copy, Debug, Default, Eq, PartialEq)]
pub enum TabSweep {
    #[default]
    Idle,
    Running,
    /// Asked for every tab again while this pass was reading.
    RunningThenAgain,
}

impl RepoIncomingState {
    pub(crate) fn mark_stale(&mut self) {
        if let Self::Current(snapshot) = self {
            *self = Self::Stale(snapshot.clone());
        }
    }
}

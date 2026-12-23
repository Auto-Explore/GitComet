use gitcomet_core::domain::HeadTracking;
use std::time::SystemTime;

#[derive(Clone, Debug, Eq, PartialEq)]
pub struct RepoTrackingSnapshot {
    pub tracking: HeadTracking,
    pub checked_at: SystemTime,
}

#[derive(Clone, Debug, Default, Eq, PartialEq)]
pub enum RepoTrackingState {
    #[default]
    Unknown,
    Current(RepoTrackingSnapshot),
    Stale(RepoTrackingSnapshot),
}

/// Where a tab stands in its window's tab sweep.
#[derive(Clone, Copy, Debug, Default, Eq, PartialEq)]
pub(crate) enum TabRead {
    #[default]
    Idle,
    Queued,
    Reading,
    NextPass,
}

/// A window's sweep of the tabs that do not read their own tracking (see
/// `reads_own_tracking`): the unselected ones, and a selected one whose open
/// failed. One batch is out at a time, and a pass ends before the next
/// begins, so no tab waits behind repeats.
#[derive(Clone, Copy, Debug, Default, Eq, PartialEq)]
pub enum TabSweep {
    #[default]
    Idle,
    Running,
    /// Asked for every tab again while this pass was reading.
    RunningThenAgain,
}

impl RepoTrackingState {
    pub(crate) fn mark_stale(&mut self) {
        if let Self::Current(snapshot) = self {
            *self = Self::Stale(snapshot.clone());
        }
    }
}

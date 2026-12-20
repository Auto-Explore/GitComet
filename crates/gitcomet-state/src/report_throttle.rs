//! Paces how often a long-running scan publishes partial results.

use std::time::{Duration, Instant};

/// Says when enough time has passed since the last publication. Shared by
/// history find and deep search so each scan reads the clock in one place.
pub(crate) struct ReportThrottle {
    interval: Duration,
    last: Instant,
}

impl ReportThrottle {
    pub(crate) fn new(interval: Duration) -> Self {
        Self {
            interval,
            last: Instant::now(),
        }
    }

    /// True at most once per interval; a true answer starts the next one.
    pub(crate) fn due(&mut self) -> bool {
        let now = Instant::now();
        if now.duration_since(self.last) >= self.interval {
            self.last = now;
            true
        } else {
            false
        }
    }
}

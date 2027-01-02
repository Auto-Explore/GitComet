use super::{
    MonitorConfig, Msg, RepoId, RepoWatchCoverage, StoreWorkerSender, WatchDisabledReason,
};
use crate::msg::RepoExternalChange;
use crate::store::agent_watch::Event;
use gitcomet_core::agent::{Launcher, Mode, Session, read_frame, wsl_launcher};
use std::{
    path::Path,
    sync::{
        Arc,
        atomic::{AtomicBool, AtomicU64, Ordering},
        mpsc,
    },
    thread,
    time::{Duration, Instant},
};

const RETRIES: [u64; 3] = [1, 2, 4];
/// Between attempts once the quick ones are spent: a distribution that
/// watched before can come back long after a restart or an update.
const SLOW_RETRY: u64 = 60;
const STABLE: Duration = Duration::from_secs(30);

/// Count consecutive failures, including failed launches during recovery.
/// A first launch without coverage must not wake a broken distro repeatedly.
#[derive(Default)]
struct Recovery {
    registered: bool,
    failures: usize,
}

impl Recovery {
    fn disconnected(&mut self, uptime: Option<Duration>) -> Option<u64> {
        if let Some(duration) = uptime {
            self.registered = true;
            if duration >= STABLE {
                self.failures = 0;
            }
        }
        if !self.registered {
            return None;
        }
        let delay = RETRIES.get(self.failures).copied().unwrap_or(SLOW_RETRY);
        self.failures = self.failures.saturating_add(1);
        Some(delay)
    }
}

pub(super) fn launcher(root: &Path) -> Option<Launcher> {
    wsl_launcher(&gitcomet_core::wsl::routing_location(root)?, Mode::Watch)
}

fn connect(command: Launcher) -> Option<(Session, mpsc::Receiver<Event>)> {
    let (session, connection) = command.spawn().ok()?;
    let (tx, rx) = mpsc::sync_channel(16);
    thread::Builder::new()
        .name("repo-agent-watch".into())
        .spawn(move || {
            let Ok((mut input, _keep_alive)) = connection.connect() else {
                return;
            };
            while let Ok(event) = read_frame(&mut input) {
                if tx.send(event).is_err() {
                    break;
                }
            }
        })
        .ok()?;
    Some((session, rx))
}

pub(super) fn watch(
    root: &Path,
    id: RepoId,
    tx: StoreWorkerSender,
    active: Arc<AtomicU64>,
    enabled: Arc<AtomicBool>,
    config: MonitorConfig,
) {
    let publish = |coverage| {
        let previous = config.coverage.replace(coverage);
        if coverage != previous {
            config.change_generation.fetch_add(1, Ordering::SeqCst);
            tx.send_watch_coverage(id, config.lifetime, &enabled, false, previous, coverage);
        }
    };
    let disabled = RepoWatchCoverage::Disabled(WatchDisabledReason::WslShare);
    // The WSL monitor has started, but has yet to confirm live coverage.
    publish(RepoWatchCoverage::Unknown);
    let deliver = |change| {
        config.change_generation.fetch_add(1, Ordering::SeqCst);
        if enabled.load(Ordering::Relaxed)
            && (active.load(Ordering::SeqCst) == id.0 || config.leased.load(Ordering::Relaxed))
        {
            tx.send_repo_monitor_or_log(
                Msg::RepoExternallyChanged {
                    repo_id: id,
                    change,
                },
                "agent watch",
            );
        }
    };
    let mut recovery = Recovery::default();
    let mut delay = 0;
    let now = Instant::now;
    loop {
        for _ in 0..delay * 10 {
            if !enabled.load(Ordering::Relaxed) {
                return;
            }
            thread::sleep(Duration::from_millis(100));
        }
        if !enabled.load(Ordering::Relaxed) {
            return;
        }
        let Some(command) = launcher(root) else {
            return;
        };
        let mut registered_at = None;
        if let Some((_session, rx)) = connect(command) {
            let deadline = now() + Duration::from_secs(30);
            while enabled.load(Ordering::Relaxed) {
                if registered_at.is_none() && now() >= deadline {
                    break;
                }
                match rx.recv_timeout(Duration::from_millis(200)) {
                    Ok(Event::Coverage(value)) => {
                        let first = registered_at.is_none();
                        registered_at.get_or_insert_with(now);
                        publish(value);
                        // Changes during initial registration or a disconnected
                        // interval were invisible to the watcher.
                        if first {
                            deliver(RepoExternalChange::all())
                        }
                    }
                    Ok(Event::Change(change)) => deliver(change),
                    Err(mpsc::RecvTimeoutError::Timeout) => (),
                    Err(mpsc::RecvTimeoutError::Disconnected) => break,
                }
            }
        }
        publish(disabled);
        let Some(next) = recovery.disconnected(registered_at.map(|t| now().duration_since(t)))
        else {
            return;
        };
        delay = next;
    }
}

#[cfg(test)]
mod tests {
    use super::{Duration, Recovery, SLOW_RETRY, STABLE};

    #[test]
    fn retry_budget_resets_only_after_stable_coverage() {
        assert_eq!(Recovery::default().disconnected(None), None);
        let mut retry = Recovery::default();
        let brief = Some(STABLE - Duration::from_millis(1));
        assert_eq!(retry.disconnected(brief), Some(1));
        assert_eq!(retry.disconnected(None), Some(2));
        assert_eq!(retry.disconnected(brief), Some(4));
        assert_eq!(retry.disconnected(Some(STABLE)), Some(1));
        assert_eq!(retry.disconnected(brief), Some(2));
        assert_eq!(retry.disconnected(None), Some(4));
        // Then it keeps trying, slowly, instead of giving up for good.
        assert_eq!(retry.disconnected(brief), Some(SLOW_RETRY));
        assert_eq!(retry.disconnected(None), Some(SLOW_RETRY));
    }
}

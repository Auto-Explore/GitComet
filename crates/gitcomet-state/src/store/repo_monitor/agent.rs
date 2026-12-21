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
    time::Duration,
};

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
    publish(disabled);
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
    // Retry a lost connection only after a successful registration. Missing
    // prerequisites should cost just one attempt per open.
    let mut registered = false;
    for delay in [0, 1, 2, 4] {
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
        if let Some((_session, rx)) = connect(command) {
            let mut startup_polls = Some(150u32);
            while enabled.load(Ordering::Relaxed) {
                match rx.recv_timeout(Duration::from_millis(200)) {
                    Ok(Event::Coverage(value)) => {
                        let first = startup_polls.take().is_some();
                        registered = true;
                        publish(value);
                        // Changes during initial registration or a disconnected
                        // interval were invisible to the watcher.
                        if first {
                            deliver(RepoExternalChange::all())
                        }
                    }
                    Ok(Event::Change(change)) => deliver(change),
                    Err(mpsc::RecvTimeoutError::Timeout) if startup_polls != Some(0) => {
                        startup_polls = startup_polls.map(|left| left - 1);
                    }
                    Err(_) => break,
                }
            }
        }
        publish(disabled);
        if !registered {
            return;
        }
    }
}

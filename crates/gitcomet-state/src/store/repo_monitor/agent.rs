use super::{
    MonitorConfig, Msg, RepoId, RepoWatchCoverage, StoreWorkerSender, WatchDisabledReason,
};
use crate::store::agent_watch::Event;
use gitcomet_core::agent::{PROTOCOL, Session, read_frame, wsl_launcher};
use std::process::Command;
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

pub(super) fn launcher(root: &Path) -> Option<Command> {
    wsl_launcher(&gitcomet_core::wsl::routing_location(root)?, "watch")
}

fn connect(command: Command) -> Option<(Session, mpsc::Receiver<Event>)> {
    let mut session = Session::spawn(command).ok()?;
    let mut input = session.0.stdout.take()?;
    let (tx, rx) = mpsc::sync_channel(16);
    thread::Builder::new()
        .name("repo-agent-watch".into())
        .spawn(move || {
            if read_frame::<String>(&mut input).as_deref().ok() != Some(PROTOCOL) {
                return;
            }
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
    command: Command,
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
    let Some((_session, rx)) = connect(command) else {
        return;
    };
    // Wait up to 30 seconds for the initial watch plan. Once installed a
    // quiet repository can go indefinitely without events.
    let mut startup_polls = Some(150u32);
    while enabled.load(Ordering::Relaxed) {
        match rx.recv_timeout(Duration::from_millis(200)) {
            Ok(Event::Coverage(value)) => {
                startup_polls = None;
                publish(value);
            }
            Ok(Event::Change(change)) => {
                config.change_generation.fetch_add(1, Ordering::SeqCst);
                if enabled.load(Ordering::Relaxed)
                    && (active.load(Ordering::SeqCst) == id.0
                        || config.leased.load(Ordering::Relaxed))
                {
                    tx.send_repo_monitor_or_log(
                        Msg::RepoExternallyChanged {
                            repo_id: id,
                            change,
                        },
                        "agent watch",
                    );
                }
            }
            Err(mpsc::RecvTimeoutError::Timeout) if startup_polls != Some(0) => {
                startup_polls = startup_polls.map(|left| left - 1);
            }
            Err(_) => {
                publish(disabled);
                break;
            }
        }
    }
}

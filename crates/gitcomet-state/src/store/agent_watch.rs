//! Forward the native monitor's debounced changes without running an app store.
use super::{
    FilesystemScope, RepoMonitorManager, StoreInstanceId, StoreWorkerCommand, StoreWorkerSender,
    auto_fetch, repository_preferences,
};
use crate::model::{RepoId, RepoWatchCoverage};
use crate::msg::{Msg, RepoExternalChange, WatchReport};
use gitcomet_core::services::GitBackend;
use std::io::{self, Read};
use std::path::PathBuf;
use std::sync::{
    Arc,
    atomic::{AtomicBool, AtomicU64},
    mpsc,
};

#[derive(serde::Serialize, serde::Deserialize)]
pub enum Event {
    Coverage(RepoWatchCoverage),
    Change(RepoExternalChange),
}

pub fn serve(backend: Arc<dyn GitBackend>, root: PathBuf) -> io::Result<()> {
    let (tx, rx) = mpsc::channel();
    let sender = StoreWorkerSender::new(
        tx.clone(),
        Arc::new(AtomicBool::new(true)),
        StoreInstanceId::next(),
        repository_preferences::PreferenceHub::shared(),
        auto_fetch::AutoFetchCoordinator::shared(),
        FilesystemScope::Process.engine(),
    );
    // EOF on the parent pipe must stop a quiet watcher, too.
    std::thread::Builder::new().spawn(move || {
        let _ = io::stdin().read(&mut [0]);
        let _ = tx.send(StoreWorkerCommand::Shutdown);
    })?;
    let mut monitors = RepoMonitorManager::new();
    monitors.start(
        RepoId(1),
        1,
        root,
        sender,
        Arc::new(AtomicU64::new(1)),
        backend,
    );
    let mut output = io::stdout().lock();
    for command in rx {
        let event = match command {
            StoreWorkerCommand::WatchCoverage {
                report: WatchReport::Coverage(value),
                ..
            } => Event::Coverage(value),
            StoreWorkerCommand::Msg(msg) | StoreWorkerCommand::Traced(msg, _) => match *msg {
                Msg::RepoExternallyChanged { change, .. } => Event::Change(change),
                _ => continue,
            },
            StoreWorkerCommand::Shutdown => break,
            _ => continue,
        };
        gitcomet_core::agent::write_frame(&mut output, &event)?;
    }
    monitors.stop_all();
    Ok(())
}

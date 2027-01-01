//! Windows may be opened before a preference write completes. Keep a weak
//! reference to each outstanding submission so a window can read the pending
//! changes together with its session, without waiting on the writer.

use super::executor::{StoreExecutorPool, TaskExecutor};
use crate::session::{self, UiSession, UiSettings};
use std::collections::VecDeque;
use std::path::PathBuf;
use std::sync::{Arc, Weak};

struct Submitted {
    path: PathBuf,
    patch: UiSettings,
}

/// Shared by windows in one application. Only the session worker keeps each
/// patch alive beyond submission.
#[derive(Default)]
pub struct UiSettingsWrites {
    pending: VecDeque<Weak<Submitted>>,
}

impl UiSettingsWrites {
    pub fn enqueue(&mut self, patch: UiSettings) {
        let Some(path) = session::default_session_file_path() else {
            return;
        };
        while self
            .pending
            .front()
            .is_some_and(|job| job.strong_count() == 0)
        {
            self.pending.pop_front();
        }
        let job = Arc::new(Submitted { path, patch });
        self.pending.push_back(Arc::downgrade(&job));
        let writer = TaskExecutor::shared_for_store(StoreExecutorPool::SessionPersist, 1);
        writer.spawn(move || {
            if let Err(error) = session::persist_ui_settings_to_path(job.patch.clone(), &job.path) {
                eprintln!("Could not save UI settings: {error}");
            }
        });
    }

    pub fn load(&self) -> UiSession {
        let Some(path) = session::default_session_file_path() else {
            return UiSession::default();
        };
        // Snapshot newest first, before reading disk. The writer is FIFO. If a
        // job is already finished, all older jobs are reflected on disk as well.
        // Reading oldest first could replay an early choice over a newer one
        // that completed between the two upgrades.
        let pending: Vec<_> = self
            .pending
            .iter()
            .rev()
            .map_while(Weak::upgrade)
            .filter(|job| job.path == path)
            .collect();
        session::load_with_settings(
            &path,
            pending.into_iter().rev().map(|job| job.patch.clone()),
        )
    }
}

/// Coalesce edits to one continuously edited value. Each independent setting
/// owns a separate slot. A replaced draft closes its receipt without saving.
/// The shared session executor also drains these writes on application exit.
#[derive(Default)]
pub struct UiSettingsDraft {
    slot: super::executor::LatestTaskSlot,
    path: Option<PathBuf>,
}

impl UiSettingsDraft {
    pub fn enqueue(
        &mut self,
        settings: UiSettings,
    ) -> Option<smol::channel::Receiver<std::io::Result<()>>> {
        let path = session::default_session_file_path()?;
        if self.path.as_ref() != Some(&path) {
            self.path = Some(path.clone());
            self.slot = Default::default();
        }
        let (reply, receipt) = smol::channel::bounded(1);
        let writer = TaskExecutor::shared_for_store(StoreExecutorPool::SessionPersist, 1);
        writer.spawn_latest(&self.slot, move || {
            let result = session::persist_ui_settings_to_path(settings, &path);
            if let Err(error) = &result {
                eprintln!("Could not save edited setting: {error}");
            }
            let _ = reply.try_send(result);
        });
        Some(receipt)
    }
}

use super::util;
use crate::model::AppState;
use crate::msg::{Msg, PersistenceEffect};
use crate::session;
use crate::store::{executor::TaskExecutor, worker_channel::StoreWorkerSender};
use std::sync::{Arc, RwLock};

pub(in crate::store) fn forget_recent(
    executor: &TaskExecutor,
    msg_tx: StoreWorkerSender,
    path: std::path::PathBuf,
) {
    schedule_recent(
        executor,
        msg_tx,
        session::RecentRepoChange::Remove(path),
        PersistenceFailure {
            repo_id: None,
            action: "forgetting a recent repository",
        },
    );
}

fn schedule_recent(
    executor: &TaskExecutor,
    msg_tx: StoreWorkerSender,
    change: session::RecentRepoChange,
    failure: PersistenceFailure,
) {
    let Some(path) = msg_tx.preferences.session_path.clone() else {
        return;
    };
    executor.spawn(move || {
        let result = match change {
            session::RecentRepoChange::Promote(root) => {
                session::persist_recent_repo_to_path(&root, &path)
            }
            session::RecentRepoChange::Remove(root) => {
                session::remove_recent_repo_to_path(&root, &path)
            }
        };
        if let Err(error) = result {
            util::send_or_log(&msg_tx, failure.message(error));
        }
    });
}

pub(super) fn schedule(
    session_persist_executor: &TaskExecutor,
    thread_state: &Arc<RwLock<Arc<AppState>>>,
    msg_tx: StoreWorkerSender,
    work: PersistenceEffect,
) {
    let failure = work.failure();
    match work {
        PersistenceEffect::UpdateRepositoryPreferences { key, update, .. } => {
            session_persist_executor.spawn(move || {
                if let Err(error) = msg_tx.preferences.update(key, &update) {
                    util::send_or_log(&msg_tx, failure.message(error));
                }
            });
        }
        PersistenceEffect::PersistSession { recent, .. } => {
            let Some(session_file_path) = msg_tx.preferences.session_path.clone() else {
                return;
            };
            // The queue must not retain an AppState (history, diffs, previews).
            // Release the read lock before projecting the ordered tab keys.
            let state = Arc::clone(&thread_state.read().unwrap_or_else(|e| e.into_inner()));
            let update = session::RepoUpdate {
                tabs: session::snapshot_repos_from_state(&state),
                recent,
            };
            session_persist_executor.spawn(move || {
                if let Err(error) = update.persist(&session_file_path) {
                    util::send_or_log(&msg_tx, failure.message(error));
                }
            });
        }
        PersistenceEffect::PersistRecentRepo { workdir, .. } => schedule_recent(
            session_persist_executor,
            msg_tx,
            session::RecentRepoChange::Promote(workdir),
            failure,
        ),
        PersistenceEffect::PersistRepoHistoryMode {
            repo_id,
            workdir,
            mode,
            ..
        } => {
            // Opening defaults cannot precede shared-identity migration. Real
            // opened repositories use the shared preference writer instead.
            if repo_id.is_some_and(|id| {
                let state = thread_state.read().unwrap_or_else(|e| e.into_inner());
                state
                    .repos
                    .iter()
                    .find(|repo| repo.id == id)
                    .is_some_and(|repo| {
                        repo.shared_preferences.is_some()
                            || !matches!(repo.open, crate::model::Loadable::Ready(()))
                    })
            }) {
                return;
            }
            let Some(session_file_path) = msg_tx.preferences.session_path.clone() else {
                return;
            };
            session_persist_executor.spawn(move || {
                if let Err(error) =
                    session::persist_repo_history_mode_to_path(&workdir, mode, &session_file_path)
                {
                    util::send_or_log(&msg_tx, failure.message(error));
                }
            });
        }
        PersistenceEffect::PersistRepoHistoryModesBatch { updates, .. } => {
            let updates = {
                let state = thread_state.read().unwrap_or_else(|e| e.into_inner());
                updates
                    .into_iter()
                    .filter(|(path, _)| {
                        !state.repos.iter().any(|repo| {
                            repo.spec.workdir == *path
                                && (repo.shared_preferences.is_some()
                                    || !matches!(repo.open, crate::model::Loadable::Ready(())))
                        })
                    })
                    .collect::<Vec<_>>()
            };
            if updates.is_empty() {
                return;
            }
            let Some(session_file_path) = msg_tx.preferences.session_path.clone() else {
                return;
            };
            session_persist_executor.spawn(move || {
                if let Err(error) =
                    session::persist_repo_history_modes_batch_to_path(&updates, &session_file_path)
                {
                    util::send_or_log(&msg_tx, failure.message(error));
                }
            });
        }
        PersistenceEffect::PersistRepoHistoryAuthorFilter {
            workdir, author, ..
        } => {
            let Some(session_file_path) = msg_tx.preferences.session_path.clone() else {
                return;
            };
            session_persist_executor.spawn(move || {
                if let Err(error) = session::persist_repo_history_author_filter_to_path(
                    &workdir,
                    author.as_deref(),
                    &session_file_path,
                ) {
                    util::send_or_log(&msg_tx, failure.message(error));
                }
            });
        }
        PersistenceEffect::PersistRepoHistoryFocus { workdir, focus, .. } => {
            let Some(session_file_path) = msg_tx.preferences.session_path.clone() else {
                return;
            };
            session_persist_executor.spawn(move || {
                if let Err(error) = session::persist_repo_history_focus_to_path(
                    &workdir,
                    &focus,
                    &session_file_path,
                ) {
                    util::send_or_log(&msg_tx, failure.message(error));
                }
            });
        }
        PersistenceEffect::PersistRepoMaintenanceSnooze { common_dir } => {
            session_persist_executor.spawn(move || {
                if let Err(error) = session::persist_repo_maintenance_snooze(&common_dir) {
                    util::send_or_log(&msg_tx, failure.message(error));
                }
            });
        }
    }
}

#[cfg(test)]
mod tests;

struct PersistenceFailure {
    repo_id: Option<crate::model::RepoId>,
    action: &'static str,
}

impl PersistenceFailure {
    fn message(self, error: impl std::fmt::Display) -> Msg {
        Msg::Internal(crate::msg::InternalMsg::SessionPersistFailed {
            repo_id: self.repo_id,
            action: self.action,
            error: error.to_string(),
        })
    }
}

impl PersistenceEffect {
    fn failure(&self) -> PersistenceFailure {
        match self {
            Self::UpdateRepositoryPreferences { repo_id, .. } => PersistenceFailure {
                repo_id: Some(*repo_id),
                action: "updating repository preferences",
            },
            Self::PersistSession {
                repo_id, action, ..
            }
            | Self::PersistRecentRepo {
                repo_id, action, ..
            }
            | Self::PersistRepoHistoryMode {
                repo_id, action, ..
            }
            | Self::PersistRepoHistoryModesBatch {
                repo_id, action, ..
            }
            | Self::PersistRepoHistoryAuthorFilter {
                repo_id, action, ..
            }
            | Self::PersistRepoHistoryFocus {
                repo_id, action, ..
            } => PersistenceFailure {
                repo_id: *repo_id,
                action,
            },
            Self::PersistRepoMaintenanceSnooze { .. } => PersistenceFailure {
                repo_id: None,
                action: "remember the maintenance reminder",
            },
        }
    }
}

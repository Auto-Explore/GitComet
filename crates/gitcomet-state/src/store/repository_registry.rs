use super::repository_runtime::RepositoryRuntimes;
use super::worker_channel::StoreWorkerCommand;
use crate::model::AppState;
use gitcomet_core::services::GitRepository;
use std::collections::HashMap;
use std::path::PathBuf;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, LazyLock, Mutex, Weak, mpsc};

pub(super) struct RepositoryTarget<T> {
    pub(super) root: PathBuf,
    pub(super) repository: Option<T>,
    pub(super) parked: bool,
}

struct Subscriber {
    alive: Weak<AtomicBool>,
    sender: mpsc::Sender<StoreWorkerCommand>,
    repositories: Vec<RepositoryTarget<Weak<dyn GitRepository>>>,
    #[cfg(test)]
    publications: usize,
}

static STORES: LazyLock<Mutex<HashMap<u64, Subscriber>>> = LazyLock::new(Mutex::default);

impl Subscriber {
    fn is_live(&self) -> bool {
        self.alive
            .upgrade()
            .is_some_and(|alive| alive.load(Ordering::Acquire))
    }
}

/// A window stops receiving broadcasts on public handle drop. Its worker
/// remains part of the exit barrier until it has scheduled its last write.
pub(super) struct Registration(u64);

impl Drop for Registration {
    fn drop(&mut self) {
        STORES
            .lock()
            .unwrap_or_else(|error| error.into_inner())
            .remove(&self.0);
    }
}

pub(super) fn subscribe(
    id: u64,
    alive: Weak<AtomicBool>,
    sender: mpsc::Sender<StoreWorkerCommand>,
) -> Registration {
    STORES
        .lock()
        .unwrap_or_else(|error| error.into_inner())
        .insert(
            id,
            Subscriber {
                alive,
                sender,
                repositories: Vec::new(),
                #[cfg(test)]
                publications: 0,
            },
        );
    Registration(id)
}

pub(super) fn workers() -> Vec<(u64, mpsc::Sender<StoreWorkerCommand>)> {
    senders(|_| true)
}

pub(super) fn subscribers() -> Vec<(u64, mpsc::Sender<StoreWorkerCommand>)> {
    senders(Subscriber::is_live)
}

fn senders(include: impl Fn(&Subscriber) -> bool) -> Vec<(u64, mpsc::Sender<StoreWorkerCommand>)> {
    let stores = STORES.lock().unwrap_or_else(|error| error.into_inner());
    stores
        .iter()
        .filter(|(_, subscriber)| include(subscriber))
        .map(|(id, subscriber)| (*id, subscriber.sender.clone()))
        .collect()
}

pub(super) fn update_repositories(id: u64, state: &AppState, repos: &mut RepositoryRuntimes) {
    // The worker still owns the state write lock. Do not enter the global
    // lock at all for reductions unrelated to repository membership.
    if repos.published_repo_tabs_rev == Some(state.repo_tabs_rev) {
        return;
    }
    let targets = state
        .repos
        .iter()
        .map(|repo| RepositoryTarget {
            root: repo.spec.workdir.clone(),
            repository: repos.repository(&repo.id).map(Arc::downgrade),
            parked: repo.is_backend_parked(),
        })
        .collect();
    let mut stores = STORES.lock().unwrap_or_else(|error| error.into_inner());
    let Some(subscriber) = stores.get_mut(&id) else {
        return;
    };
    let previous = std::mem::replace(&mut subscriber.repositories, targets);
    repos.published_repo_tabs_rev = Some(state.repo_tabs_rev);
    #[cfg(test)]
    {
        subscriber.publications += 1;
    }
    drop(stores);
    drop(previous);
}

pub(super) fn repository_targets() -> Vec<RepositoryTarget<Arc<dyn GitRepository>>> {
    let stores = STORES.lock().unwrap_or_else(|error| error.into_inner());
    stores
        .values()
        .filter(|subscriber| subscriber.is_live())
        .flat_map(|subscriber| &subscriber.repositories)
        .map(|target| RepositoryTarget {
            root: target.root.clone(),
            repository: target.repository.as_ref().and_then(Weak::upgrade),
            parked: target.parked,
        })
        .collect()
}

#[cfg(test)]
mod tests;

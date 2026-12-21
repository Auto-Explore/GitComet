use gitcomet_core::error::{Error, ErrorKind};
use gitcomet_core::services::{GitRepository, Result};
use std::collections::HashMap;
use std::path::PathBuf;
use std::sync::{Arc, LazyLock, Mutex, RwLock, Weak};

type Gates = HashMap<PathBuf, Weak<RwLock<()>>>;
static GATES: LazyLock<Mutex<Gates>> = LazyLock::new(Mutex::default);

pub(super) fn for_repo(repo: &dyn GitRepository) -> Arc<RwLock<()>> {
    let path = repo
        .common_dir()
        .unwrap_or_else(|| repo.spec().workdir.clone());
    let path = gitcomet_core::path_utils::canonicalize_or_original(path);
    let mut gates = GATES.lock().unwrap_or_else(|error| error.into_inner());
    gates.retain(|_, gate| gate.strong_count() > 0);
    if let Some(gate) = gates.get(&path).and_then(Weak::upgrade) {
        return gate;
    }
    let gate = Arc::new(RwLock::new(()));
    gates.insert(path, Arc::downgrade(&gate));
    gate
}

pub(super) fn with_exclusive_worktree<T>(
    repo: &dyn GitRepository,
    filesystem: &Mutex<gitcomet_core::filesystem::Filesystem>,
    apply: impl FnOnce() -> Result<T>,
) -> Result<T> {
    with_exclusive_repository(repo, Some(filesystem), || {
        super::repository_requirement::check(
            repo,
            gitcomet_core::domain::RepositoryRequirement::WorkingTree,
        )?;
        apply()
    })
}

pub(super) fn with_exclusive_repository<T>(
    repo: &dyn GitRepository,
    filesystem: Option<&Mutex<gitcomet_core::filesystem::Filesystem>>,
    apply: impl FnOnce() -> Result<T>,
) -> Result<T> {
    let gate = for_repo(repo);
    let _mutation = match gate.try_write() {
        Ok(guard) => guard,
        Err(std::sync::TryLockError::Poisoned(error)) => error.into_inner(),
        Err(std::sync::TryLockError::WouldBlock) => {
            return Err(Error::new(ErrorKind::Backend(
                "Another write is in progress. Try again when it finishes.".into(),
            )));
        }
    };
    let _operation = repo.acquire_operation_lease()?;
    let Some(filesystem) = filesystem else {
        return apply();
    };
    let _filesystem = match filesystem.try_lock() {
        Ok(guard) => guard,
        Err(std::sync::TryLockError::Poisoned(error)) => error.into_inner(),
        Err(std::sync::TryLockError::WouldBlock) => {
            return Err(Error::new(ErrorKind::Backend(
                "A filesystem operation is in progress. Try again when it finishes.".into(),
            )));
        }
    };
    apply()
}

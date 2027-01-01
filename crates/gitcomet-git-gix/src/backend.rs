use crate::repo::GixRepo;
use gitcomet_core::error::Error;
use gitcomet_core::path_utils::strip_windows_verbatim_prefix;
use gitcomet_core::services::{
    CancellationToken, GitBackend, GitRepository, RepositoryLocation, RepositoryTabSnapshot,
    Result, WorktreeIgnoreMatcher,
};
use gix::bstr::ByteSlice as _;
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex, Weak};

pub struct GixBackend;

/// Weak working-tree registrations. Matching windows reuse a handle; common
/// repository maintenance also refreshes compatible and incompatible stores
/// held by its other working trees.
static OPEN_REPOS: Mutex<Vec<Weak<GixRepo>>> = Mutex::new(Vec::new());

fn reuse_or_register(
    repo: GixRepo,
    cancellation: Option<&CancellationToken>,
) -> Result<Arc<GixRepo>> {
    let mut stale = Vec::new();
    loop {
        let mut open = OPEN_REPOS
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        if let Some(token) = cancellation {
            token.check_cancelled()?;
        }
        open.retain(|repo| repo.strong_count() > 0);
        let candidate = open.iter().filter_map(Weak::upgrade).find(|existing| {
            existing.identity == repo.identity
                && existing.options == repo.options
                && existing.has_same_opened_mode(&repo)
                && !stale.iter().any(|old| Arc::ptr_eq(old, existing))
        });
        let Some(existing) = candidate else {
            let repo = Arc::new(repo);
            open.push(Arc::downgrade(&repo));
            return Ok(repo);
        };
        // A changed config may require another Git command. Never hold the
        // registry mutex while waiting for a slot. Retry under the lock so a
        // concurrent open can still supply the replacement handle.
        drop(open);
        if existing.ensure_current().is_ok() {
            return Ok(existing);
        }
        stale.push(existing);
    }
}

/// Called under the common repository's maintenance lock. Active readers own
/// their old stores until they finish; all persistent owners switch together.
pub(crate) fn refresh_common_stores(origin: &GixRepo, common: u64) -> Result<()> {
    let open = OPEN_REPOS
        .lock()
        .expect("open repositories")
        .iter()
        .filter_map(Weak::upgrade)
        .filter(|repo| repo.common_identity() == common)
        .collect::<Vec<_>>();
    let result = origin.refresh_object_store();
    for repo in open {
        if !std::ptr::eq(origin, &*repo) {
            let _ = repo.refresh_object_store();
        }
    }
    result
}

pub(crate) fn release_conversion_stores(origin: &GixRepo) -> Result<()> {
    let common = origin.common_identity();
    let open = OPEN_REPOS
        .lock()
        .expect("open repositories")
        .iter()
        .filter_map(Weak::upgrade)
        .filter(|repo| repo.common_identity() == common)
        .collect::<Vec<_>>();
    origin.release_conversion_store()?;
    for repo in &open {
        if !std::ptr::eq(origin, &**repo) {
            repo.release_conversion_store()?;
        }
    }
    origin.release_conversion_identities();
    for repo in open {
        repo.release_conversion_identities();
    }
    Ok(())
}

impl Default for GixBackend {
    fn default() -> Self {
        Self
    }
}

impl GixBackend {
    fn open_impl(
        &self,
        workdir: &Path,
        cancellation: Option<&CancellationToken>,
        options: &gitcomet_core::services::RepositoryOptions,
    ) -> Result<Arc<dyn GitRepository>> {
        if let Some(cancellation) = cancellation {
            cancellation.check_cancelled()?;
        }

        crate::repo::bare::recover_before_open(workdir, cancellation)?;
        let workdir = strip_windows_verbatim_prefix(workdir.canonicalize().map_err(|error| {
            Error::from(error).with_context("canonicalize repository", Some(workdir))
        })?);
        if let Some(cancellation) = cancellation {
            cancellation.check_cancelled()?;
        }

        let repo = crate::open::open_worktree_repo(&workdir)
            .map_err(|e| crate::open::map_open_error(e, "gix open", &workdir))?;
        let _discovery = crate::repo::bare::discovery_lock(repo.common_dir())?;
        // The reftable capability probe, mode discovery and validation of a
        // previously opened handle can each wait for a Git process.
        let open = || -> Result<Arc<dyn GitRepository>> {
            crate::refs::validate_open(&repo, cancellation)?;
            if let Some(cancellation) = cancellation {
                cancellation.check_cancelled()?;
            }
            gitcomet_core::history_perf::register_shared_memory_provider(
                crate::shared_history_memory,
            );
            let repo = GixRepo::new_with_options(workdir, repo.into_sync(), options.clone())?;
            Ok(reuse_or_register(repo, cancellation)?)
        };
        match cancellation {
            Some(token) => crate::util::background::with_command_cancellation(token, open),
            None => open(),
        }
    }
}

fn location_for(repo: &gix::Repository, common_dir: PathBuf) -> RepositoryLocation {
    RepositoryLocation {
        common_dir: Some(common_dir),
        linked: repo.git_dir() != repo.common_dir(),
    }
}

fn locate_repository(workdir: &Path) -> Result<(gix::Repository, RepositoryLocation)> {
    let repo = crate::open::open_worktree_repo(workdir)
        .map_err(|error| crate::open::map_open_error(error, "repository settings", workdir))?;
    let location = location_for(
        &repo,
        strip_windows_verbatim_prefix(repo.common_dir().canonicalize()?),
    );
    Ok((repo, location))
}

impl GitBackend for GixBackend {
    fn repository_superprojects(&self, workdir: &Path) -> Result<Vec<PathBuf>> {
        GixRepo::superprojects(workdir)
    }

    fn repository_location(&self, workdir: &Path) -> Result<RepositoryLocation> {
        locate_repository(workdir).map(|(_, location)| location)
    }

    fn repository_tab_location(
        &self,
        workdir: &Path,
    ) -> Result<(RepositoryLocation, Option<String>)> {
        let (repo, location) = locate_repository(workdir)?;
        let branch = if !location.linked && repo.is_bare() {
            None
        } else {
            crate::refs::head_name(&repo)
                .ok()
                .flatten()
                .map(|name| name.shorten().to_str_lossy().into_owned())
        };
        Ok((location, branch))
    }

    fn repository_tab_tracking(
        &self,
        workdir: &Path,
        cancellation: &CancellationToken,
    ) -> Result<RepositoryTabSnapshot> {
        cancellation.check_cancelled()?;
        // A missing folder must stay an I/O error: gix reports it as "not a
        // repository", the same as a folder that is there without one.
        let workdir = strip_windows_verbatim_prefix(workdir.canonicalize().map_err(|error| {
            Error::from(error).with_context("canonicalize repository", Some(workdir))
        })?);
        let repo = crate::open::open_worktree_repo(&workdir).map_err(|error| {
            crate::open::map_open_error(error, "repository tab tracking", &workdir)
        })?;
        let (_discovery, common_dir) = crate::repo::bare::discovery_lock(repo.common_dir())?;
        Ok(RepositoryTabSnapshot {
            location: location_for(&repo, common_dir),
            tracking: crate::repo::tab_tracking(&repo, cancellation)?,
        })
    }

    fn open_for_settings(&self, workdir: &Path) -> Result<Arc<dyn GitRepository>> {
        let workdir = strip_windows_verbatim_prefix(workdir.canonicalize()?);
        let repo = crate::open::open_worktree_repo(&workdir)
            .map_err(|error| crate::open::map_open_error(error, "repository settings", &workdir))?;
        let _discovery = crate::repo::bare::discovery_lock(repo.common_dir())?;
        Ok(Arc::new(GixRepo::new(workdir, repo.into_sync())?))
    }

    fn repository_watch_info(
        &self,
        workdir: &Path,
    ) -> Result<Option<gitcomet_core::services::RepositoryWatchInfo>> {
        crate::ignore::repository_watch_info(workdir).map(Some)
    }

    fn open(&self, workdir: &Path) -> Result<Arc<dyn GitRepository>> {
        self.open_impl(workdir, None, &Default::default())
    }

    fn open_with_options(
        &self,
        workdir: &Path,
        options: &gitcomet_core::services::RepositoryOptions,
    ) -> Result<Arc<dyn GitRepository>> {
        self.open_impl(workdir, None, options)
    }

    fn open_cancellable_with_options(
        &self,
        workdir: &Path,
        options: &gitcomet_core::services::RepositoryOptions,
        cancellation: &CancellationToken,
    ) -> Result<Arc<dyn GitRepository>> {
        self.open_impl(workdir, Some(cancellation), options)
    }

    fn release_object_stores(&self, common_dir: &Path) {
        // Upgraded first so reopening runs without the registry lock.
        let open = OPEN_REPOS
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
            .iter()
            .filter_map(Weak::upgrade)
            .collect::<Vec<_>>();
        let mut released = std::collections::HashSet::new();
        for repo in open {
            if repo.common_dir_impl() == common_dir && released.insert(repo.common_identity()) {
                let Ok(_operation) = repo.operation_lease() else {
                    continue;
                };
                let _ = repo.reopen_object_store();
            }
        }
    }

    fn open_cancellable(
        &self,
        workdir: &Path,
        cancellation: &CancellationToken,
    ) -> Result<Arc<dyn GitRepository>> {
        self.open_impl(workdir, Some(cancellation), &Default::default())
    }

    fn worktree_ignore_matcher(
        &self,
        workdir: &Path,
    ) -> Result<Option<Box<dyn WorktreeIgnoreMatcher>>> {
        crate::ignore::GixWorktreeIgnoreMatcher::load(workdir)
            .map(|matcher| Some(Box::new(matcher) as Box<dyn WorktreeIgnoreMatcher>))
    }
}

#[test]
fn revalidating_a_changed_config_never_blocks_unrelated_registrations() {
    use crate::test_support::{git_success, init_test_repo, open_repo};
    use crate::util::background::with_command_cancellation;
    use crate::util::process_budget::{ProcessBudget, ProcessPriority, with_git_process_budget};
    use gitcomet_core::error::ErrorKind;
    use std::time::Duration;

    static BUDGET: ProcessBudget = ProcessBudget::new(1, 0);
    let first = tempfile::tempdir().unwrap();
    let second = tempfile::tempdir().unwrap();
    init_test_repo(first.path());
    init_test_repo(second.path());
    let original = reuse_or_register(open_repo(first.path()), None).unwrap();
    git_success(first.path(), &["config", "test.changed", "yes"]);
    let reopen = open_repo(first.path());
    let unrelated = open_repo(second.path());
    let held = BUDGET
        .acquire(ProcessPriority::Background, || false)
        .unwrap();
    let token = CancellationToken::new();
    std::thread::scope(|scope| {
        let pending = scope.spawn(|| {
            with_git_process_budget(&BUDGET, || {
                with_command_cancellation(&token, || {
                    reuse_or_register(reopen, Some(&token)).map(drop)
                })
            })
        });
        BUDGET.wait_for_waiter();
        let (tx, rx) = std::sync::mpsc::channel();
        scope.spawn(move || {
            let _ = tx.send(reuse_or_register(unrelated, None).map(drop));
        });
        let registered = rx.recv_timeout(Duration::from_secs(2));
        token.cancel();
        drop(held);
        registered.expect("registry remained available").unwrap();
        let error = pending.join().unwrap().unwrap_err();
        assert!(matches!(error.kind(), ErrorKind::Cancelled));
    });
    let next = reuse_or_register(open_repo(first.path()), None).unwrap();
    assert!(Arc::ptr_eq(&original, &next));
}

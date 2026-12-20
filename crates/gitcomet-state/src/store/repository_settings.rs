use super::executor::{StoreExecutorPool, TaskExecutor};
use super::repository_preferences::PreferenceHub;
use crate::model::{RepositoryKey, RepositoryPreferenceUpdate};
use gitcomet_core::error::{Error, ErrorKind};
use gitcomet_core::git_network::{ProxyPolicy, RemoteConnectionTest};
use gitcomet_core::services::{
    CancellationToken, GitBackend, GitRepository, RepositoryLocation, Result,
};
use std::collections::BTreeMap;
use std::path::{Path, PathBuf};
use std::sync::Arc;

mod git_flow;
pub use git_flow::{GitFlowSettings, GitFlowSettingsChange};

#[derive(Clone, Debug, Eq, PartialEq)]
pub struct RepositorySettingsTarget {
    pub key: RepositoryKey,
    pub workdir: PathBuf,
    pub linked: bool,
    pub custom_name: Option<String>,
}

#[derive(Clone)]
pub struct RepositorySettings {
    backend: Arc<dyn GitBackend>,
    hub: Arc<PreferenceHub>,
}

pub struct RepositoryLookup {
    settings: RepositorySettings,
    names: BTreeMap<String, String>,
}

impl RepositorySettings {
    pub fn shared(backend: Arc<dyn GitBackend>) -> Self {
        Self::new(backend, PreferenceHub::shared())
    }

    pub(super) fn new(backend: Arc<dyn GitBackend>, hub: Arc<PreferenceHub>) -> Self {
        Self { backend, hub }
    }

    pub fn lookup(&self) -> RepositoryLookup {
        RepositoryLookup {
            settings: self.clone(),
            names: self
                .hub
                .session_path
                .as_deref()
                .map(crate::session::repository_names)
                .unwrap_or_default(),
        }
    }

    pub fn save_name(
        &self,
        target: RepositorySettingsTarget,
        name: String,
    ) -> smol::channel::Receiver<Result<()>> {
        self.save_update(target, RepositoryPreferenceUpdate::CustomName(Some(name)))
    }

    /// Saves the repository's proxy rule; `None` inherits the global one.
    pub fn save_proxy(
        &self,
        target: RepositorySettingsTarget,
        rule: Option<ProxyPolicy>,
    ) -> smol::channel::Receiver<Result<()>> {
        self.save_update(target, RepositoryPreferenceUpdate::Proxy(rule))
    }

    /// The repository's own proxy rule, as last saved by any window.
    pub fn proxy_rule(&self, key: &RepositoryKey) -> Option<ProxyPolicy> {
        match self.hub.latest(key) {
            Some(snapshot) => snapshot.preferences.proxy.clone(),
            None => self
                .hub
                .session_path
                .as_deref()
                .and_then(|path| crate::session::repository_proxy(path, &key.storage_key())),
        }
    }

    /// Tests how the repository reaches its HTTP remote under `policy`, on a
    /// pool of its own so a slow network never delays local work.
    pub fn test_connection(
        &self,
        target: RepositorySettingsTarget,
        policy: ProxyPolicy,
        cancellation: CancellationToken,
    ) -> smol::channel::Receiver<Result<RemoteConnectionTest>> {
        let (tx, rx) = smol::channel::bounded(1);
        let settings = self.clone();
        TaskExecutor::shared_for_store(StoreExecutorPool::RemoteMetadata, 2).spawn(move || {
            let result = settings
                .open_target(&target)
                .and_then(|repo| repo.test_remote_connection(&policy, &cancellation));
            let _ = tx.try_send(result);
        });
        rx
    }

    fn save_update(
        &self,
        target: RepositorySettingsTarget,
        update: RepositoryPreferenceUpdate,
    ) -> smol::channel::Receiver<Result<()>> {
        let (tx, rx) = smol::channel::bounded(1);
        let settings = self.clone();
        TaskExecutor::shared_for_store(
            StoreExecutorPool::Metadata,
            super::executor::metadata_worker_threads(),
        )
        .spawn(move || {
            if let Err(error) = settings.prepare_save(&target) {
                let _ = tx.try_send(Err(error));
                return;
            }
            TaskExecutor::shared_for_store(StoreExecutorPool::SessionPersist, 1).spawn(move || {
                let _ = tx.try_send(
                    settings
                        .hub
                        .update(target.key, &update)
                        .map_err(Error::from),
                );
            });
        });
        rx
    }

    fn prepare_save(&self, target: &RepositorySettingsTarget) -> Result<()> {
        if let Some(snapshot) = self.hub.latest(&target.key) {
            let location = self.backend.repository_location(&target.workdir)?;
            let key = location_key(&target.workdir, location);
            target.verify(&key)?;
            target.verify(&snapshot.key)?;
            return Ok(());
        }
        let repo = self.open_target(target)?;
        let (current, _) = self
            .hub
            .initialize(target.key.clone(), &target.workdir, repo.as_ref());
        target.verify(&current.key)
    }

    fn open_target(&self, target: &RepositorySettingsTarget) -> Result<Arc<dyn GitRepository>> {
        let repo = self.backend.open_for_settings(&target.workdir)?;
        target.verify(&RepositoryKey::for_repository(
            repo.as_ref(),
            &target.workdir,
        ))?;
        Ok(repo)
    }
}

fn location_key(workdir: &Path, location: RepositoryLocation) -> RepositoryKey {
    location
        .common_dir
        .map(RepositoryKey::CommonDir)
        .unwrap_or_else(|| RepositoryKey::Worktree(workdir.to_owned()))
}

impl RepositorySettingsTarget {
    fn verify(&self, key: &RepositoryKey) -> Result<()> {
        if self.key != *key {
            return Err(Error::new(ErrorKind::Backend(
                "The repository has changed. Reopen Repository Settings.".into(),
            )));
        }
        Ok(())
    }
}

impl RepositoryLookup {
    pub fn superprojects(&self, workdir: &Path) -> Result<Vec<PathBuf>> {
        self.settings.backend.repository_superprojects(workdir)
    }

    pub fn resolve(&self, workdir: &Path) -> Result<RepositorySettingsTarget> {
        let location = self.settings.backend.repository_location(workdir)?;
        Ok(self.target(workdir, location))
    }

    pub fn resolve_tab(
        &self,
        workdir: &Path,
    ) -> Result<(RepositorySettingsTarget, Option<String>)> {
        let (location, branch) = self.settings.backend.repository_tab_location(workdir)?;
        Ok((self.target(workdir, location), branch))
    }

    pub fn target(&self, workdir: &Path, location: RepositoryLocation) -> RepositorySettingsTarget {
        let linked = location.linked;
        let key = location_key(workdir, location);
        let custom_name = match self.settings.hub.latest(&key) {
            Some(snapshot) => snapshot.preferences.custom_name.clone(),
            None => self.names.get(&key.storage_key()).cloned(),
        };
        RepositorySettingsTarget {
            key,
            workdir: workdir.to_owned(),
            linked,
            custom_name,
        }
    }
}

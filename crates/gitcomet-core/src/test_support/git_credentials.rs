use crate::auth::provided::{GitCredentialProvider, install_git_credential_provider};
use std::sync::{Mutex, MutexGuard};

pub struct InstalledGitCredentialProvider {
    _one_at_a_time: MutexGuard<'static, ()>,
}

pub fn install(provider: Option<GitCredentialProvider>) -> InstalledGitCredentialProvider {
    static ONE_AT_A_TIME: Mutex<()> = Mutex::new(());
    let one_at_a_time = ONE_AT_A_TIME.lock().unwrap_or_else(|e| e.into_inner());
    install_git_credential_provider(provider);
    InstalledGitCredentialProvider {
        _one_at_a_time: one_at_a_time,
    }
}

impl Drop for InstalledGitCredentialProvider {
    fn drop(&mut self) {
        install_git_credential_provider(None);
    }
}

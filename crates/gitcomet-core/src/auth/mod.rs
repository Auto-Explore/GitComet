pub mod askpass;
mod challenge;
pub mod provided;

pub use askpass::validate_passphrase;
pub use challenge::{
    AuthChallenge, AuthOutcome, PassphraseValidation, remember_verified_passphrase,
};

use std::cell::RefCell;
use std::collections::BTreeMap;
use std::rc::Rc;
use std::sync::{Mutex, MutexGuard, OnceLock};

pub const GITCOMET_AUTH_KIND_ENV: &str = "GITCOMET_AUTH_KIND";
pub const GITCOMET_AUTH_USERNAME_ENV: &str = "GITCOMET_AUTH_USERNAME";
pub const GITCOMET_AUTH_SECRET_ENV: &str = "GITCOMET_AUTH_SECRET";
pub const GITCOMET_AUTH_CACHE_SIZE_ENV: &str = "GITCOMET_AUTH_CACHE_SIZE";
pub const GITCOMET_AUTH_CACHE_PROMPT_ENV_PREFIX: &str = "GITCOMET_AUTH_CACHE_PROMPT_";
pub const GITCOMET_AUTH_CACHE_SECRET_ENV_PREFIX: &str = "GITCOMET_AUTH_CACHE_SECRET_";

pub const GITCOMET_AUTH_KIND_USERNAME_PASSWORD: &str = "username_password";
pub const GITCOMET_AUTH_KIND_PASSPHRASE: &str = "passphrase";
pub const GITCOMET_AUTH_KIND_PASSPHRASE_CACHED: &str = "passphrase_cached";
pub const GITCOMET_AUTH_KIND_HOST_VERIFICATION: &str = "host_verification";

/// Diagnostic trailer describing an earlier SSH passphrase prompt. Whether
/// authentication needs input is carried separately by [`AuthOutcome`].
pub const SSH_PASSPHRASE_PROMPT_MARKER: &str = "SSH key passphrase prompt:";

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum GitAuthKind {
    UsernamePassword,
    Passphrase,
    HostVerification,
}

#[derive(Clone, Eq, PartialEq)]
pub struct StagedGitAuth {
    pub kind: GitAuthKind,
    pub username: Option<String>,
    pub secret: String,
    pub challenge: Option<AuthChallenge>,
}

#[derive(Clone, Eq, PartialEq)]
pub struct CachedPassphraseEntry {
    pub prompt: String,
    pub secret: String,
}

impl std::fmt::Debug for StagedGitAuth {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        const REDACTED: &str = "<redacted>";

        f.debug_struct("StagedGitAuth")
            .field("kind", &self.kind)
            .field("username", &self.username.as_ref().map(|_| REDACTED))
            .field("secret", &REDACTED)
            .finish()
    }
}

impl std::fmt::Debug for CachedPassphraseEntry {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        const REDACTED: &str = "<redacted>";

        f.debug_struct("CachedPassphraseEntry")
            .field("prompt", &self.prompt)
            .field("secret", &REDACTED)
            .finish()
    }
}

#[derive(Default)]
struct WorkerAuth {
    pending: Option<StagedGitAuth>,
    scopes: Vec<(Rc<()>, Option<StagedGitAuth>)>,
}

impl WorkerAuth {
    fn current(&mut self) -> &mut Option<StagedGitAuth> {
        match self.scopes.last_mut() {
            Some((_, answer)) => answer,
            None => &mut self.pending,
        }
    }
}

// Neither a second worker nor a prompt cancellation on the UI thread may
// overwrite another worker's input. Only an explicit handoff is shared.
thread_local! {
    static WORKER_AUTH: RefCell<WorkerAuth> = RefCell::default();
}
static SHARED_AUTH: Mutex<Option<StagedGitAuth>> = Mutex::new(None);

struct SessionPassphrase {
    secret: String,
    key: Option<(std::path::PathBuf, [u8; 32])>,
}

fn session_passphrase_slot() -> &'static Mutex<BTreeMap<String, SessionPassphrase>> {
    static SLOT: OnceLock<Mutex<BTreeMap<String, SessionPassphrase>>> = OnceLock::new();
    SLOT.get_or_init(|| Mutex::new(BTreeMap::new()))
}

/// Lock a mutex, recovering from poison if a prior holder panicked.
fn lock_or_recover<T>(m: &Mutex<T>) -> MutexGuard<'_, T> {
    m.lock().unwrap_or_else(|e| e.into_inner())
}

pub fn clear_staged_git_auth() {
    WORKER_AUTH.with_borrow_mut(|worker| *worker.current() = None);
    *lock_or_recover(&SHARED_AUTH) = None;
}

pub fn clear_session_passphrase() {
    let mut guard = lock_or_recover(session_passphrase_slot());
    guard.clear();
}

/// Stage input that can be taken once from any thread. Effect workers use
/// [`ScopedStagedGitAuth`] to keep independent operations separate.
pub fn stage_git_auth(auth: StagedGitAuth) {
    WORKER_AUTH.with_borrow_mut(|worker| worker.pending = None);
    *lock_or_recover(&SHARED_AUTH) = Some(auth);
}

pub fn stage_git_auth_for_current_thread(auth: StagedGitAuth) {
    WORKER_AUTH.with_borrow_mut(|worker| *worker.current() = Some(auth));
}

pub fn take_staged_git_auth() -> Option<StagedGitAuth> {
    WORKER_AUTH.with_borrow_mut(|worker| {
        // After the first answer, further prompts in this operation must
        // leave both outer scopes and cross-thread handoffs untouched.
        if let Some((_, answer)) = worker.scopes.last_mut() {
            return answer.take();
        }
        worker
            .pending
            .take()
            .or_else(|| lock_or_recover(&SHARED_AUTH).take())
    })
}

/// Production caching goes through `remember_verified_passphrase`; tests use
/// this to seed an unbound entry.
#[cfg(test)]
pub(crate) fn remember_session_passphrase(prompt: &str, passphrase: &str) {
    if prompt.is_empty() || passphrase.is_empty() {
        return;
    }

    let mut guard = lock_or_recover(session_passphrase_slot());
    guard.insert(
        prompt.to_string(),
        SessionPassphrase {
            secret: passphrase.to_string(),
            key: None,
        },
    );
}

pub fn load_session_passphrases() -> Vec<CachedPassphraseEntry> {
    let mut guard = lock_or_recover(session_passphrase_slot());
    guard.retain(|_, entry| {
        entry.key.as_ref().is_none_or(|(path, fingerprint)| {
            challenge::key_fingerprint(path).as_ref() == Some(fingerprint)
        })
    });
    guard
        .iter()
        .map(|(prompt, entry)| CachedPassphraseEntry {
            prompt: prompt.clone(),
            secret: entry.secret.clone(),
        })
        .collect()
}

/// Stages thread-owned credentials and clears them again on drop.
///
/// Effect executors hold this guard for the whole effect run so credentials
/// are never left staged for another thread, whether the run succeeds, fails,
/// or panics. The `Rc` gives each scope an identity and keeps cleanup on
/// the staging thread.
#[must_use = "dropping this guard discards the staged credentials"]
pub struct ScopedStagedGitAuth(Rc<()>);

impl ScopedStagedGitAuth {
    pub fn stage(auth: StagedGitAuth) -> Self {
        let scope = Self(Rc::new(()));
        WORKER_AUTH.with_borrow_mut(|worker| {
            worker.pending = None;
            worker.scopes.push((Rc::clone(&scope.0), Some(auth)));
        });
        scope
    }
}

impl Drop for ScopedStagedGitAuth {
    fn drop(&mut self) {
        WORKER_AUTH.with_borrow_mut(|worker| {
            worker.scopes.retain(|(id, _)| !Rc::ptr_eq(id, &self.0));
        });
    }
}

#[cfg(test)]
mod tests {
    use super::{
        GitAuthKind, StagedGitAuth, clear_session_passphrase, load_session_passphrases,
        remember_session_passphrase,
    };
    use crate::test_support::child_test::in_isolated_auth_test;

    #[test]
    fn concurrent_git_workers_keep_their_own_staged_auth() {
        use super::{ScopedStagedGitAuth, clear_staged_git_auth, take_staged_git_auth};

        let input = |name: &str| StagedGitAuth {
            kind: GitAuthKind::UsernamePassword,
            username: Some(name.to_string()),
            secret: "test".into(),
            challenge: None,
        };

        // Force the other operation to stage, consume and drop its input
        // while this operation is still waiting to use its own.
        let first = input("first");
        let _scope = ScopedStagedGitAuth::stage(first.clone());
        {
            let nested = input("nested");
            let _nested = ScopedStagedGitAuth::stage(nested.clone());
            assert_eq!(take_staged_git_auth(), Some(nested));
            assert!(take_staged_git_auth().is_none());
        }
        std::thread::spawn(move || {
            assert!(take_staged_git_auth().is_none());
            let second = input("second");
            {
                let _scope = ScopedStagedGitAuth::stage(second.clone());
                assert_eq!(take_staged_git_auth(), Some(second));
                assert!(take_staged_git_auth().is_none());
            }
            drop(ScopedStagedGitAuth::stage(input("unused")));
            assert!(take_staged_git_auth().is_none());
            clear_staged_git_auth();
        })
        .join()
        .unwrap();
        assert_eq!(take_staged_git_auth(), Some(first));
        assert!(take_staged_git_auth().is_none());
    }

    #[test]
    fn retiring_a_scope_early_does_not_clear_or_revive_another_answer() {
        use super::{ScopedStagedGitAuth, take_staged_git_auth};

        let answer = StagedGitAuth {
            kind: GitAuthKind::HostVerification,
            username: None,
            secret: "yes".into(),
            challenge: None,
        };
        let earlier = ScopedStagedGitAuth::stage(StagedGitAuth {
            secret: "no".into(),
            ..answer.clone()
        });
        let newer = ScopedStagedGitAuth::stage(answer.clone());
        drop(earlier);
        assert_eq!(take_staged_git_auth(), Some(answer));
        drop(newer);
        assert!(take_staged_git_auth().is_none());
    }

    #[test]
    fn staged_git_auth_debug_redacts_sensitive_fields() {
        let auth = StagedGitAuth {
            kind: GitAuthKind::UsernamePassword,
            username: Some("alice".to_string()),
            secret: "token-123".to_string(),
            challenge: None,
        };

        let rendered = format!("{auth:?}");
        assert!(rendered.contains("StagedGitAuth"));
        assert!(rendered.contains("<redacted>"));
        assert!(!rendered.contains("alice"));
        assert!(!rendered.contains("token-123"));
    }

    #[test]
    fn session_passphrase_round_trips_and_clears() {
        if !in_isolated_auth_test(module_path!(), "session_passphrase_round_trips_and_clears") {
            return;
        }
        assert!(load_session_passphrases().is_empty());

        remember_session_passphrase("Enter passphrase for key '/tmp/key-a':", "ssh-passphrase-a");
        remember_session_passphrase("Enter passphrase for key '/tmp/key-b':", "ssh-passphrase-b");

        assert_eq!(load_session_passphrases().len(), 2);
        assert_eq!(
            load_session_passphrases()
                .iter()
                .find(|entry| entry.prompt == "Enter passphrase for key '/tmp/key-a':")
                .map(|entry| entry.secret.as_str()),
            Some("ssh-passphrase-a")
        );
        assert_eq!(
            load_session_passphrases()
                .iter()
                .find(|entry| entry.prompt == "Enter passphrase for key '/tmp/key-b':")
                .map(|entry| entry.secret.as_str()),
            Some("ssh-passphrase-b")
        );

        clear_session_passphrase();
        assert!(load_session_passphrases().is_empty());
    }

    #[test]
    fn remember_session_passphrase_overwrites_by_prompt() {
        if !in_isolated_auth_test(
            module_path!(),
            "remember_session_passphrase_overwrites_by_prompt",
        ) {
            return;
        }
        remember_session_passphrase("Enter passphrase for key '/tmp/key-a':", "first");
        remember_session_passphrase("Enter passphrase for key '/tmp/key-a':", "second");

        assert_eq!(load_session_passphrases().len(), 1);
        assert_eq!(load_session_passphrases()[0].secret, "second");
    }
}

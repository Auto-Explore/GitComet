use gitcomet_core::auth::askpass::PromptAuth;
use gitcomet_core::auth::load_session_passphrases;
use gitcomet_core::services::{CancellationToken, Result};
use std::cell::RefCell;

thread_local! {
    static BACKGROUND_GIT: RefCell<Option<Option<PromptAuth>>> = const { RefCell::new(None) };
    static COMMAND_CANCELLATIONS: RefCell<Vec<CancellationToken>> = const { RefCell::new(Vec::new()) };
}

/// Commands issued by nested synchronous helpers inherit every outer
/// cancellation token. The guard must be dropped on the entering thread.
#[must_use]
pub(crate) struct CommandCancellationScope(std::marker::PhantomData<std::rc::Rc<()>>);

impl CommandCancellationScope {
    pub(crate) fn enter(cancellation: &CancellationToken) -> Result<Self> {
        cancellation.check_cancelled()?;
        COMMAND_CANCELLATIONS.with(|tokens| tokens.borrow_mut().push(cancellation.clone()));
        Ok(Self(std::marker::PhantomData))
    }
}

impl Drop for CommandCancellationScope {
    fn drop(&mut self) {
        COMMAND_CANCELLATIONS.with(|tokens| tokens.borrow_mut().pop());
    }
}

pub(crate) fn with_command_cancellation<T>(
    cancellation: &CancellationToken,
    run: impl FnOnce() -> Result<T>,
) -> Result<T> {
    let _scope = CommandCancellationScope::enter(cancellation)?;
    let result = run();
    cancellation.check_cancelled()?;
    result
}

struct BackgroundGitScope(Option<Option<PromptAuth>>);

impl Drop for BackgroundGitScope {
    fn drop(&mut self) {
        BACKGROUND_GIT.with(|slot| slot.replace(self.0.take()));
    }
}

pub(crate) fn with_background_git<T>(
    cancellation: &CancellationToken,
    run: impl FnOnce() -> Result<T>,
) -> Result<T> {
    with_command_cancellation(cancellation, || {
        let auth = PromptAuth::from_cached_passphrases(load_session_passphrases());
        let _scope = BackgroundGitScope(BACKGROUND_GIT.with(|slot| slot.replace(Some(auth))));
        run()
    })
}

pub(super) fn background_git_enabled() -> bool {
    BACKGROUND_GIT.with(|slot| slot.borrow().is_some())
}

pub(super) fn background_git_auth() -> Option<Option<PromptAuth>> {
    BACKGROUND_GIT.with(|slot| slot.borrow().clone())
}

pub(super) fn command_scope_cancelled() -> bool {
    COMMAND_CANCELLATIONS.with(|tokens| tokens.borrow().iter().any(CancellationToken::is_cancelled))
}

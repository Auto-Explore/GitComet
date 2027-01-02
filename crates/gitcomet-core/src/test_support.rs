//! Shared test doubles for crates that consume the Git service contracts.
//!
//! Production implementations deliberately have to implement every required
//! [`GitRepository`] operation. Tests that only need a repository to exist —
//! to be handed to a reducer, or to stand in a backend map — use
//! [`UnconfiguredRepository`], which answers `Unsupported` to everything but
//! [`GitRepository::spec`].
//!
//! A test that needs real behavior implements [`GitRepository`] directly rather
//! than configuring a double: the trait's own provided methods already supply
//! the unsupported fallbacks, so only the required operations have to be
//! spelled out.

// Links the setup that runs before `main` in every test binary using this module.
use gitcomet_test_startup as _;

use crate::domain::{
    Branch, CommitDetails, CommitId, DiffTarget, LogCursor, LogPage, ReflogEntry, Remote,
    RemoteBranch, RepoSpec, RepoStatus, StashEntry,
};
use crate::error::{Error, ErrorKind};
use crate::services::{CommandOutput, GitRepository, PullMode, Result};
use std::path::{Path, PathBuf};

pub mod child_test;
pub mod git_credentials;
pub mod git_fixture;
pub mod git_lfs;
pub mod git_tool;
pub mod http_remote;
#[cfg(unix)]
pub mod localized_git;
pub mod script;
pub mod symlink;

/// Deadlock guard for tests awaiting real disk or Git work, including time
/// queued behind other writers. With parallel Git for Windows processes,
/// even starting each command in a multi-step operation can take seconds.
pub const IO_TIMEOUT: std::time::Duration = if cfg!(windows) {
    std::time::Duration::from_secs(60)
} else {
    std::time::Duration::from_secs(10)
};

fn unsupported<T>() -> Result<T> {
    Err(Error::new(ErrorKind::Unsupported(
        "test repository: this operation is not configured",
    )))
}

/// A repository that exists but does nothing.
///
/// Every required operation answers `Unsupported`; every provided operation
/// keeps the fallback [`GitRepository`] defines for it. Useful wherever a test
/// needs a `dyn GitRepository` for its identity or its [`RepoSpec`] and never
/// calls through it.
pub struct UnconfiguredRepository {
    spec: RepoSpec,
}

impl UnconfiguredRepository {
    pub fn new(workdir: impl Into<PathBuf>) -> Self {
        Self {
            spec: RepoSpec {
                workdir: workdir.into(),
            },
        }
    }
}

impl GitRepository for UnconfiguredRepository {
    fn spec(&self) -> &RepoSpec {
        &self.spec
    }

    fn log_head_page(
        &self,
        _limit: usize,
        _cursor: Option<&LogCursor>,
        cancellation: &crate::services::CancellationToken,
    ) -> Result<std::sync::Arc<LogPage>> {
        cancellation.check_cancelled()?;

        unsupported()
    }

    fn commit_details(&self, _id: &CommitId) -> Result<CommitDetails> {
        unsupported()
    }

    fn reflog_head(&self, _limit: usize) -> Result<Vec<ReflogEntry>> {
        unsupported()
    }

    fn current_branch(&self, cancellation: &crate::services::CancellationToken) -> Result<String> {
        cancellation.check_cancelled()?;

        unsupported()
    }

    fn list_branches(
        &self,
        cancellation: &crate::services::CancellationToken,
    ) -> Result<Vec<Branch>> {
        cancellation.check_cancelled()?;

        unsupported()
    }

    fn list_remotes(
        &self,
        cancellation: &crate::services::CancellationToken,
    ) -> Result<Vec<Remote>> {
        cancellation.check_cancelled()?;

        unsupported()
    }

    fn list_remote_branches(
        &self,
        cancellation: &crate::services::CancellationToken,
    ) -> Result<Vec<RemoteBranch>> {
        cancellation.check_cancelled()?;

        unsupported()
    }

    fn status(&self, cancellation: &crate::services::CancellationToken) -> Result<RepoStatus> {
        cancellation.check_cancelled()?;

        unsupported()
    }

    fn diff_unified(&self, _target: &DiffTarget) -> Result<String> {
        unsupported()
    }

    fn create_branch(&self, _name: &str, _target: &CommitId) -> Result<()> {
        unsupported()
    }

    fn delete_branch(&self, _name: &str) -> Result<()> {
        unsupported()
    }

    fn checkout_branch(&self, _name: &str) -> Result<()> {
        unsupported()
    }

    fn checkout_commit(&self, _id: &CommitId) -> Result<()> {
        unsupported()
    }

    fn stash_create(&self, _message: &str, _include_untracked: bool) -> Result<()> {
        unsupported()
    }

    fn stash_list(
        &self,
        cancellation: &crate::services::CancellationToken,
    ) -> Result<Vec<StashEntry>> {
        cancellation.check_cancelled()?;

        unsupported()
    }

    fn stash_apply(&self, _commit: &CommitId) -> Result<()> {
        unsupported()
    }

    fn stash_drop(&self, _index: usize) -> Result<()> {
        unsupported()
    }

    fn stage(&self, _paths: &[&Path]) -> Result<()> {
        unsupported()
    }

    fn unstage(&self, _paths: &[&Path]) -> Result<()> {
        unsupported()
    }

    fn commit_with_outcome(
        &self,
        _message: &str,
    ) -> Result<crate::services::CommitOperationOutcome> {
        unsupported()
    }

    fn fetch_all(&self, _prune: bool) -> Result<crate::services::CommandOutput> {
        unsupported()
    }

    fn pull(
        &self,
        _mode: PullMode,
        _scope: crate::services::PullFetchScope,
    ) -> Result<CommandOutput> {
        unsupported()
    }

    fn push_with_output(&self) -> Result<CommandOutput> {
        unsupported()
    }

    fn discard_worktree_changes_with_submodules(
        &self,
        _paths: &[&Path],
        _policy: crate::submodule_checkout::SubmoduleCheckoutPolicy,
        _target: crate::submodule_checkout::DiscardTarget,
    ) -> Result<crate::submodule_checkout::SubmoduleCheckoutReport> {
        unsupported()
    }
}

#[cfg(test)]
mod tests {
    use super::UnconfiguredRepository;
    use crate::error::ErrorKind;
    use crate::services::GitRepository;
    use std::path::PathBuf;

    #[cfg(unix)]
    #[test]
    fn test_binaries_start_with_a_raised_descriptor_limit() {
        use rustix::process::{Resource, getrlimit};

        const INITIAL_LIMIT: &str = "GITCOMET_TEST_INITIAL_NOFILE";
        let limit = getrlimit(Resource::Nofile);
        if let Ok(initial) = std::env::var(INITIAL_LIMIT) {
            let initial: u64 = initial.parse().unwrap();
            assert!(
                limit.current.is_none_or(|soft| soft > initial),
                "started at {initial}, got {limit:?}"
            );
            return;
        }

        // Leave room for an increase even when the hard limit is 256 or less.
        let hard = limit.maximum.unwrap_or(u64::MAX);
        let initial = hard.saturating_sub(1).min(256);
        let mut command = std::process::Command::new("sh");
        command
            .env(INITIAL_LIMIT, initial.to_string())
            .arg("-c")
            .arg(format!(r#"ulimit -Sn {initial} && exec "$0" "$@""#))
            .arg(std::env::current_exe().unwrap());
        super::child_test::run(
            &mut command,
            module_path!(),
            "test_binaries_start_with_a_raised_descriptor_limit",
        );
    }

    #[test]
    fn unconfigured_repository_reports_its_spec_and_refuses_everything_else() {
        let repository = UnconfiguredRepository::new("/tmp/unconfigured");
        assert_eq!(
            repository.spec().workdir,
            PathBuf::from("/tmp/unconfigured")
        );
        let error = repository
            .current_branch(&crate::services::CancellationToken::new())
            .expect_err("an unconfigured operation must be unsupported");
        assert!(matches!(error.kind(), ErrorKind::Unsupported(_)));
    }
}

/// The types the stubs below name, whichever module declares them.
#[doc(hidden)]
pub mod stub_types {
    pub use crate::domain::*;
    pub use crate::services::*;
}

/// Stubs the named required [`GitRepository`] methods inside an `impl` block,
/// for a fake that only answers a few calls. Each stub panics when reached; one
/// that takes a cancellation token reports a cancelled token first, as a real
/// repository would.
///
/// ```ignore
/// impl GitRepository for Repo {
///     fn spec(&self) -> &RepoSpec { &self.spec }
///     fn status(&self, _: &CancellationToken) -> Result<RepoStatus> { Ok(self.status.clone()) }
///     gitcomet_core::unimplemented_repository_methods!(commit_details, reflog_head);
/// }
/// ```
#[macro_export]
macro_rules! unimplemented_repository_methods {
    () => {};
    (log_head_page $(, $($rest:ident),* $(,)?)?) => {
        fn log_head_page(&self, _limit: usize, _cursor: Option<&$crate::test_support::stub_types::LogCursor>, cancellation: &$crate::test_support::stub_types::CancellationToken) -> $crate::test_support::stub_types::Result<std::sync::Arc<$crate::test_support::stub_types::LogPage>> {
            cancellation.check_cancelled()?;
            unimplemented!()
        }
        $crate::unimplemented_repository_methods!($($($rest),*)?);
    };
    (commit_details $(, $($rest:ident),* $(,)?)?) => {
        fn commit_details(&self, _id: &$crate::test_support::stub_types::CommitId) -> $crate::test_support::stub_types::Result<$crate::test_support::stub_types::CommitDetails> {
            unimplemented!()
        }
        $crate::unimplemented_repository_methods!($($($rest),*)?);
    };
    (reflog_head $(, $($rest:ident),* $(,)?)?) => {
        fn reflog_head(&self, _limit: usize) -> $crate::test_support::stub_types::Result<Vec<$crate::test_support::stub_types::ReflogEntry>> {
            unimplemented!()
        }
        $crate::unimplemented_repository_methods!($($($rest),*)?);
    };
    (current_branch $(, $($rest:ident),* $(,)?)?) => {
        fn current_branch(&self, cancellation: &$crate::test_support::stub_types::CancellationToken) -> $crate::test_support::stub_types::Result<String> {
            cancellation.check_cancelled()?;
            unimplemented!()
        }
        $crate::unimplemented_repository_methods!($($($rest),*)?);
    };
    (list_branches $(, $($rest:ident),* $(,)?)?) => {
        fn list_branches(&self, cancellation: &$crate::test_support::stub_types::CancellationToken) -> $crate::test_support::stub_types::Result<Vec<$crate::test_support::stub_types::Branch>> {
            cancellation.check_cancelled()?;
            unimplemented!()
        }
        $crate::unimplemented_repository_methods!($($($rest),*)?);
    };
    (list_remotes $(, $($rest:ident),* $(,)?)?) => {
        fn list_remotes(&self, cancellation: &$crate::test_support::stub_types::CancellationToken) -> $crate::test_support::stub_types::Result<Vec<$crate::test_support::stub_types::Remote>> {
            cancellation.check_cancelled()?;
            unimplemented!()
        }
        $crate::unimplemented_repository_methods!($($($rest),*)?);
    };
    (list_remote_branches $(, $($rest:ident),* $(,)?)?) => {
        fn list_remote_branches(&self, cancellation: &$crate::test_support::stub_types::CancellationToken) -> $crate::test_support::stub_types::Result<Vec<$crate::test_support::stub_types::RemoteBranch>> {
            cancellation.check_cancelled()?;
            unimplemented!()
        }
        $crate::unimplemented_repository_methods!($($($rest),*)?);
    };
    (status $(, $($rest:ident),* $(,)?)?) => {
        fn status(&self, cancellation: &$crate::test_support::stub_types::CancellationToken) -> $crate::test_support::stub_types::Result<$crate::test_support::stub_types::RepoStatus> {
            cancellation.check_cancelled()?;
            unimplemented!()
        }
        $crate::unimplemented_repository_methods!($($($rest),*)?);
    };
    (diff_unified $(, $($rest:ident),* $(,)?)?) => {
        fn diff_unified(&self, _target: &$crate::test_support::stub_types::DiffTarget) -> $crate::test_support::stub_types::Result<String> {
            unimplemented!()
        }
        $crate::unimplemented_repository_methods!($($($rest),*)?);
    };
    (create_branch $(, $($rest:ident),* $(,)?)?) => {
        fn create_branch(&self, _name: &str, _target: &$crate::test_support::stub_types::CommitId) -> $crate::test_support::stub_types::Result<()> {
            unimplemented!()
        }
        $crate::unimplemented_repository_methods!($($($rest),*)?);
    };
    (delete_branch $(, $($rest:ident),* $(,)?)?) => {
        fn delete_branch(&self, _name: &str) -> $crate::test_support::stub_types::Result<()> {
            unimplemented!()
        }
        $crate::unimplemented_repository_methods!($($($rest),*)?);
    };
    (checkout_branch $(, $($rest:ident),* $(,)?)?) => {
        fn checkout_branch(&self, _name: &str) -> $crate::test_support::stub_types::Result<()> {
            unimplemented!()
        }
        $crate::unimplemented_repository_methods!($($($rest),*)?);
    };
    (checkout_commit $(, $($rest:ident),* $(,)?)?) => {
        fn checkout_commit(&self, _id: &$crate::test_support::stub_types::CommitId) -> $crate::test_support::stub_types::Result<()> {
            unimplemented!()
        }
        $crate::unimplemented_repository_methods!($($($rest),*)?);
    };
    (stash_create $(, $($rest:ident),* $(,)?)?) => {
        fn stash_create(&self, _message: &str, _include_untracked: bool) -> $crate::test_support::stub_types::Result<()> {
            unimplemented!()
        }
        $crate::unimplemented_repository_methods!($($($rest),*)?);
    };
    (stash_list $(, $($rest:ident),* $(,)?)?) => {
        fn stash_list(&self, cancellation: &$crate::test_support::stub_types::CancellationToken) -> $crate::test_support::stub_types::Result<Vec<$crate::test_support::stub_types::StashEntry>> {
            cancellation.check_cancelled()?;
            unimplemented!()
        }
        $crate::unimplemented_repository_methods!($($($rest),*)?);
    };
    (stash_apply $(, $($rest:ident),* $(,)?)?) => {
        fn stash_apply(&self, _commit: &$crate::test_support::stub_types::CommitId) -> $crate::test_support::stub_types::Result<()> {
            unimplemented!()
        }
        $crate::unimplemented_repository_methods!($($($rest),*)?);
    };
    (stash_drop $(, $($rest:ident),* $(,)?)?) => {
        fn stash_drop(&self, _index: usize) -> $crate::test_support::stub_types::Result<()> {
            unimplemented!()
        }
        $crate::unimplemented_repository_methods!($($($rest),*)?);
    };
    (stage $(, $($rest:ident),* $(,)?)?) => {
        fn stage(&self, _paths: &[&std::path::Path]) -> $crate::test_support::stub_types::Result<()> {
            unimplemented!()
        }
        $crate::unimplemented_repository_methods!($($($rest),*)?);
    };
    (unstage $(, $($rest:ident),* $(,)?)?) => {
        fn unstage(&self, _paths: &[&std::path::Path]) -> $crate::test_support::stub_types::Result<()> {
            unimplemented!()
        }
        $crate::unimplemented_repository_methods!($($($rest),*)?);
    };
    (commit_with_outcome $(, $($rest:ident),* $(,)?)?) => {
        fn commit_with_outcome(&self, _message: &str) -> $crate::test_support::stub_types::Result<$crate::test_support::stub_types::CommitOperationOutcome> {
            unimplemented!()
        }
        $crate::unimplemented_repository_methods!($($($rest),*)?);
    };
    (fetch_all $(, $($rest:ident),* $(,)?)?) => {
        fn fetch_all(&self, _prune: bool) -> $crate::test_support::stub_types::Result<$crate::test_support::stub_types::CommandOutput> {
            unimplemented!()
        }
        $crate::unimplemented_repository_methods!($($($rest),*)?);
    };
    (pull $(, $($rest:ident),* $(,)?)?) => {
        fn pull(&self, _mode: $crate::test_support::stub_types::PullMode, _scope: $crate::test_support::stub_types::PullFetchScope) -> $crate::test_support::stub_types::Result<$crate::test_support::stub_types::CommandOutput> {
            unimplemented!()
        }
        $crate::unimplemented_repository_methods!($($($rest),*)?);
    };
    (push_with_output $(, $($rest:ident),* $(,)?)?) => {
        fn push_with_output(&self) -> $crate::test_support::stub_types::Result<$crate::test_support::stub_types::CommandOutput> {
            unimplemented!()
        }
        $crate::unimplemented_repository_methods!($($($rest),*)?);
    };
    (discard_worktree_changes_with_submodules $(, $($rest:ident),* $(,)?)?) => {
        fn discard_worktree_changes_with_submodules(&self, _paths: &[&std::path::Path], _policy: $crate::submodule_checkout::SubmoduleCheckoutPolicy, _target: $crate::submodule_checkout::DiscardTarget) -> $crate::test_support::stub_types::Result<$crate::submodule_checkout::SubmoduleCheckoutReport> {
            unimplemented!()
        }
        $crate::unimplemented_repository_methods!($($($rest),*)?);
    };
}

mod backend;
#[doc(hidden)]
pub mod command_trace;
mod ignore;
mod open;
mod refs;
mod repo;
#[cfg(feature = "benchmarks")]
#[doc(hidden)]
pub mod status_trace;
#[cfg(any(test, feature = "test-support"))]
mod test_support;
mod util;

pub use backend::GixBackend;
pub use repo::large_files::repository_uses_lfs;
pub use repo::{LooseMergeBackend, LooseMergeFiles};

#[cfg(any(test, feature = "test-support"))]
#[doc(hidden)]
pub use test_support::{
    allow_test_repo_local_mergetool_command, install_test_git_command_environment,
    open_test_repo_with_trusted_config,
};

/// Optional decoded retention and caller-pinned allocations, in bytes, followed
/// by optional retained row count. Pinned bytes may overlap retained bytes.
#[doc(hidden)]
pub fn shared_history_memory() -> (usize, usize, usize) {
    repo::shared_history_memory()
}

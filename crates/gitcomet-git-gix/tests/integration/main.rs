//! The backend's integration tests in one binary. Each module was a separate
//! test crate before; nextest still runs every test in its own process.

#[path = "../support/extension_formats.rs"]
#[allow(dead_code)]
mod formats;
#[path = "../support/git_cli.rs"]
mod git_cli;
#[path = "../support/source_audit.rs"]
mod source_audit;
#[path = "../support/test_git_env.rs"]
mod test_git_env;

mod annex;
mod apply_file_change;
mod backend;
mod background_fetch;
mod blame;
mod branch_ops;
mod cherry_pick;
mod commit_authors;
#[cfg(unix)]
mod commit_diff_header;
mod commit_signature;
mod comparison;
mod conflict_base_checkout;
mod git_cli_scoreboard;
mod git_flow;
mod git_flow_finish;
mod git_flow_foreign;
mod git_flow_hooks;
mod git_flow_preflight;
mod git_flow_safety;
mod git_flow_shared;
mod git_flow_undo;
mod git_flow_update;
mod git_history;
mod git_hooks;
mod git_ops_trace;
mod gitignore;
mod large_files;
mod log;
mod maintenance;
mod operation_identity;
mod operation_lease_guard;
mod patch;
mod pathspec_api_guard;
mod ref_name_confusion;
mod refs;
mod refs_api_guard;
mod refs_review_regressions;
mod reftable;
mod remote_management;
mod revert;
mod sha256;
mod squash;
mod ssh_signing_passphrase;
mod status;
mod structural_patch;
mod submodule_checkout;
mod submodule_sync;
mod submodules;
mod tag_push;
mod text_encoding;
mod upstream;
mod upstream_divergence;
mod worktrees;

// Staged auth and cached passphrases are process-wide: hold this while staging
// or clearing either.
pub(crate) fn auth_test_lock() -> std::sync::MutexGuard<'static, ()> {
    static LOCK: std::sync::Mutex<()> = std::sync::Mutex::new(());
    LOCK.lock().unwrap_or_else(|error| error.into_inner())
}

/// Whether the git under test is at least `needed`; the caller skips its test
/// when it is not. Probed once: a refresh racing another test's probe returns
/// the unprobed runtime, which would skip the test.
pub(crate) fn git_is_at_least(needed: gitcomet_core::process::GitVersion) -> bool {
    static VERSION: std::sync::OnceLock<Option<gitcomet_core::process::GitVersion>> =
        std::sync::OnceLock::new();
    let supported = VERSION
        .get_or_init(|| gitcomet_core::process::refresh_git_runtime().version())
        .is_some_and(|version| version >= needed);
    if !supported {
        eprintln!("skipping: git older than {needed}");
    }
    supported
}

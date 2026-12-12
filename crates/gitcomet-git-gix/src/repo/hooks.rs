//! Where hook scripts live and which of them Git would run.

use std::path::{Path, PathBuf};

/// The hooks directory: `override_path` when given (Git Flow's
/// `gitflow.path.hooks`), else `core.hooksPath`, else the common git
/// directory's `hooks`. A relative path is relative to where hooks run, the
/// worktree root. `None` when `core.hooksPath` can't be read.
pub(super) fn hooks_dir(repo: &gix::Repository, override_path: Option<&Path>) -> Option<PathBuf> {
    let root = repo.workdir().unwrap_or(repo.git_dir());
    if let Some(path) = override_path {
        return Some(root.join(path));
    }
    match repo.config_snapshot().trusted_path("core.hooksPath") {
        Ok(Some(path)) => Some(root.join(path)),
        Ok(None) => Some(repo.common_dir().join("hooks")),
        Err(_) => None,
    }
}

/// Git's `find_hook`: an executable file, which Windows reads as any file,
/// with or without `.exe`.
#[cfg(unix)]
pub(super) fn is_hook_program(path: &Path) -> bool {
    use std::os::unix::fs::PermissionsExt as _;
    std::fs::metadata(path).is_ok_and(|metadata| metadata.permissions().mode() & 0o111 != 0)
}

#[cfg(not(unix))]
pub(super) fn is_hook_program(path: &Path) -> bool {
    path.exists() || path.with_extension("exe").exists()
}

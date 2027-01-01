//! Where hook scripts live, which of them Git would run, and running Git
//! Flow's.

use super::GixRepo;
use crate::util::{
    bytes_to_text_preserving_utf8, git_index_write_cmd_for, run_git_flow_hook_output,
};
use gitcomet_core::error::{Error, ErrorKind};
use gitcomet_core::git_flow::hooks::FlowHookRequest;
use gitcomet_core::git_flow::run::FlowRefusal;
use gitcomet_core::process::background_command;
use gitcomet_core::services::{CancellationToken, CommandOutput, Result};
use std::path::{Component, Path, PathBuf};
use std::process::Command;

/// Windows can't run a script itself, so Git for Windows' `sh` runs it.
const RUN_THROUGH_SH: bool = cfg!(windows);
/// The `!sh` alias Git runs the script through, with Git's own PATH, which
/// holds its bundled `sh`.
const SH_ALIAS: &str = "git-flow-hook-shell";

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

/// Whether Git runs a hook here for any of `events`: one configured for the
/// event, or an executable by that name in the hooks directory. Disabled
/// configured hooks count too, and so does a hooks directory that can't be
/// read: callers only take the slower way then.
pub(super) fn runs_any_hook(repo: &gix::Repository, events: &[&str]) -> bool {
    let config = repo.config_snapshot();
    let configured = config
        .plumbing()
        .sections_by_name("hook")
        .into_iter()
        .flatten()
        .any(|section| {
            section
                .values("event")
                .iter()
                .any(|event| events.iter().any(|name| event == name))
        });
    let Some(hooks) = hooks_dir(repo, None) else {
        return true;
    };
    configured || events.iter().any(|name| is_hook_program(&hooks.join(name)))
}

/// A name that joins onto the hooks directory as one entry inside it.
fn is_one_file_name(name: &str) -> bool {
    let mut components = Path::new(name).components();
    matches!(components.next(), Some(Component::Normal(_))) && components.next().is_none()
}

impl GixRepo {
    pub(super) fn run_git_flow_hook_impl(
        &self,
        request: &FlowHookRequest,
        cancellation: &CancellationToken,
    ) -> Result<Option<CommandOutput>> {
        cancellation.check_cancelled()?;
        if !is_one_file_name(&request.name) {
            return Err(Error::new(ErrorKind::GitFlow(
                FlowRefusal::InvalidHookName {
                    name: request.name.clone(),
                },
            )));
        }
        let repo = self.repo_with_current_config()?;
        let dir =
            hooks_dir(&repo, request.hooks_path.as_deref().map(Path::new)).ok_or_else(|| {
                Error::new(ErrorKind::Backend(
                    "core.hooksPath can't be read, so Git Flow's hooks can't be found".to_owned(),
                ))
            })?;
        let script = dir.join(&request.name);
        if !is_hook_program(&script) {
            return Ok(None);
        }
        let mut command = script_command(&self.spec.workdir, &script, RUN_THROUGH_SH);
        command
            .args(&request.args)
            .envs(request.env.iter().map(|(key, value)| (key, value)))
            .current_dir(&self.spec.workdir);
        let output = run_git_flow_hook_output(command, &request.name, cancellation)?;
        Ok(Some(CommandOutput {
            command: request.name.clone(),
            stdout: bytes_to_text_preserving_utf8(&output.stdout),
            stderr: bytes_to_text_preserving_utf8(&output.stderr),
            exit_code: output.status.code(),
        }))
    }
}

/// The script itself, which reads its own `#!` line; or, `through_sh`, Git
/// running `sh <script>` as an alias from the worktree root.
fn script_command(workdir: &Path, script: &Path, through_sh: bool) -> Command {
    if !through_sh {
        return background_command(script);
    }
    let mut command = git_index_write_cmd_for(workdir);
    command
        .arg("-c")
        .arg(format!("alias.{SH_ALIAS}=!sh"))
        .arg(SH_ALIAS)
        .arg(script.to_string_lossy().replace('\\', "/"));
    command
}

#[cfg(test)]
mod tests;

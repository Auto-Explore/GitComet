use super::mergetool::{
    GitConfigScope, git_config_get_bool, git_config_get_bool_with_scope, git_config_get_with_scope,
    stable_repo_tool_fingerprint,
};
use super::mergetool_builtin::builtin_tool_key;
use crate::util::{git_command_failed_error, run_git_background_output_until_done};
use gitcomet_core::domain::{DiffTarget, ExternalDiffFiles};
use gitcomet_core::error::{Error, ErrorKind};
use gitcomet_core::services::{CancellationToken, Result};
use std::process::Command;

const SNAPSHOT_ID_AND_MODE: [&str; 2] = ["0", "100644"];

pub(super) struct Difftool {
    name: String,
    command: Option<String>,
    path: Option<String>,
    private_merge_output: bool,
    trust_exit_code: bool,
}

fn selection(
    repo: &gix::Repository,
    scope: GitConfigScope,
) -> Result<Option<(&'static str, String)>> {
    for key in ["diff.guitool", "diff.tool"] {
        if let Some(name) = git_config_get_with_scope(repo, key, scope)?
            && !name.trim().is_empty()
        {
            return Ok(Some((key, name)));
        }
    }
    Ok(None)
}

fn consent_key(repo: &gix::Repository, name: &str) -> String {
    let root = repo.workdir().unwrap_or_else(|| repo.git_dir());
    let fingerprint = stable_repo_tool_fingerprint(root, name);
    let product = gitcomet_core::identity::current().git_tool_name();
    format!("{product}.difftool.allowrepolocalcmd-{fingerprint}")
}

fn untrusted(repo: &gix::Repository, name: &str, key: &str) -> Error {
    let consent = consent_key(repo, name);
    Error::new(ErrorKind::Backend(format!(
        "Repository-local {key} requires consent.\n\n\
         Review this repository’s tool configuration. Run this command only if you trust it.\n\n\
         git config --global {consent} true"
    )))
}

fn tool_setting(
    repo: &gix::Repository,
    name: &str,
    field: &str,
    allow_local: bool,
) -> Result<Option<(&'static str, String)>> {
    let scope = if allow_local {
        GitConfigScope::Any
    } else {
        GitConfigScope::Trusted
    };
    for section in ["difftool", "mergetool"] {
        let key = format!("{section}.{name}.{field}");
        if let Some(value) = git_config_get_with_scope(repo, &key, scope)? {
            return Ok(Some((section, value)));
        }
        if !allow_local
            && git_config_get_with_scope(repo, &key, GitConfigScope::Repository)?.is_some()
        {
            return Err(untrusted(repo, name, &key));
        }
    }
    Ok(None)
}

pub(super) fn resolve(repo: &gix::Repository) -> Result<Option<Difftool>> {
    let Some((key, mut name)) = selection(repo, GitConfigScope::Any)? else {
        return Ok(None);
    };
    let allow_local =
        git_config_get_bool_with_scope(repo, &consent_key(repo, &name), GitConfigScope::Global)?
            .unwrap_or(false);
    if !allow_local && builtin_tool_key(&name).is_none() {
        let Some((_, trusted)) = selection(repo, GitConfigScope::Trusted)? else {
            return Err(untrusted(repo, &name, key));
        };
        name = trusted;
    }
    if name.contains(['/', '\\', '=', '\n', '\r', '\0']) {
        return Err(Error::new(ErrorKind::Backend(
            "Git’s diff tool must be a tool name. Use difftool.<name>.path for an executable."
                .into(),
        )));
    }
    let (command, private_merge_output) = match tool_setting(repo, &name, "cmd", allow_local)? {
        Some((section, command)) => (Some(command), section == "mergetool"),
        None => (None, builtin_tool_key(&name) == Some("smerge")),
    };
    Ok(Some(Difftool {
        command,
        private_merge_output,
        path: tool_setting(repo, &name, "path", allow_local)?.map(|(_, path)| path),
        trust_exit_code: git_config_get_bool(repo, "difftool.trustExitCode")?.unwrap_or(false),
        name,
    }))
}

impl Difftool {
    pub(super) fn run(
        self,
        mut git: Command,
        target: &DiffTarget,
        files: ExternalDiffFiles,
        cancellation: &CancellationToken,
    ) -> Result<()> {
        let merged = if self.private_merge_output {
            &files.new
        } else {
            target
                .file_path()
                .ok_or_else(|| Error::new(ErrorKind::Unsupported("Select one file to compare.")))?
        };
        let name = self.name;
        let builtin_kdiff3 = self.command.is_none() && name == "kdiff3";
        git.arg("--no-pager")
            .arg("-c")
            .arg(format!(
                "difftool.{name}.cmd={}",
                self.command.unwrap_or_default()
            ))
            .arg("-c")
            .arg(format!(
                "difftool.{name}.path={}",
                self.path.unwrap_or_default()
            ))
            .env_remove("GIT_CONFIG")
            .env_remove("GIT_DIFFTOOL_EXTCMD")
            .env_remove("GIT_DIFFTOOL_DIRDIFF")
            .env_remove("GIT_DIFFTOOL_PROMPT")
            .env("GIT_DIFFTOOL_NO_PROMPT", "1")
            .env(
                "GIT_DIFFTOOL_TRUST_EXIT_CODE",
                self.trust_exit_code.to_string(),
            )
            .env("GIT_DIFF_TOOL", &name)
            .arg("difftool--helper")
            .arg(merged)
            .arg(files.old)
            .args(SNAPSHOT_ID_AND_MODE)
            .arg(files.new)
            .args(SNAPSHOT_ID_AND_MODE);
        let label = format!("git difftool ({name})");
        let output = run_git_background_output_until_done(git, &label, cancellation)?;
        let kdiff3_exit = builtin_kdiff3 && output.stderr.is_empty();
        if gitcomet_core::external_tool::diff_succeeded(output.status, kdiff3_exit) {
            Ok(())
        } else {
            Err(git_command_failed_error(&label, output))
        }
    }
}

use crate::repo::large_files::{ANNEX_FILTER_DRIVER, LFS_FILTER_DRIVER};
use crate::repo::mergetool::{
    GitConfigScope, git_config_get_bool_with_scope, git_config_get_with_scope,
    stable_repo_tool_fingerprint,
};
use crate::util::{git_command_failed_error, run_git_preview_output};
use gitcomet_core::error::{Error, ErrorKind};
use gitcomet_core::services::{CancellationToken, Result};
use std::collections::BTreeMap;
use std::process::Command;

#[derive(Default)]
struct ScopedCommand<'a> {
    trusted: Option<&'a str>,
    repository: Option<&'a str>,
}

impl ScopedCommand<'_> {
    fn resolve(&self, repo: &gix::Repository, driver: &str, field: &str) -> Result<Option<String>> {
        let key = format!("filter.{driver}.{field}");
        let trusted = git_config_get_with_scope(repo, &key, GitConfigScope::Trusted)?
            .or_else(|| self.trusted.map(str::to_owned));
        let Some(local) = self.repository else {
            return Ok(trusted);
        };
        let root = repo.workdir().unwrap_or_else(|| repo.git_dir());
        let fingerprint = stable_repo_tool_fingerprint(root, driver);
        let product = gitcomet_core::identity::current().git_tool_name();
        let consent = format!("{product}.difftool.allowrepolocalfilter-{fingerprint}");
        if git_config_get_bool_with_scope(repo, &consent, GitConfigScope::Trusted)?.unwrap_or(false)
        {
            return Ok(Some(local.to_owned()));
        }
        if trusted.is_some() {
            return Ok(trusted);
        }
        Err(Error::new(ErrorKind::Backend(format!(
            "Repository-local {key} requires consent.\n\n\
             Review this repository’s checkout filter. Run this command only if you trust it.\n\n\
             git config --global {consent} true"
        ))))
    }
}

#[derive(Default)]
struct Driver<'a> {
    process: ScopedCommand<'a>,
    smudge: ScopedCommand<'a>,
}

fn invalid_config() -> Error {
    Error::new(ErrorKind::Unsupported(
        "Invalid Git checkout filter configuration.",
    ))
}

fn drivers(listing: &[u8]) -> Result<BTreeMap<&str, Driver<'_>>> {
    let mut drivers = BTreeMap::<&str, Driver<'_>>::new();
    let listing = std::str::from_utf8(listing).map_err(|_| invalid_config())?;
    let mut fields = listing.split_terminator('\0');
    while let Some(scope) = fields.next() {
        let entry = fields.next().ok_or_else(invalid_config)?;
        let (key, value) = entry.split_once('\n').ok_or_else(invalid_config)?;
        let (name, field) = key
            .strip_prefix("filter.")
            .and_then(|k| k.rsplit_once('.'))
            .ok_or_else(invalid_config)?;
        let driver = drivers.entry(name).or_default();
        let command = match field {
            "process" => &mut driver.process,
            "smudge" => &mut driver.smudge,
            _ => return Err(invalid_config()),
        };
        let value = (!value.is_empty()).then_some(value);
        match scope {
            "system" | "global" | "command" => command.trusted = value,
            "local" | "worktree" => command.repository = value,
            _ => return Err(invalid_config()),
        }
    }
    Ok(drivers)
}

fn active_driver(attributes: &[u8]) -> Result<Option<&str>> {
    let mut fields = attributes.split(|&byte| byte == 0);
    while let Some(path) = fields.next() {
        if path.is_empty() {
            break;
        }
        let name = fields.next().ok_or_else(invalid_config)?;
        let value = fields.next().ok_or_else(invalid_config)?;
        if name == b"filter" {
            return std::str::from_utf8(value)
                .map(Some)
                .map_err(|_| invalid_config());
        }
    }
    Ok(None)
}

pub(super) fn configure(
    checkout: &mut Command,
    mut config: Command,
    repo: &gix::Repository,
    attributes: &[u8],
    cancellation: &CancellationToken,
) -> Result<()> {
    config.env_remove("GIT_CONFIG").args([
        "--no-pager",
        "config",
        "--null",
        "--includes",
        "--show-scope",
        "--get-regexp",
        r"^filter\..*\.(smudge|process)$",
    ]);
    let label = "git config (checkout filters)";
    let output = run_git_preview_output(config, label, cancellation)?;
    if !output.status.success() && output.status.code() != Some(1) {
        return Err(git_command_failed_error(label, output));
    }
    let active = active_driver(attributes)?;
    let mut drivers = drivers(&output.stdout)?;
    for name in [LFS_FILTER_DRIVER, ANNEX_FILTER_DRIVER]
        .into_iter()
        .chain(active)
    {
        drivers.entry(name).or_default();
    }
    for (name, driver) in drivers {
        if name.contains(['=', '\n', '\r', '\0']) {
            return Err(invalid_config());
        }
        let managed = matches!(name, LFS_FILTER_DRIVER | ANNEX_FILTER_DRIVER);
        let (process, smudge) = if Some(name) == active && !managed {
            (
                driver.process.resolve(repo, name, "process")?,
                driver.smudge.resolve(repo, name, "smudge")?,
            )
        } else {
            (None, None)
        };
        let required = process.is_some() || smudge.is_some();
        if process.is_some() || smudge.is_none() {
            let process = process.unwrap_or_default();
            checkout
                .arg("-c")
                .arg(format!("filter.{name}.process={process}"));
        }
        let smudge = smudge.unwrap_or_default();
        checkout
            .arg("-c")
            .arg(format!("filter.{name}.smudge={smudge}"));
        if required || managed {
            checkout
                .arg("-c")
                .arg(format!("filter.{name}.required={required}"));
        }
    }
    Ok(())
}

use super::GixRepo;
use super::remotes::{
    Integration, NO_COLOR_CONFIG, remote_name_is_config_key_safe, tracking_refs_for_remote_branch,
};
use crate::util::{run_git_simple, validate_ref_like_arg};
use gitcomet_core::domain::Upstream;
use gitcomet_core::error::{Error, ErrorKind};
use gitcomet_core::services::{CommandOutput, PullFetchScope, PullMode, Result};
use gitcomet_core::text_utils::{redact_url_userinfo, shell_single_quote};
use gix::bstr::ByteSlice as _;
use std::process::Command;

struct PullTarget {
    repository: String,
    source_ref: gix::refs::FullName,
}

impl PullTarget {
    fn new(repository: String, source_ref: String) -> Result<Self> {
        validate_ref_like_arg(&repository, "pull repository").map_err(|error| {
            Error::new(ErrorKind::Unsupported(
                "Pull requires a repository name or URL. Configure the branch's upstream before pulling.",
            ))
            .with_source(error)
        })?;
        if !source_ref.starts_with("refs/") {
            return Err(Error::new(ErrorKind::Unsupported(
                "Pull requires a full upstream ref. Configure the branch's upstream before pulling.",
            )));
        }
        let source_ref = gix::refs::FullName::try_from(source_ref).map_err(|error| {
            Error::new(ErrorKind::Unsupported(
                "Pull requires an exact upstream ref. Configure the branch's upstream before pulling.",
            ))
            .with_source(error)
        })?;
        Ok(Self {
            repository,
            source_ref,
        })
    }
}

fn pull_command_label(command: &Command) -> String {
    std::iter::once("git".to_string())
        .chain(gitcomet_core::wsl::git_args(command).map(|argument| {
            let argument = redact_url_userinfo(&argument.to_string_lossy());
            if !argument.is_empty()
                && argument
                    .bytes()
                    .all(|byte| byte.is_ascii_alphanumeric() || b"_./:@%+=,-".contains(&byte))
            {
                argument
            } else {
                shell_single_quote(&argument)
            }
        }))
        .collect::<Vec<_>>()
        .join(" ")
}

pub(super) fn unique_tracking_ref(repo: &gix::Repository, upstream: &Upstream) -> Result<String> {
    let source_ref = format!("refs/heads/{}", upstream.branch);
    let tracking_refs = tracking_refs_for_remote_branch(repo, upstream)?;
    let [tracking_ref] = tracking_refs.as_slice() else {
        return Err(Error::new(ErrorKind::Unsupported(
            "The upstream needs one tracking destination. Check the remote's fetch mapping.",
        )));
    };
    for remote_name in repo.remote_names() {
        let remote = repo.find_remote(remote_name.as_bstr()).map_err(|error| {
            Error::new(ErrorKind::Unsupported(
                "Cannot resolve the tracking destination. Check the configured remote fetch mappings.",
            ))
            .with_source(error)
        })?;
        let matches = gix::refspec::MatchGroup::from_fetch_specs(
            remote
                .refspecs(gix::remote::Direction::Fetch)
                .iter()
                .map(|spec| spec.to_ref())
                .filter(|spec| spec.destination().is_some()),
        )
        .match_rhs(std::iter::once(gix::refspec::match_group::Item {
            full_ref_name: tracking_ref.as_bytes().as_bstr(),
            target: None,
            object: None,
        }));
        for mapping in matches.mappings {
            let is_target = remote_name.as_bstr() == upstream.remote.as_bytes().as_bstr()
                && matches!(mapping.lhs,
                    gix::refspec::match_group::SourceRef::FullName(source)
                    if source.as_ref() == source_ref.as_bytes().as_bstr());
            if !is_target {
                return Err(Error::new(ErrorKind::Unsupported(
                    "The tracking destination belongs to multiple upstreams. Configure a unique fetch mapping.",
                )));
            }
        }
    }
    Ok(tracking_ref.clone())
}

impl PullTarget {
    fn configured(repo: &gix::Repository, branch: &str) -> Result<Option<Self>> {
        let config = repo.config_snapshot();
        let config = config.plumbing();
        let subsection = Some(gix::bstr::BStr::new(branch));
        let repository = config.raw_value_by("branch", subsection, "remote").ok();
        let merges = config
            .raw_values_by("branch", subsection, "merge")
            .unwrap_or_default();
        if repository.is_none() && merges.is_empty() {
            return Ok(None);
        }
        let (Some(repository), Some(source_ref)) = (repository, merges.first()) else {
            return Err(Error::new(ErrorKind::Unsupported(
                "The upstream configuration is incomplete. Set an upstream before pulling.",
            )));
        };
        if merges.iter().any(|merge| merge != source_ref) {
            return Err(Error::new(ErrorKind::Unsupported(
                "Pull requires one upstream. Configure a single branch merge ref before pulling.",
            )));
        }
        let repository = repository.to_str().map_err(|error| {
            Error::new(ErrorKind::Unsupported("The pull repository must be UTF-8."))
                .with_source(error)
        })?;
        let source_ref = source_ref.to_str().map_err(|error| {
            Error::new(ErrorKind::Unsupported("The pull source ref must be UTF-8."))
                .with_source(error)
        })?;
        PullTarget::new(repository.to_string(), source_ref.to_string()).map(Some)
    }
}

pub(super) fn upstream_matches(
    repo: &gix::Repository,
    branch: &str,
    expected: Option<&Upstream>,
) -> Result<bool> {
    Ok(match (PullTarget::configured(repo, branch)?, expected) {
        (None, None) => true,
        (Some(target), Some(expected)) => {
            target.repository == expected.remote
                && target.source_ref.as_bstr().strip_prefix(b"refs/heads/")
                    == Some(expected.branch.as_bytes())
        }
        _ => false,
    })
}

impl GixRepo {
    fn pull_command(&self, target: &PullTarget, mode: PullMode, scope: PullFetchScope) -> Command {
        let mut command = self.git_index_write_cmd();
        command.args(NO_COLOR_CONFIG);
        command.args(["-c", "fetch.pruneTags=false"]);
        if remote_name_is_config_key_safe(&target.repository) && !target.repository.contains("://")
        {
            command
                .arg("-c")
                .arg(format!("remote.{}.pruneTags=false", target.repository));
        }
        command.args(["pull", "--progress"]);
        match mode {
            PullMode::Default | PullMode::FastForwardIfPossible => {
                command.arg("--ff");
            }
            PullMode::Merge => {
                command.args(["--no-rebase", "--ff"]);
            }
            PullMode::FastForwardOnly => {
                command.arg("--ff-only");
            }
            PullMode::Rebase => {
                command.arg("--rebase");
            }
        }
        command.args(["--no-prune", "--"]).arg(&target.repository);
        match scope {
            PullFetchScope::UpstreamBranch => {
                command.arg(target.source_ref.as_bstr().to_string());
            }
            PullFetchScope::AllBranches => {}
        }
        command
    }

    fn pull_target(
        &self,
        target: &PullTarget,
        mode: PullMode,
        scope: PullFetchScope,
    ) -> Result<CommandOutput> {
        let command = self.pull_command(target, mode, scope);
        let label = pull_command_label(&command);
        if let Some(operation) = gitcomet_core::git_operation::current() {
            operation.emit(
                gitcomet_core::git_operation::GitOperationEvent::CommandInvocation {
                    command: label.clone(),
                },
            );
        }
        self.run_integrating_git(command, &label, Integration::MergeOrRebase)
    }

    fn configured_remote_scope(
        &self,
        target: &PullTarget,
        scope: PullFetchScope,
    ) -> Result<PullFetchScope> {
        match scope {
            PullFetchScope::UpstreamBranch => Ok(PullFetchScope::UpstreamBranch),
            PullFetchScope::AllBranches => {
                let names_a_remote = self
                    .list_remotes_impl()?
                    .iter()
                    .any(|remote| remote.name == target.repository);
                Ok(if names_a_remote {
                    PullFetchScope::AllBranches
                } else {
                    PullFetchScope::UpstreamBranch
                })
            }
        }
    }

    pub(super) fn pull_with_output_impl(
        &self,
        mode: PullMode,
        scope: PullFetchScope,
    ) -> Result<CommandOutput> {
        let branch = self.current_branch_name()?.ok_or_else(|| {
            Error::new(ErrorKind::Unsupported(
                "Pull requires a checked-out branch. Check out a branch before pulling.",
            ))
        })?;
        if let Some(target) = PullTarget::configured(&self.reopen_repo()?, &branch)? {
            let scope = self.configured_remote_scope(&target, scope)?;
            return self.pull_target(&target, mode, scope);
        }

        let remote = self.preferred_remote_name()?.ok_or_else(|| {
            Error::new(ErrorKind::Unsupported(
                "No remote is configured. Add a remote and set an upstream before pulling.",
            ))
        })?;
        let target = PullTarget::new(remote, format!("refs/heads/{branch}"))?;
        let repo = self.reopen_repo()?;
        let tracking_ref = unique_tracking_ref(
            &repo,
            &Upstream {
                remote: target.repository.clone(),
                branch: branch.clone(),
            },
        )?;

        let output = self.pull_target(&target, mode, PullFetchScope::UpstreamBranch)?;
        let mut set_upstream = self.git_workdir_cmd();
        set_upstream
            .args(["branch", "--set-upstream-to"])
            .arg(tracking_ref)
            .arg("--")
            .arg(&branch);
        let label = pull_command_label(&set_upstream);
        run_git_simple(set_upstream, &label)?;
        Ok(output)
    }

    pub(super) fn pull_branch_with_output_impl(
        &self,
        remote: &str,
        branch: &str,
    ) -> Result<CommandOutput> {
        validate_ref_like_arg(branch, "branch name")?;
        let target = PullTarget::new(remote.to_string(), format!("refs/heads/{branch}"))?;
        self.pull_target(&target, PullMode::Merge, PullFetchScope::UpstreamBranch)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn command_labels_quote_arguments_and_mask_url_credentials_without_changing_argv() {
        let mut command = Command::new("git");
        command.args([
            "-C",
            "/work/a b's repo",
            "pull",
            "--rebase",
            "--",
            "https://test-token@example.test/repo.git",
            "refs/heads/topic;echo",
        ]);
        assert_eq!(
            pull_command_label(&command),
            "git -C '/work/a b'\"'\"'s repo' pull --rebase -- 'https://***@example.test/repo.git' 'refs/heads/topic;echo'"
        );
        assert!(
            command
                .get_args()
                .any(|arg| arg == "https://test-token@example.test/repo.git")
        );
        command.arg("ssh://user:test-password@example.test/repo.git");
        let label = pull_command_label(&command);
        assert!(label.ends_with("'ssh://user:***@example.test/repo.git'"));
        assert!(!label.contains("test-password"));
    }
}

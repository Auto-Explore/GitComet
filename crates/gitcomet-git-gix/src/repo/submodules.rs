use super::comparison::{
    NumstatCounts, git_range_numstat_counts, git_range_status_changes, parse_numstat_field,
};
use super::history::gix_head_id_or_none;
use super::{GixRepo, object_id_from_commit_id, oid_to_arc_str};
use crate::util::{
    bytes_to_text_preserving_utf8, fnv1a_64, git_workdir_cmd_for, path_buf_from_git_bytes,
    push_literal_paths, push_read_only_diff_flags, run_git_capture_bytes_cancellable,
    run_git_metadata_capture, run_git_simple, run_git_with_output, stable_path_bytes,
    submodule_script_path,
};
use gitcomet_core::domain::{
    CommitId, DiffTarget, FileStatus, RepoStatus, Submodule, SubmoduleDiffRange,
    SubmoduleDiffRangeKind, SubmoduleDiffSummary, SubmoduleDiffSummaryMode, SubmoduleInnerChange,
    SubmoduleStatus,
};
use gitcomet_core::error::{Error, ErrorKind, GitFailure};
use gitcomet_core::path_utils::canonicalize_or_original;
use gitcomet_core::remote_url::{
    RemoteUrlPolicy, restrict_native_git_transports, validate_remote_url_with_policy,
};
use gitcomet_core::services::{
    CancellationToken, CommandOutput, Result, SubmoduleTrustDecision, SubmoduleTrustTarget,
};
use gitcomet_core::text_utils::redact_url_userinfo;
use gix::bstr::ByteSlice as _;
use std::collections::BTreeMap;
use std::ffi::OsStr;
use std::fs;
use std::path::{Component, Path, PathBuf};
use std::process::Command;
use std::thread;
use std::time::Duration;

const SUBMODULE_HISTORY_UNAVAILABLE_REASON: &str = "Submodule history is not available locally.";
const SUBMODULE_POINTER_SIDE_UNAVAILABLE_REASON: &str =
    "Only one side of the submodule pointer is available.";
const GIT_CONFIG_CONTENTION_RETRIES: usize = 6;
const GIT_CONFIG_CONTENTION_RETRY_DELAY: Duration = Duration::from_millis(25);
type SubmoduleTrustTargets = BTreeMap<(PathBuf, PathBuf), SubmoduleTrustTarget>;

fn allow_file_submodule_transport(cmd: &mut Command) {
    // `git submodule` blocks local-path remotes unless `protocol.file.allow` is enabled.
    // Use per-command config so local workflows keep working without disabling `https`/`ssh`.
    cmd.arg("-c").arg("protocol.file.allow=always");
}

fn deny_file_submodule_transport(cmd: &mut Command) {
    const ALLOW: &str = "GIT_ALLOW_PROTOCOL";
    cmd.args(["-c", "protocol.file.allow=never"]);
    let inherited = cmd
        .get_envs()
        .find_map(|(key, value)| (key == ALLOW).then_some(value))
        .map_or_else(
            || std::env::var_os(ALLOW),
            |value| value.map(OsStr::to_owned),
        );
    if let Some(inherited) = inherited {
        let allowed = inherited
            .to_str()
            .unwrap_or_default()
            .split(':')
            .filter(|name| *name != "file")
            .collect::<Vec<_>>()
            .join(":");
        cmd.env(ALLOW, allowed);
    }
}

impl GixRepo {
    pub(super) fn head_path_is_gitlink_impl(&self, path: &Path) -> Result<bool> {
        let path = if path.is_absolute() {
            path.strip_prefix(&self.spec.workdir).map_err(|_| {
                Error::new(ErrorKind::Backend(format!(
                    "submodule path '{}' is outside repository '{}'",
                    path.display(),
                    self.spec.workdir.display()
                )))
            })?
        } else {
            path
        };
        let repo = self.reopen_repo()?;
        Ok(head_gitlink_commit_id(&repo, path)?.is_some())
    }

    pub(super) fn list_submodules_impl(&self) -> Result<Vec<Submodule>> {
        self.list_submodules_cancellable_impl(&CancellationToken::new())
    }

    pub(super) fn list_submodules_cancellable_impl(
        &self,
        cancellation: &CancellationToken,
    ) -> Result<Vec<Submodule>> {
        cancellation.check_cancelled()?;
        let repo = self.reopen_repo()?;
        list_submodules_in(&repo, cancellation)
    }

    pub(super) fn submodule_diff_summary_cancellable_impl(
        &self,
        target: &DiffTarget,
        cancellation: &CancellationToken,
    ) -> Result<SubmoduleDiffSummary> {
        cancellation.check_cancelled()?;
        let repo = self.reopen_repo()?;
        match target {
            DiffTarget::WorkingTree { path, .. } => {
                submodule_worktree_diff_summary(&repo, path, cancellation)
            }
            DiffTarget::Commit {
                commit_id, path, ..
            } => submodule_commit_diff_summary(&repo, commit_id, path, cancellation),
            _ => Err(Error::new(ErrorKind::Unsupported(
                "submodule summaries require a submodule working-tree target or committed submodule path",
            ))),
        }
    }

    pub(super) fn check_submodule_add_trust_impl(
        &self,
        url: &str,
        path: &Path,
        remote_url_policy: RemoteUrlPolicy,
    ) -> Result<SubmoduleTrustDecision> {
        validate_remote_url_with_policy(url, remote_url_policy)?;
        let repo = self.reopen_repo()?;
        let mut sources = Vec::new();
        for target in submodule_add_trust_targets(&repo, path, url, remote_url_policy)? {
            if !submodule_source_trusted(repo_workdir_for_submodule_trust(&repo), &target)? {
                sources.push(target);
            }
        }
        if sources.is_empty() {
            Ok(SubmoduleTrustDecision::Proceed)
        } else {
            Ok(SubmoduleTrustDecision::Prompt { sources })
        }
    }

    pub(super) fn check_submodule_update_trust_impl(
        &self,
        remote_url_policy: RemoteUrlPolicy,
    ) -> Result<SubmoduleTrustDecision> {
        let repo = self.reopen_repo()?;
        let trust_root = repo_workdir_for_submodule_trust(&repo);
        let mut sources = BTreeMap::new();
        collect_repo_untrusted_submodule_sources(
            &repo,
            trust_root,
            Path::new(""),
            &mut sources,
            remote_url_policy,
        )?;
        if sources.is_empty() {
            Ok(SubmoduleTrustDecision::Proceed)
        } else {
            Ok(SubmoduleTrustDecision::Prompt {
                sources: sources.into_values().collect(),
            })
        }
    }

    pub(super) fn check_submodule_load_trust_impl(
        &self,
        path: &Path,
        remote_url_policy: RemoteUrlPolicy,
    ) -> Result<SubmoduleTrustDecision> {
        let repo = self.reopen_repo()?;
        let trust_root = repo_workdir_for_submodule_trust(&repo);
        let mut sources = BTreeMap::new();
        let found = collect_target_submodule_untrusted_sources(
            &repo,
            trust_root,
            Path::new(""),
            path,
            &mut sources,
            remote_url_policy,
        )?;
        if !found {
            return Err(Error::new(ErrorKind::Backend(format!(
                "submodule '{}' is not configured in this repository",
                path.display()
            ))));
        }
        if sources.is_empty() {
            Ok(SubmoduleTrustDecision::Proceed)
        } else {
            Ok(SubmoduleTrustDecision::Prompt {
                sources: sources.into_values().collect(),
            })
        }
    }

    pub(super) fn add_submodule_with_output_impl(
        &self,
        url: &str,
        path: &Path,
        branch: Option<&str>,
        name: Option<&str>,
        force: bool,
        approved_sources: &[SubmoduleTrustTarget],
        remote_url_policy: RemoteUrlPolicy,
    ) -> Result<CommandOutput> {
        validate_remote_url_with_policy(url, remote_url_policy)?;
        let repo = self.reopen_repo()?;
        let trust_root = repo_workdir_for_submodule_trust(&repo);
        let git_dir = repo.git_dir().to_path_buf();
        persist_submodule_trust_approvals(trust_root, approved_sources)?;

        let mut cmd = self.git_workdir_cmd();
        restrict_native_git_transports(&mut cmd, remote_url_policy, Some(url));
        let local_targets = submodule_add_trust_targets(&repo, path, url, remote_url_policy)?;
        for target in &local_targets {
            if !submodule_source_trusted(trust_root, target)? {
                return Err(untrusted_local_submodule_error(target, "add"));
            }
        }
        if local_targets.is_empty() {
            deny_file_submodule_transport(&mut cmd);
        } else {
            allow_file_submodule_transport(&mut cmd);
        }
        let logical_name = name
            .map(PathBuf::from)
            .unwrap_or_else(|| path.to_path_buf());
        validate_submodule_git_dir_name(&logical_name)?;

        let command = push_submodule_add_args(&mut cmd, url, path, branch, name, force);
        match run_git_with_output(cmd, &command) {
            Ok(output) => Ok(output),
            Err(err) => Err(cleanup_failed_submodule_add_error(
                trust_root,
                &git_dir,
                path,
                &logical_name,
                err,
            )),
        }
    }

    pub(super) fn update_submodules_with_output_impl(
        &self,
        approved_sources: &[SubmoduleTrustTarget],
        remote_url_policy: RemoteUrlPolicy,
    ) -> Result<CommandOutput> {
        let repo = self.reopen_repo()?;
        let trust_root = repo_workdir_for_submodule_trust(&repo).to_path_buf();
        persist_submodule_trust_approvals(&trust_root, approved_sources)?;

        let mut outputs = Vec::new();
        update_repo_submodules_recursive(
            &repo,
            &trust_root,
            Path::new(""),
            &mut outputs,
            remote_url_policy,
        )?;

        if outputs.is_empty() {
            Ok(CommandOutput::empty_success(
                "git submodule update --init --recursive",
            ))
        } else {
            Ok(combine_submodule_update_outputs(outputs))
        }
    }

    pub(super) fn load_submodule_with_output_impl(
        &self,
        path: &Path,
        approved_sources: &[SubmoduleTrustTarget],
        remote_url_policy: RemoteUrlPolicy,
    ) -> Result<CommandOutput> {
        let repo = self.reopen_repo()?;
        let trust_root = repo_workdir_for_submodule_trust(&repo).to_path_buf();
        persist_submodule_trust_approvals(&trust_root, approved_sources)?;

        let mut outputs = Vec::new();
        let found = load_target_submodule_recursive(
            &repo,
            &trust_root,
            Path::new(""),
            path,
            &mut outputs,
            remote_url_policy,
        )?;
        if !found {
            return Err(Error::new(ErrorKind::Backend(format!(
                "submodule '{}' is not configured in this repository",
                path.display()
            ))));
        }
        if outputs.is_empty() {
            Ok(CommandOutput::empty_success(format!(
                "git submodule update --init -- {}",
                path.display()
            )))
        } else {
            Ok(CommandOutput::combine(
                format!("Load submodule {}", path.display()),
                &outputs,
            ))
        }
    }

    pub(super) fn change_submodule_pointer_with_output_impl(
        &self,
        path: &Path,
        reference: &str,
    ) -> Result<CommandOutput> {
        let repo = self.reopen_repo()?;
        let Some(nested_repo) = open_gitlink_repo(&repo, path)? else {
            return Err(Error::new(ErrorKind::Backend(format!(
                "submodule '{}' is not initialized",
                path.display()
            ))));
        };

        let nested_workdir = repo_workdir_for_submodule_trust(&repo).join(path);
        let nested_status_repo =
            GixRepo::new(nested_workdir.clone(), nested_repo.clone().into_sync())?;
        let nested_status = nested_status_repo.status_impl()?;
        if !nested_status.staged.is_empty() || !nested_status.unstaged.is_empty() {
            return Err(Error::new(ErrorKind::Backend(format!(
                "submodule '{}' has inner changes. Commit, stash, or discard them before changing the pointer.",
                path.display()
            ))));
        }

        let target_commit = resolve_submodule_target_commit_id(&nested_repo, reference)?;
        let target_commit_hex = target_commit.to_string();

        let mut checkout_cmd = git_workdir_cmd_for(&nested_workdir);
        checkout_cmd
            .arg("checkout")
            .arg("--detach")
            .arg(target_commit_hex.as_str());
        let checkout_output = run_git_with_output(
            checkout_cmd,
            &format!("git checkout --detach {}", target_commit_hex),
        )?;

        let mut stage_cmd = self.git_workdir_cmd();
        stage_cmd.arg("add");
        push_literal_paths(&mut stage_cmd, [path]);
        let stage_output =
            run_git_with_output(stage_cmd, &format!("git add -- {}", path.display()))?;

        Ok(CommandOutput::combine(
            format!("Change submodule pointer {}", path.display()),
            &[checkout_output, stage_output],
        ))
    }

    pub(super) fn remove_submodule_with_output_impl(&self, path: &Path) -> Result<CommandOutput> {
        let repo = self.reopen_repo()?;
        let workdir = repo_workdir_for_submodule_trust(&repo).to_path_buf();
        let git_dir = repo.git_dir().to_path_buf();
        let logical_name =
            resolve_submodule_logical_name(&repo, path)?.unwrap_or_else(|| path.to_path_buf());

        let mut cmd1 = self.git_workdir_cmd();
        cmd1.arg("submodule").arg("deinit").arg("-f");
        push_literal_paths(&mut cmd1, [submodule_script_path(path)]);
        let out1 =
            run_git_with_output(cmd1, &format!("git submodule deinit -f {}", path.display()))?;

        let mut cmd2 = self.git_workdir_cmd();
        cmd2.arg("rm").arg("-f");
        push_literal_paths(&mut cmd2, [path]);
        let out2 = run_git_with_output(cmd2, &format!("git rm -f {}", path.display()))?;

        cleanup_removed_submodule_metadata(&workdir, &git_dir, &logical_name).map_err(|err| {
            Error::new(ErrorKind::Backend(format!(
                "Removed submodule '{}' from the worktree and index, but failed to clean metadata: {err}",
                path.display()
            ))).with_source(err)
})?;

        Ok(CommandOutput {
            command: format!("Remove submodule {}", path.display()),
            stdout: [out1.stdout.trim_end(), out2.stdout.trim_end()]
                .into_iter()
                .filter(|s| !s.is_empty())
                .collect::<Vec<_>>()
                .join("\n"),
            stderr: [out1.stderr.trim_end(), out2.stderr.trim_end()]
                .into_iter()
                .filter(|s| !s.is_empty())
                .collect::<Vec<_>>()
                .join("\n"),
            exit_code: Some(0),
        })
    }
}

#[derive(Clone, Copy, Debug, Default)]
struct GitlinkIndexState {
    kind: Option<gix::hash::Kind>,
    index_id: Option<gix::ObjectId>,
    conflict: bool,
}

impl GitlinkIndexState {
    fn null_head(self, repo: &gix::Repository) -> CommitId {
        CommitId(
            self.kind
                .unwrap_or_else(|| repo.object_hash())
                .null()
                .to_string()
                .into(),
        )
    }

    fn index_head_or_null(self, repo: &gix::Repository) -> CommitId {
        self.index_id
            .map(object_id_to_commit_id)
            .unwrap_or_else(|| self.null_head(repo))
    }
}

fn collect_repo_submodules(
    repo: &gix::Repository,
    prefix: &Path,
    out: &mut Vec<Submodule>,
    cancellation: &CancellationToken,
) -> Result<()> {
    cancellation.check_cancelled()?;
    let mut gitlinks = collect_gitlinks(repo, cancellation)?;
    if let Some(submodules) = crate::refs::submodules(repo).map_err(|e| {
        Error::new(ErrorKind::Backend(format!("gix submodules: {e}"))).with_source(e)
    })? {
        for submodule in submodules {
            cancellation.check_cancelled()?;
            let relative_path = submodule
                .path()
                .map_err(|e| Error::new(ErrorKind::Backend(format!("gix submodule path: {e}"))))
                .and_then(|path| pathbuf_from_gix_path(path.as_ref()))?;
            let Some(gitlink) = gitlinks.remove(&relative_path) else {
                continue;
            };

            let full_path = prefix.join(&relative_path);
            let (row, nested_repo) =
                configured_submodule_row(repo, submodule, full_path.clone(), gitlink)?;
            out.push(row);
            cancellation.check_cancelled()?;
            if let Some(nested_repo) = nested_repo {
                collect_nested_submodules(&nested_repo, &full_path, out, cancellation)?;
            }
        }
    }

    for (relative_path, gitlink) in gitlinks {
        cancellation.check_cancelled()?;
        let full_path = prefix.join(&relative_path);
        out.push(Submodule {
            path: full_path.clone(),
            recorded_head: gitlink.index_head_or_null(repo),
            checked_out_head: None,
            status: SubmoduleStatus::MissingMapping,
        });
        cancellation.check_cancelled()?;
        if let Some(nested_repo) = open_gitlink_repo(repo, &relative_path)? {
            collect_nested_submodules(&nested_repo, &full_path, out, cancellation)?;
        }
    }

    Ok(())
}

/// Whether a failed nested enumeration prunes that subtree instead of failing
/// the whole listing. Everything but cancellation does: narrowing it to the
/// corrupt-repository kinds would let one unreadable gitlink empty the whole
/// Submodules section, and a pruned subtree only looks like an empty one.
fn nested_failure_prunes_subtree(kind: &ErrorKind) -> bool {
    match kind {
        ErrorKind::Backend(_)
        | ErrorKind::Unsupported(_)
        | ErrorKind::NotARepository
        | ErrorKind::BareUnsupported
        | ErrorKind::BareConversionRefused(_)
        | ErrorKind::Io(_)
        | ErrorKind::Git(_) => true,
        ErrorKind::Cancelled
        | ErrorKind::RepositoryChanged
        | ErrorKind::BareConversionRecovery { .. } => false,
    }
}

/// Recurse into one submodule; a broken one prunes only its own subtree,
/// rather than failing the whole listing.
fn collect_nested_submodules(
    nested_repo: &gix::Repository,
    full_path: &Path,
    out: &mut Vec<Submodule>,
    cancellation: &CancellationToken,
) -> Result<()> {
    let collected = out.len();
    match collect_repo_submodules(nested_repo, full_path, out, cancellation) {
        Ok(()) => Ok(()),
        Err(error) if nested_failure_prunes_subtree(error.kind()) => {
            out.truncate(collected);
            Ok(())
        }
        Err(error) => Err(error),
    }
}

/// Append the `git submodule add` arguments and return the display label.
///
/// `--` keeps a user-typed URL or path that starts with `-` out of the option
/// parser (`--reference=<path>` would borrow objects from an arbitrary repo).
fn push_submodule_add_args(
    cmd: &mut Command,
    url: &str,
    path: &Path,
    branch: Option<&str>,
    name: Option<&str>,
    force: bool,
) -> String {
    cmd.arg("submodule").arg("add");
    let mut command = "git submodule add".to_string();
    if let Some(branch) = branch {
        cmd.arg("--branch").arg(branch);
        command.push_str(&format!(" --branch {branch}"));
    }
    if force {
        cmd.arg("--force");
        command.push_str(" --force");
    }
    if let Some(name) = name {
        cmd.arg("--name").arg(name);
        command.push_str(&format!(" --name {name}"));
    }
    // The label stays a human-readable summary; `--` is an argv concern only,
    // and credentials in the URL are masked because the label is displayed.
    push_literal_paths(
        cmd,
        [std::ffi::OsStr::new(url), &*submodule_script_path(path)],
    );
    command.push_str(&format!(" {} {}", redact_url_userinfo(url), path.display()));
    command
}

/// A configured submodule with its path relative to its repository and joined
/// onto the walk's prefix.
struct SubmoduleEntry<'repo> {
    submodule: gix::Submodule<'repo>,
    relative_path: PathBuf,
    full_path: PathBuf,
}

/// `repo`'s configured submodules in order, each resolved when reached so a walk
/// that stops at its target never reads the entries after it.
fn submodule_entries<'repo>(
    repo: &'repo gix::Repository,
    prefix: &Path,
) -> Result<impl Iterator<Item = Result<SubmoduleEntry<'repo>>> + 'repo> {
    let submodules = crate::refs::submodules(repo).map_err(|e| {
        Error::new(ErrorKind::Backend(format!("gix submodules: {e}"))).with_source(e)
    })?;
    let prefix = prefix.to_path_buf();
    Ok(submodules.into_iter().flatten().map(move |submodule| {
        let relative_path = submodule
            .path()
            .map_err(|e| Error::new(ErrorKind::Backend(format!("gix submodule path: {e}"))))
            .and_then(|path| pathbuf_from_gix_path(path.as_ref()))?;
        let full_path = prefix.join(&relative_path);
        Ok(SubmoduleEntry {
            submodule,
            relative_path,
            full_path,
        })
    }))
}

/// Records `submodule`'s source if it is local and untrusted, then its nested ones.
fn collect_untrusted_submodule_source(
    repo: &gix::Repository,
    trust_root: &Path,
    entry: &SubmoduleEntry<'_>,
    out: &mut SubmoduleTrustTargets,
    remote_url_policy: RemoteUrlPolicy,
) -> Result<()> {
    let SubmoduleEntry {
        submodule,
        full_path,
        ..
    } = entry;
    for target in submodule_trust_targets(repo, entry, remote_url_policy)? {
        if !submodule_source_trusted(trust_root, &target)? {
            out.insert(
                (full_path.to_path_buf(), target.local_source_path.clone()),
                target,
            );
        }
    }
    if let Some(nested_repo) = open_configured_submodule_repo(submodule)? {
        collect_repo_untrusted_submodule_sources(
            &nested_repo,
            trust_root,
            full_path,
            out,
            remote_url_policy,
        )?;
    }
    Ok(())
}

/// `git submodule update --init` for one submodule of `repo`, refusing an
/// untrusted local source, then the same for everything nested in it.
fn update_submodule_recursive(
    repo: &gix::Repository,
    trust_root: &Path,
    entry: &SubmoduleEntry<'_>,
    outputs: &mut Vec<CommandOutput>,
    remote_url_policy: RemoteUrlPolicy,
) -> Result<()> {
    let SubmoduleEntry {
        relative_path,
        full_path,
        ..
    } = entry;
    let current_workdir = repo_workdir_for_submodule_trust(repo);
    let local_targets = submodule_trust_targets(repo, entry, remote_url_policy)?;
    let mut cmd = git_workdir_cmd_for(current_workdir);
    restrict_native_git_transports(&mut cmd, remote_url_policy, None);
    for target in &local_targets {
        if !submodule_source_trusted(trust_root, target)? {
            return Err(untrusted_local_submodule_error(target, "update"));
        }
    }
    if local_targets.is_empty() {
        deny_file_submodule_transport(&mut cmd);
    } else {
        allow_file_submodule_transport(&mut cmd);
    }

    cmd.args([
        "-c",
        "fetch.recurseSubmodules=false",
        "-c",
        "submodule.recurse=false",
    ])
    .arg("submodule")
    .arg("update")
    .arg("--init");
    push_literal_paths(&mut cmd, [submodule_script_path(relative_path)]);
    outputs.push(run_git_with_output(
        cmd,
        &format!("git submodule update --init -- {}", full_path.display()),
    )?);

    if let Some(nested_repo) = open_gitlink_repo(repo, relative_path)? {
        update_repo_submodules_recursive(
            &nested_repo,
            trust_root,
            full_path,
            outputs,
            remote_url_policy,
        )?;
    }
    Ok(())
}

fn collect_repo_untrusted_submodule_sources(
    repo: &gix::Repository,
    trust_root: &Path,
    prefix: &Path,
    out: &mut SubmoduleTrustTargets,
    remote_url_policy: RemoteUrlPolicy,
) -> Result<()> {
    for entry in submodule_entries(repo, prefix)? {
        let entry = entry?;
        collect_untrusted_submodule_source(repo, trust_root, &entry, out, remote_url_policy)?;
    }

    Ok(())
}

fn update_repo_submodules_recursive(
    repo: &gix::Repository,
    trust_root: &Path,
    prefix: &Path,
    outputs: &mut Vec<CommandOutput>,
    remote_url_policy: RemoteUrlPolicy,
) -> Result<()> {
    for entry in submodule_entries(repo, prefix)? {
        let entry = entry?;
        update_submodule_recursive(repo, trust_root, &entry, outputs, remote_url_policy)?;
    }

    Ok(())
}

fn collect_target_submodule_untrusted_sources(
    repo: &gix::Repository,
    trust_root: &Path,
    prefix: &Path,
    target_path: &Path,
    out: &mut SubmoduleTrustTargets,
    remote_url_policy: RemoteUrlPolicy,
) -> Result<bool> {
    for entry in submodule_entries(repo, prefix)? {
        let entry = entry?;
        if entry.full_path == target_path {
            collect_untrusted_submodule_source(repo, trust_root, &entry, out, remote_url_policy)?;
            return Ok(true);
        }

        if target_path.starts_with(&entry.full_path)
            && let Some(nested_repo) = open_configured_submodule_repo(&entry.submodule)?
            && collect_target_submodule_untrusted_sources(
                &nested_repo,
                trust_root,
                &entry.full_path,
                target_path,
                out,
                remote_url_policy,
            )?
        {
            return Ok(true);
        }
    }

    Ok(false)
}

fn load_target_submodule_recursive(
    repo: &gix::Repository,
    trust_root: &Path,
    prefix: &Path,
    target_path: &Path,
    outputs: &mut Vec<CommandOutput>,
    remote_url_policy: RemoteUrlPolicy,
) -> Result<bool> {
    for entry in submodule_entries(repo, prefix)? {
        let entry = entry?;
        if entry.full_path == target_path {
            update_submodule_recursive(repo, trust_root, &entry, outputs, remote_url_policy)?;
            return Ok(true);
        }

        if target_path.starts_with(&entry.full_path)
            && let Some(nested_repo) = open_gitlink_repo(repo, &entry.relative_path)?
            && load_target_submodule_recursive(
                &nested_repo,
                trust_root,
                &entry.full_path,
                target_path,
                outputs,
                remote_url_policy,
            )?
        {
            return Ok(true);
        }
    }

    Ok(false)
}

fn configured_submodule_row(
    repo: &gix::Repository,
    submodule: gix::Submodule<'_>,
    full_path: PathBuf,
    gitlink: GitlinkIndexState,
) -> Result<(Submodule, Option<gix::Repository>)> {
    if gitlink.conflict {
        return Ok((
            Submodule {
                path: full_path,
                recorded_head: gitlink.null_head(repo),
                checked_out_head: None,
                status: SubmoduleStatus::MergeConflict,
            },
            None,
        ));
    }

    let nested_repo = open_configured_submodule_repo(&submodule)?;
    let Some(nested_repo) = nested_repo else {
        return Ok((
            Submodule {
                path: full_path,
                recorded_head: gitlink.index_head_or_null(repo),
                checked_out_head: None,
                status: SubmoduleStatus::NotInitialized,
            },
            None,
        ));
    };

    let checked_out_head_id = gix_head_id_or_none(&nested_repo)?;
    let status = if checked_out_head_id == gitlink.index_id {
        SubmoduleStatus::UpToDate
    } else {
        SubmoduleStatus::HeadMismatch
    };
    let head = checked_out_head_id
        .map(object_id_to_commit_id)
        .unwrap_or_else(|| gitlink.null_head(repo));

    Ok((
        Submodule {
            path: full_path,
            recorded_head: gitlink.index_head_or_null(repo),
            checked_out_head: Some(head),
            status,
        },
        Some(nested_repo),
    ))
}

/// Look up just this gitlink, including conflict stages, without collecting
/// every file in an index or opening any sibling submodule repositories.
fn index_gitlink_at_path(index: &gix::index::State, path: &Path) -> Option<GitlinkIndexState> {
    let key = gix::path::to_unix_separators_on_windows(gix::path::into_bstr(path).ok()?);
    let mut result = None;
    for stage in [
        gix::index::entry::Stage::Unconflicted,
        gix::index::entry::Stage::Base,
        gix::index::entry::Stage::Ours,
        gix::index::entry::Stage::Theirs,
    ] {
        let Some(entry) = index.entry_by_path_and_stage(key.as_ref(), stage) else {
            continue;
        };
        if entry.mode != gix::index::entry::Mode::COMMIT {
            continue;
        }
        let state = result.get_or_insert_with(GitlinkIndexState::default);
        state.kind.get_or_insert(entry.id.kind());
        if stage == gix::index::entry::Stage::Unconflicted {
            state.index_id = Some(entry.id);
        } else {
            state.conflict = true;
        }
    }
    result
}

fn submodule_worktree_diff_summary(
    repo: &gix::Repository,
    path: &Path,
    cancellation: &CancellationToken,
) -> Result<SubmoduleDiffSummary> {
    cancellation.check_cancelled()?;
    let index = crate::refs::index_or_load_from_head_or_empty(repo)
        .map_err(|e| Error::new(ErrorKind::Backend(format!("gix index: {e}"))).with_source(e))?;
    let gitlink = index_gitlink_at_path(&index, path);
    if gitlink.is_none() {
        // The sidebar includes nested paths. Resolve their pointers against
        // the owning repository, following only the ancestors of the target.
        for ancestor in path
            .ancestors()
            .skip(1)
            .filter(|p| !p.as_os_str().is_empty())
        {
            cancellation.check_cancelled()?;
            if index_gitlink_at_path(&index, ancestor).is_some()
                && let Some(nested) = open_gitlink_repo(repo, ancestor)?
            {
                let relative = path.strip_prefix(ancestor).expect("path ancestor");
                let mut summary = submodule_worktree_diff_summary(&nested, relative, cancellation)?;
                summary.path = ancestor.join(summary.path);
                return Ok(summary);
            }
        }
    }
    let mut submodule = None;
    let mut configured_repo = None;
    if let Some(gitlink) = gitlink {
        if let Some(configured) = crate::refs::submodules(repo).map_err(|e| {
            Error::new(ErrorKind::Backend(format!("gix submodules: {e}"))).with_source(e)
        })? {
            for candidate in configured {
                cancellation.check_cancelled()?;
                let candidate_path = candidate.path().map_err(|e| {
                    Error::new(ErrorKind::Backend(format!("gix submodule path: {e}")))
                })?;
                if pathbuf_from_gix_path(candidate_path.as_ref())? == path {
                    let (row, opened) =
                        configured_submodule_row(repo, candidate, path.to_path_buf(), gitlink)?;
                    submodule = Some(row);
                    configured_repo = opened;
                    break;
                }
            }
        }
        if submodule.is_none() {
            submodule = Some(Submodule {
                path: path.to_path_buf(),
                recorded_head: gitlink.index_head_or_null(repo),
                checked_out_head: None,
                status: SubmoduleStatus::MissingMapping,
            });
        }
    }
    cancellation.check_cancelled()?;
    let head_gitlink = head_gitlink_commit_id(repo, path)?;
    let (summary_path, status, index_gitlink, checked_out_head) = match submodule {
        Some(submodule) => (
            submodule.path,
            Some(submodule.status),
            Some(submodule.recorded_head),
            submodule.checked_out_head,
        ),
        None => {
            if head_gitlink.is_none() {
                return Err(Error::new(ErrorKind::Backend(format!(
                    "submodule '{}' is not configured in this repository",
                    path.display()
                ))));
            }
            (path.to_path_buf(), None, None, None)
        }
    };

    let nested_workdir = repo_workdir_for_submodule_trust(repo).join(&summary_path);
    // Reuse the repository `configured_submodule_row` already opened rather than
    // opening the same directory twice. Conflicted and uninitialised submodules
    // return none, and still fall back to the on-disk checkout.
    let nested_repo = match configured_repo {
        Some(nested) => Some(nested),
        None => open_gitlink_repo(repo, &summary_path)?,
    };
    let (live_staged, live_unstaged) =
        submodule_live_inner_changes(&nested_workdir, nested_repo.as_ref(), cancellation)?;

    let not_loaded_reason = (nested_repo.is_none() || checked_out_head.is_none())
        .then_some("Submodule is not loaded locally.".to_string());

    let ranges = vec![
        build_submodule_range(
            &nested_workdir,
            nested_repo.as_ref(),
            SubmoduleDiffRangeKind::StagedPointer,
            head_gitlink,
            index_gitlink.clone(),
            None,
            cancellation,
        )?,
        build_submodule_range(
            &nested_workdir,
            nested_repo.as_ref(),
            SubmoduleDiffRangeKind::UnstagedPointer,
            index_gitlink,
            checked_out_head.clone(),
            not_loaded_reason,
            cancellation,
        )?,
    ];

    Ok(SubmoduleDiffSummary {
        path: summary_path,
        mode: SubmoduleDiffSummaryMode::Worktree,
        status,
        checkout_available: nested_repo.is_some(),
        commit_id: None,
        parent_commit_id: None,
        checked_out_head,
        ranges,
        live_staged,
        live_unstaged,
    })
}

fn submodule_commit_diff_summary(
    repo: &gix::Repository,
    commit_id: &CommitId,
    path: &Path,
    cancellation: &CancellationToken,
) -> Result<SubmoduleDiffSummary> {
    cancellation.check_cancelled()?;
    let parent_commit_id = first_parent_commit_id(repo, commit_id)?;
    let from = match parent_commit_id.as_ref() {
        Some(parent_commit_id) => {
            gitlink_commit_id_at_revision(repo, parent_commit_id.as_ref(), path)?
        }
        None => None,
    };
    let to = gitlink_commit_id_at_revision(repo, commit_id.as_ref(), path)?;

    let nested_workdir = repo_workdir_for_submodule_trust(repo).join(path);
    let nested_repo = open_gitlink_repo(repo, path)?;
    let unavailable_reason = if nested_repo.is_none() {
        Some(SUBMODULE_HISTORY_UNAVAILABLE_REASON.to_string())
    } else {
        None
    };

    let ranges = vec![build_submodule_range(
        &nested_workdir,
        nested_repo.as_ref(),
        SubmoduleDiffRangeKind::CommitHistory,
        from,
        to,
        unavailable_reason,
        cancellation,
    )?];

    Ok(SubmoduleDiffSummary {
        path: path.to_path_buf(),
        mode: SubmoduleDiffSummaryMode::CommitHistory,
        status: None,
        checkout_available: nested_repo.is_some(),
        commit_id: Some(commit_id.clone()),
        parent_commit_id,
        checked_out_head: None,
        ranges,
        live_staged: Vec::new(),
        live_unstaged: Vec::new(),
    })
}

fn submodule_live_inner_changes(
    nested_workdir: &Path,
    nested_repo: Option<&gix::Repository>,
    cancellation: &CancellationToken,
) -> Result<(Vec<SubmoduleInnerChange>, Vec<SubmoduleInnerChange>)> {
    let Some(nested_repo) = nested_repo else {
        return Ok((Vec::new(), Vec::new()));
    };

    let nested_status_repo = GixRepo::new(
        nested_workdir.to_path_buf(),
        nested_repo.clone().into_sync(),
    )?;
    let RepoStatus { staged, unstaged } =
        nested_status_repo.status_cancellable_impl(cancellation)?;
    let staged_counts = git_numstat_counts(nested_workdir, true, cancellation)?;
    let unstaged_counts = git_numstat_counts(nested_workdir, false, cancellation)?;
    Ok((
        submodule_inner_changes_from_status(&staged, &staged_counts, cancellation)?,
        submodule_inner_changes_from_status(&unstaged, &unstaged_counts, cancellation)?,
    ))
}

#[allow(clippy::too_many_arguments)]
fn build_submodule_range(
    nested_workdir: &Path,
    nested_repo: Option<&gix::Repository>,
    kind: SubmoduleDiffRangeKind,
    from: Option<CommitId>,
    to: Option<CommitId>,
    unavailable_reason: Option<String>,
    cancellation: &CancellationToken,
) -> Result<SubmoduleDiffRange> {
    cancellation.check_cancelled()?;
    let unavailable_reason = unavailable_reason
        .or_else(|| submodule_range_unavailable_reason(nested_repo, from.as_ref(), to.as_ref()));

    let changes = if unavailable_reason.is_none() {
        match (nested_repo, from.as_ref(), to.as_ref()) {
            (_, Some(from), Some(to)) if from == to => Vec::new(),
            (Some(_), Some(from), Some(to)) => {
                submodule_range_changes_from_commits(nested_workdir, from, to, cancellation)?
            }
            _ => Vec::new(),
        }
    } else {
        Vec::new()
    };

    Ok(SubmoduleDiffRange {
        kind,
        from,
        to,
        changes,
        unavailable_reason,
    })
}

fn submodule_range_unavailable_reason(
    nested_repo: Option<&gix::Repository>,
    from: Option<&CommitId>,
    to: Option<&CommitId>,
) -> Option<String> {
    let (Some(from), Some(to)) = (from, to) else {
        return Some(SUBMODULE_POINTER_SIDE_UNAVAILABLE_REASON.to_string());
    };
    let Some(nested_repo) = nested_repo else {
        return Some(SUBMODULE_HISTORY_UNAVAILABLE_REASON.to_string());
    };
    if from == to {
        return None;
    }
    if !submodule_commit_available(nested_repo, from)
        || !submodule_commit_available(nested_repo, to)
    {
        return Some(SUBMODULE_HISTORY_UNAVAILABLE_REASON.to_string());
    }
    None
}

fn submodule_commit_available(repo: &gix::Repository, commit_id: &CommitId) -> bool {
    object_id_from_commit_id(commit_id, repo.object_hash())
        .and_then(|object_id| repo.find_commit(object_id).ok())
        .is_some()
}

fn submodule_range_changes_from_commits(
    nested_workdir: &Path,
    from: &CommitId,
    to: &CommitId,
    cancellation: &CancellationToken,
) -> Result<Vec<SubmoduleInnerChange>> {
    let status_changes =
        git_range_status_changes(nested_workdir, from, Some(to), None, cancellation)?;
    let counts = git_range_numstat_counts(nested_workdir, from, Some(to), None, cancellation)?;
    status_changes
        .into_iter()
        .map(|change| {
            cancellation.check_cancelled()?;
            let (additions, deletions) = change.line_counts(&counts);
            Ok(SubmoduleInnerChange::new(change.path, change.kind)
                .with_line_counts(additions, deletions)
                .with_old_path(change.old_path))
        })
        .collect()
}

fn submodule_inner_changes_from_status(
    entries: &[FileStatus],
    counts: &NumstatCounts,
    cancellation: &CancellationToken,
) -> Result<Vec<SubmoduleInnerChange>> {
    entries
        .iter()
        .map(|entry| {
            cancellation.check_cancelled()?;
            let (additions, deletions) = counts.get(&entry.path).cloned().unwrap_or((None, None));
            Ok(SubmoduleInnerChange::new(entry.path.clone(), entry.kind)
                .with_line_counts(additions, deletions))
        })
        .collect()
}

fn git_numstat_counts(
    workdir: &Path,
    cached: bool,
    cancellation: &CancellationToken,
) -> Result<NumstatCounts> {
    let mut command = git_workdir_cmd_for(workdir);
    push_read_only_diff_flags(&mut command);
    command.arg("diff").args(["--no-ext-diff", "--no-textconv"]);
    if cached {
        command.arg("--cached");
    }
    // A gitlink would count its "Subproject commit" line, and these rows
    // carry no mode to drop that by.
    command
        .arg("--numstat")
        .arg("-z")
        .arg("--no-renames")
        .arg("--ignore-submodules=all");
    let label = if cached {
        "git diff --cached --numstat -z --no-renames --ignore-submodules=all"
    } else {
        "git diff --numstat -z --no-renames --ignore-submodules=all"
    };
    let output = run_git_capture_bytes_cancellable(command, label, cancellation)?;

    let mut counts = NumstatCounts::default();
    for record in output
        .split(|byte| *byte == 0)
        .filter(|record| !record.is_empty())
    {
        cancellation.check_cancelled()?;
        let mut fields = record.splitn(3, |byte| *byte == b'\t');
        let additions = parse_numstat_field(fields.next().unwrap_or_default());
        let deletions = parse_numstat_field(fields.next().unwrap_or_default());
        let path =
            path_buf_from_git_bytes(fields.next().unwrap_or_default(), "git diff --numstat path")?;
        counts.insert(path, (additions, deletions));
    }

    Ok(counts)
}

fn resolve_submodule_target_commit_id(
    repo: &gix::Repository,
    reference: &str,
) -> Result<gix::ObjectId> {
    let object = crate::refs::resolve_required(repo, reference)
        .map_err(|error| {
            Error::new(ErrorKind::Backend(format!(
                "submodule reference '{}' did not resolve to an object",
                reference
            )))
            .with_source(error)
        })?
        .object()
        .map_err(|e| {
            Error::new(ErrorKind::Backend(format!(
                "resolve submodule reference '{}': {e}",
                reference
            )))
        })?;
    let commit = object.peel_to_commit().map_err(|e| {
        Error::new(ErrorKind::Backend(format!(
            "submodule reference '{}' does not point to a commit: {e}",
            reference
        )))
    })?;
    Ok(commit.id)
}

fn first_parent_commit_id(
    repo: &gix::Repository,
    commit_id: &CommitId,
) -> Result<Option<CommitId>> {
    let Some(object_id) = object_id_from_commit_id(commit_id, repo.object_hash()) else {
        return Err(Error::new(ErrorKind::Backend(format!(
            "invalid commit id '{}'",
            commit_id.as_ref()
        ))));
    };
    let commit = repo
        .find_commit(object_id)
        .map_err(|e| Error::new(ErrorKind::Backend(format!("gix find commit: {e}"))))?;
    Ok(commit
        .parent_ids()
        .next()
        .map(|id| object_id_to_commit_id(id.detach())))
}

fn gitlink_commit_id_at_revision(
    repo: &gix::Repository,
    revision: &str,
    path: &Path,
) -> Result<Option<CommitId>> {
    let object_id = crate::refs::resolve_required(repo, revision)
        .map(|id| id.detach())
        .map_err(|e| {
            Error::new(ErrorKind::Backend(format!(
                "resolve revision '{revision}' for submodule '{}': {e}",
                path.display()
            )))
            .with_source(e)
        })?;
    gitlink_commit_id_in_object(repo, object_id, path)
}

fn gitlink_commit_id_in_object(
    repo: &gix::Repository,
    object_id: gix::ObjectId,
    path: &Path,
) -> Result<Option<CommitId>> {
    let object = repo.find_object(object_id).map_err(|e| {
        Error::new(ErrorKind::Backend(format!(
            "gix find object {object_id}: {e}"
        )))
    })?;
    let tree = object.peel_to_tree().map_err(|e| {
        Error::new(ErrorKind::Backend(format!(
            "gix peel tree for submodule '{}': {e}",
            path.display()
        )))
    })?;
    let Some(entry) = tree.lookup_entry_by_path(path).map_err(|e| {
        Error::new(ErrorKind::Backend(format!(
            "gix lookup submodule '{}': {e}",
            path.display()
        )))
    })?
    else {
        return Ok(None);
    };
    if !entry.mode().is_commit() {
        return Ok(None);
    }
    Ok(Some(object_id_to_commit_id(entry.object_id())))
}

fn head_gitlink_commit_id(repo: &gix::Repository, path: &Path) -> Result<Option<CommitId>> {
    let Some(head_id) = gix_head_id_or_none(repo)? else {
        return Ok(None);
    };
    gitlink_commit_id_in_object(repo, head_id, path)
}

fn resolve_submodule_logical_name(repo: &gix::Repository, path: &Path) -> Result<Option<PathBuf>> {
    let Some(submodules) = crate::refs::submodules(repo).map_err(|e| {
        Error::new(ErrorKind::Backend(format!("gix submodules: {e}"))).with_source(e)
    })?
    else {
        return Ok(None);
    };

    for submodule in submodules {
        let relative_path = submodule
            .path()
            .map_err(|e| Error::new(ErrorKind::Backend(format!("gix submodule path: {e}"))))
            .and_then(|path| pathbuf_from_gix_path(path.as_ref()))?;
        if relative_path == path {
            let name = submodule.validated_name().map_err(|e| {
                Error::new(ErrorKind::Backend(format!(
                    "submodule '{}' has an unsafe name {:?}: {e}",
                    path.display(),
                    submodule.name()
                )))
            })?;
            let logical_name = pathbuf_from_gix_path(name)?;
            validate_submodule_git_dir_name(&logical_name)?;
            return Ok(Some(logical_name));
        }
    }

    Ok(None)
}

fn cleanup_failed_submodule_add_error(
    workdir: &Path,
    git_dir: &Path,
    path: &Path,
    logical_name: &Path,
    err: Error,
) -> Error {
    let clone_only_state = match failed_submodule_add_left_clone_only_state(workdir, path) {
        Ok(value) => value,
        Err(probe_err) => {
            return append_failed_submodule_add_note(
                err,
                &format!(
                    "{} could not inspect failed submodule add state: {probe_err}",
                    gitcomet_core::identity::current().display_name()
                ),
                probe_err,
                workdir,
            );
        }
    };

    if !clone_only_state {
        return err;
    }

    match cleanup_failed_submodule_add_leftovers(workdir, git_dir, path, logical_name) {
        Ok(()) => err,
        Err(cleanup_err) => append_failed_submodule_add_note(
            err,
            &format!("Cleanup after failed submodule add also failed: {cleanup_err}"),
            cleanup_err,
            workdir,
        ),
    }
}

fn failed_submodule_add_left_clone_only_state(workdir: &Path, path: &Path) -> Result<bool> {
    let repo = crate::open::open_worktree_repo(workdir).map_err(|e| {
        Error::new(ErrorKind::Backend(format!(
            "open repo after failed submodule add {}: {e}",
            workdir.display()
        )))
    })?;
    Ok(!submodule_path_registered(&repo, path)?)
}

fn submodule_path_registered(repo: &gix::Repository, path: &Path) -> Result<bool> {
    if configured_submodule_path_exists(repo, path)? {
        return Ok(true);
    }
    Ok(collect_gitlinks(repo, &CancellationToken::new())?.contains_key(path))
}

fn configured_submodule_path_exists(repo: &gix::Repository, path: &Path) -> Result<bool> {
    let Some(submodules) = crate::refs::submodules(repo).map_err(|e| {
        Error::new(ErrorKind::Backend(format!("gix submodules: {e}"))).with_source(e)
    })?
    else {
        return Ok(false);
    };

    for submodule in submodules {
        let relative_path = submodule
            .path()
            .map_err(|e| Error::new(ErrorKind::Backend(format!("gix submodule path: {e}"))))
            .and_then(|path| pathbuf_from_gix_path(path.as_ref()))?;
        if relative_path == path {
            return Ok(true);
        }
    }

    Ok(false)
}

fn cleanup_failed_submodule_add_leftovers(
    workdir: &Path,
    git_dir: &Path,
    path: &Path,
    logical_name: &Path,
) -> Result<()> {
    remove_failed_submodule_checkout(workdir, git_dir, path, logical_name)?;
    cleanup_removed_submodule_metadata(workdir, git_dir, logical_name)
}

fn cleanup_removed_submodule_metadata(
    workdir: &Path,
    git_dir: &Path,
    logical_name: &Path,
) -> Result<()> {
    remove_local_submodule_config_section_if_present(workdir, logical_name)?;
    remove_submodule_git_dir(git_dir, logical_name)?;
    Ok(())
}

fn remove_failed_submodule_checkout(
    workdir: &Path,
    git_dir: &Path,
    submodule_path: &Path,
    logical_name: &Path,
) -> Result<()> {
    let checkout_path = submodule_worktree_path(workdir, submodule_path)?;
    if !checkout_path.exists() {
        return Ok(());
    }

    let expected_git_dir = canonicalize_or_original(git_dir.join("modules").join(logical_name));
    let Some(actual_git_dir) = checkout_git_dir_reference(&checkout_path)? else {
        return Err(Error::new(ErrorKind::Backend(format!(
            "refusing to remove failed submodule checkout {} because it is not linked to {}",
            checkout_path.display(),
            expected_git_dir.display()
        ))));
    };

    if actual_git_dir != expected_git_dir {
        return Err(Error::new(ErrorKind::Backend(format!(
            "refusing to remove failed submodule checkout {} because it points to {} instead of {}",
            checkout_path.display(),
            actual_git_dir.display(),
            expected_git_dir.display()
        ))));
    }

    fs::remove_dir_all(&checkout_path).map_err(|e| {
        Error::new(ErrorKind::Backend(format!(
            "remove failed submodule checkout {}: {e}",
            checkout_path.display()
        )))
        .with_source(e)
        .with_context("remove failed submodule checkout", Some(&checkout_path))
    })
}

fn submodule_worktree_path(workdir: &Path, submodule_path: &Path) -> Result<PathBuf> {
    if submodule_path.is_absolute() {
        if submodule_path.starts_with(workdir) {
            return Ok(submodule_path.to_path_buf());
        }
        return Err(Error::new(ErrorKind::Backend(format!(
            "refusing to clean failed submodule add outside repository workdir: {}",
            submodule_path.display()
        ))));
    }
    Ok(workdir.join(submodule_path))
}

fn checkout_git_dir_reference(checkout_path: &Path) -> Result<Option<PathBuf>> {
    let dot_git = checkout_path.join(".git");
    let metadata = match fs::metadata(&dot_git) {
        Ok(metadata) => metadata,
        Err(err) if err.kind() == std::io::ErrorKind::NotFound => return Ok(None),
        Err(err) => {
            return Err(
                Error::from(err).with_context("inspect submodule Git directory", Some(&dot_git))
            );
        }
    };

    if metadata.is_dir() {
        return Ok(Some(canonicalize_or_original(dot_git)));
    }

    let bytes = fs::read(&dot_git).map_err(|error| {
        Error::from(error).with_context("read submodule Git directory", Some(&dot_git))
    })?;
    let text = bytes_to_text_preserving_utf8(&bytes);
    let Some(git_dir) = text.strip_prefix("gitdir:") else {
        return Ok(None);
    };

    let git_dir = PathBuf::from(git_dir.trim());
    let resolved = if git_dir.is_absolute() {
        git_dir
    } else {
        checkout_path.join(git_dir)
    };
    Ok(Some(canonicalize_or_original(resolved)))
}

#[derive(Debug)]
struct SubmoduleCleanupError {
    original: Error,
    cleanup: Error,
}

impl std::fmt::Display for SubmoduleCleanupError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(f, "{}; {}", self.original, self.cleanup)
    }
}

impl std::error::Error for SubmoduleCleanupError {
    fn source(&self) -> Option<&(dyn std::error::Error + 'static)> {
        Some(&self.original)
    }
}

fn append_failed_submodule_add_note(
    err: Error,
    note: &str,
    cleanup: Error,
    workdir: &Path,
) -> Error {
    let error = match err.kind() {
        ErrorKind::Git(failure) => {
            let mut detailed_failure = GitFailure::new(
                failure.command(),
                failure.id(),
                failure.exit_code(),
                failure.stdout().to_vec(),
                failure.stderr().to_vec(),
                Some(match failure.detail() {
                    Some(detail) if !detail.is_empty() => format!("{detail}\n\n{note}"),
                    _ => note.to_string(),
                }),
            );
            if let Some(auth_outcome) = failure.auth_outcome() {
                detailed_failure = detailed_failure.with_auth_outcome(auth_outcome.clone());
            }
            Error::new(ErrorKind::Git(detailed_failure))
        }
        _ => Error::new(ErrorKind::Backend(format!("{err}\n\n{note}"))),
    };
    error
        .with_source(SubmoduleCleanupError {
            original: err,
            cleanup,
        })
        .with_context("clean up failed submodule add", Some(workdir))
}

fn remove_local_submodule_config_section_if_present(
    workdir: &Path,
    logical_name: &Path,
) -> Result<()> {
    let Some(logical_name) = logical_name.to_str() else {
        return Err(Error::new(ErrorKind::Unsupported(
            "submodule logical name is not valid UTF-8",
        )));
    };
    // Freshly: `submodule deinit` usually removed the section just before.
    // Edited through gix: `git config --remove-section` cannot match a name
    // such as `[z]`, and its refusal is translated prose.
    let repo =
        crate::open::open_worktree_repo_with_options(workdir, gix::open::Options::isolated())
            .map_err(|e| crate::open::map_open_error(e, "gix open submodule config", workdir))?;
    super::porcelain::edit_local_config_strict(&repo, |config| {
        let mut removed = false;
        while config
            .remove_section("submodule", Some(logical_name.into()))
            .is_some()
        {
            removed = true;
        }
        Ok(removed)
    })
}

/// Refuse a submodule name that could leave `.git/modules/` once joined onto
/// it.
///
/// Names come from `.gitmodules` (`[submodule "<name>"]`, tracked content that
/// whoever published the repository controls) or from the user's own `--name`.
/// Git only forbids `..` components, so an absolute name passes its checks —
/// and `Path::join` adopts an absolute right-hand side wholesale, which would
/// aim the metadata removal below at an arbitrary directory.
fn validate_submodule_git_dir_name(logical_name: &Path) -> Result<()> {
    let mut has_normal_component = false;
    for component in logical_name.components() {
        match component {
            Component::Normal(_) => has_normal_component = true,
            Component::CurDir => {}
            Component::ParentDir | Component::RootDir | Component::Prefix(_) => {
                return Err(unsafe_submodule_name_error(logical_name));
            }
        }
    }
    if !has_normal_component {
        return Err(unsafe_submodule_name_error(logical_name));
    }
    Ok(())
}

fn unsafe_submodule_name_error(logical_name: &Path) -> Error {
    Error::new(ErrorKind::Backend(format!(
        "refusing to use submodule name '{}': it must be a relative path without '..' components so it stays inside .git/modules",
        logical_name.display()
    )))
}

fn remove_submodule_git_dir(git_dir: &Path, logical_name: &Path) -> Result<()> {
    validate_submodule_git_dir_name(logical_name)?;
    let modules_root = git_dir.join("modules");
    let module_dir = modules_root.join(logical_name);
    if !module_dir.starts_with(&modules_root) {
        return Err(unsafe_submodule_name_error(logical_name));
    }
    if !module_dir.exists() {
        return Ok(());
    }

    fs::remove_dir_all(&module_dir).map_err(|e| {
        Error::new(ErrorKind::Backend(format!(
            "remove submodule git dir {}: {e}",
            module_dir.display()
        )))
        .with_source(e)
        .with_context("remove submodule Git directory", Some(&module_dir))
    })?;
    prune_empty_module_parent_dirs(&modules_root, &module_dir)
}

fn prune_empty_module_parent_dirs(modules_root: &Path, removed_dir: &Path) -> Result<()> {
    let mut current = removed_dir.parent();
    while let Some(dir) = current {
        if dir == modules_root || !dir.starts_with(modules_root) {
            break;
        }

        let mut entries = fs::read_dir(dir).map_err(|e| {
            Error::new(ErrorKind::Backend(format!(
                "read module metadata dir {}: {e}",
                dir.display()
            )))
            .with_source(e)
            .with_context("read module metadata directory", Some(dir))
        })?;
        match entries.next() {
            None => {
                fs::remove_dir(dir).map_err(|e| {
                    Error::new(ErrorKind::Backend(format!(
                        "remove empty module metadata dir {}: {e}",
                        dir.display()
                    )))
                    .with_source(e)
                    .with_context("remove empty module metadata directory", Some(dir))
                })?;
                current = dir.parent();
            }
            Some(Ok(_)) => break,
            Some(Err(e)) => {
                return Err(Error::new(ErrorKind::Backend(format!(
                    "read module metadata dir entry {}: {e}",
                    dir.display()
                )))
                .with_source(e)
                .with_context("read module metadata directory entry", Some(dir)));
            }
        }
    }
    Ok(())
}

fn collect_gitlinks(
    repo: &gix::Repository,
    cancellation: &CancellationToken,
) -> Result<BTreeMap<PathBuf, GitlinkIndexState>> {
    cancellation.check_cancelled()?;
    let index = crate::refs::index_or_load_from_head_or_empty(repo)
        .map_err(|e| Error::new(ErrorKind::Backend(format!("gix index: {e}"))).with_source(e))?;
    let path_backing = index.path_backing();

    let mut gitlinks: BTreeMap<PathBuf, GitlinkIndexState> = BTreeMap::new();
    for entry in index.entries() {
        cancellation.check_cancelled()?;
        if entry.mode != gix::index::entry::Mode::COMMIT {
            continue;
        }

        let path = pathbuf_from_gix_path(entry.path_in(path_backing))?;
        let state = gitlinks.entry(path).or_default();
        state.kind.get_or_insert(entry.id.kind());
        if entry.stage() == gix::index::entry::Stage::Unconflicted {
            state.index_id = Some(entry.id);
        } else {
            state.conflict = true;
        }
    }

    Ok(gitlinks)
}

fn open_gitlink_repo(
    repo: &gix::Repository,
    relative_path: &Path,
) -> Result<Option<gix::Repository>> {
    let Some(workdir) = repo.workdir() else {
        return Ok(None);
    };
    let path = workdir.join(relative_path);

    match crate::open::open_worktree_repo(&path) {
        Ok(repo) => Ok(Some(repo)),
        Err(e) if e.is_not_found() => Ok(None),
        Err(e) => Err(crate::open::map_open_error(
            e,
            "gix open nested submodule repo",
            &path,
        )),
    }
}

fn open_configured_submodule_repo(
    submodule: &gix::Submodule<'_>,
) -> Result<Option<gix::Repository>> {
    let state = crate::refs::submodule_state(submodule).map_err(|e| {
        Error::new(ErrorKind::Backend(format!("gix submodule state: {e}"))).with_source(e)
    })?;
    if !(state.repository_exists && state.worktree_checkout) {
        return Ok(None);
    }
    // gix's own `Submodule::open` opens the submodule's git directory directly
    // (`modules/<name>`, following the worktree `.git` pointer) and sets the
    // workdir by hand, so it already handles submodule worktrees whose directory
    // ends in `.git` — no `git_dir_for_workdir` shim is needed here.
    submodule
        .open()
        .map_err(|e| Error::new(ErrorKind::Backend(format!("gix submodule open: {e}"))))
}

fn submodule_trust_targets(
    repo: &gix::Repository,
    entry: &SubmoduleEntry<'_>,
    remote_url_policy: RemoteUrlPolicy,
) -> Result<Vec<SubmoduleTrustTarget>> {
    let name = entry.submodule.name();
    let configured = repo.config_snapshot().string_by("submodule", name, "url");
    let source = match configured {
        Some(url) => url,
        None => {
            let modules = crate::refs::modules_snapshot(repo).map_err(|_| {
                Error::new(ErrorKind::Backend(
                    "could not read submodule sources".into(),
                ))
            })?;
            let url = modules
                .and_then(|modules| modules.config().string_by("submodule", Some(name), "url"))
                .ok_or_else(|| Error::new(ErrorKind::Backend("submodule has no source".into())))?;
            validate_submodule_source(url.as_bstr(), remote_url_policy)?;
            resolve_submodule_source(repo, url.as_bstr())?
        }
    };
    let mut targets =
        submodule_clone_trust_targets(repo, &entry.full_path, source.as_bstr(), remote_url_policy)?;
    let nested = entry
        .submodule
        .open()
        .map_err(|e| Error::new(ErrorKind::Backend(format!("gix submodule open: {e}"))))?;
    if let Some(nested) = nested.as_ref() {
        let workdir = repo_workdir_for_submodule_trust(repo).join(&entry.relative_path);
        let names = nested.remote_names();
        let default_remote = default_submodule_remote(nested)?;
        let fallback =
            (!names.contains(default_remote.as_bstr())).then_some(default_remote.as_bstr());
        for name in names.iter().map(|name| name.as_bstr()).chain(fallback) {
            let url =
                native_effective_submodule_url(repo, Some((nested.git_dir(), &workdir)), name)?;
            if let Some(target) = local_submodule_source(
                &workdir,
                &entry.full_path,
                url.as_bstr(),
                remote_url_policy,
            )? {
                let missing_implicit_origin = fallback == Some(name)
                    && name == "origin"
                    && target.local_source_path == workdir.join("origin")
                    && !target.local_source_path.exists();
                if !missing_implicit_origin {
                    targets.insert(target.local_source_path.clone(), target);
                }
            }
        }
    }
    Ok(targets.into_values().collect())
}

fn native_effective_submodule_url(
    repo: &gix::Repository,
    nested: Option<(&Path, &Path)>,
    source: &gix::bstr::BStr,
) -> Result<gix::bstr::BString> {
    let mut command = git_workdir_cmd_for(repo_workdir_for_submodule_trust(repo));
    command.arg("--no-pager");
    if let Some((git_dir, worktree)) = nested {
        command
            .arg("--git-dir")
            .arg(git_dir)
            .arg("--work-tree")
            .arg(worktree);
    }
    command
        .args(["ls-remote", "--get-url", "--"])
        .arg(path_buf_from_git_bytes(source, "Git submodule source")?);
    let output = run_git_metadata_capture(command, "git ls-remote --get-url").map_err(|error| {
        if matches!(error.kind(), ErrorKind::Cancelled) {
            error
        } else {
            Error::new(ErrorKind::Backend(
                "Git could not resolve the effective submodule source".into(),
            ))
        }
    })?;
    let url = output.strip_suffix(b"\n").ok_or_else(|| {
        Error::new(ErrorKind::Backend(
            "Git did not return a submodule source".into(),
        ))
    })?;
    Ok(url.to_vec().into())
}

fn submodule_clone_trust_targets(
    repo: &gix::Repository,
    path: &Path,
    resolved: &gix::bstr::BStr,
    policy: RemoteUrlPolicy,
) -> Result<BTreeMap<PathBuf, SubmoduleTrustTarget>> {
    let rewritten = native_effective_submodule_url(repo, None, resolved)?;
    let mut targets = BTreeMap::new();
    for url in [resolved, rewritten.as_bstr()] {
        if let Some(target) =
            local_submodule_source(repo_workdir_for_submodule_trust(repo), path, url, policy)?
        {
            targets.insert(target.local_source_path.clone(), target);
        }
    }
    Ok(targets)
}

fn default_submodule_remote(repo: &gix::Repository) -> Result<gix::bstr::BString> {
    let config = repo.config_snapshot();
    let branch = crate::refs::head_name(repo)?;
    Ok(branch
        .as_ref()
        .and_then(|branch| config.string_by("branch", branch.shorten(), "remote"))
        .or_else(|| repo.remote_default_name(gix::remote::Direction::Fetch))
        .unwrap_or_else(|| "origin".into()))
}

fn submodule_add_trust_targets(
    repo: &gix::Repository,
    submodule_path: &Path,
    raw_source: &str,
    policy: RemoteUrlPolicy,
) -> Result<Vec<SubmoduleTrustTarget>> {
    let source = resolve_submodule_source(repo, raw_source.as_bytes().as_bstr())?;
    Ok(
        submodule_clone_trust_targets(repo, submodule_path, source.as_bstr(), policy)?
            .into_values()
            .collect(),
    )
}

fn resolve_submodule_source(
    repo: &gix::Repository,
    source: &gix::bstr::BStr,
) -> Result<gix::bstr::BString> {
    if !submodule_url_starts_with_segment(source, b".")
        && !submodule_url_starts_with_segment(source, b"..")
    {
        return Ok(source.to_owned());
    }
    let remote = default_submodule_remote(repo)?;
    let config = repo.config_snapshot();
    let base = match config.string_by("remote", remote.as_bstr(), "url") {
        Some(url) => url,
        None => gix::path::into_bstr(repo_workdir_for_submodule_trust(repo))
            .map_err(|_| {
                Error::new(ErrorKind::Backend(
                    "submodule worktree path is invalid".into(),
                ))
            })?
            .into_owned(),
    };
    resolve_relative_submodule_source(base.as_bstr(), source)
}

fn submodule_url_separator(byte: u8) -> bool {
    byte == b'/' || cfg!(windows) && byte == b'\\'
}

fn submodule_url_starts_with_segment(url: &[u8], segment: &[u8]) -> bool {
    url.strip_prefix(segment)
        .and_then(|remainder| remainder.first().copied())
        .is_some_and(submodule_url_separator)
}

fn resolve_relative_submodule_source(
    upstream: &gix::bstr::BStr,
    mut source: &[u8],
) -> Result<gix::bstr::BString> {
    let invalid = || {
        Error::new(ErrorKind::Backend(
            "relative submodule source exceeds its upstream path".into(),
        ))
    };
    let mut base = upstream.to_vec();
    if base.is_empty() {
        return Err(invalid());
    }
    if base.last().copied().is_some_and(submodule_url_separator) {
        base.pop();
    }
    let has_drive = cfg!(windows) && gix::path::windows_drive_prefix(base.as_bstr()).is_some();
    let relative = !has_drive
        && !base.first().copied().is_some_and(submodule_url_separator)
        && base
            .find_byte(b':')
            .is_none_or(|colon| base.find_byte(b'/').is_some_and(|slash| slash < colon));
    if relative
        && !submodule_url_starts_with_segment(&base, b".")
        && !submodule_url_starts_with_segment(&base, b"..")
    {
        base.splice(..0, *b"./");
    }
    let mut separator = b'/';
    loop {
        if submodule_url_starts_with_segment(source, b".") {
            source = &source[2..];
        } else if submodule_url_starts_with_segment(source, b"..") {
            source = &source[3..];
            if let Some(slash) = base.iter().rposition(|&byte| submodule_url_separator(byte)) {
                base.truncate(slash);
            } else if let Some(colon) = base.rfind_byte(b':') {
                base.truncate(colon);
                separator = b':';
            } else if relative || base == b"." {
                return Err(invalid());
            } else {
                base = b".".to_vec();
            }
        } else {
            break;
        }
    }
    base.push(separator);
    base.extend_from_slice(source.strip_suffix(b"/").unwrap_or(source));
    if submodule_url_starts_with_segment(&base, b".") {
        base.drain(..2);
    }
    Ok(base.into())
}

fn validate_submodule_source(source: &gix::bstr::BStr, policy: RemoteUrlPolicy) -> Result<()> {
    validate_remote_url_with_policy(&bytes_to_text_preserving_utf8(source), policy)
}

fn local_submodule_source(
    current_repo_workdir: &Path,
    submodule_path: &Path,
    source: &gix::bstr::BStr,
    policy: RemoteUrlPolicy,
) -> Result<Option<SubmoduleTrustTarget>> {
    validate_submodule_source(source, policy)?;
    let url = gix::url::parse(source)
        .map_err(|_| Error::new(ErrorKind::Backend("invalid submodule source".into())))?;
    if url.scheme != gix::url::Scheme::File {
        return Ok(None);
    }

    let local_source_path = canonicalize_or_original(resolve_local_file_transport_path(
        current_repo_workdir,
        &url,
    )?);
    Ok(Some(SubmoduleTrustTarget {
        submodule_path: submodule_path.to_path_buf(),
        display_source: redact_url_userinfo(&bytes_to_text_preserving_utf8(source)),
        local_source_path,
    }))
}

fn resolve_local_file_transport_path(
    current_repo_workdir: &Path,
    url: &gix::Url,
) -> Result<PathBuf> {
    let mut path = pathbuf_from_gix_path(url.path.as_ref())?;
    if let Some(host) = url.host.as_deref()
        && !host.eq_ignore_ascii_case("localhost")
    {
        let host_path = PathBuf::from(format!("//{host}")).join(&path);
        path = host_path;
    }
    if path.is_relative() {
        path = current_repo_workdir.join(path);
    }
    Ok(path)
}

fn persist_submodule_trust_approvals(
    trust_root: &Path,
    approved_sources: &[SubmoduleTrustTarget],
) -> Result<()> {
    for source in approved_sources {
        let key = submodule_file_transport_consent_key(trust_root, &source.local_source_path);
        if git_config_get_bool_global_with_retry(trust_root, &key)?.unwrap_or(false) {
            continue;
        }

        if let Err(write_err) = git_config_set_bool_global_with_retry(trust_root, &key) {
            if git_config_get_bool_global_with_retry(trust_root, &key)?.unwrap_or(false) {
                continue;
            }
            return Err(write_err);
        }
    }
    Ok(())
}

fn git_config_get_bool_global_with_retry(trust_root: &Path, key: &str) -> Result<Option<bool>> {
    retry_git_config_contention(|| git_config_get_bool_global(trust_root, key))
}

fn git_config_set_bool_global_with_retry(trust_root: &Path, key: &str) -> Result<()> {
    retry_git_config_contention(|| {
        let mut cmd = git_workdir_cmd_for(trust_root);
        // Contention is recognized by Git's English text.
        cmd.env("LC_ALL", "C")
            .arg("config")
            .arg("--global")
            .arg(key)
            .arg("true");
        run_git_simple(cmd, &format!("git config --global {key} true"))
    })
}

fn retry_git_config_contention<T>(mut operation: impl FnMut() -> Result<T>) -> Result<T> {
    for attempt in 0..GIT_CONFIG_CONTENTION_RETRIES {
        match operation() {
            Ok(value) => return Ok(value),
            Err(err) => {
                if attempt + 1 == GIT_CONFIG_CONTENTION_RETRIES
                    || !is_git_config_contention_error(&err)
                {
                    return Err(err);
                }
                thread::sleep(GIT_CONFIG_CONTENTION_RETRY_DELAY);
            }
        }
    }
    unreachable!("the retry loop always returns after the final attempt");
}

fn is_git_config_contention_error(err: &Error) -> bool {
    let text = match err.kind() {
        ErrorKind::Git(failure) => format!(
            "{}{}{}",
            failure.detail().unwrap_or_default(),
            String::from_utf8_lossy(failure.stderr()),
            String::from_utf8_lossy(failure.stdout())
        ),
        _ => err.to_string(),
    };
    let text = text.to_ascii_lowercase();
    text.contains("could not lock config file")
        || (text.contains("unable to access")
            && text.contains("permission denied")
            && text.contains("reading the configuration files"))
}

fn submodule_source_trusted(trust_root: &Path, source: &SubmoduleTrustTarget) -> Result<bool> {
    let key = submodule_file_transport_consent_key(trust_root, &source.local_source_path);
    Ok(git_config_get_bool_global_with_retry(trust_root, &key)?.unwrap_or(false))
}

fn untrusted_local_submodule_error(source: &SubmoduleTrustTarget, action: &str) -> Error {
    Error::new(ErrorKind::Backend(format!(
        "Refusing to {action} local submodule '{}' from '{}'. Explicit trust is required before enabling file transport.",
        source.submodule_path.display(),
        source.display_source
    )))
}

fn combine_submodule_update_outputs(outputs: Vec<CommandOutput>) -> CommandOutput {
    CommandOutput::combine("git submodule update --init --recursive", &outputs)
}

fn repo_workdir_for_submodule_trust(repo: &gix::Repository) -> &Path {
    repo.workdir().unwrap_or_else(|| repo.git_dir())
}

fn submodule_file_transport_consent_key(trust_root: &Path, source_path: &Path) -> String {
    let root = canonicalize_or_original(trust_root.to_path_buf());
    let source = canonicalize_or_original(source_path.to_path_buf());

    let mut bytes = stable_path_bytes(&root);
    bytes.push(0);
    bytes.extend_from_slice(&stable_path_bytes(&source));
    format!(
        "gitcomet.submodule.allowfiletransport-{:016x}",
        fnv1a_64(&bytes)
    )
}

fn git_config_get_bool_global(trust_root: &Path, key: &str) -> Result<Option<bool>> {
    let mut cmd = git_workdir_cmd_for(trust_root);
    // Contention is recognized by Git's English text.
    cmd.env("LC_ALL", "C")
        .arg("config")
        .arg("--global")
        .arg("--type=bool")
        .arg("--get")
        .arg(key);

    let output = cmd.output().map_err(Error::from)?;

    if output.status.success() {
        let value = bytes_to_text_preserving_utf8(&output.stdout);
        return match value.trim() {
            "true" => Ok(Some(true)),
            "false" => Ok(Some(false)),
            other => Err(Error::new(ErrorKind::Backend(format!(
                "Invalid boolean value for git config {key}: {:?}. Expected true or false.",
                other
            )))),
        };
    }

    if output.status.code() == Some(1) {
        return Ok(None);
    }

    Err(Error::new(ErrorKind::Backend(format!(
        "git config --global --type=bool --get {key} failed: {}",
        bytes_to_text_preserving_utf8(&output.stderr).trim()
    ))))
}

fn pathbuf_from_gix_path(path: &gix::bstr::BStr) -> Result<PathBuf> {
    gix::path::from_bstr(path)
        .map(|path| path.into_owned())
        .map_err(|_| Error::new(ErrorKind::Unsupported("path is not valid UTF-8")))
}

fn object_id_to_commit_id(id: gix::ObjectId) -> CommitId {
    CommitId(oid_to_arc_str(&id))
}

/// Submodules of an already-open repository, sorted by path.
fn list_submodules_in(
    repo: &gix::Repository,
    cancellation: &CancellationToken,
) -> Result<Vec<Submodule>> {
    let mut submodules = Vec::new();
    collect_repo_submodules(repo, Path::new(""), &mut submodules, cancellation)?;
    cancellation.check_cancelled()?;
    submodules.sort_unstable_by(|a, b| a.path.cmp(&b.path));
    Ok(submodules)
}

#[cfg(test)]
mod tests {
    use gitcomet_core::remote_url::{
        RemoteProtocol, RemoteUrlPolicy, validate_remote_url_with_policy,
    };

    use super::*;
    use crate::test_support::{git_success, init_test_repo, open_repo};
    use gitcomet_core::domain::{CommitId, DiffArea, DiffTarget, SubmoduleDiffRangeKind};
    use gitcomet_core::error::{Error, ErrorKind, GitFailure, GitFailureId};
    use gitcomet_core::services::CancellationToken;
    use std::cell::Cell;
    use std::error::Error as _;
    use std::ffi::OsStr;
    use std::path::Path;
    use std::process::Command;

    #[test]
    fn submodule_cleanup_failure_keeps_original_git_details_and_both_causes() {
        let failure = GitFailure::new(
            "git submodule add",
            GitFailureId::CommandFailed,
            Some(128),
            vec![0xff, b'\n'],
            vec![0xfe, b'\n'],
            Some("clone failed".into()),
        );
        for kind in [
            ErrorKind::Backend("clone failed".into()),
            ErrorKind::Git(failure.clone()),
        ] {
            let original = Error::new(kind).with_source(std::io::Error::from_raw_os_error(5));
            let cleanup = Error::new(ErrorKind::Backend("cleanup failed".into()))
                .with_source(std::io::Error::from_raw_os_error(28));
            let workdir = Path::new("submodule-workdir");
            let note = "Cleanup after failed submodule add also failed: cleanup failed";
            let error = append_failed_submodule_add_note(original, note, cleanup, workdir);
            match error.kind() {
                ErrorKind::Backend(message) => {
                    assert_eq!(message, &format!("clone failed\n\n{note}"));
                }
                ErrorKind::Git(actual) => {
                    assert_eq!(actual.command(), "git submodule add");
                    assert_eq!(actual.id(), GitFailureId::CommandFailed);
                    assert_eq!(actual.exit_code(), Some(128));
                    assert_eq!(actual.stdout(), &[0xff, b'\n']);
                    assert_eq!(actual.stderr(), &[0xfe, b'\n']);
                    assert_eq!(
                        actual.detail(),
                        Some(format!("clone failed\n\n{note}").as_str())
                    );
                }
                other => panic!("classification changed: {other:?}"),
            }
            assert_eq!(error.context().unwrap().path(), Some(workdir));
            let cause = error
                .source()
                .unwrap()
                .downcast_ref::<SubmoduleCleanupError>()
                .unwrap();
            for (error, expected) in [(&cause.original, 5), (&cause.cleanup, 28)] {
                assert_eq!(
                    error
                        .source()
                        .unwrap()
                        .downcast_ref::<std::io::Error>()
                        .unwrap()
                        .raw_os_error(),
                    Some(expected)
                );
            }
            assert!(std::ptr::addr_eq(cause.source().unwrap(), &cause.original));
        }
    }

    /// One unreadable submodule costs its own subtree and nothing else.
    #[test]
    fn only_cancellation_stops_a_nested_listing_instead_of_pruning_it() {
        for kind in [
            ErrorKind::Backend("gix index: decode failed".to_string()),
            ErrorKind::Unsupported("path is not valid UTF-8"),
            ErrorKind::NotARepository,
            ErrorKind::Io(std::io::ErrorKind::PermissionDenied),
            ErrorKind::Git(GitFailure::new(
                "git submodule status",
                GitFailureId::CommandFailed,
                Some(128),
                Vec::new(),
                Vec::new(),
                None,
            )),
        ] {
            assert!(
                nested_failure_prunes_subtree(&kind),
                "{kind:?} must cost only this subtree, not the whole listing"
            );
        }
        assert!(!nested_failure_prunes_subtree(&ErrorKind::Cancelled));
    }

    #[test]
    fn configured_submodule_urls_survive_validation() {
        // The URL is validated after gix re-serializes it, so every shape a
        // real .gitmodules carries has to come back through unchanged enough.
        let policy = RemoteUrlPolicy::default().with_allowed(RemoteProtocol::Http, true);
        for source in [
            "../sibling.git",
            "./nested.git",
            "sub/other.git",
            "/srv/git/repo.git",
            "https://example.com/org/repo.git",
            "http://git.internal/org/repo.git",
            "ssh://git@example.com/org/repo.git",
            "git@example.com:org/repo.git",
            "file:///srv/git/repo.git",
        ] {
            let url = gix::url::parse(source.as_bytes().as_bstr()).expect(source);
            let rendered = bytes_to_text_preserving_utf8(url.to_bstring().as_ref());
            assert!(
                validate_remote_url_with_policy(&rendered, policy).is_ok(),
                "{source} rendered as {rendered}"
            );
        }
    }

    /// A submodule whose own nested submodule pointer `vendor/x` moves in
    /// two commits and once more in the index. Returns the two commits.
    fn nested_pointer_moves(dir: &Path) -> (CommitId, CommitId) {
        init_test_repo(dir);
        let point = |digit: char| {
            let id = digit
                .to_string()
                .repeat(gix::open(dir).unwrap().object_hash().len_in_hex());
            git_success(
                dir,
                &[
                    "update-index",
                    "--add",
                    "--cacheinfo",
                    &format!("160000,{id},vendor/x"),
                ],
            );
        };
        let head = || {
            CommitId(
                gix::open(dir)
                    .unwrap()
                    .head_id()
                    .unwrap()
                    .to_string()
                    .into(),
            )
        };
        point('1');
        git_success(dir, &["commit", "-q", "-m", "first"]);
        let first = head();
        point('2');
        git_success(dir, &["commit", "-q", "-m", "second"]);
        let second = head();
        point('3');
        (first, second)
    }

    fn pointer_counts(changes: &[SubmoduleInnerChange]) -> (Option<u32>, Option<u32>) {
        let pointer = changes
            .iter()
            .find(|change| change.path == Path::new("vendor/x"))
            .expect("the nested pointer is listed");
        (pointer.additions, pointer.deletions)
    }

    /// numstat counts a gitlink's "Subproject commit" line, not content.
    #[test]
    fn a_nested_pointer_has_no_line_counts_between_commits() {
        let tmp = tempfile::tempdir().unwrap();
        let (first, second) = nested_pointer_moves(tmp.path());
        let changes = submodule_range_changes_from_commits(
            tmp.path(),
            &first,
            &second,
            &CancellationToken::new(),
        )
        .unwrap();
        assert_eq!(pointer_counts(&changes), (None, None));
    }

    #[test]
    fn a_nested_pointer_has_no_line_counts_in_the_live_lists() {
        let tmp = tempfile::tempdir().unwrap();
        nested_pointer_moves(tmp.path());
        let repo = open_repo(tmp.path()).repo();
        let (staged, _) =
            submodule_live_inner_changes(tmp.path(), Some(&repo), &CancellationToken::new())
                .unwrap();
        assert_eq!(pointer_counts(&staged), (None, None));
    }

    /// Stale stats would make `git diff --numstat` write refreshed ones back to
    /// the submodule's index, which its watcher reports as an index change.
    #[test]
    fn live_lists_do_not_write_the_submodule_index() {
        let tmp = tempfile::tempdir().unwrap();
        let dir = tmp.path();
        init_test_repo(dir);
        std::fs::write(dir.join("touched.txt"), "unchanged\n").unwrap();
        std::fs::write(dir.join("edited.txt"), "one\ntwo\n").unwrap();
        git_success(dir, &["add", "."]);
        git_success(dir, &["commit", "-q", "-m", "seed"]);
        std::fs::write(dir.join("edited.txt"), "one\n2\n").unwrap();
        let stale =
            filetime::FileTime::from_unix_time(filetime::FileTime::now().unix_seconds() - 120, 0);
        for name in ["touched.txt", "edited.txt"] {
            crate::test_support::set_file_mtime(dir.join(name), stale).unwrap();
        }
        let index = dir.join(".git/index");
        let before = std::fs::read(&index).unwrap();

        let repo = open_repo(dir).repo();
        let (_, unstaged) =
            submodule_live_inner_changes(dir, Some(&repo), &CancellationToken::new()).unwrap();

        let listed: Vec<_> = unstaged
            .iter()
            .map(|change| (change.path.as_path(), change.additions, change.deletions))
            .collect();
        assert_eq!(listed, vec![(Path::new("edited.txt"), Some(1), Some(1))]);
        assert_eq!(
            std::fs::read(&index).unwrap(),
            before,
            "the live lists refreshed index stat metadata"
        );
    }

    /// numstat still counts a gitlink replaced by a file, submodules ignored
    /// or not; that change is a submodule's, so it has no counts either.
    #[test]
    fn a_nested_pointer_replaced_by_a_file_has_no_line_counts() {
        let tmp = tempfile::tempdir().unwrap();
        let dir = tmp.path();
        let (_, second) = nested_pointer_moves(dir);
        git_success(dir, &["rm", "--cached", "-q", "vendor/x"]);
        std::fs::create_dir_all(dir.join("vendor")).unwrap();
        std::fs::write(dir.join("vendor/x"), "a\nb\nc\n").unwrap();
        git_success(dir, &["add", "vendor/x"]);
        git_success(dir, &["commit", "-q", "-m", "third"]);
        let third = CommitId(
            gix::open(dir)
                .unwrap()
                .head_id()
                .unwrap()
                .to_string()
                .into(),
        );

        let changes =
            submodule_range_changes_from_commits(dir, &second, &third, &CancellationToken::new())
                .unwrap();

        assert_eq!(pointer_counts(&changes), (None, None));
    }

    #[test]
    fn submodule_add_args_separate_positionals_from_options() {
        let mut cmd = Command::new("git");
        let label = push_submodule_add_args(
            &mut cmd,
            "--reference=/tmp/evil",
            Path::new("sub"),
            Some("main"),
            Some("lib/sub"),
            true,
        );
        let args: Vec<_> = cmd.get_args().collect();
        assert_eq!(
            cmd.get_envs().collect::<Vec<_>>(),
            [(OsStr::new("GIT_LITERAL_PATHSPECS"), Some(OsStr::new("1")))]
        );
        assert_eq!(
            args,
            [
                OsStr::new("submodule"),
                OsStr::new("add"),
                OsStr::new("--branch"),
                OsStr::new("main"),
                OsStr::new("--force"),
                OsStr::new("--name"),
                OsStr::new("lib/sub"),
                OsStr::new("--"),
                OsStr::new("--reference=/tmp/evil"),
                OsStr::new("sub"),
            ]
        );
        assert_eq!(
            label,
            "git submodule add --branch main --force --name lib/sub --reference=/tmp/evil sub"
        );
    }

    #[test]
    fn submodule_add_label_masks_credentials_but_argv_keeps_the_url() {
        let mut cmd = Command::new("git");
        let url = "https://user:s3cret@example.com/lib.git";
        let label = push_submodule_add_args(&mut cmd, url, Path::new("lib"), None, None, false);
        assert_eq!(
            label,
            "git submodule add https://user:***@example.com/lib.git lib"
        );
        assert!(cmd.get_args().any(|arg| arg == OsStr::new(url)));
    }

    #[test]
    fn submodule_git_dir_name_validation_accepts_nested_relative_names() {
        for name in ["sub", "group/sub", "./sub", "a.b/c-d"] {
            validate_submodule_git_dir_name(Path::new(name))
                .unwrap_or_else(|e| panic!("{name}: {e}"));
        }
    }

    #[test]
    fn submodule_git_dir_name_validation_rejects_names_that_escape_modules_dir() {
        for name in ["", ".", "..", "../victim", "sub/../../victim", "sub/.."] {
            let err = validate_submodule_git_dir_name(Path::new(name))
                .expect_err(&format!("{name:?} must be rejected"));
            assert!(
                matches!(err.kind(), ErrorKind::Backend(_)),
                "{name:?}: {err}"
            );
        }
        let absolute = std::env::temp_dir().join("gitcomet-victim");
        validate_submodule_git_dir_name(&absolute).expect_err("absolute names must be rejected");
    }

    #[test]
    fn remove_submodule_git_dir_refuses_parent_dir_names() {
        let tmp = tempfile::tempdir().expect("tempdir");
        let git_dir = tmp.path().join(".git");
        let victim = tmp.path().join("victim");
        std::fs::create_dir_all(git_dir.join("modules")).expect("modules dir");
        std::fs::create_dir_all(&victim).expect("victim dir");
        std::fs::write(victim.join("keep"), b"keep").expect("victim file");

        let err = remove_submodule_git_dir(&git_dir, Path::new("../../victim"))
            .expect_err("a name with '..' must not be joined onto .git/modules");
        assert!(err.to_string().contains("../../victim"), "{err}");
        assert!(victim.join("keep").exists(), "victim directory was deleted");
    }

    #[test]
    fn remove_submodule_git_dir_refuses_absolute_names() {
        let tmp = tempfile::tempdir().expect("tempdir");
        let git_dir = tmp.path().join(".git");
        std::fs::create_dir_all(git_dir.join("modules")).expect("modules dir");
        let victim = tempfile::tempdir().expect("victim tempdir");
        std::fs::write(victim.path().join("keep"), b"keep").expect("victim file");

        let err = remove_submodule_git_dir(&git_dir, victim.path())
            .expect_err("an absolute name must not replace the .git/modules root");
        assert!(matches!(err.kind(), ErrorKind::Backend(_)), "{err}");
        assert!(
            victim.path().join("keep").exists(),
            "victim directory was deleted"
        );
    }

    #[test]
    fn remove_submodule_git_dir_removes_nested_module_and_prunes_empty_parents() {
        let tmp = tempfile::tempdir().expect("tempdir");
        let git_dir = tmp.path().join(".git");
        let modules = git_dir.join("modules");
        let module_dir = modules.join("group").join("sub");
        std::fs::create_dir_all(&module_dir).expect("module dir");
        std::fs::write(module_dir.join("HEAD"), b"ref: refs/heads/main\n").expect("module file");

        remove_submodule_git_dir(&git_dir, Path::new("group/sub")).expect("remove module dir");

        assert!(!module_dir.exists());
        assert!(
            !modules.join("group").exists(),
            "empty parent should be pruned"
        );
        assert!(modules.exists(), "modules root must survive");
    }

    #[test]
    fn resolve_submodule_logical_name_rejects_names_that_escape_modules_dir() {
        for name in ["../../escape", "/tmp/gitcomet-victim"] {
            let tmp = tempfile::tempdir().expect("tempdir");
            init_test_repo(tmp.path());
            std::fs::write(
                tmp.path().join(".gitmodules"),
                format!(
                    "[submodule \"{name}\"]\n\tpath = sub\n\turl = https://example.invalid/sub.git\n"
                ),
            )
            .expect("write .gitmodules");

            let repo = open_repo(tmp.path()).repo();
            let err = resolve_submodule_logical_name(&repo, Path::new("sub"))
                .expect_err(&format!("name {name:?} must be rejected"));
            assert!(err.to_string().contains(name), "{name:?}: {err}");
        }
    }

    #[test]
    fn resolve_submodule_logical_name_returns_safe_names() {
        let tmp = tempfile::tempdir().expect("tempdir");
        init_test_repo(tmp.path());
        std::fs::write(
            tmp.path().join(".gitmodules"),
            "[submodule \"group/sub\"]\n\tpath = sub\n\turl = https://example.invalid/sub.git\n",
        )
        .expect("write .gitmodules");

        let repo = open_repo(tmp.path()).repo();
        let name = resolve_submodule_logical_name(&repo, Path::new("sub")).expect("resolve name");
        assert_eq!(name.as_deref(), Some(Path::new("group/sub")));
    }

    #[test]
    fn cancelled_recursive_submodule_listing_stops_early() {
        let tmp = tempfile::tempdir().expect("tempdir");
        init_test_repo(tmp.path());
        let repo = open_repo(tmp.path());
        let cancellation = CancellationToken::new();
        cancellation.cancel();

        let error = repo
            .list_submodules_cancellable_impl(&cancellation)
            .expect_err("cancelled submodule listing should fail");
        assert!(matches!(error.kind(), ErrorKind::Cancelled));
    }

    #[test]
    fn allow_file_submodule_transport_uses_git_config_not_protocol_allowlist() {
        let mut cmd = Command::new("git");

        allow_file_submodule_transport(&mut cmd);

        let args = cmd
            .get_args()
            .map(|arg| arg.to_string_lossy().into_owned())
            .collect::<Vec<_>>();
        assert_eq!(args, ["-c", "protocol.file.allow=always"]);
        assert!(
            !cmd.get_envs()
                .any(|(key, _)| key == OsStr::new("GIT_ALLOW_PROTOCOL"))
        );
    }

    #[test]
    fn unapproved_submodule_file_transport_cannot_inherit_a_file_allowlist() {
        let mut cmd = Command::new("git");
        cmd.env("GIT_ALLOW_PROTOCOL", "file:https");
        deny_file_submodule_transport(&mut cmd);
        assert!(cmd.get_args().any(|arg| arg == "protocol.file.allow=never"));
        assert_eq!(
            cmd.get_envs()
                .find_map(|(key, value)| (key == "GIT_ALLOW_PROTOCOL").then_some(value))
                .flatten(),
            Some(OsStr::new("https"))
        );
    }

    #[test]
    fn invalid_submodule_source_errors_omit_url_credentials() {
        let error = local_submodule_source(
            Path::new("."),
            Path::new("module"),
            b"https://test:fixture-secret@example.invalid:not-a-port/repo".as_bstr(),
            RemoteUrlPolicy::default(),
        )
        .unwrap_err();
        assert_eq!(error.to_string(), "invalid submodule source");
    }

    fn git_config_failure(stderr: &str) -> Error {
        Error::new(ErrorKind::Git(GitFailure::new(
            "git config --global gitcomet.submodule.allowfiletransport-example true",
            GitFailureId::CommandFailed,
            Some(128),
            Vec::new(),
            stderr.as_bytes().to_vec(),
            None,
        )))
    }

    #[test]
    fn git_config_contention_detection_handles_windows_access_denied() {
        assert!(is_git_config_contention_error(&git_config_failure(
            "error: could not lock config file .gitconfig: File exists"
        )));
        let windows_access_denied = "warning: unable to access 'C:\\Temp\\global.gitconfig': Permission denied\n\
             fatal: unknown error occurred while reading the configuration files";
        assert!(is_git_config_contention_error(&git_config_failure(
            windows_access_denied
        )));
        assert!(is_git_config_contention_error(&Error::new(
            ErrorKind::Backend(format!(
                "git config --global --type=bool --get key failed: {windows_access_denied}"
            ))
        )));
        assert!(!is_git_config_contention_error(&git_config_failure(
            "fatal: could not read Username for 'https://example.com': terminal prompts disabled"
        )));
    }

    #[test]
    fn git_config_contention_retry_retries_known_contention() {
        let attempts = Cell::new(0);
        retry_git_config_contention(|| {
            attempts.set(attempts.get() + 1);
            if attempts.get() == 1 {
                return Err(git_config_failure(
                    "error: could not lock config file .gitconfig: File exists",
                ));
            }
            Ok(())
        })
        .expect("known config contention should be retried");

        assert_eq!(attempts.get(), 2);
    }

    #[test]
    fn git_config_contention_retry_does_not_retry_unrelated_failures() {
        let attempts = Cell::new(0);
        let err = retry_git_config_contention(|| {
            attempts.set(attempts.get() + 1);
            Err::<(), _>(git_config_failure("fatal: invalid config value"))
        })
        .expect_err("unrelated config failure should not be retried");

        assert_eq!(attempts.get(), 1);
        assert_eq!(
            err.to_string(),
            "git config --global gitcomet.submodule.allowfiletransport-example true failed"
        );
    }

    #[test]
    fn consent_key_depends_on_root_and_source_path() {
        let a = submodule_file_transport_consent_key(
            Path::new("/repo-a"),
            Path::new("/sources/local-one"),
        );
        let b = submodule_file_transport_consent_key(
            Path::new("/repo-a"),
            Path::new("/sources/local-two"),
        );
        let c = submodule_file_transport_consent_key(
            Path::new("/repo-b"),
            Path::new("/sources/local-one"),
        );

        assert_ne!(a, b);
        assert_ne!(a, c);
    }

    #[test]
    fn worktree_summary_for_staged_removed_gitlink_uses_head_pointer() {
        let tmp = tempfile::tempdir().expect("tempdir");
        let submodule_path = Path::new("vendor/submodule");
        init_test_repo(tmp.path());
        git_success(
            tmp.path(),
            &[
                "update-index",
                "--add",
                "--cacheinfo",
                &format!(
                    "160000,{},vendor/submodule",
                    "1".repeat(gix::open(tmp.path()).unwrap().object_hash().len_in_hex())
                ),
            ],
        );
        git_success(tmp.path(), &["commit", "-m", "add submodule gitlink"]);
        git_success(
            tmp.path(),
            &["update-index", "--force-remove", "vendor/submodule"],
        );

        let repo = open_repo(tmp.path());
        let summary = repo
            .submodule_diff_summary_cancellable_impl(
                &DiffTarget::working_tree(submodule_path.into(), DiffArea::Staged),
                &gitcomet_core::services::CancellationToken::new(),
            )
            .expect("staged submodule removal summary");
        let staged_range = summary
            .ranges
            .iter()
            .find(|range| range.kind == SubmoduleDiffRangeKind::StagedPointer)
            .expect("staged pointer range");

        assert_eq!(summary.path, submodule_path);
        assert_eq!(summary.status, None);
        assert_eq!(
            staged_range.from,
            Some(CommitId(
                "1".repeat(repo.repo().object_hash().len_in_hex()).into()
            ))
        );
        assert_eq!(staged_range.to, None);
    }
}

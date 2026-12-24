use crate::model::{AppState, Loadable, SubmoduleTrustPromptOperation};
use crate::msg::{BranchOp, InternalMsg, Msg, RepoCommandKind, SubmodulePushCheck};
use crate::msg::{RepoCommandEffect, WorktreeRemoval, WorktreeSaveOutcome};
use crate::store::repository_runtime::RepositoryRuntimes;
use gitcomet_core::auth::StagedGitAuth;
use gitcomet_core::branch_cleanup::{
    BranchCleanupChoice, clean_up_branches, outcome_details, outcome_summary,
};
use gitcomet_core::domain::{DiffTarget, SubmodulePointer};
use gitcomet_core::error::{Error, ErrorKind};
use gitcomet_core::remote_url::RemoteUrlPolicy;
use gitcomet_core::services::{
    CommandOutput, ConflictSide, ForcePushLease, GitBackend, GitHooks, GitRepository,
    InteractiveRebaseEntry, MergeFastForward, MergeOptions, PullFetchScope, PullMode,
    RemoteUrlKind, ResetMode, SafePushAfterCommitContext, SafePushAfterCommitTarget,
    SubmoduleTrustTarget, TagKind, TagSigning, WorktreeCheckout,
};
use gitcomet_core::submodule_push::{
    SubmodulePushGuard, refuse_unpushed_submodule_pointers,
    refuse_unpushed_submodule_pointers_at_head,
};
use std::path::{Component, Path, PathBuf};
use std::sync::Arc;
use std::sync::RwLock;

use super::super::{RepoId, executor::TaskExecutor, worker_channel::StoreWorkerSender};
use super::repo_actions::following_submodule_pointers;
use super::util::{
    GitOperationTask, SKIPPING_HOOKS_CONTEXT, message_subject, missing_repo_error,
    run_with_git_auth, send_or_log, short_commit_id, single_line_context, spawn_with_repo,
    spawn_with_repo_or_else,
};

const GITIGNORE_FILE_NAME: &str = gitcomet_core::gitignore::FILE_NAME;

fn pull_mode_suffix(mode: PullMode) -> Option<&'static str> {
    match mode {
        PullMode::Default => None,
        PullMode::Merge => Some("merge"),
        PullMode::FastForwardIfPossible => Some("fast-forward if possible"),
        PullMode::FastForwardOnly => Some("fast-forward only"),
        PullMode::Rebase => Some("rebase"),
    }
}

/// One-line subject for an activity row: the paths, patterns or remote.
fn large_file_command_context(command: &gitcomet_core::large_files::LargeFileCommand) -> String {
    use gitcomet_core::large_files::LargeFileCommand as C;
    let paths = |paths: &[PathBuf]| match paths {
        [] => "all files".to_string(),
        [path] => path.display().to_string(),
        many => format!("{} files", many.len()),
    };
    let annex_paths = |items: &[PathBuf]| {
        if items.is_empty() {
            "all versions".to_string()
        } else {
            paths(items)
        }
    };
    match command {
        C::LfsPull { paths: p } | C::LfsLock { paths: p } => paths(p),
        C::LfsFetchForDiff { target } => match target {
            DiffTarget::WorkingTree { path, .. }
            | DiffTarget::Commit { path, .. }
            | DiffTarget::CommitRange {
                path: Some(path), ..
            } => path.display().to_string(),
            _ => "selected revisions".to_string(),
        },
        C::LfsUnlock { paths: p, force } => {
            format!("{}{}", paths(p), if *force { " · force" } else { "" })
        }
        C::LfsPushAll { remote } => remote.clone(),
        C::LfsTrack { patterns, .. } => patterns.join(", "),
        C::LfsFetchAll => "all refs".to_string(),
        C::LfsPrune | C::LfsFsck | C::LfsInstall => "this repository".to_string(),
        C::AnnexGet { paths: p, from } | C::AnnexDrop { paths: p, from, .. } => match from {
            Some(from) => format!("{} · {from}", annex_paths(p)),
            None => annex_paths(p),
        },
        C::AnnexGetKeys { keys } => match keys.as_slice() {
            [key] => key.clone(),
            many => format!("{} versions", many.len()),
        },
        C::AnnexCopy { paths: p, to } | C::AnnexMove { paths: p, to } => {
            format!("{} · to {to}", annex_paths(p))
        }
        C::AnnexUnlock { paths: p } | C::AnnexLock { paths: p } | C::AnnexAdd { paths: p } => {
            paths(p)
        }
        C::AnnexPull { content } | C::AnnexPush { content } | C::AnnexSync { content } => {
            if *content {
                "with content".to_string()
            } else {
                "branches only".to_string()
            }
        }
        C::AnnexAdjust { mode } => mode.label().to_string(),
        C::AnnexLeaveAdjusted { base } => base.clone(),
        C::AnnexEnableRemote { name, .. }
        | C::AnnexInitRemote { name, .. }
        | C::AnnexVerifyRemote { name, .. } => name.clone(),
        C::AnnexTrust { repository, trust } => format!("{repository} · {}", trust.label()),
        C::AnnexDescribe { repository, .. } => repository.clone(),
        C::AnnexNumcopies { copies } => copies.to_string(),
        C::AnnexDropUnused { force, .. } => {
            format!("unused content{}", if *force { " · force" } else { "" })
        }
        C::AnnexInit | C::AnnexFsck | C::AnnexRestage | C::AnnexWebapp | C::AnnexStopAssistant => {
            "this repository".to_string()
        }
    }
}

fn conflict_side_name(side: ConflictSide) -> &'static str {
    match side {
        ConflictSide::Ours => "ours",
        ConflictSide::Theirs => "theirs",
    }
}

fn repo_command_context(command: &RepoCommandKind) -> Option<String> {
    let context = match command {
        RepoCommandKind::FetchAll { .. } => "All remotes".to_string(),
        RepoCommandKind::FetchRemote { remote } => remote.clone(),
        RepoCommandKind::FetchRefspecs { remote, refspecs } => {
            format!("{remote}: {}", refspecs.join(" "))
        }
        RepoCommandKind::CleanUpBranches { choice, .. } => chosen_branch_names(choice),
        RepoCommandKind::PruneLocalTags => "Local tags missing on remotes".to_string(),
        RepoCommandKind::RunMaintenance => "Repacking objects".to_string(),
        RepoCommandKind::Pull { mode } => pull_mode_suffix(*mode).map_or_else(
            || "Configured upstream → current branch".to_string(),
            |mode| format!("Configured upstream → current branch · {mode}"),
        ),
        RepoCommandKind::PullBranch { remote, branch } => {
            format!("{remote}/{branch} → current branch")
        }
        RepoCommandKind::MergeRef {
            reference,
            fast_forward,
        } => merge_ref_context(reference, *fast_forward),
        RepoCommandKind::SquashRef { reference } => reference.clone(),
        RepoCommandKind::PushWithTags { push } => format!(
            "{} → {}/{} · {}",
            push.request.local_branch,
            push.request.remote,
            push.request.branch,
            push.request.mode.flag()
        ),
        RepoCommandKind::Push | RepoCommandKind::ForcePush => {
            "Current branch → configured upstream".to_string()
        }
        RepoCommandKind::PushAfterCommit { target, hooks, .. } => {
            let context = format!(
                "{} → {}/{}",
                target.local_branch, target.remote, target.branch
            );
            if hooks.skipped() {
                format!("{context} · {SKIPPING_HOOKS_CONTEXT}")
            } else {
                context
            }
        }
        RepoCommandKind::ForcePushWithLease { lease } => {
            format!("{} → {}/{}", lease.local_branch, lease.remote, lease.branch)
        }
        RepoCommandKind::PushSetUpstream { remote, branch } => {
            format!("Current branch → {remote}/{branch}")
        }
        RepoCommandKind::PushSubmodules { pointers, .. } => pointers
            .iter()
            .map(|pointer| pointer.path.display().to_string())
            .collect::<Vec<_>>()
            .join(", "),
        RepoCommandKind::DeleteRemoteBranch { remote, branch } => {
            format!("{remote}/{branch}")
        }
        RepoCommandKind::DeleteRemoteBranches { remote, branches } => format!(
            "{remote}: {}",
            crate::name_summary::elide_names(branches, ", ")
        ),
        RepoCommandKind::Reset { mode, target } => {
            let mode = match mode {
                ResetMode::Soft => "soft",
                ResetMode::Mixed => "mixed",
                ResetMode::Hard => "hard",
            };
            format!("{target} · {mode}")
        }
        RepoCommandKind::SquashCommits { message, count, .. } => {
            let subject = message_subject(message).unwrap_or_else(|| "No commit message".into());
            format!("{count} commits · {subject}")
        }
        RepoCommandKind::RewordCommit {
            commit_id, message, ..
        } => {
            let subject = message_subject(message).unwrap_or_else(|| "No commit message".into());
            format!("{} · {subject}", short_commit_id(commit_id.as_ref()))
        }
        RepoCommandKind::Rebase { onto } => format!("Current branch onto {onto}"),
        RepoCommandKind::RebaseContinue => "Current rebase".to_string(),
        RepoCommandKind::RebaseAbort => "Current rebase".to_string(),
        RepoCommandKind::InteractiveRebase { base, .. } => format!("Current branch onto {base}"),
        RepoCommandKind::InteractiveCherryPick { entries, .. } => match entries.as_slice() {
            [] => "Selected commits".to_string(),
            [entry] => {
                message_subject(&entry.summary).unwrap_or_else(|| short_commit_id(&entry.commit_id))
            }
            [first, ..] => format!(
                "{} commits · {}",
                entries.len(),
                message_subject(&first.summary)
                    .unwrap_or_else(|| short_commit_id(&first.commit_id))
            ),
        },
        RepoCommandKind::CherryPick {
            commit_id, summary, ..
        }
        | RepoCommandKind::Revert {
            commit_id, summary, ..
        } => message_subject(summary).unwrap_or_else(|| short_commit_id(commit_id.as_ref())),
        RepoCommandKind::ApplyFileChange { target, .. } => {
            let revision = gitcomet_core::services::apply_change_revision(&target.source);
            match target.paths.as_slice() {
                [path] => format!("{} · {revision}", path.display()),
                paths => format!("{} files · {revision}", paths.len()),
            }
        }
        RepoCommandKind::MergeAbort => "Current merge".to_string(),
        RepoCommandKind::CreateTag { name, target, .. } => format!("{name} at {target}"),
        RepoCommandKind::DeleteTag { name } => name.clone(),
        RepoCommandKind::PushTag { remote, name } => format!("{name} → {remote}"),
        RepoCommandKind::BranchOp(op) => op.detail(),
        RepoCommandKind::DeleteRemoteTag { remote, name } => format!("{remote}/{name}"),
        RepoCommandKind::AddRemote { name, .. }
        | RepoCommandKind::RemoveRemote { name }
        | RepoCommandKind::SetRemoteUrl { name, .. } => name.clone(),
        RepoCommandKind::CheckoutConflict { path, side } => {
            format!("{} · {}", path.display(), conflict_side_name(*side))
        }
        RepoCommandKind::AcceptConflictDeletion { path }
        | RepoCommandKind::CheckoutConflictBase { path } => path.display().to_string(),
        RepoCommandKind::LaunchMergetool { merge } => merge.path.display().to_string(),
        RepoCommandKind::SaveWorktreeFile { path, stage } => format!(
            "{}{}",
            path.display(),
            if *stage { " · stage after saving" } else { "" }
        ),
        RepoCommandKind::LargeFile { command } => large_file_command_context(command),
        RepoCommandKind::GitFlow(command) => command.context(),
        RepoCommandKind::AppendGitattributesRule { rule } => rule.clone(),
        RepoCommandKind::AppendGitignorePatterns { patterns } => match patterns.as_slice() {
            [] => GITIGNORE_FILE_NAME.to_string(),
            [pattern] => pattern.clone(),
            many => format!(
                "{} patterns: {}",
                many.len(),
                crate::name_summary::elide_names(many, ", ")
            ),
        },
        RepoCommandKind::ExportPatch { commit_ids, dest } => match commit_ids.as_ref() {
            [id] => format!("{} → {}", short_commit_id(id.as_ref()), dest.display()),
            ids => format!("{} commits → {}", ids.len(), dest.display()),
        },
        RepoCommandKind::ApplyPatch { patch } => patch.display().to_string(),
        RepoCommandKind::AddWorktree { path, checkout, .. } => format!(
            "{} → {}",
            crate::msg::worktree_checkout_label(checkout),
            path.display()
        ),
        RepoCommandKind::RemoveWorktree { path, .. }
        | RepoCommandKind::ForceRemoveWorktree { path, .. } => path.display().to_string(),
        RepoCommandKind::AddSubmodule {
            path, branch, name, ..
        } => {
            let mut detail = name.clone().unwrap_or_else(|| path.display().to_string());
            if let Some(branch) = branch {
                detail.push_str(" · ");
                detail.push_str(branch);
            }
            detail
        }
        RepoCommandKind::UpdateSubmodules { .. } => "All submodules".to_string(),
        RepoCommandKind::LoadSubmodule { path, .. } | RepoCommandKind::RemoveSubmodule { path } => {
            path.display().to_string()
        }
        RepoCommandKind::ChangeSubmodulePointer { path, reference } => {
            format!("{} → {reference}", path.display())
        }
        RepoCommandKind::StageHunk
        | RepoCommandKind::UnstageHunk
        | RepoCommandKind::ApplyWorktreePatch { .. } => "Selected hunk".to_string(),
    };
    single_line_context(context)
}

fn schedule_repo_command_with_context<F>(
    executor: &TaskExecutor,
    repos: &RepositoryRuntimes,
    msg_tx: StoreWorkerSender,
    repo_id: RepoId,
    command: RepoCommandKind,
    context_override: Option<String>,
    run: F,
) where
    F: FnOnce(Arc<dyn GitRepository>) -> Result<CommandOutput, Error> + Send + 'static,
{
    schedule_gated_repo_command(
        executor,
        repos,
        msg_tx,
        repo_id,
        command,
        context_override,
        None,
        move |repo, _command| run(repo),
    );
}

/// A push the unpushed-submodule check may stop; `push_override` is the
/// repository's push that "Push anyway" lets past it, if any.
fn schedule_push_command<F>(
    executor: &TaskExecutor,
    repos: &RepositoryRuntimes,
    msg_tx: StoreWorkerSender,
    repo_id: RepoId,
    command: RepoCommandKind,
    context_override: Option<String>,
    push_override: Option<RepoCommandKind>,
    run: F,
) where
    F: FnOnce(Arc<dyn GitRepository>) -> Result<CommandOutput, Error> + Send + 'static,
{
    schedule_gated_repo_command(
        executor,
        repos,
        msg_tx,
        repo_id,
        command,
        context_override,
        push_override,
        move |repo, _command| run(repo),
    );
}

/// Like [`schedule_repo_command`], and `run` may record what the command did
/// in its [`RepoCommandKind`] before the completion reports it.
pub(super) fn schedule_recording_repo_command<F>(
    executor: &TaskExecutor,
    repos: &RepositoryRuntimes,
    msg_tx: StoreWorkerSender,
    repo_id: RepoId,
    command: RepoCommandKind,
    run: F,
) where
    F: FnOnce(Arc<dyn GitRepository>, &mut RepoCommandKind) -> Result<CommandOutput, Error>
        + Send
        + 'static,
{
    schedule_gated_repo_command(executor, repos, msg_tx, repo_id, command, None, None, run);
}

fn schedule_gated_repo_command<F>(
    executor: &TaskExecutor,
    repos: &RepositoryRuntimes,
    msg_tx: StoreWorkerSender,
    repo_id: RepoId,
    command: RepoCommandKind,
    context_override: Option<String>,
    push_override: Option<RepoCommandKind>,
    run: F,
) where
    F: FnOnce(Arc<dyn GitRepository>, &mut RepoCommandKind) -> Result<CommandOutput, Error>
        + Send
        + 'static,
{
    let gated = command.holds_mutation_gate();
    let requirement = command.repository_requirement();
    schedule_repo_command_task(
        executor,
        repos,
        msg_tx,
        repo_id,
        command,
        context_override,
        move |repo, command| {
            let gate = gated.then(|| super::super::mutation_gate::for_repo(repo.as_ref()));
            let (_shared, _exclusive);
            if let Some(gate) = &gate {
                if command.requires_exclusive_worktree_access() {
                    _exclusive = gate.write().unwrap_or_else(|error| error.into_inner());
                } else {
                    _shared = gate.read().unwrap_or_else(|error| error.into_inner());
                }
            }
            let _operation = repo.acquire_operation_lease()?;
            super::super::repository_requirement::check(repo.as_ref(), requirement)?;
            let guard = submodule_push_guard(push_override.as_ref(), command);
            match command.submodule_push_check() {
                SubmodulePushCheck::Head => {
                    refuse_unpushed_submodule_pointers_at_head(repo.as_ref(), guard)?;
                }
                SubmodulePushCheck::Unchecked
                | SubmodulePushCheck::BranchPushStep
                | SubmodulePushCheck::FlowPushStep => {}
            }
            run(repo, command)
        },
    );
}

/// `run` may record what the command did in its [`RepoCommandKind`] before
/// the completion reports it.
fn schedule_repo_command_task<F>(
    executor: &TaskExecutor,
    repos: &RepositoryRuntimes,
    msg_tx: StoreWorkerSender,
    repo_id: RepoId,
    mut command: RepoCommandKind,
    context_override: Option<String>,
    run: F,
) where
    F: FnOnce(Arc<dyn GitRepository>, &mut RepoCommandKind) -> Result<CommandOutput, Error>
        + Send
        + 'static,
{
    let auto_fetch = Arc::clone(&msg_tx.auto_fetch);
    let foreground = if command.blocks_auto_fetch() {
        repos.repository(&repo_id).map(|repo| {
            auto_fetch
                .admission()
                .reserve(super::super::auto_fetch::repository_key(repo.as_ref()))
        })
    } else {
        None
    };
    let is_manual_fetch = command.fetches_every_remote();
    let label = command.hook_activity_label();
    let context = context_override.or_else(|| repo_command_context(&command));
    // The reducer counted the command in flight and only its completion
    // releases that count, so a missing handle must still finish it.
    let missing = command.clone();
    spawn_with_repo_or_else(
        executor,
        repos,
        repo_id,
        msg_tx,
        move |repo, msg_tx| {
            let fetches_objects = command.fetches_objects();
            let changes_tracking = command.changes_tracking();
            let operation = GitOperationTask::start_with_progress_lane(
                repo_id,
                label,
                context,
                command.shows_progress(),
                &msg_tx,
            );
            let result = foreground
                .as_ref()
                .map_or(Ok(()), |reservation| {
                    reservation.wait(operation.cancellation())
                })
                .and_then(|()| {
                    let _scope = operation.attach();
                    run(Arc::clone(&repo), &mut command)
                });
            if fetches_objects {
                // The refresh this command triggers should read the new packs
                // through a fresh store, and old packs must not stay mapped.
                repo.release_object_store();
                super::repo_load::release_all_worktree_scan_handles();
            }
            if is_manual_fetch {
                auto_fetch.manual_fetch_finished(
                    &repo.spec().workdir,
                    std::time::SystemTime::now(),
                    &result,
                );
            }
            drop(foreground);
            if changes_tracking {
                msg_tx.refresh_other_tracking(repo_id, repo.as_ref());
            }
            let outcome = GitOperationTask::outcome(&result);
            if let RepoCommandKind::ApplyFileChange { commit_retry, .. } = &mut command
                && let Err(error) = &result
                && let ErrorKind::Git(failure) = error.kind()
                && let Some(retry) = failure.apply_file_change_retry()
            {
                *commit_retry = Some(retry.clone());
            }
            operation.finish(outcome, command.finished(repo_id, result));
        },
        move |msg_tx| {
            send_or_log(
                &msg_tx,
                Msg::Internal(missing.finished(repo_id, Err(missing_repo_error(repo_id)))),
            );
        },
    );
}

pub(super) fn schedule_repo_command<F>(
    executor: &TaskExecutor,
    repos: &RepositoryRuntimes,
    msg_tx: StoreWorkerSender,
    repo_id: RepoId,
    command: RepoCommandKind,
    run: F,
) where
    F: FnOnce(Arc<dyn GitRepository>) -> Result<CommandOutput, Error> + Send + 'static,
{
    schedule_repo_command_with_context(executor, repos, msg_tx, repo_id, command, None, run);
}

fn normalize_worktree_relative_path(path: &Path) -> Result<PathBuf, Error> {
    const OUTSIDE_WORKDIR_ERROR: &str = "refusing to write outside repository workdir";
    let mut normalized = PathBuf::new();
    for component in path.components() {
        match component {
            Component::CurDir => {}
            Component::Normal(part) => {
                if gitcomet_core::path_utils::is_git_metadata_component(part) {
                    return Err(Error::new(ErrorKind::Backend(
                        "refusing to write inside .git".to_string(),
                    )));
                }
                normalized.push(part);
            }
            Component::ParentDir => {
                if !normalized.pop() {
                    return Err(Error::new(ErrorKind::Backend(
                        OUTSIDE_WORKDIR_ERROR.to_string(),
                    )));
                }
            }
            Component::RootDir | Component::Prefix(_) => {
                return Err(Error::new(ErrorKind::Backend(
                    OUTSIDE_WORKDIR_ERROR.to_string(),
                )));
            }
        }
    }
    if normalized.as_os_str().is_empty() {
        return Err(Error::new(ErrorKind::Backend(
            "worktree file path must not be empty".to_string(),
        )));
    }
    Ok(normalized)
}

/// Where a worktree save for `path` lands, or why it must not.
///
/// Containment is checked twice: lexically, so `..` cannot leave the workdir,
/// and on the filesystem, so a symlink cannot redirect the write outside it.
fn resolve_worktree_save_target(workdir: &Path, path: &Path) -> Result<(PathBuf, PathBuf), Error> {
    let relative_path = normalize_worktree_relative_path(path)?;
    let full = gitcomet_core::path_utils::symlink_free_write_target(workdir, &relative_path)
        .map_err(|error| {
            let error = match error.kind() {
                std::io::ErrorKind::InvalidInput => {
                    Error::new(ErrorKind::Backend(error.to_string())).with_source(error)
                }
                _ => Error::from(error),
            };
            error.with_context(
                "resolve worktree save target",
                Some(&workdir.join(&relative_path)),
            )
        })?;
    Ok((relative_path, full))
}

struct AddSubmoduleRequest {
    url: String,
    path: PathBuf,
    branch: Option<String>,
    name: Option<String>,
    force: bool,
    approved_sources: Vec<SubmoduleTrustTarget>,
    remote_url_policy: RemoteUrlPolicy,
    auth: Option<StagedGitAuth>,
}

struct CheckSubmoduleAddTrustRequest {
    url: String,
    path: PathBuf,
    branch: Option<String>,
    name: Option<String>,
    force: bool,
    remote_url_policy: RemoteUrlPolicy,
}

struct SaveWorktreeFileRequest {
    path: PathBuf,
    contents: crate::msg::ContentBytes,
    expected_contents: Option<std::sync::Arc<[u8]>>,
    stage: bool,
    completion: Option<smol::channel::Sender<WorktreeSaveOutcome>>,
}

struct SaveCompletion(Option<smol::channel::Sender<WorktreeSaveOutcome>>);

impl SaveCompletion {
    fn finish(mut self, outcome: WorktreeSaveOutcome) {
        if let Some(sender) = self.0.take() {
            let _ = sender.try_send(outcome);
        }
    }
}

impl Drop for SaveCompletion {
    fn drop(&mut self) {
        if !std::thread::panicking()
            && let Some(sender) = self.0.take()
        {
            let _ = sender.try_send(WorktreeSaveOutcome::WriteFailed);
        }
    }
}

fn schedule_save_worktree_file(
    executor: &TaskExecutor,
    repos: &RepositoryRuntimes,
    msg_tx: StoreWorkerSender,
    repo_id: RepoId,
    request: SaveWorktreeFileRequest,
) {
    let SaveWorktreeFileRequest {
        path,
        contents,
        expected_contents,
        stage,
        completion,
    } = request;
    let completion = SaveCompletion(completion);
    let command_path = path.clone();
    let engine = msg_tx.filesystem;
    schedule_repo_command(
        executor,
        repos,
        msg_tx,
        repo_id,
        RepoCommandKind::SaveWorktreeFile {
            path: command_path,
            stage,
        },
        move |repo| {
            let mut outcome = WorktreeSaveOutcome::WriteFailed;
            let result = (|| {
                let mut filesystem = engine.lock().unwrap_or_else(|e| e.into_inner());
                let (relative_path, full) =
                    resolve_worktree_save_target(&repo.spec().workdir, &path)?;
                guarded_worktree_save(
                    &mut filesystem,
                    &full,
                    contents.as_bytes(),
                    expected_contents.as_deref(),
                )?;
                if stage {
                    outcome = WorktreeSaveOutcome::WrittenButStageFailed;
                    repo.stage(&[&relative_path])?;
                    outcome = WorktreeSaveOutcome::WrittenAndStaged;
                } else {
                    outcome = WorktreeSaveOutcome::Written;
                }
                Ok(CommandOutput {
                    command: format!(
                        "Save {}{}",
                        relative_path.display(),
                        if stage { " (staged)" } else { "" }
                    ),
                    stdout: String::new(),
                    stderr: String::new(),
                    exit_code: Some(0),
                })
            })();
            completion.finish(outcome);
            result
        },
    );
}

fn guarded_worktree_save(
    filesystem: &mut gitcomet_core::filesystem::Filesystem,
    path: &Path,
    contents: &[u8],
    expected_contents: Option<&[u8]>,
) -> Result<(), Error> {
    let io_error = |error: std::io::Error| {
        Error::new(ErrorKind::Backend(error.to_string()))
            .with_source(error)
            .with_context("save worktree file", Some(path))
    };
    use gitcomet_core::filesystem::DiskVersion;
    let version = match DiskVersion::read_file(path, u64::MAX) {
        Ok(version) => Some(version),
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => None,
        Err(error) => return Err(io_error(error)),
    };
    let unchanged = match (&version, expected_contents) {
        (None, None) => true,
        (Some(actual), Some(expected)) => {
            *actual == DiskVersion::from_loaded_bytes(path, expected).map_err(io_error)?
        }
        _ => false,
    };
    if !unchanged {
        return Err(Error::new(ErrorKind::Backend(
            "The file changed on disk. Reload the conflict before saving; the current file was preserved.".into(),
        )));
    }
    if expected_contents == Some(contents) {
        return Ok(());
    }
    filesystem
        .save(path, contents, version.as_ref(), false)
        .map_err(io_error)?;
    Ok(())
}

/// Append patterns to the repository-root `.gitignore`.
///
/// The read and the write happen in the same worker closure on purpose. Doing
/// the read in the UI would mean holding the file's contents across a
/// user-visible dialog and then writing the whole thing back, clobbering any
/// competing edit from the file editor, an external editor, or another window.
fn schedule_append_gitignore_patterns(
    executor: &TaskExecutor,
    repos: &RepositoryRuntimes,
    msg_tx: StoreWorkerSender,
    repo_id: RepoId,
    patterns: Vec<String>,
) {
    let command_patterns = patterns.clone();
    let engine = msg_tx.filesystem;
    schedule_repo_command(
        executor,
        repos,
        msg_tx,
        repo_id,
        RepoCommandKind::AppendGitignorePatterns {
            patterns: command_patterns,
        },
        move |repo| append_gitignore_patterns_in_workdir(engine, &repo.spec().workdir, &patterns),
    );
}

fn schedule_append_gitattributes_rule(
    executor: &TaskExecutor,
    repos: &RepositoryRuntimes,
    msg_tx: StoreWorkerSender,
    repo_id: RepoId,
    rule: String,
) {
    let command_rule = rule.clone();
    schedule_repo_command(
        executor,
        repos,
        msg_tx,
        repo_id,
        RepoCommandKind::AppendGitattributesRule { rule: command_rule },
        move |repo| append_gitattributes_rule_in_workdir(&repo.spec().workdir, &rule),
    );
}

/// Read and write in the worker, byte for byte: the file may be in any
/// encoding and may be edited elsewhere at the same time.
fn append_gitattributes_rule_in_workdir(
    workdir: &Path,
    rule: &str,
) -> Result<CommandOutput, Error> {
    use gitcomet_core::gitattributes::{GITATTRIBUTES_FILE_NAME, NOTHING_TO_ADD, append_rule};
    let (_, full) = resolve_worktree_save_target(workdir, Path::new(GITATTRIBUTES_FILE_NAME))?;
    let existing = match std::fs::read(&full) {
        Ok(bytes) => bytes,
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => Vec::new(),
        Err(error) => {
            return Err(Error::from(error).with_context("read .gitattributes", Some(&full)));
        }
    };
    let stdout = match append_rule(&existing, rule) {
        Some(updated) => {
            std::fs::write(&full, updated).map_err(|error| {
                Error::from(error).with_context("write .gitattributes", Some(&full))
            })?;
            String::new()
        }
        None => NOTHING_TO_ADD.to_string(),
    };
    Ok(CommandOutput {
        command: format!("Update {GITATTRIBUTES_FILE_NAME}"),
        stdout,
        stderr: String::new(),
        exit_code: Some(0),
    })
}

fn append_gitignore_patterns_in_workdir(
    engine: &std::sync::Mutex<gitcomet_core::filesystem::Filesystem>,
    workdir: &Path,
    patterns: &[String],
) -> Result<CommandOutput, Error> {
    let mut filesystem = engine.lock().unwrap_or_else(|e| e.into_inner());
    let (_, full) = resolve_worktree_save_target(workdir, Path::new(GITIGNORE_FILE_NAME))?;
    let version = match gitcomet_core::filesystem::DiskVersion::read(&full) {
        Ok(version) => Some(version),
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => None,
        Err(error) => {
            return Err(Error::from(error).with_context("read .gitignore version", Some(&full)));
        }
    };

    // Read bytes and convert explicitly: `read_to_string` would report a
    // Latin-1 `.gitignore` as a bare `InvalidData` I/O error, which tells
    // the user nothing about what to do next. Never rewrite it lossily.
    let existing = match std::fs::read(&full) {
        Ok(bytes) => String::from_utf8(bytes).map_err(|error| {
            Error::new(ErrorKind::Backend(format!(
                "{GITIGNORE_FILE_NAME} is not valid UTF-8; edit it manually"
            )))
            .with_source(error.utf8_error())
            .with_context("decode .gitignore", Some(&full))
        })?,
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => String::new(),
        Err(error) => {
            return Err(Error::from(error).with_context("read .gitignore", Some(&full)));
        }
    };

    let Some(updated) = gitcomet_core::gitignore::append_patterns(&existing, patterns) else {
        return Ok(CommandOutput {
            command: format!("Update {GITIGNORE_FILE_NAME}"),
            stdout: gitcomet_core::gitignore::NOTHING_TO_ADD.to_string(),
            stderr: String::new(),
            exit_code: Some(0),
        });
    };

    filesystem
        .save(&full, updated.as_bytes(), version.as_ref(), false)
        .map_err(|error| {
            Error::new(ErrorKind::Backend(error.to_string()))
                .with_source(error)
                .with_context("save .gitignore", Some(&full))
        })?;

    Ok(CommandOutput {
        command: format!("Update {GITIGNORE_FILE_NAME}"),
        stdout: String::new(),
        stderr: String::new(),
        exit_code: Some(0),
    })
}

fn schedule_export_patch(
    executor: &TaskExecutor,
    repos: &RepositoryRuntimes,
    msg_tx: StoreWorkerSender,
    repo_id: RepoId,
    commit_ids: Arc<[gitcomet_core::domain::CommitId]>,
    dest: PathBuf,
) {
    schedule_repo_command(
        executor,
        repos,
        msg_tx,
        repo_id,
        RepoCommandKind::ExportPatch {
            commit_ids: commit_ids.clone(),
            dest: dest.clone(),
        },
        move |repo| match commit_ids.as_ref() {
            [id] => repo.export_patch_with_output(id, &dest),
            _ => repo.export_patch_series_with_output(&commit_ids, &dest),
        },
    );
}

fn schedule_apply_patch(
    executor: &TaskExecutor,
    repos: &RepositoryRuntimes,
    msg_tx: StoreWorkerSender,
    repo_id: RepoId,
    patch: PathBuf,
) {
    let command_patch = patch.clone();
    schedule_repo_command(
        executor,
        repos,
        msg_tx,
        repo_id,
        RepoCommandKind::ApplyPatch {
            patch: command_patch,
        },
        move |repo| repo.apply_patch_with_output(&patch),
    );
}

fn schedule_add_worktree(
    executor: &TaskExecutor,
    repos: &RepositoryRuntimes,
    msg_tx: StoreWorkerSender,
    repo_id: RepoId,
    path: PathBuf,
    checkout: WorktreeCheckout,
    open_after: bool,
) {
    let command_path = path.clone();
    let command_checkout = checkout.clone();
    schedule_repo_command(
        executor,
        repos,
        msg_tx,
        repo_id,
        RepoCommandKind::AddWorktree {
            path: command_path,
            checkout: command_checkout,
            open_after,
        },
        move |repo| repo.add_worktree_with_output(&path, &checkout),
    );
}

fn schedule_remove_worktree(
    executor: &TaskExecutor,
    repos: &RepositoryRuntimes,
    msg_tx: StoreWorkerSender,
    repo_id: RepoId,
    path: PathBuf,
    delete_branch: Option<String>,
    removal: WorktreeRemoval,
) {
    let command = removal.command(path.clone(), delete_branch.clone());
    schedule_repo_command(executor, repos, msg_tx, repo_id, command, move |repo| {
        // A checkout can change while the confirmation is open. Check the
        // live registration again on each attempt, including a force retry.
        if delete_branch.is_some() || removal == WorktreeRemoval::UnregisterMissing {
            let trees = repo.list_worktrees(&gitcomet_core::services::CancellationToken::new())?;
            let tree = trees.iter().find(|tree| tree.path == path);
            if let Some(branch) = delete_branch
                && tree.is_none_or(|tree| tree.detached || tree.branch.as_ref() != Some(&branch))
            {
                return Err(Error::new(ErrorKind::Backend(format!(
                    "the worktree at '{}' no longer has branch '{branch}' checked out",
                    path.display()
                ))));
            }
            if removal == WorktreeRemoval::UnregisterMissing
                && tree.is_none_or(|tree| !tree.missing)
            {
                return Err(Error::new(ErrorKind::Backend(format!(
                    "the worktree at '{}' is no longer listed as missing",
                    path.display()
                ))));
            }
        }
        match removal {
            WorktreeRemoval::Normal => repo.remove_worktree_with_output(&path),
            WorktreeRemoval::Force => repo.force_remove_worktree_with_output(&path),
            WorktreeRemoval::UnregisterMissing => repo.unregister_missing_worktree(&path),
        }
    });
}

fn schedule_add_submodule(
    executor: &TaskExecutor,
    repos: &RepositoryRuntimes,
    msg_tx: StoreWorkerSender,
    repo_id: RepoId,
    request: AddSubmoduleRequest,
) {
    let AddSubmoduleRequest {
        url,
        path,
        branch,
        name,
        force,
        approved_sources,
        remote_url_policy,
        auth,
    } = request;
    let command_url = url.clone();
    let command_path = path.clone();
    let command_branch = branch.clone();
    let command_name = name.clone();
    let command_sources = approved_sources.clone();
    schedule_repo_command(
        executor,
        repos,
        msg_tx,
        repo_id,
        RepoCommandKind::AddSubmodule {
            url: command_url,
            path: command_path,
            branch: command_branch,
            name: command_name,
            force,
            approved_sources: command_sources,
        },
        move |repo| {
            run_with_git_auth(auth, || {
                repo.add_submodule_with_output(
                    &url,
                    &path,
                    branch.as_deref(),
                    name.as_deref(),
                    force,
                    &approved_sources,
                    remote_url_policy,
                )
            })
        },
    );
}

fn schedule_update_submodules(
    executor: &TaskExecutor,
    repos: &RepositoryRuntimes,
    msg_tx: StoreWorkerSender,
    repo_id: RepoId,
    approved_sources: Vec<SubmoduleTrustTarget>,
    remote_url_policy: RemoteUrlPolicy,
    auth: Option<StagedGitAuth>,
) {
    let command_sources = approved_sources.clone();
    schedule_repo_command(
        executor,
        repos,
        msg_tx,
        repo_id,
        RepoCommandKind::UpdateSubmodules {
            approved_sources: command_sources,
        },
        move |repo| {
            run_with_git_auth(auth, || {
                repo.update_submodules_with_output(&approved_sources, remote_url_policy)
            })
        },
    );
}

fn schedule_check_submodule_add_trust(
    executor: &TaskExecutor,
    repos: &RepositoryRuntimes,
    msg_tx: StoreWorkerSender,
    repo_id: RepoId,
    request: CheckSubmoduleAddTrustRequest,
) {
    let CheckSubmoduleAddTrustRequest {
        url,
        path,
        branch,
        name,
        force,
        remote_url_policy,
    } = request;
    spawn_with_repo(executor, repos, repo_id, msg_tx, move |repo, msg_tx| {
        let result = repo.check_submodule_add_trust(&url, &path, remote_url_policy);
        send_or_log(
            &msg_tx,
            Msg::Internal(crate::msg::InternalMsg::SubmoduleTrustChecked {
                repo_id,
                operation: SubmoduleTrustPromptOperation::Add {
                    url,
                    path,
                    branch,
                    name,
                    force,
                },
                result,
            }),
        );
    });
}

fn schedule_check_submodule_update_trust(
    executor: &TaskExecutor,
    repos: &RepositoryRuntimes,
    msg_tx: StoreWorkerSender,
    repo_id: RepoId,
    remote_url_policy: RemoteUrlPolicy,
) {
    spawn_with_repo(executor, repos, repo_id, msg_tx, move |repo, msg_tx| {
        let result = repo.check_submodule_update_trust(remote_url_policy);
        send_or_log(
            &msg_tx,
            Msg::Internal(crate::msg::InternalMsg::SubmoduleTrustChecked {
                repo_id,
                operation: SubmoduleTrustPromptOperation::Update,
                result,
            }),
        );
    });
}

fn schedule_check_submodule_load_trust(
    executor: &TaskExecutor,
    repos: &RepositoryRuntimes,
    msg_tx: StoreWorkerSender,
    repo_id: RepoId,
    path: PathBuf,
    remote_url_policy: RemoteUrlPolicy,
) {
    spawn_with_repo(executor, repos, repo_id, msg_tx, move |repo, msg_tx| {
        let result = repo.check_submodule_load_trust(&path, remote_url_policy);
        send_or_log(
            &msg_tx,
            Msg::Internal(crate::msg::InternalMsg::SubmoduleTrustChecked {
                repo_id,
                operation: SubmoduleTrustPromptOperation::Load { path },
                result,
            }),
        );
    });
}

fn schedule_load_submodule(
    executor: &TaskExecutor,
    repos: &RepositoryRuntimes,
    msg_tx: StoreWorkerSender,
    repo_id: RepoId,
    path: PathBuf,
    approved_sources: Vec<SubmoduleTrustTarget>,
    remote_url_policy: RemoteUrlPolicy,
    auth: Option<StagedGitAuth>,
) {
    let command_path = path.clone();
    let command_sources = approved_sources.clone();
    schedule_repo_command(
        executor,
        repos,
        msg_tx,
        repo_id,
        RepoCommandKind::LoadSubmodule {
            path: command_path,
            approved_sources: command_sources,
        },
        move |repo| {
            run_with_git_auth(auth, || {
                repo.load_submodule_with_output(&path, &approved_sources, remote_url_policy)
            })
        },
    );
}

fn schedule_change_submodule_pointer(
    executor: &TaskExecutor,
    repos: &RepositoryRuntimes,
    msg_tx: StoreWorkerSender,
    repo_id: RepoId,
    path: PathBuf,
    reference: String,
) {
    let command_path = path.clone();
    let command_reference = reference.clone();
    schedule_repo_command(
        executor,
        repos,
        msg_tx,
        repo_id,
        RepoCommandKind::ChangeSubmodulePointer {
            path: command_path,
            reference: command_reference,
        },
        move |repo| repo.change_submodule_pointer_with_output(&path, &reference),
    );
}

fn schedule_remove_submodule(
    executor: &TaskExecutor,
    repos: &RepositoryRuntimes,
    msg_tx: StoreWorkerSender,
    repo_id: RepoId,
    path: PathBuf,
) {
    let command_path = path.clone();
    schedule_repo_command(
        executor,
        repos,
        msg_tx,
        repo_id,
        RepoCommandKind::RemoveSubmodule { path: command_path },
        move |repo| repo.remove_submodule_with_output(&path),
    );
}

fn schedule_stage_hunk(
    executor: &TaskExecutor,
    repos: &RepositoryRuntimes,
    msg_tx: StoreWorkerSender,
    repo_id: RepoId,
    patch: crate::msg::ContentBytes,
) {
    schedule_repo_command(
        executor,
        repos,
        msg_tx,
        repo_id,
        RepoCommandKind::StageHunk,
        move |repo| repo.apply_unified_patch_to_index_with_output(patch.as_bytes(), false),
    );
}

fn schedule_unstage_hunk(
    executor: &TaskExecutor,
    repos: &RepositoryRuntimes,
    msg_tx: StoreWorkerSender,
    repo_id: RepoId,
    patch: crate::msg::ContentBytes,
) {
    schedule_repo_command(
        executor,
        repos,
        msg_tx,
        repo_id,
        RepoCommandKind::UnstageHunk,
        move |repo| repo.apply_unified_patch_to_index_with_output(patch.as_bytes(), true),
    );
}

fn schedule_apply_worktree_patch(
    executor: &TaskExecutor,
    repos: &RepositoryRuntimes,
    msg_tx: StoreWorkerSender,
    repo_id: RepoId,
    patch: crate::msg::ContentBytes,
    reverse: bool,
) {
    schedule_repo_command(
        executor,
        repos,
        msg_tx,
        repo_id,
        RepoCommandKind::ApplyWorktreePatch { reverse },
        move |repo| repo.apply_unified_patch_to_worktree_with_output(patch.as_bytes(), reverse),
    );
}

fn schedule_large_file_command(
    executor: &TaskExecutor,
    repos: &RepositoryRuntimes,
    msg_tx: StoreWorkerSender,
    repo_id: RepoId,
    command: gitcomet_core::large_files::LargeFileCommand,
    auth: Option<StagedGitAuth>,
) {
    let kind = RepoCommandKind::LargeFile {
        command: command.clone(),
    };
    schedule_repo_command(executor, repos, msg_tx, repo_id, kind, move |repo| {
        run_with_git_auth(auth, || repo.run_large_file_command(&command))
    });
}

fn schedule_fetch_all(
    executor: &TaskExecutor,
    repos: &RepositoryRuntimes,
    msg_tx: StoreWorkerSender,
    repo_id: RepoId,
    prune: bool,
    auth: Option<StagedGitAuth>,
) {
    schedule_repo_command(
        executor,
        repos,
        msg_tx,
        repo_id,
        RepoCommandKind::FetchAll { prune },
        move |repo| run_with_git_auth(auth, || repo.fetch_all(prune)),
    );
}

fn schedule_fetch_remote(
    executor: &TaskExecutor,
    repos: &RepositoryRuntimes,
    msg_tx: StoreWorkerSender,
    repo_id: RepoId,
    remote: String,
    prune: bool,
    auth: Option<StagedGitAuth>,
) {
    let command = RepoCommandKind::FetchRemote {
        remote: remote.clone(),
    };
    schedule_repo_command(executor, repos, msg_tx, repo_id, command, move |repo| {
        run_with_git_auth(auth, || repo.fetch_remote(&remote, prune))
    });
}

fn schedule_fetch_refspecs(
    executor: &TaskExecutor,
    repos: &RepositoryRuntimes,
    msg_tx: StoreWorkerSender,
    repo_id: RepoId,
    remote: String,
    refspecs: Vec<String>,
    auth: Option<StagedGitAuth>,
) {
    let command = RepoCommandKind::FetchRefspecs {
        remote: remote.clone(),
        refspecs: refspecs.clone(),
    };
    schedule_repo_command(executor, repos, msg_tx, repo_id, command, move |repo| {
        run_with_git_auth(auth, || repo.fetch_refspecs_with_output(&remote, &refspecs))
    });
}

fn chosen_branch_names(choice: &BranchCleanupChoice) -> String {
    let names = choice.targets.iter().map(|target| target.name.as_str());
    crate::name_summary::elide_names(&names.collect::<Vec<_>>(), ", ")
}

fn schedule_clean_up_branches(
    executor: &TaskExecutor,
    repos: &RepositoryRuntimes,
    msg_tx: StoreWorkerSender,
    repo_id: RepoId,
    choice: BranchCleanupChoice,
) {
    schedule_recording_repo_command(
        executor,
        repos,
        msg_tx,
        repo_id,
        RepoCommandKind::clean_up_branches(choice),
        |repo, command| {
            let RepoCommandKind::CleanUpBranches { choice, outcomes } = command else {
                unreachable!("scheduled as a clean-up of branches")
            };
            let cancellation = gitcomet_core::git_operation::current()
                .map(|operation| operation.cancellation().clone())
                .unwrap_or_default();
            // Recorded before a partial result becomes an error, so that the
            // message and the tabs of removed worktrees know what was done.
            *outcomes = clean_up_branches(repo.as_ref(), choice, &cancellation)?;
            if outcomes.iter().any(|outcome| outcome.problem().is_some()) {
                return Err(Error::new(ErrorKind::Backend(format!(
                    "{}\n\n{}",
                    outcome_summary(outcomes),
                    outcome_details(outcomes)
                ))));
            }
            Ok(CommandOutput::empty_success("Clean up branches"))
        },
    );
}

fn schedule_prune_local_tags(
    executor: &TaskExecutor,
    repos: &RepositoryRuntimes,
    msg_tx: StoreWorkerSender,
    repo_id: RepoId,
) {
    schedule_repo_command(
        executor,
        repos,
        msg_tx,
        repo_id,
        RepoCommandKind::PruneLocalTags,
        |repo| repo.prune_local_tags_with_output(),
    );
}

/// Maintenance can run for hours, so it gets a thread of its own rather than
/// holding one of the primary pool's.
fn maintenance_executor() -> TaskExecutor {
    TaskExecutor::shared_for_store(super::super::executor::StoreExecutorPool::Maintenance, 1)
}

/// Asks git whether the repository needs maintenance, at most once a day per
/// repository: the claim lives in the session file, shared by its worktrees
/// and every window.
fn schedule_check_maintenance(
    repos: &RepositoryRuntimes,
    msg_tx: StoreWorkerSender,
    repo_id: RepoId,
) {
    spawn_with_repo(
        &maintenance_executor(),
        repos,
        repo_id,
        msg_tx,
        move |repo, msg_tx| {
            let Some(common_dir) = repo.common_dir() else {
                return;
            };
            if !crate::session::claim_repo_maintenance_check(&common_dir).unwrap_or(false) {
                return;
            }
            // Unsupported or failed checks only mean no recommendation.
            let needed = repo.maintenance_needed().unwrap_or(false);
            send_or_log(
                &msg_tx,
                Msg::Internal(InternalMsg::RepoMaintenanceChecked { repo_id, needed }),
            );
        },
    );
}

fn schedule_run_maintenance(
    repos: &RepositoryRuntimes,
    backend: Arc<dyn GitBackend>,
    msg_tx: StoreWorkerSender,
    repo_id: RepoId,
) {
    schedule_repo_command(
        &maintenance_executor(),
        repos,
        msg_tx,
        repo_id,
        RepoCommandKind::RunMaintenance,
        move |repo| {
            // Every store mapping these packs, in any window, keeps Windows
            // from deleting them; afterwards, stores must see the new pack.
            let common_dir = repo.common_dir();
            let release = || {
                if let Some(common_dir) = &common_dir {
                    backend.release_object_stores(common_dir);
                }
                super::repo_load::release_all_worktree_scan_handles();
            };
            release();
            let result = repo.run_maintenance_with_output();
            release();
            result
        },
    );
}

fn schedule_pull(
    executor: &TaskExecutor,
    repos: &RepositoryRuntimes,
    msg_tx: StoreWorkerSender,
    repo_id: RepoId,
    mode: PullMode,
    scope: PullFetchScope,
    context: Option<String>,
    auth: Option<StagedGitAuth>,
    follow_submodules: bool,
) {
    let command = RepoCommandKind::Pull { mode };
    let follow_tx = msg_tx.clone();
    let context = context.map(|context| match pull_mode_suffix(mode) {
        Some(mode) => format!("{context} · {mode}"),
        None => context,
    });
    schedule_repo_command_with_context(
        executor,
        repos,
        msg_tx,
        repo_id,
        command,
        context,
        move |repo| {
            following_submodule_pointers(
                repo.as_ref(),
                follow_submodules,
                &follow_tx,
                repo_id,
                || run_with_git_auth(auth, || repo.pull(mode, scope)),
            )
        },
    );
}

fn schedule_pull_branch(
    executor: &TaskExecutor,
    repos: &RepositoryRuntimes,
    msg_tx: StoreWorkerSender,
    repo_id: RepoId,
    remote: String,
    branch: String,
    local_branch: Option<String>,
    auth: Option<StagedGitAuth>,
    follow_submodules: bool,
) {
    let command_remote = remote.clone();
    let follow_tx = msg_tx.clone();
    let command_branch = branch.clone();
    let context = local_branch.map(|local| format!("{remote}/{branch} → {local}"));
    schedule_repo_command_with_context(
        executor,
        repos,
        msg_tx,
        repo_id,
        RepoCommandKind::PullBranch {
            remote: command_remote,
            branch: command_branch,
        },
        context,
        move |repo| {
            following_submodule_pointers(
                repo.as_ref(),
                follow_submodules,
                &follow_tx,
                repo_id,
                || run_with_git_auth(auth, || repo.pull_branch_with_output(&remote, &branch)),
            )
        },
    );
}

fn merge_ref_context(reference: &str, fast_forward: MergeFastForward) -> String {
    match fast_forward {
        MergeFastForward::Allow => format!("{reference} → current branch"),
        MergeFastForward::Never => format!("{reference} → current branch · no fast-forward"),
        MergeFastForward::Only => format!("{reference} → current branch · fast-forward only"),
    }
}

fn schedule_merge_ref(
    executor: &TaskExecutor,
    repos: &RepositoryRuntimes,
    msg_tx: StoreWorkerSender,
    repo_id: RepoId,
    reference: String,
    fast_forward: MergeFastForward,
    follow_submodules: bool,
) {
    let command_reference = reference.clone();
    let follow_tx = msg_tx.clone();
    schedule_repo_command(
        executor,
        repos,
        msg_tx,
        repo_id,
        RepoCommandKind::MergeRef {
            reference: command_reference,
            fast_forward,
        },
        move |repo| {
            following_submodule_pointers(
                repo.as_ref(),
                follow_submodules,
                &follow_tx,
                repo_id,
                || {
                    repo.merge_ref_with_output(
                        &reference,
                        &MergeOptions {
                            fast_forward,
                            ..MergeOptions::default()
                        },
                    )
                },
            )
        },
    );
}

fn schedule_squash_ref(
    executor: &TaskExecutor,
    repos: &RepositoryRuntimes,
    msg_tx: StoreWorkerSender,
    repo_id: RepoId,
    reference: String,
) {
    let command_reference = reference.clone();
    schedule_repo_command(
        executor,
        repos,
        msg_tx,
        repo_id,
        RepoCommandKind::SquashRef {
            reference: command_reference,
        },
        move |repo| repo.squash_ref_with_output(&reference),
    );
}

fn schedule_push_with_tags(
    executor: &TaskExecutor,
    repos: &RepositoryRuntimes,
    msg_tx: StoreWorkerSender,
    repo_id: RepoId,
    push: crate::msg::TagPushCommand,
    auth: Option<StagedGitAuth>,
    push_override: Option<RepoCommandKind>,
) {
    schedule_push_command(
        executor,
        repos,
        msg_tx,
        repo_id,
        RepoCommandKind::PushWithTags { push: push.clone() },
        Some(format!(
            "{} → {}/{} · {}",
            push.request.local_branch,
            push.request.remote,
            push.request.branch,
            push.request.mode.flag()
        )),
        push_override,
        move |repo| run_with_git_auth(auth, || repo.push_with_tags(&push.request)),
    );
}

fn schedule_push(
    executor: &TaskExecutor,
    repos: &RepositoryRuntimes,
    msg_tx: StoreWorkerSender,
    repo_id: RepoId,
    tracking: Option<(String, String)>,
    auth: Option<StagedGitAuth>,
    push_override: Option<RepoCommandKind>,
) {
    let context = tracking.map(|(local, upstream)| format!("{local} → {upstream}"));
    schedule_push_command(
        executor,
        repos,
        msg_tx,
        repo_id,
        RepoCommandKind::Push,
        context,
        push_override,
        move |repo| run_with_git_auth(auth, || repo.push_with_output()),
    );
}

fn schedule_push_after_commit(
    executor: &TaskExecutor,
    repos: &RepositoryRuntimes,
    msg_tx: StoreWorkerSender,
    repo_id: RepoId,
    target: SafePushAfterCommitTarget,
    set_upstream: bool,
    hooks: GitHooks,
    auth: Option<StagedGitAuth>,
    push_override: Option<RepoCommandKind>,
) {
    let command_target = target.clone();
    schedule_push_command(
        executor,
        repos,
        msg_tx,
        repo_id,
        RepoCommandKind::PushAfterCommit {
            target: command_target,
            set_upstream,
            hooks,
        },
        None,
        push_override,
        move |repo| {
            run_with_git_auth(auth, || {
                repo.push_after_commit_with_hooks(&target, set_upstream, hooks)
            })
        },
    );
}

fn schedule_safe_push_after_commit(
    executor: &TaskExecutor,
    repos: &RepositoryRuntimes,
    msg_tx: StoreWorkerSender,
    repo_id: RepoId,
    context: SafePushAfterCommitContext,
    auth: Option<StagedGitAuth>,
) {
    let finish_context = context.clone();
    let follow_up_auth = auth.clone();
    let missing_context = context.clone();
    let missing_auth = auth.clone();
    // The preflight fetches the push target and then reads FETCH_HEAD, which
    // an automatic fetch beside it would rewrite.
    let foreground = repos.repository(&repo_id).map(|repo| {
        msg_tx
            .auto_fetch
            .admission()
            .reserve(super::super::auto_fetch::repository_key(repo.as_ref()))
    });
    spawn_with_repo_or_else(
        executor,
        repos,
        repo_id,
        msg_tx,
        move |repo, msg_tx| {
            let result = foreground
                .as_ref()
                .map_or(Ok(()), |reservation| {
                    reservation.wait(&gitcomet_core::services::CancellationToken::new())
                })
                .and_then(|()| run_with_git_auth(auth, || repo.safe_push_after_commit(&context)));
            drop(foreground);
            send_or_log(
                &msg_tx,
                Msg::Internal(crate::msg::InternalMsg::SafePushAfterCommitFinished {
                    repo_id,
                    context: finish_context,
                    auth: follow_up_auth,
                    result,
                }),
            );
        },
        move |msg_tx| {
            send_or_log(
                &msg_tx,
                Msg::Internal(crate::msg::InternalMsg::SafePushAfterCommitFinished {
                    repo_id,
                    context: missing_context,
                    auth: missing_auth,
                    result: Err(missing_repo_error(repo_id)),
                }),
            );
        },
    );
}

fn schedule_force_push(
    executor: &TaskExecutor,
    repos: &RepositoryRuntimes,
    msg_tx: StoreWorkerSender,
    repo_id: RepoId,
    tracking: Option<(String, String)>,
    auth: Option<StagedGitAuth>,
    push_override: Option<RepoCommandKind>,
) {
    let context = tracking.map(|(local, upstream)| format!("{local} → {upstream}"));
    schedule_push_command(
        executor,
        repos,
        msg_tx,
        repo_id,
        RepoCommandKind::ForcePush,
        context,
        push_override,
        move |repo| run_with_git_auth(auth, || repo.push_force_with_output()),
    );
}

fn schedule_force_push_with_lease(
    executor: &TaskExecutor,
    repos: &RepositoryRuntimes,
    msg_tx: StoreWorkerSender,
    repo_id: RepoId,
    lease: ForcePushLease,
    auth: Option<StagedGitAuth>,
    push_override: Option<RepoCommandKind>,
) {
    let command_lease = lease.clone();
    schedule_push_command(
        executor,
        repos,
        msg_tx,
        repo_id,
        RepoCommandKind::ForcePushWithLease {
            lease: command_lease,
        },
        None,
        push_override,
        move |repo| run_with_git_auth(auth, || repo.push_force_with_lease_with_output(&lease)),
    );
}

fn schedule_push_set_upstream(
    executor: &TaskExecutor,
    repos: &RepositoryRuntimes,
    msg_tx: StoreWorkerSender,
    repo_id: RepoId,
    remote: String,
    branch: String,
    local_branch: Option<String>,
    auth: Option<StagedGitAuth>,
    push_override: Option<RepoCommandKind>,
) {
    let command_remote = remote.clone();
    let command_branch = branch.clone();
    let context = local_branch.map(|local| format!("{local} → {remote}/{branch}"));
    schedule_push_command(
        executor,
        repos,
        msg_tx,
        repo_id,
        RepoCommandKind::PushSetUpstream {
            remote: command_remote,
            branch: command_branch,
        },
        context,
        push_override,
        move |repo| {
            run_with_git_auth(auth, || {
                repo.push_set_upstream_with_output(&remote, &branch)
            })
        },
    );
}

/// The checkout whose submodule clones hold `branch`'s commits: the worktree
/// that has it checked out, or else this one. Every worktree clones its
/// submodules separately, so a holder that cannot be opened is an error:
/// this checkout would find nothing to report.
fn branch_checkout(
    repo: &Arc<dyn GitRepository>,
    branch: &str,
) -> Result<Arc<dyn GitRepository>, Error> {
    match repo.branch_checked_out_in_other_worktree(branch)? {
        Some(path) => repo.open_worktree(&path),
        None => Ok(Arc::clone(repo)),
    }
}

fn schedule_push_submodules(
    executor: &TaskExecutor,
    repos: &RepositoryRuntimes,
    msg_tx: StoreWorkerSender,
    repo_id: RepoId,
    pointers: Vec<SubmodulePointer>,
    then: Box<RepoCommandKind>,
    auth: Option<StagedGitAuth>,
) {
    let command_pointers = pointers.clone();
    let named_branch = match then.as_ref() {
        RepoCommandKind::BranchOp(BranchOp::Push(request)) => Some(request.local_branch.clone()),
        _ => None,
    };
    schedule_repo_command(
        executor,
        repos,
        msg_tx,
        repo_id,
        RepoCommandKind::PushSubmodules {
            pointers: command_pointers,
            then,
        },
        move |repo| {
            let checkout = match &named_branch {
                Some(branch) => branch_checkout(&repo, branch)?,
                None => repo,
            };
            run_with_git_auth(auth, || {
                let outputs = pointers
                    .iter()
                    .map(|pointer| checkout.push_submodule_commit_with_output(pointer))
                    .collect::<Result<Vec<_>, _>>()?;
                Ok(CommandOutput::combine("git push", &outputs))
            })
        },
    );
}

/// The push "Push anyway" lets past the unpushed-submodule check in
/// `repo_id`, if any.
fn submodule_push_override(
    thread_state: &Arc<RwLock<Arc<AppState>>>,
    repo_id: RepoId,
) -> Option<RepoCommandKind> {
    let state = thread_state
        .read()
        .unwrap_or_else(|error| error.into_inner());
    state
        .submodule_push_override
        .as_ref()
        .filter(|skip| skip.repo_id == repo_id)
        .map(|skip| skip.push.clone())
}

/// Only the exact push "Push anyway" started skips the check.
fn submodule_push_guard(
    push_override: Option<&RepoCommandKind>,
    command: &RepoCommandKind,
) -> SubmodulePushGuard {
    if push_override == Some(command) {
        SubmodulePushGuard::Skip
    } else {
        SubmodulePushGuard::Check
    }
}

fn schedule_delete_remote_branch(
    executor: &TaskExecutor,
    repos: &RepositoryRuntimes,
    msg_tx: StoreWorkerSender,
    repo_id: RepoId,
    remote: String,
    branch: String,
    auth: Option<StagedGitAuth>,
) {
    let command_remote = remote.clone();
    let command_branch = branch.clone();
    schedule_repo_command(
        executor,
        repos,
        msg_tx,
        repo_id,
        RepoCommandKind::DeleteRemoteBranch {
            remote: command_remote,
            branch: command_branch,
        },
        move |repo| {
            run_with_git_auth(auth, || {
                repo.delete_remote_branch_with_output(&remote, &branch)
            })
        },
    );
}

fn schedule_delete_remote_branches(
    executor: &TaskExecutor,
    repos: &RepositoryRuntimes,
    msg_tx: StoreWorkerSender,
    repo_id: RepoId,
    remote: String,
    branches: Vec<String>,
    auth: Option<StagedGitAuth>,
) {
    let command_remote = remote.clone();
    let command_branches = branches.clone();
    schedule_repo_command(
        executor,
        repos,
        msg_tx,
        repo_id,
        RepoCommandKind::DeleteRemoteBranches {
            remote: command_remote,
            branches: command_branches,
        },
        move |repo| {
            run_with_git_auth(auth, || {
                repo.delete_remote_branches_with_output(&remote, &branches)
            })
        },
    );
}

fn schedule_reset(
    executor: &TaskExecutor,
    repos: &RepositoryRuntimes,
    msg_tx: StoreWorkerSender,
    repo_id: RepoId,
    target: String,
    mode: ResetMode,
    follow_submodules: bool,
) {
    let command_target = target.clone();
    let follow_tx = msg_tx.clone();
    schedule_repo_command(
        executor,
        repos,
        msg_tx,
        repo_id,
        RepoCommandKind::Reset {
            mode,
            target: command_target,
        },
        move |repo| {
            // Only a hard reset rewrites the working tree, as with Git's own
            // `--recurse-submodules`.
            following_submodule_pointers(
                repo.as_ref(),
                follow_submodules && mode == ResetMode::Hard,
                &follow_tx,
                repo_id,
                || repo.reset_with_output(&target, mode),
            )
        },
    );
}

fn schedule_squash_commits(
    executor: &TaskExecutor,
    repos: &RepositoryRuntimes,
    msg_tx: StoreWorkerSender,
    repo_id: RepoId,
    oldest: gitcomet_core::domain::CommitId,
    expected_head: gitcomet_core::domain::CommitId,
    message: String,
    count: usize,
) {
    let command = RepoCommandKind::SquashCommits {
        oldest: oldest.clone(),
        expected_head: expected_head.clone(),
        message: message.clone(),
        count,
    };
    schedule_repo_command(executor, repos, msg_tx, repo_id, command, move |repo| {
        repo.squash_commits_with_output(&oldest, &expected_head, &message)
    });
}

fn schedule_reword_commit(
    executor: &TaskExecutor,
    repos: &RepositoryRuntimes,
    msg_tx: StoreWorkerSender,
    repo_id: RepoId,
    request_id: crate::model::RewordRequestId,
    commit_id: gitcomet_core::domain::CommitId,
    message: String,
    resume: bool,
    auth: Option<StagedGitAuth>,
) {
    let command = RepoCommandKind::RewordCommit {
        request_id,
        commit_id: commit_id.clone(),
        message: message.clone(),
        rebase_paused: resume,
        rewritten_id: None,
    };
    schedule_repo_command_task(
        executor,
        repos,
        msg_tx,
        repo_id,
        command,
        None,
        move |repo, command| {
            let gate = super::super::mutation_gate::for_repo(repo.as_ref());
            let _mutation = gate.read().unwrap_or_else(|error| error.into_inner());
            let result = run_with_git_auth(auth, || {
                if resume {
                    repo.continue_reword_commit_with_output(&commit_id, &message)
                } else {
                    repo.reword_commit_with_output(&commit_id, &message)
                }
            });
            if let RepoCommandKind::RewordCommit {
                rewritten_id,
                rebase_paused,
                ..
            } = command
            {
                match &result {
                    Ok(outcome) => *rewritten_id = outcome.rewritten_id.clone(),
                    Err(_) => {
                        *rebase_paused = repo
                            .reword_commit_in_progress(&commit_id, &message)
                            .unwrap_or(resume);
                    }
                }
            }
            result.map(|outcome| outcome.output)
        },
    );
}

fn schedule_rebase(
    executor: &TaskExecutor,
    repos: &RepositoryRuntimes,
    msg_tx: StoreWorkerSender,
    repo_id: RepoId,
    onto: String,
) {
    let command_onto = onto.clone();
    schedule_repo_command(
        executor,
        repos,
        msg_tx,
        repo_id,
        RepoCommandKind::Rebase { onto: command_onto },
        move |repo| repo.rebase_with_output(&onto),
    );
}

fn schedule_rebase_continue(
    executor: &TaskExecutor,
    repos: &RepositoryRuntimes,
    msg_tx: StoreWorkerSender,
    repo_id: RepoId,
    auth: Option<StagedGitAuth>,
) {
    schedule_repo_command(
        executor,
        repos,
        msg_tx,
        repo_id,
        RepoCommandKind::RebaseContinue,
        move |repo| run_with_git_auth(auth, || repo.rebase_continue_with_output()),
    );
}

fn schedule_rebase_abort(
    executor: &TaskExecutor,
    repos: &RepositoryRuntimes,
    msg_tx: StoreWorkerSender,
    repo_id: RepoId,
) {
    schedule_repo_command(
        executor,
        repos,
        msg_tx,
        repo_id,
        RepoCommandKind::RebaseAbort,
        |repo| repo.rebase_abort_with_output(),
    );
}

fn schedule_interactive_rebase(
    executor: &TaskExecutor,
    repos: &RepositoryRuntimes,
    msg_tx: StoreWorkerSender,
    repo_id: RepoId,
    base: String,
    entries: Vec<InteractiveRebaseEntry>,
    interactive: bool,
) {
    let base_for_cmd = base.clone();
    schedule_repo_command(
        executor,
        repos,
        msg_tx,
        repo_id,
        RepoCommandKind::InteractiveRebase {
            base: base_for_cmd,
            interactive,
        },
        move |repo| repo.interactive_rebase_with_output(&base, &entries),
    );
}

fn schedule_interactive_cherry_pick(
    executor: &TaskExecutor,
    repos: &RepositoryRuntimes,
    msg_tx: StoreWorkerSender,
    repo_id: RepoId,
    entries: Vec<InteractiveRebaseEntry>,
    commit: bool,
) {
    let command_entries = entries.clone();
    schedule_repo_command(
        executor,
        repos,
        msg_tx,
        repo_id,
        RepoCommandKind::InteractiveCherryPick {
            entries: command_entries,
            commit,
        },
        move |repo| repo.interactive_cherry_pick_with_output(&entries, commit),
    );
}

fn schedule_cherry_pick_commit(
    executor: &TaskExecutor,
    repos: &RepositoryRuntimes,
    msg_tx: StoreWorkerSender,
    repo_id: RepoId,
    commit_id: gitcomet_core::domain::CommitId,
    commit: bool,
    mainline: Option<usize>,
    summary: String,
    auth: Option<StagedGitAuth>,
) {
    let command_commit_id = commit_id.clone();
    schedule_repo_command(
        executor,
        repos,
        msg_tx,
        repo_id,
        RepoCommandKind::CherryPick {
            commit_id: command_commit_id,
            commit,
            mainline,
            summary,
        },
        move |repo| {
            run_with_git_auth(auth, || {
                repo.cherry_pick_with_output(&commit_id, commit, mainline)
            })
        },
    );
}

fn schedule_revert_commit(
    executor: &TaskExecutor,
    repos: &RepositoryRuntimes,
    msg_tx: StoreWorkerSender,
    repo_id: RepoId,
    commit_id: gitcomet_core::domain::CommitId,
    commit: bool,
    mainline: Option<usize>,
    summary: String,
    auth: Option<StagedGitAuth>,
) {
    let command_commit_id = commit_id.clone();
    let suggestion_tx = msg_tx.clone();
    schedule_repo_command(
        executor,
        repos,
        msg_tx,
        repo_id,
        RepoCommandKind::Revert {
            commit_id: command_commit_id,
            commit,
            mainline,
            summary,
        },
        move |repo| {
            let output = run_with_git_auth(auth, || {
                repo.revert_with_output(&commit_id, commit, mainline)
            });
            // A staged revert leaves git's message behind; offer it to the
            // commit box the user now has to type in.
            if !commit
                && output.is_ok()
                && let Ok(Some(message)) = repo.commit_message_template()
            {
                send_or_log(
                    &suggestion_tx,
                    Msg::Internal(InternalMsg::CommitMessageSuggested { repo_id, message }),
                );
            }
            output
        },
    );
}

fn schedule_apply_file_change(
    executor: &TaskExecutor,
    repos: &RepositoryRuntimes,
    msg_tx: StoreWorkerSender,
    repo_id: RepoId,
    target: gitcomet_core::domain::ApplyChangeTarget,
    commit: bool,
    commit_retry: Option<gitcomet_core::domain::ApplyFileChangeRetry>,
    auth: Option<StagedGitAuth>,
) {
    let command_target = target.clone();
    let suggestion_tx = msg_tx.clone();
    schedule_repo_command(
        executor,
        repos,
        msg_tx,
        repo_id,
        RepoCommandKind::ApplyFileChange {
            target: command_target,
            commit,
            commit_retry: commit_retry.clone(),
        },
        move |repo| {
            let output = run_with_git_auth(auth, || match &commit_retry {
                Some(retry) => repo.commit_applied_file_change_with_output(retry),
                None => repo.apply_file_change_with_output(&target, commit),
            });
            // A change left staged or conflicted still needs a commit the user
            // types, so offer the message the committing path would use.
            let awaits_commit = match &output {
                Ok(output) => {
                    !commit
                        && !output.stdout.contains(
                            gitcomet_core::services::APPLY_FILE_CHANGE_ALREADY_APPLIED_SENTINEL,
                        )
                }
                Err(error) => matches!(
                    error.kind(),
                    gitcomet_core::error::ErrorKind::Git(failure) if matches!(
                        failure.id(),
                        gitcomet_core::error::GitFailureId::ApplyChangeConflict
                            | gitcomet_core::error::GitFailureId::ApplyChangeCommitFailed
                    )
                ),
            };
            if (awaits_commit || (commit && output.is_ok()))
                && let Some(message) = applied_change_commit_message(&*repo, &target)
            {
                send_or_log(
                    &suggestion_tx,
                    Msg::Internal(if awaits_commit {
                        InternalMsg::CommitMessageSuggested { repo_id, message }
                    } else {
                        InternalMsg::CommitMessageSuggestionConsumed { repo_id, message }
                    }),
                );
            }
            output
        },
    );
}

/// The message "Apply change" commits with: the source commit's own message,
/// or for a comparison one naming the range.
fn applied_change_commit_message(
    repo: &dyn gitcomet_core::services::GitRepository,
    target: &gitcomet_core::domain::ApplyChangeTarget,
) -> Option<String> {
    use gitcomet_core::domain::ApplyChangeSource;
    match &target.source {
        ApplyChangeSource::Commit(commit_id) => repo
            .commit_messages(std::slice::from_ref(commit_id))
            .ok()?
            .pop()
            .map(|message| message.trim_end().to_string())
            .filter(|message| !message.is_empty()),
        ApplyChangeSource::Range { from, to } => Some(
            gitcomet_core::services::apply_file_change_range_message(from, to, &target.paths),
        ),
    }
}

fn schedule_merge_abort(
    executor: &TaskExecutor,
    repos: &RepositoryRuntimes,
    msg_tx: StoreWorkerSender,
    repo_id: RepoId,
) {
    schedule_repo_command(
        executor,
        repos,
        msg_tx,
        repo_id,
        RepoCommandKind::MergeAbort,
        |repo| repo.merge_abort_with_output(),
    );
}

fn schedule_create_tag(
    executor: &TaskExecutor,
    repos: &RepositoryRuntimes,
    msg_tx: StoreWorkerSender,
    repo_id: RepoId,
    name: String,
    target: String,
    message: Option<String>,
    annotated: bool,
) {
    let command_name = name.clone();
    let command_target = target.clone();
    let command_message = message.clone();
    schedule_repo_command(
        executor,
        repos,
        msg_tx,
        repo_id,
        RepoCommandKind::CreateTag {
            name: command_name,
            target: command_target,
            message: command_message,
            annotated,
        },
        move |repo| {
            let kind = if annotated {
                TagKind::Annotated {
                    message: message.unwrap_or_default(),
                    signing: TagSigning::FromConfig,
                }
            } else {
                TagKind::Lightweight
            };
            repo.create_tag_with_output(&name, &target, &kind)
        },
    );
}

fn schedule_delete_tag(
    executor: &TaskExecutor,
    repos: &RepositoryRuntimes,
    msg_tx: StoreWorkerSender,
    repo_id: RepoId,
    name: String,
) {
    let command_name = name.clone();
    schedule_repo_command(
        executor,
        repos,
        msg_tx,
        repo_id,
        RepoCommandKind::DeleteTag { name: command_name },
        move |repo| repo.delete_tag_with_output(&name),
    );
}

fn schedule_push_tag(
    executor: &TaskExecutor,
    repos: &RepositoryRuntimes,
    msg_tx: StoreWorkerSender,
    repo_id: RepoId,
    remote: String,
    name: String,
    auth: Option<StagedGitAuth>,
) {
    let command_remote = remote.clone();
    let command_name = name.clone();
    schedule_repo_command(
        executor,
        repos,
        msg_tx,
        repo_id,
        RepoCommandKind::PushTag {
            remote: command_remote,
            name: command_name,
        },
        move |repo| run_with_git_auth(auth, || repo.push_tag_with_output(&remote, &name)),
    );
}

/// The tab whose submodule list reloads after a linked fast-forward moves
/// them: the checkout's own when it is open. Otherwise the tab the command
/// started in, so its app-wide notices and errors still show.
fn fast_forward_tab(
    thread_state: &Arc<RwLock<Arc<AppState>>>,
    repo_id: RepoId,
    op: &BranchOp,
) -> RepoId {
    let BranchOp::FastForward(request) = op else {
        return repo_id;
    };
    let Some(path) = &request.expected_worktree else {
        return repo_id;
    };
    let state = thread_state
        .read()
        .unwrap_or_else(|error| error.into_inner());
    state
        .repos
        .iter()
        .find(|tab| tab.spec.workdir == *path)
        .map_or(repo_id, |tab| tab.id)
}

/// Runs `update`; when it moves the files of another checkout, that
/// checkout's submodules follow as they do after a pull there.
fn fast_forward_following_submodules(
    repo: &dyn GitRepository,
    request: &gitcomet_core::branch_ops::FastForwardBranch,
    follow: Option<(&StoreWorkerSender, RepoId)>,
    update: impl FnOnce() -> Result<CommandOutput, Error>,
) -> Result<CommandOutput, Error> {
    let (Some(path), Some((msg_tx, tab))) = (&request.expected_worktree, follow) else {
        return update();
    };
    // A checkout that cannot be opened fails the update itself.
    let Ok(checkout) = repo.open_worktree(path) else {
        return update();
    };
    following_submodule_pointers(checkout.as_ref(), true, msg_tx, tab, update)
}

fn schedule_branch_op(
    executor: &TaskExecutor,
    repos: &RepositoryRuntimes,
    msg_tx: StoreWorkerSender,
    repo_id: RepoId,
    op: BranchOp,
    auth: Option<StagedGitAuth>,
    thread_state: &Arc<RwLock<Arc<AppState>>>,
) {
    let follow_tx = msg_tx.clone();
    let follow_tab = super::follow_submodule_pointers(thread_state)
        .then(|| fast_forward_tab(thread_state, repo_id, &op));
    if matches!(&op, BranchOp::FastForward(request) if request.fetch) {
        // A fetch can wait on credentials. Keep other worktrees writable
        // until we can revalidate and apply the update in one critical section.
        return schedule_repo_command_task(
            executor,
            repos,
            msg_tx,
            repo_id,
            RepoCommandKind::BranchOp(op),
            None,
            move |repo, command| {
                let requirement = command.repository_requirement();
                let RepoCommandKind::BranchOp(BranchOp::FastForward(request)) = command else {
                    unreachable!("scheduled a branch fast-forward")
                };
                let update = run_with_git_auth(auth, || repo.prepare_branch_fast_forward(request))?;
                let gate = super::super::mutation_gate::for_repo(repo.as_ref());
                let _exclusive = gate.write().unwrap_or_else(|error| error.into_inner());
                let _operation = repo.acquire_operation_lease()?;
                super::super::repository_requirement::check(repo.as_ref(), requirement)?;
                fast_forward_following_submodules(
                    repo.as_ref(),
                    request,
                    follow_tab.map(|tab| (&follow_tx, tab)),
                    update,
                )
            },
        );
    }
    let push_override = if matches!(op, BranchOp::Push(_)) {
        submodule_push_override(thread_state, repo_id)
    } else {
        None
    };
    schedule_gated_repo_command(
        executor,
        repos,
        msg_tx,
        repo_id,
        RepoCommandKind::BranchOp(op),
        None,
        None,
        move |repo, command| {
            let guard = submodule_push_guard(push_override.as_ref(), command);
            let RepoCommandKind::BranchOp(op) = command else {
                unreachable!("scheduled a branch operation")
            };
            match op {
                BranchOp::SetUpstream { branch, upstream } => {
                    repo.set_upstream_branch_with_output(branch, upstream)
                }
                BranchOp::UnsetUpstream { branch } => {
                    repo.unset_upstream_branch_with_output(branch)
                }
                BranchOp::FastForward(request) => fast_forward_following_submodules(
                    repo.as_ref(),
                    request,
                    follow_tab.map(|tab| (&follow_tx, tab)),
                    || run_with_git_auth(auth, || repo.fast_forward_branch_with_output(request)),
                ),
                BranchOp::Push(request) => {
                    // "Push anyway" needs no checkout to look in.
                    if guard == SubmodulePushGuard::Check {
                        refuse_unpushed_submodule_pointers(
                            branch_checkout(&repo, &request.local_branch)?.as_ref(),
                            guard,
                            std::slice::from_ref(&request.new_tip),
                        )?;
                    }
                    run_with_git_auth(auth, || repo.push_branch_to_with_output(request))
                }
            }
        },
    );
}

fn schedule_delete_remote_tag(
    executor: &TaskExecutor,
    repos: &RepositoryRuntimes,
    msg_tx: StoreWorkerSender,
    repo_id: RepoId,
    remote: String,
    name: String,
    auth: Option<StagedGitAuth>,
) {
    let command_remote = remote.clone();
    let command_name = name.clone();
    schedule_repo_command(
        executor,
        repos,
        msg_tx,
        repo_id,
        RepoCommandKind::DeleteRemoteTag {
            remote: command_remote,
            name: command_name,
        },
        move |repo| run_with_git_auth(auth, || repo.delete_remote_tag_with_output(&remote, &name)),
    );
}

fn schedule_add_remote(
    executor: &TaskExecutor,
    repos: &RepositoryRuntimes,
    msg_tx: StoreWorkerSender,
    repo_id: RepoId,
    name: String,
    url: String,
    remote_url_policy: RemoteUrlPolicy,
) {
    let command_name = name.clone();
    let command_url = url.clone();
    schedule_repo_command(
        executor,
        repos,
        msg_tx,
        repo_id,
        RepoCommandKind::AddRemote {
            name: command_name,
            url: command_url,
        },
        move |repo| repo.add_remote_with_output(&name, &url, remote_url_policy),
    );
}

fn schedule_remove_remote(
    executor: &TaskExecutor,
    repos: &RepositoryRuntimes,
    msg_tx: StoreWorkerSender,
    repo_id: RepoId,
    name: String,
) {
    let command_name = name.clone();
    schedule_repo_command(
        executor,
        repos,
        msg_tx,
        repo_id,
        RepoCommandKind::RemoveRemote { name: command_name },
        move |repo| repo.remove_remote_with_output(&name),
    );
}

fn schedule_set_remote_url(
    executor: &TaskExecutor,
    repos: &RepositoryRuntimes,
    msg_tx: StoreWorkerSender,
    repo_id: RepoId,
    name: String,
    url: String,
    kind: RemoteUrlKind,
    remote_url_policy: RemoteUrlPolicy,
) {
    let command_name = name.clone();
    let command_url = url.clone();
    schedule_repo_command(
        executor,
        repos,
        msg_tx,
        repo_id,
        RepoCommandKind::SetRemoteUrl {
            name: command_name,
            url: command_url,
            kind,
        },
        move |repo| repo.set_remote_url_with_output(&name, &url, kind, remote_url_policy),
    );
}

fn schedule_checkout_conflict_side(
    executor: &TaskExecutor,
    repos: &RepositoryRuntimes,
    msg_tx: StoreWorkerSender,
    repo_id: RepoId,
    path: PathBuf,
    side: ConflictSide,
) {
    let command_path = path.clone();
    schedule_repo_command(
        executor,
        repos,
        msg_tx,
        repo_id,
        RepoCommandKind::CheckoutConflict {
            path: command_path,
            side,
        },
        move |repo| repo.checkout_conflict_side(&path, side),
    );
}

fn schedule_checkout_conflict_base(
    executor: &TaskExecutor,
    repos: &RepositoryRuntimes,
    msg_tx: StoreWorkerSender,
    repo_id: RepoId,
    path: PathBuf,
) {
    let command_path = path.clone();
    schedule_repo_command(
        executor,
        repos,
        msg_tx,
        repo_id,
        RepoCommandKind::CheckoutConflictBase { path: command_path },
        move |repo| repo.checkout_conflict_base(&path),
    );
}

fn schedule_accept_conflict_deletion(
    executor: &TaskExecutor,
    repos: &RepositoryRuntimes,
    msg_tx: StoreWorkerSender,
    repo_id: RepoId,
    path: PathBuf,
) {
    let command_path = path.clone();
    schedule_repo_command(
        executor,
        repos,
        msg_tx,
        repo_id,
        RepoCommandKind::AcceptConflictDeletion { path: command_path },
        move |repo| repo.accept_conflict_deletion(&path),
    );
}

fn schedule_launch_mergetool(
    executor: &TaskExecutor,
    repos: &RepositoryRuntimes,
    msg_tx: StoreWorkerSender,
    repo_id: RepoId,
    merge: crate::msg::MergetoolRequest,
) {
    schedule_repo_command(
        executor,
        repos,
        msg_tx,
        repo_id,
        RepoCommandKind::LaunchMergetool {
            merge: merge.clone(),
        },
        move |repo| {
            let result = match merge.command {
                Some(command) => repo.launch_mergetool_with_command(&merge.path, &command),
                None => repo.launch_mergetool(&merge.path),
            }?;
            if result.success {
                Ok(result.output)
            } else {
                Err(Error::new(ErrorKind::Backend(format!(
                    "Mergetool '{}' did not complete successfully",
                    result.tool_name
                ))))
            }
        },
    );
}

fn current_branch_context(
    thread_state: &Arc<RwLock<Arc<AppState>>>,
    repo_id: RepoId,
) -> Option<String> {
    let state = thread_state
        .read()
        .unwrap_or_else(|error| error.into_inner());
    let repo = state.repos.iter().find(|repo| repo.id == repo_id)?;
    match &repo.head_branch {
        Loadable::Ready(branch) if branch != "HEAD" => Some(branch.clone()),
        _ => None,
    }
}

/// Returns `(local branch, remote/branch)` from the same UI-state snapshot
/// that enabled the operation. This is display metadata only; Git still
/// resolves and validates the real target when the command executes.
fn tracking_branch_context(
    thread_state: &Arc<RwLock<Arc<AppState>>>,
    repo_id: RepoId,
) -> Option<(String, String)> {
    let state = thread_state
        .read()
        .unwrap_or_else(|error| error.into_inner());
    let repo = state.repos.iter().find(|repo| repo.id == repo_id)?;
    let Loadable::Ready(local) = &repo.head_branch else {
        return None;
    };
    let Loadable::Ready(branches) = &repo.branches else {
        return None;
    };
    let upstream = branches
        .iter()
        .find(|branch| branch.name == *local)?
        .upstream
        .as_ref()?;
    Some((
        local.clone(),
        format!("{}/{}", upstream.remote, upstream.branch),
    ))
}

pub(super) fn schedule(
    executor: &TaskExecutor,
    filesystem_executor: &TaskExecutor,
    thread_state: &Arc<RwLock<Arc<AppState>>>,
    backend: &Arc<dyn GitBackend>,
    repos: &RepositoryRuntimes,
    msg_tx: StoreWorkerSender,
    work: RepoCommandEffect,
) {
    match work {
        RepoCommandEffect::SaveWorktreeFile {
            repo_id,
            path,
            contents,
            expected_contents,
            stage,
            completion,
        } => schedule_save_worktree_file(
            filesystem_executor,
            repos,
            msg_tx,
            repo_id,
            SaveWorktreeFileRequest {
                path,
                contents,
                expected_contents,
                stage,
                completion,
            },
        ),
        RepoCommandEffect::AppendGitignorePatterns { repo_id, patterns } => {
            schedule_append_gitignore_patterns(
                filesystem_executor,
                repos,
                msg_tx,
                repo_id,
                patterns,
            )
        }
        RepoCommandEffect::RunLargeFileCommand {
            repo_id,
            command,
            auth,
        } => schedule_large_file_command(executor, repos, msg_tx, repo_id, command, auth),
        RepoCommandEffect::AppendGitattributesRule { repo_id, rule } => {
            schedule_append_gitattributes_rule(filesystem_executor, repos, msg_tx, repo_id, rule)
        }
        RepoCommandEffect::CherryPickCommit {
            repo_id,
            commit_id,
            commit,
            mainline,
            summary,
            auth,
        } => schedule_cherry_pick_commit(
            executor, repos, msg_tx, repo_id, commit_id, commit, mainline, summary, auth,
        ),
        RepoCommandEffect::RevertCommit {
            repo_id,
            commit_id,
            commit,
            mainline,
            summary,
            auth,
        } => schedule_revert_commit(
            executor, repos, msg_tx, repo_id, commit_id, commit, mainline, summary, auth,
        ),
        RepoCommandEffect::ApplyFileChange {
            repo_id,
            target,
            commit,
            commit_retry,
            auth,
        } => {
            schedule_apply_file_change(
                executor,
                repos,
                msg_tx,
                repo_id,
                target,
                commit,
                commit_retry,
                auth,
            );
        }
        RepoCommandEffect::ExportPatch {
            repo_id,
            commit_ids,
            dest,
        } => schedule_export_patch(executor, repos, msg_tx, repo_id, commit_ids, dest),
        RepoCommandEffect::ApplyPatch { repo_id, patch } => {
            schedule_apply_patch(executor, repos, msg_tx, repo_id, patch);
        }
        RepoCommandEffect::AddWorktree {
            repo_id,
            path,
            checkout,
            open_after,
        } => schedule_add_worktree(executor, repos, msg_tx, repo_id, path, checkout, open_after),
        RepoCommandEffect::RemoveWorktree {
            repo_id,
            path,
            delete_branch,
            removal,
        } => schedule_remove_worktree(
            &crate::store::executor::WORKTREE_REMOVAL_QUEUE,
            repos,
            msg_tx,
            repo_id,
            path,
            delete_branch,
            removal,
        ),
        RepoCommandEffect::CheckSubmoduleAddTrust {
            repo_id,
            url,
            path,
            branch,
            name,
            force,
            remote_url_policy,
        } => {
            schedule_check_submodule_add_trust(
                executor,
                repos,
                msg_tx,
                repo_id,
                CheckSubmoduleAddTrustRequest {
                    url,
                    path,
                    branch,
                    name,
                    force,
                    remote_url_policy,
                },
            );
        }
        RepoCommandEffect::CheckSubmoduleUpdateTrust {
            repo_id,
            remote_url_policy,
        } => {
            schedule_check_submodule_update_trust(
                executor,
                repos,
                msg_tx,
                repo_id,
                remote_url_policy,
            );
        }
        RepoCommandEffect::CheckSubmoduleLoadTrust {
            repo_id,
            path,
            remote_url_policy,
        } => {
            schedule_check_submodule_load_trust(
                executor,
                repos,
                msg_tx,
                repo_id,
                path,
                remote_url_policy,
            );
        }
        RepoCommandEffect::AddSubmodule {
            repo_id,
            url,
            path,
            branch,
            name,
            force,
            approved_sources,
            remote_url_policy,
            auth,
        } => {
            schedule_add_submodule(
                executor,
                repos,
                msg_tx,
                repo_id,
                AddSubmoduleRequest {
                    url,
                    path,
                    branch,
                    name,
                    force,
                    approved_sources,
                    remote_url_policy,
                    auth,
                },
            );
        }
        RepoCommandEffect::UpdateSubmodules {
            repo_id,
            approved_sources,
            remote_url_policy,
            auth,
        } => {
            schedule_update_submodules(
                executor,
                repos,
                msg_tx,
                repo_id,
                approved_sources,
                remote_url_policy,
                auth,
            );
        }
        RepoCommandEffect::LoadSubmodule {
            repo_id,
            path,
            approved_sources,
            remote_url_policy,
            auth,
        } => {
            schedule_load_submodule(
                executor,
                repos,
                msg_tx,
                repo_id,
                path,
                approved_sources,
                remote_url_policy,
                auth,
            );
        }
        RepoCommandEffect::ChangeSubmodulePointer {
            repo_id,
            path,
            reference,
        } => {
            schedule_change_submodule_pointer(executor, repos, msg_tx, repo_id, path, reference);
        }
        RepoCommandEffect::RemoveSubmodule { repo_id, path } => {
            schedule_remove_submodule(executor, repos, msg_tx, repo_id, path);
        }
        RepoCommandEffect::StageHunk { repo_id, patch } => {
            schedule_stage_hunk(executor, repos, msg_tx, repo_id, patch);
        }
        RepoCommandEffect::ApplyPreparedDiffPatch {
            repo_id,
            lifetime,
            view,
            file_rev,
            generation,
            prepared,
        } => {
            use gitcomet_core::patch_action::{PatchActionError, PatchOperation};
            let command = match prepared.operation() {
                PatchOperation::Stage => RepoCommandKind::StageHunk,
                PatchOperation::Unstage => RepoCommandKind::UnstageHunk,
                PatchOperation::Discard => RepoCommandKind::ApplyWorktreePatch { reverse: true },
            };
            let filesystem = msg_tx.filesystem;
            let thread_state = Arc::clone(thread_state);
            schedule_repo_command_task(
                executor,
                repos,
                msg_tx,
                repo_id,
                command,
                None,
                move |repo, _command| {
                    super::super::mutation_gate::with_exclusive_worktree(
                        repo.as_ref(),
                        filesystem,
                        || {
                            let current = thread_state
                                .read()
                                .unwrap_or_else(|error| error.into_inner())
                                .repos
                                .iter()
                                .find(|repo| repo.id == repo_id)
                                .is_some_and(|repo| {
                                    repo.matches_diff_origin(
                                        lifetime,
                                        view,
                                        file_rev,
                                        generation,
                                        prepared.target(),
                                    )
                                });
                            if !current {
                                return Err(Error::new(ErrorKind::Backend(
                                    PatchActionError::Stale.to_string(),
                                )));
                            }
                            repo.apply_prepared_diff_patch(&prepared)
                        },
                    )
                },
            );
        }
        RepoCommandEffect::UnstageHunk { repo_id, patch } => {
            schedule_unstage_hunk(executor, repos, msg_tx, repo_id, patch);
        }
        RepoCommandEffect::ApplyWorktreePatch {
            repo_id,
            patch,
            reverse,
        } => schedule_apply_worktree_patch(executor, repos, msg_tx, repo_id, patch, reverse),
        RepoCommandEffect::SafePushAfterCommit {
            repo_id,
            context,
            auth,
        } => {
            schedule_safe_push_after_commit(executor, repos, msg_tx, repo_id, context, auth);
        }
        RepoCommandEffect::FetchAll {
            repo_id,
            prune,
            auth,
        } => schedule_fetch_all(executor, repos, msg_tx, repo_id, prune, auth),
        RepoCommandEffect::FetchRemote {
            repo_id,
            remote,
            prune,
            auth,
        } => schedule_fetch_remote(executor, repos, msg_tx, repo_id, remote, prune, auth),
        RepoCommandEffect::FetchRefspecs {
            repo_id,
            remote,
            refspecs,
            auth,
        } => schedule_fetch_refspecs(executor, repos, msg_tx, repo_id, remote, refspecs, auth),
        RepoCommandEffect::CleanUpBranches { repo_id, choice } => {
            schedule_clean_up_branches(executor, repos, msg_tx, repo_id, choice)
        }
        RepoCommandEffect::PruneLocalTags { repo_id } => {
            schedule_prune_local_tags(executor, repos, msg_tx, repo_id)
        }
        RepoCommandEffect::CheckRepoMaintenance { repo_id } => {
            schedule_check_maintenance(repos, msg_tx, repo_id)
        }
        RepoCommandEffect::RunMaintenance { repo_id } => {
            schedule_run_maintenance(repos, Arc::clone(backend), msg_tx, repo_id)
        }
        RepoCommandEffect::Pull {
            repo_id,
            mode,
            scope,
            auth,
        } => schedule_pull(
            executor,
            repos,
            msg_tx,
            repo_id,
            mode,
            scope,
            tracking_branch_context(thread_state, repo_id)
                .map(|(local, upstream)| format!("{upstream} → {local}"))
                .or_else(|| current_branch_context(thread_state, repo_id)),
            auth,
            super::follow_submodule_pointers(thread_state),
        ),
        RepoCommandEffect::PullBranch {
            repo_id,
            remote,
            branch,
            auth,
        } => schedule_pull_branch(
            executor,
            repos,
            msg_tx,
            repo_id,
            remote,
            branch,
            current_branch_context(thread_state, repo_id),
            auth,
            super::follow_submodule_pointers(thread_state),
        ),
        RepoCommandEffect::MergeRef {
            repo_id,
            reference,
            fast_forward,
        } => {
            schedule_merge_ref(
                executor,
                repos,
                msg_tx,
                repo_id,
                reference,
                fast_forward,
                super::follow_submodule_pointers(thread_state),
            );
        }
        RepoCommandEffect::SquashRef { repo_id, reference } => {
            schedule_squash_ref(executor, repos, msg_tx, repo_id, reference);
        }
        RepoCommandEffect::PushWithTags {
            repo_id,
            push,
            auth,
        } => schedule_push_with_tags(
            executor,
            repos,
            msg_tx,
            repo_id,
            push,
            auth,
            submodule_push_override(thread_state, repo_id),
        ),
        RepoCommandEffect::Push { repo_id, auth } => schedule_push(
            executor,
            repos,
            msg_tx,
            repo_id,
            tracking_branch_context(thread_state, repo_id),
            auth,
            submodule_push_override(thread_state, repo_id),
        ),
        RepoCommandEffect::PushAfterCommit {
            repo_id,
            target,
            set_upstream,
            hooks,
            auth,
        } => schedule_push_after_commit(
            executor,
            repos,
            msg_tx,
            repo_id,
            target,
            set_upstream,
            hooks,
            auth,
            submodule_push_override(thread_state, repo_id),
        ),
        RepoCommandEffect::ForcePush { repo_id, auth } => schedule_force_push(
            executor,
            repos,
            msg_tx,
            repo_id,
            tracking_branch_context(thread_state, repo_id),
            auth,
            submodule_push_override(thread_state, repo_id),
        ),
        RepoCommandEffect::ForcePushWithLease {
            repo_id,
            lease,
            auth,
        } => schedule_force_push_with_lease(
            executor,
            repos,
            msg_tx,
            repo_id,
            lease,
            auth,
            submodule_push_override(thread_state, repo_id),
        ),
        RepoCommandEffect::PushSetUpstream {
            repo_id,
            remote,
            branch,
            auth,
        } => schedule_push_set_upstream(
            executor,
            repos,
            msg_tx,
            repo_id,
            remote,
            branch,
            current_branch_context(thread_state, repo_id),
            auth,
            submodule_push_override(thread_state, repo_id),
        ),
        RepoCommandEffect::PushSubmodules {
            repo_id,
            pointers,
            then,
            auth,
        } => schedule_push_submodules(executor, repos, msg_tx, repo_id, pointers, then, auth),
        RepoCommandEffect::DeleteRemoteBranch {
            repo_id,
            remote,
            branch,
            auth,
        } => schedule_delete_remote_branch(executor, repos, msg_tx, repo_id, remote, branch, auth),
        RepoCommandEffect::DeleteRemoteBranches {
            repo_id,
            remote,
            branches,
            auth,
        } => schedule_delete_remote_branches(
            executor, repos, msg_tx, repo_id, remote, branches, auth,
        ),
        RepoCommandEffect::Reset {
            repo_id,
            target,
            mode,
        } => schedule_reset(
            executor,
            repos,
            msg_tx,
            repo_id,
            target,
            mode,
            super::follow_submodule_pointers(thread_state),
        ),
        RepoCommandEffect::SquashCommits {
            repo_id,
            oldest,
            expected_head,
            message,
            count,
        } => schedule_squash_commits(
            executor,
            repos,
            msg_tx,
            repo_id,
            oldest,
            expected_head,
            message,
            count,
        ),
        RepoCommandEffect::RewordCommit {
            repo_id,
            request_id,
            commit_id,
            message,
            resume,
            auth,
        } => schedule_reword_commit(
            executor, repos, msg_tx, repo_id, request_id, commit_id, message, resume, auth,
        ),
        RepoCommandEffect::Rebase { repo_id, onto } => {
            schedule_rebase(executor, repos, msg_tx, repo_id, onto)
        }
        RepoCommandEffect::RebaseContinue { repo_id, auth } => {
            schedule_rebase_continue(executor, repos, msg_tx, repo_id, auth);
        }
        RepoCommandEffect::RebaseAbort { repo_id } => {
            schedule_rebase_abort(executor, repos, msg_tx, repo_id)
        }
        RepoCommandEffect::InteractiveRebase {
            repo_id,
            base,
            entries,
            interactive,
        } => schedule_interactive_rebase(
            executor,
            repos,
            msg_tx,
            repo_id,
            base,
            entries,
            interactive,
        ),
        RepoCommandEffect::InteractiveCherryPick {
            repo_id,
            entries,
            commit,
        } => schedule_interactive_cherry_pick(executor, repos, msg_tx, repo_id, entries, commit),
        RepoCommandEffect::MergeAbort { repo_id } => {
            schedule_merge_abort(executor, repos, msg_tx, repo_id)
        }
        RepoCommandEffect::CreateTag {
            repo_id,
            name,
            target,
            message,
            annotated,
        } => schedule_create_tag(
            executor, repos, msg_tx, repo_id, name, target, message, annotated,
        ),
        RepoCommandEffect::GitFlow(run) => {
            let guard = submodule_push_guard(
                submodule_push_override(thread_state, run.repo_id).as_ref(),
                &RepoCommandKind::GitFlow(run.command.clone()),
            );
            super::git_flow::schedule_command(executor, repos, msg_tx, run, guard)
        }
        RepoCommandEffect::DeleteTag { repo_id, name } => {
            schedule_delete_tag(executor, repos, msg_tx, repo_id, name);
        }
        RepoCommandEffect::BranchOp { repo_id, op, auth } => {
            schedule_branch_op(executor, repos, msg_tx, repo_id, op, auth, thread_state)
        }
        RepoCommandEffect::PushTag {
            repo_id,
            remote,
            name,
            auth,
        } => schedule_push_tag(executor, repos, msg_tx, repo_id, remote, name, auth),
        RepoCommandEffect::DeleteRemoteTag {
            repo_id,
            remote,
            name,
            auth,
        } => schedule_delete_remote_tag(executor, repos, msg_tx, repo_id, remote, name, auth),
        RepoCommandEffect::AddRemote {
            repo_id,
            name,
            url,
            remote_url_policy,
        } => schedule_add_remote(
            executor,
            repos,
            msg_tx,
            repo_id,
            name,
            url,
            remote_url_policy,
        ),
        RepoCommandEffect::RemoveRemote { repo_id, name } => {
            schedule_remove_remote(executor, repos, msg_tx, repo_id, name);
        }
        RepoCommandEffect::SetRemoteUrl {
            repo_id,
            name,
            url,
            kind,
            remote_url_policy,
        } => schedule_set_remote_url(
            executor,
            repos,
            msg_tx,
            repo_id,
            name,
            url,
            kind,
            remote_url_policy,
        ),
        RepoCommandEffect::CheckoutConflictSide {
            repo_id,
            path,
            side,
        } => schedule_checkout_conflict_side(executor, repos, msg_tx, repo_id, path, side),
        RepoCommandEffect::AcceptConflictDeletion { repo_id, path } => {
            schedule_accept_conflict_deletion(executor, repos, msg_tx, repo_id, path)
        }
        RepoCommandEffect::CheckoutConflictBase { repo_id, path } => {
            schedule_checkout_conflict_base(executor, repos, msg_tx, repo_id, path)
        }
        RepoCommandEffect::LaunchMergetool { repo_id, merge } => {
            schedule_launch_mergetool(executor, repos, msg_tx, repo_id, merge);
        }
    }
}

#[cfg(test)]
mod hook_activity_context_tests;
#[cfg(test)]
mod worktree_save_target_tests;

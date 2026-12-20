use crate::model::AppState;
use crate::msg::{
    GitFlowCommandKind, GitFlowEffect, GitFlowInternalMsg, GitFlowRun, InternalMsg, Msg,
    RepoCommandKind,
};
use crate::store::executor::TaskExecutor;
use crate::store::repository_runtime::RepositoryRuntimes;
use crate::store::worker_channel::StoreWorkerSender;
use gitcomet_core::git_flow::facts::gather;
use gitcomet_core::git_flow::plan::FlowOptions;
use gitcomet_core::git_flow::run::{
    FlowOutcome, abort_operation, continue_operation, discard_unreadable_record, execute,
    execute_recording, undo_finish,
};
use gitcomet_core::git_flow::setup::save_settings;
use gitcomet_core::git_flow::shared::{save_shared_file, use_shared_settings};
use gitcomet_core::git_flow::snapshot::GitFlowSnapshot;
use gitcomet_core::services::{CancellationToken, GitRepository};
use gitcomet_core::submodule_push::SubmodulePushGuard;
use std::sync::{Arc, RwLock};

use super::load_tokens::repo_load_context;
use super::repo_commands::schedule_recording_repo_command;
use super::util::{
    missing_repo_error, run_with_git_auth, send_or_log, spawn_detached_with_repo_or_else,
};

pub(super) fn schedule(
    metadata_executor: &TaskExecutor,
    thread_state: &Arc<RwLock<Arc<AppState>>>,
    repos: &mut RepositoryRuntimes,
    msg_tx: StoreWorkerSender,
    work: GitFlowEffect,
) {
    let repo_id = work.repo_id();
    let Some((msg_tx, cancellation)) = repo_load_context(thread_state, repos, msg_tx, repo_id)
    else {
        return;
    };
    let failed = work.clone();
    let run = move |repo: Arc<dyn GitRepository>, msg_tx: StoreWorkerSender| {
        send_or_log(
            &msg_tx,
            Msg::Internal(run(work, repo.as_ref(), &cancellation)),
        );
    };
    let missing = move |msg_tx: StoreWorkerSender| {
        send_or_log(
            &msg_tx,
            Msg::Internal(failed.failed(missing_repo_error(repo_id))),
        );
    };
    spawn_detached_with_repo_or_else(
        metadata_executor,
        "load-git-flow",
        repos,
        repo_id,
        msg_tx,
        run,
        missing,
    );
}

fn run(
    work: GitFlowEffect,
    repo: &dyn GitRepository,
    cancellation: &CancellationToken,
) -> InternalMsg {
    match work {
        GitFlowEffect::Load { repo_id } => InternalMsg::GitFlow(GitFlowInternalMsg::Loaded {
            repo_id,
            result: repo
                .git_flow_inputs(cancellation)
                .map(|inputs| Box::new(GitFlowSnapshot::from_inputs(&inputs))),
        }),
        GitFlowEffect::LoadFacts {
            repo_id,
            cancellation: refresh,
            revision,
            config,
            request,
            preliminary,
        } => InternalMsg::GitFlow(GitFlowInternalMsg::FactsLoaded {
            repo_id,
            revision,
            result: gather(
                repo,
                &config,
                &request,
                &refresh.with_parent(cancellation.clone()),
            )
            .map(Arc::new),
            request,
            preliminary,
        }),
        GitFlowEffect::CheckPlan {
            repo_id,
            revision,
            checks,
            cancellation: check,
        } => InternalMsg::GitFlow(GitFlowInternalMsg::PlanChecked {
            repo_id,
            revision,
            result: repo
                .git_flow_preflight(&checks, &check.with_parent(cancellation.clone()))
                .map(Arc::from),
        }),
    }
}

/// Runs a Git Flow command with the staged sign-in, if any, and records on
/// its kind when every local step finished and only the push failed.
pub(super) fn schedule_command(
    executor: &TaskExecutor,
    repos: &RepositoryRuntimes,
    msg_tx: StoreWorkerSender,
    GitFlowRun {
        repo_id,
        command,
        auth,
    }: GitFlowRun,
    submodule_guard: SubmodulePushGuard,
) {
    let kind = RepoCommandKind::GitFlow(command.clone());
    schedule_recording_repo_command(executor, repos, msg_tx, repo_id, kind, move |repo, kind| {
        let repo = repo.as_ref();
        let token = gitcomet_core::git_operation::current()
            .map(|operation| operation.cancellation().clone())
            .unwrap_or_default();
        let recorded = || {
            if let RepoCommandKind::GitFlow(command) = kind {
                command.mark_recorded();
            }
        };
        let outcome = run_with_git_auth(auth, || match command {
            GitFlowCommandKind::SaveSettings { config } => {
                save_settings(repo, &config, &token).map(FlowOutcome::completed)
            }
            GitFlowCommandKind::UseSharedSettings { trust } => {
                use_shared_settings(repo, trust, &token).map(FlowOutcome::completed)
            }
            GitFlowCommandKind::SaveSharedFile => {
                save_shared_file(repo, &token).map(FlowOutcome::completed)
            }
            GitFlowCommandKind::Start { options, plan } => execute(
                repo,
                &FlowOptions::Start(options),
                &plan,
                submodule_guard,
                &token,
            ),
            GitFlowCommandKind::Finish { options, plan, .. } => execute_recording(
                repo,
                &FlowOptions::Finish(*options),
                &plan,
                submodule_guard,
                &token,
                recorded,
            ),
            GitFlowCommandKind::Update { options, plan, .. } => execute_recording(
                repo,
                &FlowOptions::Update(options),
                &plan,
                submodule_guard,
                &token,
                recorded,
            ),
            GitFlowCommandKind::Integrate { options, plan, .. } => execute_recording(
                repo,
                &FlowOptions::Integrate(options),
                &plan,
                submodule_guard,
                &token,
                recorded,
            ),
            GitFlowCommandKind::Continue { .. } | GitFlowCommandKind::RetryPush { .. } => {
                continue_operation(repo, submodule_guard, &token)
            }
            GitFlowCommandKind::Abort => abort_operation(repo, &token).map(FlowOutcome::completed),
            GitFlowCommandKind::DiscardRecord => {
                discard_unreadable_record(repo, &token).map(FlowOutcome::completed)
            }
            GitFlowCommandKind::Undo => undo_finish(repo, &token).map(FlowOutcome::completed),
        })?;
        if let RepoCommandKind::GitFlow(GitFlowCommandKind::Continue {
            worktree_cleanup, ..
        }) = kind
        {
            *worktree_cleanup = outcome.worktree_cleanup().cloned();
        }
        match outcome {
            FlowOutcome::Completed { output, .. } => Ok(output),
            FlowOutcome::PushFailed { local, error, .. } => {
                if let RepoCommandKind::GitFlow(command) = kind {
                    command.mark_push_failed(local);
                }
                Err(error)
            }
        }
    });
}

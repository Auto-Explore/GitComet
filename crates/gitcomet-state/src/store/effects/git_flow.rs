use crate::model::{AppState, RepoId};
use crate::msg::{
    GitFlowCommandKind, GitFlowEffect, GitFlowInternalMsg, InternalMsg, Msg, RepoCommandKind,
};
use crate::store::executor::TaskExecutor;
use crate::store::repository_runtime::RepositoryRuntimes;
use crate::store::worker_channel::StoreWorkerSender;
use gitcomet_core::git_flow::facts::gather;
use gitcomet_core::git_flow::plan::FlowOptions;
use gitcomet_core::git_flow::run::{FlowOutcome, execute};
use gitcomet_core::git_flow::setup::save_settings;
use gitcomet_core::git_flow::snapshot::GitFlowSnapshot;
use gitcomet_core::services::{CancellationToken, GitRepository};
use std::sync::{Arc, RwLock};

use super::load_tokens::repo_load_context;
use super::repo_commands::schedule_repo_command;
use super::util::{missing_repo_error, send_or_log, spawn_detached_with_repo_or_else};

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
                .map(|inputs| GitFlowSnapshot::from_inputs(&inputs)),
        }),
        GitFlowEffect::LoadFacts {
            repo_id,
            config,
            request,
        } => InternalMsg::GitFlow(GitFlowInternalMsg::FactsLoaded {
            repo_id,
            result: gather(repo, &config, &request, cancellation),
            request,
        }),
    }
}

pub(super) fn schedule_command(
    executor: &TaskExecutor,
    repos: &RepositoryRuntimes,
    msg_tx: StoreWorkerSender,
    repo_id: RepoId,
    command: GitFlowCommandKind,
) {
    let kind = RepoCommandKind::GitFlow(command.clone());
    schedule_repo_command(
        executor,
        repos,
        msg_tx,
        repo_id,
        kind,
        move |repo| match command {
            GitFlowCommandKind::SaveSettings { config } => {
                save_settings(repo.as_ref(), &config, &CancellationToken::new())
            }
            GitFlowCommandKind::Start { options, plan } => execute(
                repo.as_ref(),
                &FlowOptions::Start(options),
                &plan,
                &CancellationToken::new(),
            )
            .and_then(FlowOutcome::into_result),
        },
    );
}

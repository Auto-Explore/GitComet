//! The unpushed-submodule push guard: the prompt a stopped push opens, its
//! answers, and the one-push override "Push anyway" sets.

use super::prepared::ReducerInputs;
use crate::model::{
    AppState, AuthPromptState, AuthRetryOperation, RepoId, SubmodulePushOverride,
    UnpushedSubmodulesAnswer, UnpushedSubmodulesPrompt,
};
use crate::msg::{Effect, RepoCommandEffect, RepoCommandKind, SubmodulePushCheck};
use crate::store::repository_runtime::RepositoryRuntimes;
use gitcomet_core::domain::SubmodulePointer;
use gitcomet_core::error::{Error, ErrorKind};
use gitcomet_core::services::CommandOutput;
use std::sync::atomic::AtomicU64;

fn checks_submodule_pointers(command: &RepoCommandKind) -> bool {
    command.submodule_push_check() != SubmodulePushCheck::Unchecked
}

/// The prompt a push the check stopped opens.
pub(super) fn prompt(
    generation: u64,
    repo_id: RepoId,
    command: &RepoCommandKind,
    result: &Result<CommandOutput, Error>,
) -> Option<UnpushedSubmodulesPrompt> {
    let Err(error) = result else {
        return None;
    };
    let ErrorKind::UnpushedSubmodulePointers(refusal) = error.kind() else {
        return None;
    };
    checks_submodule_pointers(command).then(|| UnpushedSubmodulesPrompt {
        generation,
        repo_id,
        pointers: refusal.0.clone(),
        push: command.clone(),
    })
}

pub(super) fn install(state: &mut AppState, prompt: UnpushedSubmodulesPrompt) {
    if state.repos.iter().any(|repo| repo.id == prompt.repo_id) {
        state.unpushed_submodules_prompt_generation = prompt.generation;
        state.unpushed_submodules_prompt = Some(prompt);
    }
}

pub(super) fn answer(
    inputs: &ReducerInputs,
    repos: &mut RepositoryRuntimes,
    id_alloc: &AtomicU64,
    state: &mut AppState,
    prompt: UnpushedSubmodulesPrompt,
    answer: UnpushedSubmodulesAnswer,
) -> Vec<Effect> {
    dismiss(state, &prompt);
    let UnpushedSubmodulesPrompt {
        repo_id,
        pointers,
        push,
        ..
    } = prompt;
    match answer {
        UnpushedSubmodulesAnswer::PushSubmodulesFirst => {
            push_submodules(repos, state, repo_id, pointers, Box::new(push))
        }
        UnpushedSubmodulesAnswer::PushAnyway => {
            let effects = replay(inputs, repos, id_alloc, state, repo_id, push);
            // Only the push the replay started skips the check; a replay
            // that started none leaves nothing to skip.
            state.submodule_push_override = effects.iter().find_map(|effect| {
                let Effect::RepoCommand(work) = effect else {
                    return None;
                };
                let (started_in, push) = work.command_kind()?;
                (started_in == repo_id && checks_submodule_pointers(&push))
                    .then_some(SubmodulePushOverride { repo_id, push })
            });
            effects
        }
    }
}

pub(super) fn dismiss(state: &mut AppState, prompt: &UnpushedSubmodulesPrompt) {
    if state.unpushed_submodules_prompt.as_ref() == Some(prompt) {
        state.unpushed_submodules_prompt = None;
    }
}

pub(super) fn push_submodules(
    repos: &RepositoryRuntimes,
    state: &mut AppState,
    repo_id: RepoId,
    pointers: Vec<SubmodulePointer>,
    then: Box<RepoCommandKind>,
) -> Vec<Effect> {
    super::actions_emit_effects::begin_push(repos, state, repo_id);
    vec![Effect::RepoCommand(RepoCommandEffect::PushSubmodules {
        repo_id,
        pointers,
        then,
        auth: None,
    })]
}

/// The stopped push to run again once its submodules are pushed. The check
/// runs again too, and now finds the commits on the submodules' remotes.
pub(super) fn replay_after(command: &RepoCommandKind, succeeded: bool) -> Option<RepoCommandKind> {
    match command {
        RepoCommandKind::PushSubmodules { then, .. } if succeeded => Some((**then).clone()),
        _ => None,
    }
}

pub(super) fn replay(
    inputs: &ReducerInputs,
    repos: &mut RepositoryRuntimes,
    id_alloc: &AtomicU64,
    state: &mut AppState,
    repo_id: RepoId,
    push: RepoCommandKind,
) -> Vec<Effect> {
    if !state.repos.iter().any(|repo| repo.id == repo_id) {
        return Vec::new();
    }
    let Some(msg) = super::auth::retry_msg_for_repo_command(repo_id, push) else {
        return Vec::new();
    };
    if super::refuse_for_repository_requirement(inputs, state, &msg) {
        return Vec::new();
    }
    super::reduce_inner(inputs, repos, id_alloc, state, msg)
}

/// "Push anyway" answers one push. A push that stopped for a sign-in runs
/// again from `auth_prompt`, so the override stays for the retry.
pub(super) fn push_finished(
    state: &mut AppState,
    repo_id: RepoId,
    command: &RepoCommandKind,
    auth_prompt: Option<&AuthPromptState>,
) {
    if !checks_submodule_pointers(command) || !overridden(state, repo_id) {
        return;
    }
    let retried = auth_prompt.is_some_and(|prompt| {
        matches!(
            &prompt.operation,
            AuthRetryOperation::RepoCommand {
                repo_id: prompt_repo,
                command: prompt_command,
            } if *prompt_repo == repo_id && prompt_command == command
        )
    });
    if !retried {
        state.submodule_push_override = None;
    }
}

/// A cancelled sign-in for the overridden push ends that push.
pub(super) fn auth_cancelled(state: &mut AppState, operation: &AuthRetryOperation) {
    if let AuthRetryOperation::RepoCommand { repo_id, command } = operation
        && checks_submodule_pointers(command)
    {
        clear_override(state, *repo_id);
    }
}

pub(super) fn forget_repo(state: &mut AppState, repo_id: RepoId) {
    if state
        .unpushed_submodules_prompt
        .as_ref()
        .is_some_and(|prompt| prompt.repo_id == repo_id)
    {
        state.unpushed_submodules_prompt = None;
    }
    clear_override(state, repo_id);
}

pub(super) fn clear_override(state: &mut AppState, repo_id: RepoId) {
    if overridden(state, repo_id) {
        state.submodule_push_override = None;
    }
}

fn overridden(state: &AppState, repo_id: RepoId) -> bool {
    state
        .submodule_push_override
        .as_ref()
        .is_some_and(|skip| skip.repo_id == repo_id)
}

use super::{ReducerInputs, begin_head_changing_local_action, begin_local_action, util};
use crate::model::{AppNotificationKind, AppState, RepoId, StashTarget};
use crate::msg::{Effect, StashAction, StashSubmission};

pub(super) fn submit(
    state: &mut AppState,
    repo_id: RepoId,
    submission: StashSubmission,
) -> Vec<Effect> {
    if let StashSubmission::Selected {
        lifetime,
        completion,
        ..
    } = &submission
        && !state.repos.iter().any(|repo| {
            state.active_repo == Some(repo_id)
                && repo.id == repo_id
                && repo.lifetime() == *lifetime
                && repo.local_actions_in_flight == 0
                && !repo.git_operation_in_flight()
        })
    {
        let _ = completion.try_send(Err(gitcomet_core::error::Error::new(
            gitcomet_core::error::ErrorKind::Backend(
                "The repository changed or is busy. Review the changes and try again.".into(),
            ),
        )));
        return Vec::new();
    }
    begin_local_action(state, repo_id);
    vec![Effect::Stash {
        repo_id,
        submission,
    }]
}

pub(super) fn act(
    inputs: &ReducerInputs,
    state: &mut AppState,
    repo_id: RepoId,
    stash: StashTarget,
    action: StashAction,
) -> Vec<Effect> {
    let Some(repo) = state
        .repos
        .iter_mut()
        .find(|r| r.id == repo_id && stash.can_act_in(r, state.active_repo))
    else {
        util::push_notification(
            inputs,
            state,
            AppNotificationKind::Warning,
            "The repository changed. Select the stash again.".into(),
        );
        return Vec::new();
    };
    // The effect checks the live reflog under the repository's write lock.
    let effect = match action {
        StashAction::Branch(name) => {
            // Checkout can move HEAD even if applying the stash then fails.
            repo.set_detached_head_commit(None);
            begin_head_changing_local_action(state, repo_id);
            return vec![Effect::StashBranch {
                repo_id,
                name,
                stash,
            }];
        }
        StashAction::Apply => Effect::ApplyStash { repo_id, stash },
        StashAction::Pop => Effect::PopStash { repo_id, stash },
        StashAction::Drop => Effect::DropStash { repo_id, stash },
    };
    begin_local_action(state, repo_id);
    vec![effect]
}

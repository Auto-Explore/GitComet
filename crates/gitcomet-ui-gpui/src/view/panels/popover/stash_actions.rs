//! Stash targets may be older than the menu, and the menu may be older
//! than the store. Rendering and execution use the same capability rules.
use super::{
    AppState, Loadable, Msg, PopoverHost, PopoverKind, RepoId, RepoState, StashPickerPurpose,
    StashTarget,
};

use gitcomet_state::msg::StashAction;

const CHANGED: &str = "The stash list changed. Select the stash again.";
const UNAVAILABLE: &str = "The active repository changed. Select the stash again.";

pub(super) enum Intent {
    Pick(StashPickerPurpose),
    ConfirmDrop,
    Branch(String),
}

pub(super) enum Outcome {
    Confirm(StashTarget),
    Submitted,
    Declined,
}

enum Decision {
    Confirm(StashTarget),
    Dispatch(StashAction, StashTarget),
}

fn available(
    state: &AppState,
    repo_id: RepoId,
    writable: bool,
) -> Result<&RepoState, &'static str> {
    if state.active_repo != Some(repo_id) {
        return Err(UNAVAILABLE);
    }
    let repo = state
        .repos
        .iter()
        .find(|repo| repo.id == repo_id)
        .ok_or(UNAVAILABLE)?;
    if let Some(reason) = repo.worktree_unavailable_reason() {
        return Err(reason);
    }
    if !writable {
        return Err("Stash actions are unavailable in a read-only view.");
    }
    Ok(repo)
}

fn same_slot(repo: &RepoState, target: &StashTarget) -> Option<StashTarget> {
    repo.resolve_stash(target)
        .filter(|entry| entry.index == target.index)
}

impl Intent {
    fn decide(self, repo: &RepoState, target: &StashTarget) -> Result<Decision, &'static str> {
        // Only a branch name prompt follows an entry through a renumbering.
        let stash = if matches!(self, Self::Branch(_)) {
            if matches!(repo.stashes, Loadable::Loading | Loadable::NotLoaded) {
                return Err("The stash list is refreshing. Try again when it finishes.");
            }
            repo.resolve_stash(target)
        } else {
            same_slot(repo, target)
        }
        .ok_or(CHANGED)?;
        let action = match self {
            Self::Pick(StashPickerPurpose::Apply) => StashAction::Apply,
            Self::Pick(StashPickerPurpose::Pop) => StashAction::Pop,
            Self::Pick(StashPickerPurpose::Drop) => return Ok(Decision::Confirm(stash)),
            Self::ConfirmDrop => StashAction::Drop,
            Self::Branch(name) => StashAction::Branch(name),
        };
        Ok(Decision::Dispatch(action, stash))
    }
}

impl PopoverHost {
    pub(super) fn stash_repository(&self, repo_id: RepoId) -> Result<&RepoState, &'static str> {
        available(
            &self.state,
            repo_id,
            self.store.stage_status_store().is_some(),
        )
    }

    fn stash_decision(
        &self,
        repo_id: RepoId,
        stash: &StashTarget,
        intent: Intent,
    ) -> Result<Decision, &'static str> {
        let shown = self.stash_repository(repo_id)?;
        let live = self.store.snapshot().ok_or(UNAVAILABLE)?;
        let current = available(&live, repo_id, true)?;
        if shown.lifetime_id() != current.lifetime_id() {
            return Err(UNAVAILABLE);
        }
        intent.decide(current, stash)
    }

    /// The caller decides where a confirmation opens and where focus returns.
    pub(super) fn pick_stash(
        &mut self,
        repo_id: RepoId,
        stash: &StashTarget,
        purpose: StashPickerPurpose,
        cx: &mut gpui::Context<Self>,
    ) -> Option<PopoverKind> {
        match self.act_on_stash(repo_id, stash, Intent::Pick(purpose), cx) {
            Outcome::Confirm(stash) => Some(PopoverKind::StashDropConfirm { repo_id, stash }),
            Outcome::Submitted | Outcome::Declined => None,
        }
    }

    pub(super) fn act_on_stash(
        &mut self,
        repo_id: RepoId,
        stash: &StashTarget,
        intent: Intent,
        cx: &mut gpui::Context<Self>,
    ) -> Outcome {
        match self.stash_decision(repo_id, stash, intent) {
            Ok(Decision::Confirm(stash)) => Outcome::Confirm(stash),
            Ok(Decision::Dispatch(action, stash)) => {
                self.store.dispatch(action.message(repo_id, stash));
                Outcome::Submitted
            }
            Err(reason) => {
                self.explain_unavailable(reason, cx);
                Outcome::Declined
            }
        }
    }

    pub(super) fn stash_prompt_reason(&self, kind: &PopoverKind) -> Option<&'static str> {
        let repo_id = match kind {
            PopoverKind::StashPrompt(seed) => seed.repository(self.active_repo_id()),
            PopoverKind::StashPickerPrompt { repo_id, .. }
            | PopoverKind::StashBranchPrompt { repo_id, .. }
            | PopoverKind::StashDropConfirm { repo_id, .. } => Some(*repo_id),
            _ => return None,
        };
        repo_id
            .ok_or(UNAVAILABLE)
            .and_then(|id| self.stash_repository(id))
            .err()
    }

    /// Repository opens and cancelled background reads can leave a picker
    /// or branch prompt with no list. A folded sidebar won't request one.
    pub(super) fn retry_unloaded_stashes(&self) {
        let Some(
            PopoverKind::StashPickerPrompt { repo_id, .. }
            | PopoverKind::StashBranchPrompt { repo_id, .. },
        ) = &self.popover
        else {
            return;
        };
        if let Some(repo) = self.state.repos.iter().find(|repo| repo.id == *repo_id)
            && matches!(repo.open, Loadable::Ready(()))
            && matches!(repo.stashes, Loadable::NotLoaded)
        {
            self.store.dispatch(Msg::LoadStashes { repo_id: *repo_id });
        }
    }

    pub(super) fn request_stash_list(&self, repo: &RepoState) {
        if matches!(repo.stashes, Loadable::NotLoaded | Loadable::Error(_))
            || repo.stashes.ready().is_some_and(|rows| rows.is_empty())
        {
            self.store.dispatch(Msg::LoadStashes { repo_id: repo.id });
        }
    }
}

pub(super) fn stale_reason(
    before: &AppState,
    after: &AppState,
    popover: Option<&PopoverKind>,
) -> Option<&'static str> {
    let kind = popover?;
    let repo_id = match kind {
        PopoverKind::StashPrompt(seed) => seed.repository(before.active_repo)?,
        PopoverKind::StashSectionMenu { repo_id }
        | PopoverKind::StashMenu { repo_id, .. }
        | PopoverKind::StashPickerPrompt { repo_id, .. }
        | PopoverKind::StashDropConfirm { repo_id, .. }
        | PopoverKind::StashBranchPrompt { repo_id, .. } => *repo_id,
        _ => return None,
    };
    let Some(current) = after.repos.iter().find(|repo| repo.id == repo_id) else {
        return Some(UNAVAILABLE);
    };
    let previous = before.repos.iter().find(|repo| repo.id == repo_id)?;
    if after.active_repo != Some(repo_id) || previous.lifetime_id() != current.lifetime_id() {
        return Some(UNAVAILABLE);
    }
    if previous.stashes_rev == current.stashes_rev {
        return None;
    }
    let stale = match kind {
        // A picker cursor is an index into a filtered list. Once actionable
        // rows change, Enter must not inherit the new occupant of that index.
        PopoverKind::StashPickerPrompt { .. } => previous.stashes.ready().is_some_and(|rows| {
            !rows.is_empty() && !previous.stash_targets().eq(current.stash_targets())
        }),
        PopoverKind::StashBranchPrompt { stash, .. } => current
            .stashes
            .ready()
            .is_some_and(|_| current.resolve_stash(stash).is_none()),
        PopoverKind::StashMenu { stash, .. } | PopoverKind::StashDropConfirm { stash, .. } => {
            same_slot(current, stash).is_none()
        }
        _ => false,
    };
    stale.then_some(CHANGED)
}

#[cfg(test)]
mod tests {
    use super::{
        AppState, Decision, Intent, Loadable, RepoId, RepoState, StashAction, StashPickerPurpose,
        available,
    };
    use gitcomet_core::domain::{CommitId, RepoSpec, RepositoryMode, StashEntry};
    use gitcomet_state::model::BareModeConversionState;
    use std::sync::Arc;

    #[test]
    fn stash_decisions_require_an_active_writable_checkout_and_unambiguous_target() {
        let repo_id = RepoId(1);
        let mut state = AppState {
            active_repo: Some(repo_id),
            ..AppState::test_default()
        };
        let mut repo = RepoState::new_opening(
            repo_id,
            RepoSpec {
                workdir: "repo".into(),
            },
        );
        let saved = StashEntry {
            index: 0,
            id: CommitId("saved".into()),
            message: "same".into(),
            created_at: None,
        };
        repo.stashes = Loadable::Ready(Arc::new(vec![saved.clone()]));
        state.repos.push(repo);
        assert!(available(&state, repo_id, false).is_err());
        state.active_repo = None;
        assert!(available(&state, repo_id, true).is_err());
        state.active_repo = Some(repo_id);
        state.repos[0].repository_mode = Some(RepositoryMode::Bare);
        assert!(available(&state, repo_id, true).is_err());
        state.repos[0].repository_mode = None;
        let old_mode = std::mem::replace(
            &mut state.repos[0].bare_mode_conversion,
            BareModeConversionState::Reopening,
        );
        assert!(available(&state, repo_id, true).is_err());
        state.repos[0].bare_mode_conversion = old_mode;
        let repo = available(&state, repo_id, true).unwrap();
        let target = repo.stash_targets().next().unwrap();
        let decide = |intent: Intent| intent.decide(repo, &target).unwrap();
        use StashPickerPurpose::{Apply, Drop, Pop};
        assert!(
            matches!(decide(Intent::Pick(Apply)), Decision::Dispatch(StashAction::Apply, stash) if stash == target)
        );
        assert!(
            matches!(decide(Intent::Pick(Pop)), Decision::Dispatch(StashAction::Pop, stash) if stash == target)
        );
        assert!(matches!(decide(Intent::Pick(Drop)), Decision::Confirm(stash) if stash == target));
        assert!(
            matches!(decide(Intent::ConfirmDrop), Decision::Dispatch(StashAction::Drop, stash) if stash == target)
        );

        let repo = &mut state.repos[0];
        let moved = StashEntry {
            index: 1,
            ..saved.clone()
        };
        repo.stashes = Loadable::Ready(Arc::new(vec![
            StashEntry {
                id: CommitId("other".into()),
                ..saved.clone()
            },
            moved.clone(),
        ]));
        for intent in [
            Intent::Pick(Apply),
            Intent::Pick(Pop),
            Intent::Pick(Drop),
            Intent::ConfirmDrop,
        ] {
            assert!(intent.decide(repo, &target).is_err());
        }
        let branch = || Intent::Branch("restored".to_string());
        assert!(
            matches!(branch().decide(repo, &target), Ok(Decision::Dispatch(StashAction::Branch(_), stash)) if stash.index == 1 && stash.key == target.key)
        );
        repo.stashes = Loadable::Ready(Arc::new(vec![saved, moved]));
        assert!(branch().decide(repo, &target).is_err());
    }
}

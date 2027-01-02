use crate::containing_refs::{
    ContainingRefs, ContainingRefsEffect, ContainingRefsMsg, ContainingRefsQuery,
    ContainingRefsSource,
};
use crate::model::{AppState, LoadKind, Loadable, RepoState};
use crate::msg::{Effect, ReferenceEffect};
use gitcomet_core::domain::CommitId;
use gitcomet_core::services::{CancellationToken, Result};
use rustc_hash::FxHashSet;
use std::sync::Arc;

pub(super) fn reduce(state: &mut AppState, event: ContainingRefsMsg) -> Vec<Effect> {
    let (ContainingRefsMsg::Ensure { repo_id, .. }
    | ContainingRefsMsg::Forget { repo_id }
    | ContainingRefsMsg::Loaded { repo_id, .. }) = &event;
    let Some(repo) = state.repos.iter_mut().find(|repo| repo.id == *repo_id) else {
        return Vec::new();
    };
    match event {
        ContainingRefsMsg::Ensure {
            commit_id, retry, ..
        } => ensure(repo, commit_id, retry),
        ContainingRefsMsg::Forget { .. } => {
            repo.history_state.containing_refs.reset();
            Vec::new()
        }
        ContainingRefsMsg::Loaded { seq, result, .. } => {
            loaded(repo, seq, result);
            Vec::new()
        }
    }
}

fn ensure(repo: &mut RepoState, commit_id: CommitId, retry: bool) -> Vec<Effect> {
    if !matches!(repo.open, Loadable::Ready(()))
        || repo.history_state.selected_commit.as_ref() != Some(&commit_id)
    {
        return Vec::new();
    }
    let mut effects = load_missing_lists(repo, retry);
    let containing = &mut repo.history_state.containing_refs;
    if retry && matches!(containing.query, ContainingRefsQuery::Failed(_)) {
        containing.source = None;
        containing.query = ContainingRefsQuery::Idle;
        containing.rev = containing.rev.wrapping_add(1);
    }
    if repo.containing_ref_lists().is_none() || !repo.needs_containing_refs(&commit_id) {
        return effects;
    }
    let source = ContainingRefsSource::new(repo, commit_id.clone());
    let epoch = repo.load_epoch;
    let containing = &mut repo.history_state.containing_refs;
    containing.cancel();
    let cancellation = CancellationToken::new();
    containing.seq = containing.seq.wrapping_add(1);
    containing.rev = containing.rev.wrapping_add(1);
    containing.source = Some(source);
    containing.query = ContainingRefsQuery::Running {
        epoch,
        cancellation: cancellation.clone(),
    };
    effects.push(Effect::ContainingRefs(ContainingRefsEffect {
        repo_id: repo.id,
        seq: containing.seq,
        commit_id,
        cancellation,
    }));
    effects
}

/// The tags load here because nothing else asks for them while history tags
/// are off and the sidebar's section is folded.
fn load_missing_lists(repo: &mut RepoState, retry: bool) -> Vec<Effect> {
    let repo_id = repo.id;
    let mut effects = Vec::new();
    let mut request = |repo: &mut RepoState, kind, effect| {
        if repo.loads_in_flight.request(kind) {
            effects.push(Effect::References(effect));
        }
    };
    if retry && matches!(repo.branches, Loadable::Error(_)) {
        repo.set_branches(Loadable::Loading);
        let effect = ReferenceEffect::LoadBranches { repo_id };
        request(repo, LoadKind::Branches, effect);
    }
    if retry && matches!(repo.remote_branches, Loadable::Error(_)) {
        repo.set_remote_branches(Loadable::Loading);
        let effect = ReferenceEffect::LoadRemoteBranches { repo_id };
        request(repo, LoadKind::RemoteBranches, effect);
    }
    if matches!(repo.tags, Loadable::NotLoaded)
        || (retry && matches!(repo.tags, Loadable::Error(_)))
    {
        repo.set_tags(Loadable::Loading);
        request(repo, LoadKind::Tags, ReferenceEffect::LoadTags { repo_id });
    }
    effects
}

fn loaded(repo: &mut RepoState, seq: u64, result: Result<Arc<FxHashSet<CommitId>>>) {
    let containing = &repo.history_state.containing_refs;
    let Some(source) = &containing.source else {
        return;
    };
    if containing.seq != seq || repo.needs_containing_refs(&source.commit_id) {
        return;
    }
    let Some((branches, remote_branches, tags)) = repo.containing_ref_lists() else {
        return;
    };
    let answer = result.map(|tips| ContainingRefs {
        tips,
        branches: branches.clone(),
        remote_branches: remote_branches.clone(),
        tags: tags.clone(),
    });
    let containing = &mut repo.history_state.containing_refs;
    containing.rev = containing.rev.wrapping_add(1);
    match answer {
        Ok(answer) => {
            containing.answer = Some(answer);
            containing.query = ContainingRefsQuery::Idle;
        }
        Err(error) => containing.query = ContainingRefsQuery::Failed(error.to_string()),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::model::RepoId;
    use gitcomet_core::domain::{Branch, RepoSpec, Tag};
    use gitcomet_core::error::{Error, ErrorKind};

    const REPO: RepoId = RepoId(1);

    fn id(value: u8) -> CommitId {
        CommitId(format!("{value:02x}").repeat(20).into())
    }

    fn main_at(tip: u8) -> Loadable<Vec<Branch>> {
        Loadable::Ready(vec![Branch {
            name: "main".into(),
            target: id(tip),
            upstream: None,
            divergence: None,
            publication: Default::default(),
            committed_at: None,
        }])
    }

    fn failure() -> Error {
        Error::new(ErrorKind::Backend("no answer".into()))
    }

    /// Commit 1 selected, `main` on commit 2, no remote branches or tags.
    fn fixture() -> AppState {
        let mut repo = RepoState::new_opening(
            REPO,
            RepoSpec {
                workdir: "/tmp/containing-refs".into(),
            },
        );
        repo.set_open(Loadable::Ready(()));
        repo.set_branches(main_at(2));
        repo.set_remote_branches(Loadable::Ready(Vec::new()));
        repo.set_tags(Loadable::Ready(Vec::new()));
        repo.set_selected_commit(Some(id(1)));
        AppState {
            repos: vec![repo],
            ..Default::default()
        }
    }

    fn ensure(state: &mut AppState, retry: bool) -> Vec<Effect> {
        let commit_id = id(1);
        reduce(
            state,
            ContainingRefsMsg::Ensure {
                repo_id: REPO,
                commit_id,
                retry,
            },
        )
    }

    fn query(state: &mut AppState) -> ContainingRefsEffect {
        let mut effects = ensure(state, false);
        let Some(Effect::ContainingRefs(work)) = effects.pop() else {
            panic!("no query was started");
        };
        assert!(effects.is_empty());
        work
    }

    fn answer(state: &mut AppState, work: &ContainingRefsEffect, tips: &[u8]) {
        let tips = Arc::new(tips.iter().map(|&tip| id(tip)).collect());
        reduce(state, work.finished(Ok(tips)));
    }

    /// The local branches the answer names, if there is one.
    fn named(state: &AppState) -> Option<Vec<&str>> {
        let answer = state.repos[0]
            .history_state
            .containing_refs
            .answer
            .as_ref()?;
        let holds = |branch: &&Branch| answer.tips.contains(&branch.target);
        let branches = answer.branches.iter().filter(holds);
        Some(branches.map(|branch| branch.name.as_str()).collect())
    }

    #[test]
    fn an_open_list_asks_once_and_again_when_refs_change() {
        let mut state = fixture();
        let first = query(&mut state);
        assert!(ensure(&mut state, false).is_empty());
        assert!(ensure(&mut state, true).is_empty(), "nothing failed");
        answer(&mut state, &first, &[2]);
        assert!(ensure(&mut state, false).is_empty());
        assert_eq!(named(&state), Some(vec!["main"]));

        // The branch moves: its new tip is not in the old answer, which still
        // names it until the new answer comes.
        state.repos[0].set_branches(main_at(3));
        let second = query(&mut state);
        assert_eq!(named(&state), Some(vec!["main"]));
        answer(&mut state, &second, &[3]);
        assert_eq!(named(&state), Some(vec!["main"]));

        // A reply that finds the refs changed again is not matched with them.
        state.repos[0].set_branches(main_at(4));
        let third = query(&mut state);
        state.repos[0].set_branches(main_at(5));
        answer(&mut state, &third, &[4]);
        assert_eq!(named(&state), Some(vec!["main"]));
        let fourth = query(&mut state);
        assert!(third.cancellation.is_cancelled());
        answer(&mut state, &third, &[]);
        assert_eq!(named(&state), Some(vec!["main"]), "an older reply");
        answer(&mut state, &fourth, &[]);
        assert_eq!(named(&state), Some(Vec::new()));
    }

    #[test]
    fn another_commit_and_folding_drop_the_answer() {
        let forget = |state: &mut AppState| {
            reduce(state, ContainingRefsMsg::Forget { repo_id: REPO });
        };
        let select = |state: &mut AppState| state.repos[0].set_selected_commit(Some(id(2)));
        let drops: [&dyn Fn(&mut AppState); 2] = [&forget, &select];
        for drop in drops {
            let mut state = fixture();
            let work = query(&mut state);
            answer(&mut state, &work, &[2]);
            state.repos[0].set_branches(main_at(3));
            let running = query(&mut state);
            drop(&mut state);
            assert!(running.cancellation.is_cancelled());
            assert!(named(&state).is_none());
            answer(&mut state, &running, &[3]);
            assert!(named(&state).is_none());
        }
        let mut state = fixture();
        state.repos[0].set_selected_commit(Some(id(2)));
        assert!(ensure(&mut state, false).is_empty(), "not the shown commit");
    }

    /// Staging a file moves the load epoch. It drops the reply of a running
    /// query, but says nothing about refs.
    #[test]
    fn a_new_load_epoch_restarts_a_running_query_and_keeps_an_answer() {
        let mut state = fixture();
        let first = query(&mut state);
        let rev = state.repos[0].history_state.containing_refs.rev;
        state.repos[0].bump_load_epoch();
        assert!(first.cancellation.is_cancelled());
        assert_ne!(rev, state.repos[0].history_state.containing_refs.rev);
        answer(&mut state, &first, &[2]);
        assert!(named(&state).is_none());

        let second = query(&mut state);
        answer(&mut state, &second, &[2]);
        state.repos[0].bump_load_epoch();
        assert!(ensure(&mut state, false).is_empty());
        assert_eq!(named(&state), Some(vec!["main"]));
    }

    #[test]
    fn closing_the_repository_cancels_the_query() {
        let mut state = fixture();
        let work = query(&mut state);
        state.repos[0].history_state.cancel_pending_reads();
        assert!(work.cancellation.is_cancelled());
    }

    #[test]
    fn a_failed_query_waits_for_retry() {
        let mut state = fixture();
        let work = query(&mut state);
        reduce(&mut state, work.finished(Err(failure())));
        let error = state.repos[0].containing_refs_error();
        assert!(error.is_some_and(|error| error.contains("no answer")));
        assert!(ensure(&mut state, false).is_empty());
        assert_eq!(ensure(&mut state, true).len(), 1);
        assert_eq!(state.repos[0].containing_refs_error(), None);
    }

    #[test]
    fn missing_tags_load_first_and_failed_lists_only_on_retry() {
        let mut state = fixture();
        state.repos[0].set_tags(Loadable::NotLoaded);
        assert!(matches!(
            ensure(&mut state, false).as_slice(),
            [Effect::References(ReferenceEffect::LoadTags { .. })]
        ));
        assert!(ensure(&mut state, false).is_empty());

        let repo = &mut state.repos[0];
        repo.loads_in_flight.finish(LoadKind::Tags);
        repo.set_tags(Loadable::Error("tags".into()));
        repo.set_remote_branches(Loadable::Error("remote".into()));
        assert_eq!(repo.containing_refs_error(), Some("remote"));
        assert!(!repo.needs_containing_refs(&id(1)));
        assert!(ensure(&mut state, false).is_empty());
        assert!(matches!(
            ensure(&mut state, true).as_slice(),
            [
                Effect::References(ReferenceEffect::LoadRemoteBranches { .. }),
                Effect::References(ReferenceEffect::LoadTags { .. })
            ]
        ));

        let repo = &mut state.repos[0];
        assert_eq!(repo.containing_refs_error(), None);
        repo.set_remote_branches(Loadable::Ready(Vec::new()));
        repo.set_tags(Loadable::Ready(Vec::<Tag>::new()));
        query(&mut state);
    }
}

use super::*;
use crate::model::{RepoTabMode, RepositoryKey, RepositoryPreferencesSnapshot};
use crate::msg::{PersistenceEffect, RepoTabLocation, RepoTabSource, RepoTabsMsg};
use crate::session;
use crate::store::repository_runtime::RepositoryRuntimes;

mod submodules;

fn interleaved_worktrees() -> AppState {
    let mut state = AppState::test_default();
    for (id, name, common) in [
        (1, "project", "project/.git"),
        (2, "clone/project", "clone/project/.git"),
        (3, "feature", "project/.git"),
        (4, "other", "other/.git"),
        (5, "fix", "project/.git"),
    ] {
        let mut repo = RepoState::new_opening(
            RepoId(id),
            RepoSpec {
                workdir: name.into(),
            },
        );
        repo.common_dir = Some(Arc::from(Path::new(common)));
        repo.is_linked_worktree = matches!(id, 3 | 5);
        repo.set_open(Loadable::NotLoaded);
        state.repos.push(repo);
    }
    state.active_repo = Some(RepoId(3));
    state
}

fn tab_action(state: &mut AppState, message: Msg) -> Vec<Effect> {
    reduce(
        &mut RepositoryRuntimes::default(),
        &AtomicU64::new(6),
        state,
        message,
    )
}

#[test]
fn grouping_and_ungrouping_preserve_the_interleaved_session() {
    let mut state = interleaved_worktrees();
    let saved = session::snapshot_repos_from_state(&state);
    assert_eq!(saved.active_repo_index, Some(2));
    assert_eq!(state.repo_tab_order(), [1, 3, 5, 2, 4].map(RepoId));
    for mode in [RepoTabMode::Flat, RepoTabMode::Grouped] {
        assert!(tab_action(&mut state, Msg::RepoTabs(RepoTabsMsg::SetMode(mode))).is_empty());
        let expected = if mode == RepoTabMode::Flat {
            [1, 2, 3, 4, 5]
        } else {
            [1, 3, 5, 2, 4]
        };
        assert_eq!(state.repo_tab_order(), expected.map(RepoId));
        assert_eq!(session::snapshot_repos_from_state(&state), saved);
    }
}

#[test]
fn only_siblings_with_a_shared_git_directory_get_a_header() {
    let mut state = interleaved_worktrees();
    state.repos.remove(0);
    state.repos[1].set_backend_parked_for_test(true);
    state.repos[3].shared_preferences = Some(RepositoryPreferencesSnapshot {
        key: RepositoryKey::CommonDir("project/.git".into()),
        revision: 1,
        preferences: Arc::default(),
    });
    state.repos[3].common_dir = Some(Arc::from(Path::new("other/.git")));
    assert_eq!(state.repo_tab_order(), [2, 3, 5, 4].map(RepoId));
    let keys = state
        .repo_tab_groups()
        .into_iter()
        .map(|group| group.common_dir())
        .collect::<Vec<_>>();
    assert_eq!(keys, [None, Some(Path::new("project/.git")), None]);
    state.repos[3].shared_preferences.as_mut().unwrap().key =
        RepositoryKey::Worktree("project/.git".into());
    assert!(
        state
            .repo_tab_groups()
            .iter()
            .all(|group| group.common_dir().is_none())
    );
}

#[test]
fn group_listing_follows_the_latest_live_read_even_if_its_contents_did_not_change() {
    let mut state = interleaved_worktrees();
    let source = |state: &AppState| {
        state.repo_tab_groups()[0]
            .latest_worktrees()
            .map(|(repo, _)| repo.id)
    };
    for (index, seq) in [(0, 1), (2, 2), (0, 3)] {
        let repo = &mut state.repos[index];
        repo.worktrees_read_seq = seq;
        repo.set_worktrees_shared(Loadable::Ready(Arc::default()));
        assert_eq!(source(&state), Some(state.repos[index].id));
    }
    state.repos[0].set_backend_parked_for_test(true);
    assert_eq!(source(&state), Some(RepoId(3)));
}

#[test]
fn submodule_identity_survives_parking_but_cannot_cross_tab_lifetimes_or_paths() {
    let mut state = interleaved_worktrees();
    let repo = &mut state.repos[2];
    repo.set_spec(RepoSpec {
        workdir: "project/lib".into(),
    });
    repo.set_open(Loadable::Ready(()));
    let location = RepoTabLocation {
        lifetime: repo.lifetime_id(),
        workdir: repo.spec.workdir.clone(),
        superprojects: Some(Arc::from([PathBuf::from("project")])),
        common_dir: None,
        branch: None,
    };
    let saved = session::snapshot_repos_from_state(&state);
    let apply = |state: &mut AppState, location| {
        assert!(
            tab_action(state, Msg::RepoTabs(RepoTabsMsg::Locations(vec![location]))).is_empty()
        );
    };
    let mut stale = location.clone();
    stale.lifetime = crate::model::RepoLifetime::allocate();
    apply(&mut state, stale);
    assert!(!state.repos[2].is_submodule());
    apply(&mut state, location.clone());
    assert!(state.repos[2].is_submodule());
    apply(
        &mut state,
        RepoTabLocation {
            superprojects: None,
            ..location.clone()
        },
    );
    assert!(state.repos[2].is_submodule());
    assert_eq!(session::snapshot_repos_from_state(&state), saved);
    state.repos[2].set_backend_parked_for_test(true);
    assert!(state.repos[2].is_submodule());
    state.repos[2].set_spec(RepoSpec {
        workdir: "another/lib".into(),
    });
    apply(&mut state, location);
    assert!(!state.repos[2].is_submodule());
}

#[test]
fn restored_tab_identity_does_not_open_a_backend_or_override_a_live_checkout() {
    let mut state = interleaved_worktrees();
    let repo = &mut state.repos[2];
    repo.common_dir = None;
    let update = RepoTabLocation {
        lifetime: repo.lifetime_id(),
        workdir: repo.spec.workdir.clone(),
        common_dir: Some(Arc::from(Path::new("project/.git"))),
        branch: Some("review".into()),
        superprojects: Some(Arc::default()),
    };
    let saved = session::snapshot_repos_from_state(&state);
    let apply = |state: &mut AppState, location| {
        let effects = tab_action(state, Msg::RepoTabs(RepoTabsMsg::Locations(vec![location])));
        assert!(effects.is_empty());
    };
    let mut moved = update.clone();
    moved.workdir = "old/path".into();
    apply(&mut state, moved);
    assert_eq!(state.repo_tab_order(), [1, 5, 2, 3, 4].map(RepoId));
    let mut stale = update.clone();
    stale.lifetime = crate::model::RepoLifetime::allocate();
    apply(&mut state, stale);
    assert_eq!(state.repo_tab_order(), [1, 5, 2, 3, 4].map(RepoId));
    apply(&mut state, update.clone());
    assert_eq!(state.repo_tab_order(), [1, 3, 5, 2, 4].map(RepoId));
    assert_eq!(state.repos[2].open, Loadable::NotLoaded);
    assert!(state.repos[2].common_dir.is_none());
    assert_eq!(
        state.repos[2].restored_tab_branch.as_deref(),
        Some("review")
    );
    assert_eq!(state.repos[2].head_branch, Loadable::NotLoaded);
    assert_eq!(session::snapshot_repos_from_state(&state), saved);
    state.repos[2].set_open(Loadable::Loading);
    assert_eq!(state.repo_tab_order(), [1, 3, 5, 2, 4].map(RepoId));
    state.repos[2].common_dir = Some(Arc::from(Path::new("clone/project/.git")));
    state.repos[2].set_open(Loadable::Ready(()));
    apply(&mut state, update);
    assert!(state.repos[2].restored_tab_branch.is_none());
    assert_eq!(state.repo_tab_order(), [1, 5, 2, 3, 4].map(RepoId));
}

#[test]
fn provisional_or_failed_tabs_stay_standalone() {
    let mut state = interleaved_worktrees();
    let mut dropped = RepoState::new_external_drop_opening(
        RepoId(6),
        RepoSpec {
            workdir: "drop".into(),
        },
        state.active_repo,
    );
    dropped.common_dir = state.repos[0].common_dir.clone();
    state.repos.push(dropped);
    state.repos[4].set_open(Loadable::Error("missing".into()));
    assert_eq!(state.repo_tab_order(), [1, 3, 2, 4, 5, 6].map(RepoId));
}

#[test]
fn explicit_moves_persist_the_full_logical_order_once_and_keep_the_active_tab() {
    for (source, before, expected) in [
        (RepoTabSource::Group(RepoId(1)), Some(4), [2, 1, 3, 5, 4]),
        (RepoTabSource::Group(RepoId(1)), None, [2, 4, 1, 3, 5]),
        (
            RepoTabSource::Standalone(RepoId(4)),
            Some(1),
            [4, 1, 3, 5, 2],
        ),
        (RepoTabSource::Worktree(RepoId(5)), Some(1), [5, 1, 3, 2, 4]),
        (RepoTabSource::Worktree(RepoId(1)), None, [3, 5, 1, 2, 4]),
    ] {
        let mut state = interleaved_worktrees();
        let effects = tab_action(&mut state, source.reorder_before(before.map(RepoId)));
        assert!(matches!(
            effects.as_slice(),
            [Effect::Persistence(
                PersistenceEffect::PersistSession { .. }
            )]
        ));
        assert_eq!(state.repo_tab_order(), expected.map(RepoId));
        assert_eq!(state.active_repo, Some(RepoId(3)));
        tab_action(
            &mut state,
            Msg::RepoTabs(RepoTabsMsg::SetMode(RepoTabMode::Flat)),
        );
        assert_eq!(state.repo_tab_order(), expected.map(RepoId));
        assert_eq!(
            session::snapshot_repos_from_state(&state).active_repo_index,
            expected.iter().position(|id| *id == 3)
        );
    }
}

#[test]
fn stale_cross_group_and_noop_drags_cannot_rewrite_the_session() {
    let mut state = interleaved_worktrees();
    let saved = session::snapshot_repos_from_state(&state);
    for (source, before) in [
        (RepoTabSource::Group(RepoId(1)), 2),
        (RepoTabSource::Group(RepoId(2)), 1),
        (RepoTabSource::Standalone(RepoId(2)), 3),
        (RepoTabSource::Standalone(RepoId(1)), 4),
        (RepoTabSource::Worktree(RepoId(3)), 5),
        (RepoTabSource::Worktree(RepoId(3)), 2),
        (RepoTabSource::Worktree(RepoId(4)), 5),
        (RepoTabSource::Group(RepoId(1)), 42),
    ] {
        assert!(tab_action(&mut state, source.reorder_before(Some(RepoId(before)))).is_empty());
        assert_eq!(session::snapshot_repos_from_state(&state), saved);
    }
}

#[test]
fn closing_grouped_worktrees_activates_the_previous_logical_tab() {
    for message in [
        Msg::CloseRepo { repo_id: RepoId(3) },
        Msg::MoveRepoOut { repo_id: RepoId(3) },
        Msg::CloseRepos {
            repo_ids: vec![RepoId(3), RepoId(5)],
            activate_after: None,
        },
    ] {
        let mut state = interleaved_worktrees();
        let effects = tab_action(&mut state, message);
        assert_eq!(state.active_repo, Some(RepoId(1)));
        assert!(effects.iter().any(|effect| matches!(
            effect,
            Effect::OpenRepo {
                repo_id: RepoId(1),
                ..
            }
        )));
    }
}

#[test]
fn closing_interleaved_repositories_records_recents_in_grouped_tab_order() {
    let mut state = interleaved_worktrees();
    let effects = tab_action(
        &mut state,
        Msg::CloseRepos {
            repo_ids: vec![RepoId(2), RepoId(5), RepoId(3)],
            activate_after: None,
        },
    );
    assert_eq!(
        recent_repo_effect_workdirs(&effects),
        ["feature", "fix", "clone/project"].map(PathBuf::from)
    );
    assert_eq!(state.active_repo, Some(RepoId(1)));
}

#[test]
fn close_repo_removes_and_moves_active() {
    let mut repos: RepositoryRuntimes = Default::default();
    let id_alloc = AtomicU64::new(10);
    let mut state = AppState::test_default();

    reduce(
        &mut repos,
        &id_alloc,
        &mut state,
        Msg::OpenRepo(PathBuf::from("/tmp/repo1")),
    );
    reduce(
        &mut repos,
        &id_alloc,
        &mut state,
        Msg::OpenRepo(PathBuf::from("/tmp/repo2")),
    );

    assert_eq!(state.repos.len(), 2);
    assert_eq!(state.active_repo, Some(RepoId(11)));
    let old_epoch = state
        .repos
        .iter()
        .find(|repo| repo.id == RepoId(11))
        .expect("repo 11 exists")
        .load_epoch;

    let effects = reduce(
        &mut repos,
        &id_alloc,
        &mut state,
        Msg::CloseRepo {
            repo_id: RepoId(11),
        },
    );

    assert!(has_cancel_repo_loads_effect(
        &effects,
        RepoId(11),
        old_epoch
    ));
    assert!(effects.iter().any(
        |effect| matches!(effect, Effect::OpenRepo { repo_id, .. } if *repo_id == RepoId(10))
    ));
    assert!(effects.iter().any(|effect| matches!(
        effect,
        Effect::Persistence(PersistenceEffect::PersistSession { .. })
    )));
    assert_eq!(state.repos.len(), 1);
    assert_eq!(state.active_repo, Some(RepoId(10)));
}

fn recent_repo_effect_workdirs(effects: &[Effect]) -> Vec<PathBuf> {
    effects
        .iter()
        .filter_map(|effect| match effect {
            Effect::Persistence(PersistenceEffect::PersistSession { recent, .. }) => Some(recent),
            _ => None,
        })
        .flatten()
        .filter_map(|change| match change {
            crate::session::RecentRepoChange::Promote(path) => Some(path.clone()),
            crate::session::RecentRepoChange::Remove(_) => None,
        })
        .collect()
}

/// Recording the close here rather than at the affordance that asked for it is
/// what keeps the Recently Closed order the same whichever way a repository was
/// closed — the repo tab's `x`, its menu, or the picker's row menu.
#[test]
fn close_repo_records_the_closed_repository_as_recent() {
    let mut repos: RepositoryRuntimes = Default::default();
    let id_alloc = AtomicU64::new(1);
    let mut state = AppState::test_default();

    for name in ["repo1", "repo2"] {
        reduce(
            &mut repos,
            &id_alloc,
            &mut state,
            Msg::OpenRepo(PathBuf::from(format!("/tmp/{name}"))),
        );
    }
    let closed_workdir = state
        .repos
        .iter()
        .find(|repo| repo.id == RepoId(2))
        .expect("repo 2 exists")
        .spec
        .workdir
        .clone();

    let effects = reduce(
        &mut repos,
        &id_alloc,
        &mut state,
        Msg::CloseRepo { repo_id: RepoId(2) },
    );

    assert_eq!(recent_repo_effect_workdirs(&effects), vec![closed_workdir]);

    // Closing something that is not open leaves the recents alone: there is no
    // workdir to name, and re-running a close must not reorder the list.
    let effects = reduce(
        &mut repos,
        &id_alloc,
        &mut state,
        Msg::CloseRepo { repo_id: RepoId(2) },
    );
    assert!(recent_repo_effect_workdirs(&effects).is_empty());
}

#[test]
fn moving_repo_out_removes_it_without_recording_a_recent_close() {
    let mut repos: RepositoryRuntimes = Default::default();
    let id_alloc = AtomicU64::new(1);
    let mut state = AppState::test_default();

    for name in ["repo1", "repo2"] {
        reduce(
            &mut repos,
            &id_alloc,
            &mut state,
            Msg::OpenRepo(std::env::temp_dir().join(name)),
        );
    }

    let effects = reduce(
        &mut repos,
        &id_alloc,
        &mut state,
        Msg::MoveRepoOut { repo_id: RepoId(2) },
    );

    assert!(recent_repo_effect_workdirs(&effects).is_empty());
    assert_eq!(
        state
            .repos
            .iter()
            .map(|repo| repo.spec.workdir.clone())
            .collect::<Vec<_>>(),
        vec![std::env::temp_dir().join("repo1")]
    );
    assert_eq!(state.active_repo, Some(RepoId(1)));
    assert!(effects.iter().any(|effect| matches!(
        effect,
        Effect::Persistence(PersistenceEffect::PersistSession { .. })
    )));
}

/// Bulk closes walk the tab strip left to right rather than the `FxHashSet` of
/// ids, so the Recently Closed order they leave behind is the same on every run.
#[test]
fn close_repos_records_recents_in_tab_order() {
    let mut repos: RepositoryRuntimes = Default::default();
    let id_alloc = AtomicU64::new(1);
    let mut state = AppState::test_default();

    for ix in 1..=3 {
        reduce(
            &mut repos,
            &id_alloc,
            &mut state,
            Msg::OpenRepo(PathBuf::from(format!("/tmp/repo{ix}"))),
        );
    }
    let workdir_of = |state: &AppState, repo_id: RepoId| {
        state
            .repos
            .iter()
            .find(|repo| repo.id == repo_id)
            .expect("repo exists")
            .spec
            .workdir
            .clone()
    };
    let first = workdir_of(&state, RepoId(1));
    let third = workdir_of(&state, RepoId(3));

    let effects = reduce(
        &mut repos,
        &id_alloc,
        &mut state,
        Msg::CloseRepos {
            repo_ids: vec![RepoId(3), RepoId(999), RepoId(1)],
            activate_after: None,
        },
    );

    assert_eq!(recent_repo_effect_workdirs(&effects), vec![first, third]);
}

#[test]
fn close_repo_selects_right_neighbor_when_closing_first_active_tab() {
    let mut repos: RepositoryRuntimes = Default::default();
    let id_alloc = AtomicU64::new(20);
    let mut state = AppState::test_default();

    reduce(
        &mut repos,
        &id_alloc,
        &mut state,
        Msg::OpenRepo(PathBuf::from("/tmp/repo1")),
    );
    reduce(
        &mut repos,
        &id_alloc,
        &mut state,
        Msg::OpenRepo(PathBuf::from("/tmp/repo2")),
    );
    reduce(
        &mut repos,
        &id_alloc,
        &mut state,
        Msg::OpenRepo(PathBuf::from("/tmp/repo3")),
    );
    reduce(
        &mut repos,
        &id_alloc,
        &mut state,
        Msg::SetActiveRepo {
            repo_id: RepoId(20),
        },
    );
    let old_epoch = state
        .repos
        .iter()
        .find(|repo| repo.id == RepoId(20))
        .expect("repo 20 exists")
        .load_epoch;

    let effects = reduce(
        &mut repos,
        &id_alloc,
        &mut state,
        Msg::CloseRepo {
            repo_id: RepoId(20),
        },
    );

    assert!(has_cancel_repo_loads_effect(
        &effects,
        RepoId(20),
        old_epoch
    ));
    assert!(effects.iter().any(
        |effect| matches!(effect, Effect::OpenRepo { repo_id, .. } if *repo_id == RepoId(21))
    ));
    assert!(effects.iter().any(|effect| matches!(
        effect,
        Effect::Persistence(PersistenceEffect::PersistSession { .. })
    )));
    assert_eq!(state.repos.len(), 2);
    assert_eq!(state.active_repo, Some(RepoId(21)));
}

#[test]
fn close_repos_ignores_unknown_ids_and_persists_once() {
    let mut repos: RepositoryRuntimes = Default::default();
    let id_alloc = AtomicU64::new(1);
    let mut state = AppState::test_default();

    reduce(
        &mut repos,
        &id_alloc,
        &mut state,
        Msg::OpenRepo(PathBuf::from("/tmp/repo1")),
    );
    reduce(
        &mut repos,
        &id_alloc,
        &mut state,
        Msg::OpenRepo(PathBuf::from("/tmp/repo2")),
    );
    reduce(
        &mut repos,
        &id_alloc,
        &mut state,
        Msg::OpenRepo(PathBuf::from("/tmp/repo3")),
    );
    let old_epoch = state
        .repos
        .iter()
        .find(|repo| repo.id == RepoId(1))
        .expect("repo 1 exists")
        .load_epoch;

    let effects = reduce(
        &mut repos,
        &id_alloc,
        &mut state,
        Msg::CloseRepos {
            repo_ids: vec![RepoId(999), RepoId(1), RepoId(1)],
            activate_after: None,
        },
    );

    assert!(has_cancel_repo_loads_effect(&effects, RepoId(1), old_epoch));
    assert_eq!(
        effects
            .iter()
            .filter(|effect| matches!(
                effect,
                Effect::Persistence(PersistenceEffect::PersistSession { .. })
            ))
            .count(),
        1
    );
    assert_eq!(
        state.repos.iter().map(|repo| repo.id).collect::<Vec<_>>(),
        vec![RepoId(2), RepoId(3)]
    );
    assert_eq!(state.active_repo, Some(RepoId(3)));
}

#[test]
fn close_repos_selects_left_neighbor_when_active_repo_is_closed() {
    let mut repos: RepositoryRuntimes = Default::default();
    let id_alloc = AtomicU64::new(1);
    let mut state = AppState::test_default();

    for ix in 1..=3 {
        reduce(
            &mut repos,
            &id_alloc,
            &mut state,
            Msg::OpenRepo(PathBuf::from(format!("/tmp/repo{ix}"))),
        );
    }
    reduce(
        &mut repos,
        &id_alloc,
        &mut state,
        Msg::SetActiveRepo { repo_id: RepoId(2) },
    );

    reduce(
        &mut repos,
        &id_alloc,
        &mut state,
        Msg::CloseRepos {
            repo_ids: vec![RepoId(2)],
            activate_after: None,
        },
    );

    assert_eq!(
        state.repos.iter().map(|repo| repo.id).collect::<Vec<_>>(),
        vec![RepoId(1), RepoId(3)]
    );
    assert_eq!(state.active_repo, Some(RepoId(1)));
}

#[test]
fn close_repos_uses_requested_active_repo_after_batch_close() {
    let mut repos: RepositoryRuntimes = Default::default();
    let id_alloc = AtomicU64::new(1);
    let mut state = AppState::test_default();

    for ix in 1..=3 {
        reduce(
            &mut repos,
            &id_alloc,
            &mut state,
            Msg::OpenRepo(PathBuf::from(format!("/tmp/repo{ix}"))),
        );
    }
    reduce(
        &mut repos,
        &id_alloc,
        &mut state,
        Msg::SetActiveRepo { repo_id: RepoId(1) },
    );

    reduce(
        &mut repos,
        &id_alloc,
        &mut state,
        Msg::CloseRepos {
            repo_ids: vec![RepoId(1), RepoId(3)],
            activate_after: Some(RepoId(2)),
        },
    );

    assert_eq!(
        state.repos.iter().map(|repo| repo.id).collect::<Vec<_>>(),
        vec![RepoId(2)]
    );
    assert_eq!(state.active_repo, Some(RepoId(2)));
}

#[test]
fn close_repos_noops_when_no_existing_repos_match() {
    let mut repos: RepositoryRuntimes = Default::default();
    let id_alloc = AtomicU64::new(1);
    let mut state = AppState::test_default();

    for ix in 1..=2 {
        reduce(
            &mut repos,
            &id_alloc,
            &mut state,
            Msg::OpenRepo(PathBuf::from(format!("/tmp/repo{ix}"))),
        );
    }
    let original_repo_ids = state.repos.iter().map(|repo| repo.id).collect::<Vec<_>>();
    let original_active = state.active_repo;

    let effects = reduce(
        &mut repos,
        &id_alloc,
        &mut state,
        Msg::CloseRepos {
            repo_ids: vec![RepoId(999)],
            activate_after: Some(RepoId(1)),
        },
    );

    assert!(effects.is_empty());
    assert_eq!(
        state.repos.iter().map(|repo| repo.id).collect::<Vec<_>>(),
        original_repo_ids
    );
    assert_eq!(state.active_repo, original_active);
}

#[test]
fn close_repos_closing_all_repos_clears_active_and_persists_once() {
    let mut repos: RepositoryRuntimes = Default::default();
    let id_alloc = AtomicU64::new(1);
    let mut state = AppState::test_default();

    for ix in 1..=2 {
        reduce(
            &mut repos,
            &id_alloc,
            &mut state,
            Msg::OpenRepo(PathBuf::from(format!("/tmp/repo{ix}"))),
        );
    }

    let effects = reduce(
        &mut repos,
        &id_alloc,
        &mut state,
        Msg::CloseRepos {
            repo_ids: vec![RepoId(1), RepoId(2)],
            activate_after: Some(RepoId(1)),
        },
    );

    assert!(state.repos.is_empty());
    assert_eq!(state.active_repo, None);
    assert_eq!(
        effects
            .iter()
            .filter(|effect| matches!(
                effect,
                Effect::Persistence(PersistenceEffect::PersistSession { .. })
            ))
            .count(),
        1
    );
}

#[test]
fn reorder_repo_tabs_moves_repo_and_keeps_active() {
    let mut repos: RepositoryRuntimes = Default::default();
    let id_alloc = AtomicU64::new(1);
    let mut state = AppState::test_default();

    reduce(
        &mut repos,
        &id_alloc,
        &mut state,
        Msg::OpenRepo(PathBuf::from("/tmp/repo1")),
    );
    reduce(
        &mut repos,
        &id_alloc,
        &mut state,
        Msg::OpenRepo(PathBuf::from("/tmp/repo2")),
    );
    reduce(
        &mut repos,
        &id_alloc,
        &mut state,
        Msg::OpenRepo(PathBuf::from("/tmp/repo3")),
    );

    assert_eq!(
        state.repos.iter().map(|r| r.id).collect::<Vec<_>>(),
        vec![RepoId(1), RepoId(2), RepoId(3)]
    );
    assert_eq!(state.active_repo, Some(RepoId(3)));

    let effects = reduce(
        &mut repos,
        &id_alloc,
        &mut state,
        RepoTabSource::Standalone(RepoId(3)).reorder_before(Some(RepoId(1))),
    );

    assert!(matches!(
        effects.as_slice(),
        [Effect::Persistence(
            PersistenceEffect::PersistSession { .. }
        )]
    ));
    assert_eq!(
        state.repos.iter().map(|r| r.id).collect::<Vec<_>>(),
        vec![RepoId(3), RepoId(1), RepoId(2)]
    );
    assert_eq!(state.active_repo, Some(RepoId(3)));

    let effects = reduce(
        &mut repos,
        &id_alloc,
        &mut state,
        RepoTabSource::Standalone(RepoId(3)).reorder_before(None),
    );

    assert!(matches!(
        effects.as_slice(),
        [Effect::Persistence(
            PersistenceEffect::PersistSession { .. }
        )]
    ));
    assert_eq!(
        state.repos.iter().map(|r| r.id).collect::<Vec<_>>(),
        vec![RepoId(1), RepoId(2), RepoId(3)]
    );
    assert_eq!(state.active_repo, Some(RepoId(3)));
}

#[test]
fn reorder_repo_tabs_noops_for_invalid_or_already_stable_ordering() {
    let mut repos: RepositoryRuntimes = Default::default();
    let id_alloc = AtomicU64::new(1);
    let mut state = AppState::test_default();

    reduce(
        &mut repos,
        &id_alloc,
        &mut state,
        Msg::OpenRepo(PathBuf::from("/tmp/repo1")),
    );
    let original = state.repos.iter().map(|r| r.id).collect::<Vec<_>>();
    let effects = reduce(
        &mut repos,
        &id_alloc,
        &mut state,
        RepoTabSource::Standalone(RepoId(1)).reorder_before(None),
    );
    assert!(effects.is_empty());
    assert_eq!(
        state.repos.iter().map(|r| r.id).collect::<Vec<_>>(),
        original
    );

    reduce(
        &mut repos,
        &id_alloc,
        &mut state,
        Msg::OpenRepo(PathBuf::from("/tmp/repo2")),
    );
    reduce(
        &mut repos,
        &id_alloc,
        &mut state,
        Msg::OpenRepo(PathBuf::from("/tmp/repo3")),
    );
    let original = state.repos.iter().map(|r| r.id).collect::<Vec<_>>();

    let effects = reduce(
        &mut repos,
        &id_alloc,
        &mut state,
        RepoTabSource::Standalone(RepoId(999)).reorder_before(Some(RepoId(1))),
    );
    assert!(effects.is_empty());
    assert_eq!(
        state.repos.iter().map(|r| r.id).collect::<Vec<_>>(),
        original
    );

    let effects = reduce(
        &mut repos,
        &id_alloc,
        &mut state,
        RepoTabSource::Standalone(RepoId(2)).reorder_before(Some(RepoId(2))),
    );
    assert!(effects.is_empty());
    assert_eq!(
        state.repos.iter().map(|r| r.id).collect::<Vec<_>>(),
        original
    );

    let effects = reduce(
        &mut repos,
        &id_alloc,
        &mut state,
        RepoTabSource::Standalone(RepoId(1)).reorder_before(Some(RepoId(2))),
    );
    assert!(effects.is_empty());
    assert_eq!(
        state.repos.iter().map(|r| r.id).collect::<Vec<_>>(),
        original
    );

    let effects = reduce(
        &mut repos,
        &id_alloc,
        &mut state,
        RepoTabSource::Standalone(RepoId(3)).reorder_before(None),
    );
    assert!(effects.is_empty());
    assert_eq!(
        state.repos.iter().map(|r| r.id).collect::<Vec<_>>(),
        original
    );
}

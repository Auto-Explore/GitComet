use super::*;
use crate::store::reducer::normalize_repo_path;
use gitcomet_core::domain::{Submodule, SubmoduleStatus};

fn listed_worktrees() -> AppState {
    let mut state = interleaved_worktrees();
    for parent in [0, 2] {
        let repo = &mut state.repos[parent];
        repo.set_spec(RepoSpec {
            workdir: normalize_repo_path(repo.spec.workdir.clone()),
        });
        repo.set_open(Loadable::Ready(()));
    }
    state
}

fn listed_submodule(path: &str) -> Submodule {
    Submodule {
        path: path.into(),
        recorded_head: CommitId("abc".into()),
        checked_out_head: Some(CommitId("def".into())),
        status: SubmoduleStatus::HeadMismatch,
        branch: None,
        url: None,
        nested: false,
        sync: None,
    }
}

#[test]
fn opening_a_listed_checkout_places_it_next_to_its_parent_before_the_backend_is_ready() {
    let mut state = listed_worktrees();
    for parent in [0, 2] {
        state.repos[parent].set_submodules(Loadable::Ready(vec![listed_submodule("modules/lib")]));
    }
    let path = normalize_repo_path("feature/modules/lib".into());
    tab_action(&mut state, Msg::OpenRepo(path.clone()));
    assert_eq!(state.active_repo, Some(RepoId(6)));
    let child = &state.repos[5];
    assert!(child.open.is_loading());
    assert!(child.is_submodule());
    assert_eq!(
        child.superprojects.as_ref(),
        [state.repos[2].spec.workdir.clone()]
    );
    let lifetime = child.lifetime_id();
    assert_eq!(state.repo_tab_order(), [1, 3, 6, 5, 2, 4].map(RepoId));
    tab_action(
        &mut state,
        Msg::RepoTabs(RepoTabsMsg::Locations(vec![RepoTabLocation {
            lifetime,
            workdir: path,
            superprojects: Some(Arc::default()),
            common_dir: None,
            branch: None,
        }])),
    );
    assert!(!state.repos[5].is_submodule());
    assert_eq!(state.repo_tab_order(), [1, 3, 5, 2, 4, 6].map(RepoId));
}

#[test]
fn nested_listings_keep_the_nearest_parent_first_even_if_the_outer_tab_opened_first() {
    let mut state = listed_worktrees();
    let parent = &mut state.repos[2];
    let root = parent.spec.workdir.clone();
    parent.set_submodules(Loadable::Ready(vec![
        listed_submodule("lib"),
        listed_submodule("lib/widgets"),
        listed_submodule("other"),
    ]));
    for (repo, name) in state.repos[3..].iter_mut().zip(["lib", "other"]) {
        repo.set_spec(RepoSpec {
            workdir: root.join(name),
        });
        repo.set_open(Loadable::Ready(()));
        repo.superprojects = [root.clone()].into();
    }
    for loaded in [true, false] {
        let mut state = state.clone();
        if loaded {
            state.repos[3].set_submodules(Loadable::Ready(vec![listed_submodule("widgets")]));
        }
        tab_action(&mut state, Msg::OpenRepo(root.join("lib/widgets")));
        assert_eq!(
            state.repos[5].superprojects.as_ref(),
            [root.join("lib"), root.clone()]
        );
        assert_eq!(state.repo_tab_order(), [1, 3, 4, 6, 5, 2].map(RepoId));
        tab_action(&mut state, Msg::CloseRepo { repo_id: RepoId(4) });
        assert_eq!(state.repo_tab_order(), [1, 3, 5, 6, 2].map(RepoId));
    }
}

#[test]
fn opening_a_folder_needs_a_loaded_exact_gitlink_before_attaching_it() {
    let mut state = listed_worktrees();
    let parent = &mut state.repos[2];
    let mut unloaded = listed_submodule("unloaded");
    unloaded.checked_out_head = None;
    unloaded.status = SubmoduleStatus::NotInitialized;
    parent.set_submodules(Loadable::Ready(vec![listed_submodule("lib"), unloaded]));
    for path in ["feature/other/lib", "feature/lib/other", "feature/unloaded"] {
        let mut copy = state.clone();
        tab_action(&mut copy, Msg::OpenRepo(path.into()));
        assert!(!copy.repos[5].is_submodule());
    }
    let mut provisional = state.clone();
    tab_action(
        &mut provisional,
        Msg::OpenRepoFromExternalDrop("feature/lib".into()),
    );
    assert!(provisional.repos[5].superprojects.is_empty());
    state.repos[2].set_backend_parked_for_test(true);
    tab_action(&mut state, Msg::OpenRepo("feature/lib".into()));
    assert!(!state.repos[5].is_submodule());
}

fn nested_checkouts() -> AppState {
    let mut state = interleaved_worktrees();
    for (id, path, parents) in [
        (6, "project/lib", vec!["project"]),
        (7, "feature/lib", vec!["feature"]),
        (8, "feature/lib/dep", vec!["feature/lib", "feature"]),
        (9, "feature/ui", vec!["feature"]),
        (10, "other/unrelated", vec![]),
    ] {
        let mut repo = RepoState::new_opening(
            RepoId(id),
            RepoSpec {
                workdir: path.into(),
            },
        );
        repo.superprojects = parents.into_iter().map(PathBuf::from).collect();
        if id == 7 || id == 8 {
            state.repos.insert(0, repo);
        } else {
            state.repos.push(repo);
        }
    }
    state.active_repo = Some(RepoId(8));
    state
}

#[test]
fn submodule_tabs_follow_their_own_checkout_including_after_a_child_first_restore() {
    let mut state = nested_checkouts();
    let saved = session::snapshot_repos_from_state(&state);
    assert_eq!(
        state.repo_tab_order(),
        [1, 6, 3, 7, 8, 9, 5, 2, 4, 10].map(RepoId)
    );
    state.repo_tab_mode = RepoTabMode::Flat;
    assert_eq!(
        state.repo_tab_order(),
        [8, 7, 1, 2, 3, 4, 5, 6, 9, 10].map(RepoId)
    );
    assert_eq!(session::snapshot_repos_from_state(&state), saved);
    assert!(state.repos[0].is_submodule());
    assert!(!state.repos.last().unwrap().is_submodule());
    let moved = tab_action(
        &mut state,
        RepoTabSource::Standalone(RepoId(9)).reorder_before(Some(RepoId(7))),
    );
    assert_eq!(moved.len(), 1);
    assert_eq!(
        state.repo_tab_order(),
        [8, 9, 7, 1, 2, 3, 4, 5, 6, 10].map(RepoId)
    );
    state.repo_tab_mode = RepoTabMode::Grouped;
    assert_eq!(
        state.repo_tab_order(),
        [1, 6, 3, 9, 7, 8, 5, 2, 4, 10].map(RepoId)
    );
}

#[test]
fn closing_or_moving_a_parent_keeps_descendants_with_the_nearest_open_ancestor() {
    for msg in [
        Msg::CloseRepo { repo_id: RepoId(7) },
        Msg::MoveRepoOut { repo_id: RepoId(7) },
    ] {
        let mut state = nested_checkouts();
        let parent = state.repos[1].clone();
        tab_action(&mut state, msg);
        assert_eq!(state.active_repo, Some(RepoId(8)));
        assert_eq!(
            state.repo_tab_order(),
            [1, 6, 3, 8, 9, 5, 2, 4, 10].map(RepoId)
        );
        assert!(state.repos[0].is_submodule());
        state.repos.insert(1, parent);
        assert_eq!(
            state.repo_tab_order(),
            [1, 6, 3, 7, 8, 9, 5, 2, 4, 10].map(RepoId)
        );
        tab_action(&mut state, Msg::CloseRepo { repo_id: RepoId(3) });
        assert_eq!(
            state.repo_tab_order(),
            [7, 8, 1, 6, 5, 2, 4, 9, 10].map(RepoId)
        );
        assert!(state.repos[1].is_submodule());
    }
}

#[test]
fn a_single_worktree_and_its_submodule_have_no_group_header() {
    let mut state = nested_checkouts();
    state
        .repos
        .retain(|repo| matches!(repo.id.0, 3 | 7 | 8 | 9));
    {
        let groups = state.repo_tab_groups();
        assert_eq!(groups.len(), 1);
        assert!(groups[0].common_dir().is_none());
    }
    assert_eq!(state.repo_tab_order(), [3, 7, 8, 9].map(RepoId));
    let moved = tab_action(
        &mut state,
        RepoTabSource::Submodule {
            repo_id: RepoId(9),
            parent_id: RepoId(3),
        }
        .reorder_before(Some(RepoId(7))),
    );
    assert_eq!(moved.len(), 1);
    assert_eq!(state.repo_tab_order(), [3, 9, 7, 8].map(RepoId));
}

#[test]
fn dragging_a_tab_moves_its_descendants_and_only_reorders_siblings() {
    for (source, before, expected) in [
        (
            RepoTabSource::Group(RepoId(1)),
            None,
            [2, 4, 10, 1, 6, 3, 7, 8, 9, 5],
        ),
        (
            RepoTabSource::Worktree(RepoId(3)),
            Some(1),
            [3, 7, 8, 9, 1, 6, 5, 2, 4, 10],
        ),
        (
            RepoTabSource::Submodule {
                repo_id: RepoId(7),
                parent_id: RepoId(3),
            },
            None,
            [1, 6, 3, 9, 7, 8, 5, 2, 4, 10],
        ),
    ] {
        let mut state = nested_checkouts();
        let effects = tab_action(&mut state, source.reorder_before(before.map(RepoId)));
        assert!(matches!(
            effects.as_slice(),
            [Effect::Persistence(
                PersistenceEffect::PersistSession { .. }
            )]
        ));
        assert_eq!(state.repo_tab_order(), expected.map(RepoId));
        state.repo_tab_mode = RepoTabMode::Flat;
        assert_eq!(state.repo_tab_order(), expected.map(RepoId));
        assert_eq!(state.active_repo, Some(RepoId(8)));
    }
}

#[test]
fn duplicate_parent_paths_do_not_trade_children_when_dragged() {
    let mut state = nested_checkouts();
    let mut duplicate = RepoState::new_opening(
        RepoId(11),
        RepoSpec {
            workdir: "feature".into(),
        },
    );
    duplicate.common_dir = Some(Arc::from(Path::new("project/.git")));
    state.repos.push(duplicate);
    assert_eq!(
        state.repo_tab_order(),
        [1, 6, 3, 7, 8, 9, 5, 11, 2, 4, 10].map(RepoId)
    );
    let source = RepoTabSource::Worktree(RepoId(3));
    tab_action(&mut state, source.reorder_before(None));
    assert_eq!(
        state.repo_tab_order(),
        [1, 6, 5, 11, 3, 7, 8, 9, 2, 4, 10].map(RepoId)
    );
    tab_action(&mut state, source.reorder_before(Some(RepoId(1))));
    assert_eq!(
        state.repo_tab_order(),
        [3, 7, 8, 9, 1, 6, 5, 11, 2, 4, 10].map(RepoId)
    );
}

#[test]
fn stale_and_cross_parent_drags_leave_the_session_alone() {
    let mut state = nested_checkouts();
    let saved = session::snapshot_repos_from_state(&state);
    for (child, parent, target) in [
        (7, 1, 9),
        (7, 3, 6),
        (8, 7, 9),
        (7, 3, 8),
        (9, 3, 5),
        (7, 3, 9),
    ] {
        let source = RepoTabSource::Submodule {
            repo_id: RepoId(child),
            parent_id: RepoId(parent),
        };
        assert!(tab_action(&mut state, source.reorder_before(Some(RepoId(target)))).is_empty());
    }
    assert_eq!(session::snapshot_repos_from_state(&state), saved);
}

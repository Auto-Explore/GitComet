use super::*;
use crate::model::{Loadable, RepoState};
use crate::msg::{PersistenceEffect, StatusEffect};
use gitcomet_core::domain::RepoSpec;
use gitcomet_core::domain::{DiffArea, DiffTarget, RepoStatus};
use std::path::PathBuf;
use std::sync::Arc;

#[test]
fn set_active_repo_sync_uses_reducer_path() {
    let mut state = AppState::test_default();

    let mut repo1 = RepoState::new_opening(
        RepoId(1),
        RepoSpec {
            workdir: PathBuf::from("/tmp/bench-repo-1"),
        },
    );
    repo1.open = Loadable::Ready(());

    let mut repo2 = RepoState::new_opening(
        RepoId(2),
        RepoSpec {
            workdir: PathBuf::from("/tmp/bench-repo-2"),
        },
    );
    repo2.open = Loadable::Ready(());

    state.repos.push(repo1);
    state.repos.push(repo2);
    state.active_repo = Some(RepoId(1));

    with_set_active_repo_sync(&mut state, RepoId(2), |_state, effects| {
        assert!(
            effects.iter().any(|effect| matches!(
                effect,
                Effect::Status(StatusEffect::LoadStatus { repo_id }) if *repo_id == RepoId(2)
            )),
            "expected reducer refresh effects for the target repo"
        );
    });
    assert_eq!(state.active_repo, Some(RepoId(2)));
}

#[test]
fn reorder_repo_tabs_sync_uses_reducer_path() {
    let mut state = AppState::test_default();

    let mut repo1 = RepoState::new_opening(
        RepoId(1),
        RepoSpec {
            workdir: PathBuf::from("/tmp/bench-repo-tab-1"),
        },
    );
    repo1.open = Loadable::Ready(());

    let mut repo2 = RepoState::new_opening(
        RepoId(2),
        RepoSpec {
            workdir: PathBuf::from("/tmp/bench-repo-tab-2"),
        },
    );
    repo2.open = Loadable::Ready(());

    state.repos.push(repo1);
    state.repos.push(repo2);
    state.active_repo = Some(RepoId(1));

    with_reorder_repo_tabs_sync(&mut state, RepoId(1), None, |_state, effects| {
        assert!(matches!(
            effects,
            [Effect::Persistence(PersistenceEffect::PersistSession {
                repo_id: Some(RepoId(1)),
                action: "reordering repository tabs",
                ..
            })]
        ));
    });
    assert_eq!(state.repos[0].id, RepoId(2));
    assert_eq!(state.repos[1].id, RepoId(1));
}

#[test]
fn select_diff_sync_uses_inline_reducer_path() {
    let mut state = AppState::test_default();

    let mut repo = RepoState::new_opening(
        RepoId(1),
        RepoSpec {
            workdir: PathBuf::from("/tmp/bench-repo-select"),
        },
    );
    repo.open = Loadable::Ready(());
    repo.status = Loadable::Ready(Arc::new(RepoStatus::default()));
    state.repos.push(repo);
    state.active_repo = Some(RepoId(1));

    let target = DiffTarget::working_tree(PathBuf::from("src/lib.rs"), DiffArea::Staged);

    with_select_diff_sync(&mut state, RepoId(1), target.clone(), |state, effects| {
        assert!(matches!(
            effects,
            [Effect::LoadSelectedDiff {
                repo_id: RepoId(1),
                load_patch_diff: true,
                load_file_text: true,
                load_file_image: false,
                preview_text_side: None,
                load_submodule_summary: false,
            }]
        ));
        assert_eq!(state.repos[0].diff_state.diff_target, Some(target.clone()));
        assert!(state.repos[0].diff_state.diff.is_loading());
        assert!(state.repos[0].diff_state.diff_file.is_loading());
    });
}

#[test]
fn stage_path_sync_uses_inline_reducer_path() {
    let mut state = AppState::test_default();

    let mut repo = RepoState::new_opening(
        RepoId(1),
        RepoSpec {
            workdir: PathBuf::from("/tmp/bench-repo-stage"),
        },
    );
    repo.open = Loadable::Ready(());
    state.repos.push(repo);
    state.active_repo = Some(RepoId(1));

    let path = PathBuf::from("src/lib.rs");
    with_stage_path_sync(&mut state, RepoId(1), path.clone(), |state, effects| {
        assert!(matches!(
            effects,
            [Effect::Stage { repo_id: RepoId(1), request: crate::msg::StageRequest { selection: crate::msg::StageSelection::Path(effect_path), guard: None } }]
                if effect_path == &path
        ));
        assert_eq!(state.repos[0].ops_rev, 1);
        assert_eq!(state.repos[0].local_actions_in_flight, 1);
    });
}

#[test]
fn stage_paths_sync_uses_inline_reducer_path() {
    let mut state = AppState::test_default();

    let mut repo = RepoState::new_opening(
        RepoId(1),
        RepoSpec {
            workdir: PathBuf::from("/tmp/bench-repo-stage-batch"),
        },
    );
    repo.open = Loadable::Ready(());
    state.repos.push(repo);
    state.active_repo = Some(RepoId(1));

    let paths = RepoPathList::from(vec![
        PathBuf::from("src/lib.rs"),
        PathBuf::from("src/main.rs"),
    ]);
    with_stage_paths_sync(&mut state, RepoId(1), paths.clone(), |state, effects| {
        assert!(matches!(
            effects,
            [Effect::Stage {
                repo_id: RepoId(1),
                request: crate::msg::StageRequest {selection: crate::msg::StageSelection::Paths(effect_paths), guard: None}
            }] if effect_paths == &paths
        ));
        assert_eq!(state.repos[0].ops_rev, 1);
        assert_eq!(state.repos[0].local_actions_in_flight, 1);
    });
}

#[test]
fn unstage_path_sync_uses_inline_reducer_path() {
    let mut state = AppState::test_default();

    let mut repo = RepoState::new_opening(
        RepoId(1),
        RepoSpec {
            workdir: PathBuf::from("/tmp/bench-repo-unstage"),
        },
    );
    repo.open = Loadable::Ready(());
    state.repos.push(repo);
    state.active_repo = Some(RepoId(1));

    let path = PathBuf::from("src/lib.rs");
    with_unstage_path_sync(&mut state, RepoId(1), path.clone(), |state, effects| {
        assert!(matches!(
            effects,
            [Effect::UnstagePath { repo_id: RepoId(1), path: effect_path }]
                if effect_path == &path
        ));
        assert_eq!(state.repos[0].ops_rev, 1);
        assert_eq!(state.repos[0].local_actions_in_flight, 1);
    });
}

#[test]
fn unstage_paths_sync_uses_inline_reducer_path() {
    let mut state = AppState::test_default();

    let mut repo = RepoState::new_opening(
        RepoId(1),
        RepoSpec {
            workdir: PathBuf::from("/tmp/bench-repo-unstage-batch"),
        },
    );
    repo.open = Loadable::Ready(());
    state.repos.push(repo);
    state.active_repo = Some(RepoId(1));

    let paths = RepoPathList::from(vec![
        PathBuf::from("src/lib.rs"),
        PathBuf::from("src/main.rs"),
    ]);
    with_unstage_paths_sync(&mut state, RepoId(1), paths.clone(), |state, effects| {
        assert!(matches!(
            effects,
            [Effect::UnstagePaths {
                repo_id: RepoId(1),
                paths: effect_paths
            }] if effect_paths == &paths
        ));
        assert_eq!(state.repos[0].ops_rev, 1);
        assert_eq!(state.repos[0].local_actions_in_flight, 1);
    });
}

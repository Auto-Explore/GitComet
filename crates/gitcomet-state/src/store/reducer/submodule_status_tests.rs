//! A status refresh fills the submodule rows' inner changes from itself and
//! re-reads the list only when a first-level checkout moved.
use super::*;
use crate::model::RepoState;
use gitcomet_core::domain::{
    CommitId, FileStatus, FileStatusKind, RepoSpec, RepoStatus, Submodule, SubmoduleChanges,
    SubmoduleDrift, SubmoduleStatus, SubmoduleSync,
};
use gitcomet_core::error::{Error, ErrorKind};
use std::path::PathBuf;

fn state() -> (AppState, RepoId) {
    let id = RepoId(1);
    let mut repo = RepoState::new_opening(
        id,
        RepoSpec {
            workdir: PathBuf::from("/w/app"),
        },
    );
    repo.set_submodules(Loadable::Ready(vec![Submodule {
        path: PathBuf::from("vendor/lib"),
        recorded_head: CommitId("a".into()),
        checked_out_head: Some(CommitId("a".into())),
        status: SubmoduleStatus::UpToDate,
        branch: None,
        url: None,
        nested: false,
        sync: Some(SubmoduleSync {
            drift: Some(SubmoduleDrift::default()),
            has_inner_changes: false,
        }),
    }]));
    let mut state = AppState::test_default();
    state.repos.push(repo);
    (state, id)
}

fn entry(path: &str, submodule: Option<SubmoduleChanges>) -> FileStatus {
    FileStatus {
        path: PathBuf::from(path),
        kind: FileStatusKind::Modified,
        conflict: None,
        submodule,
    }
}

fn status(unstaged: Vec<FileStatus>) -> RepoStatus {
    RepoStatus {
        staged: Arc::new(Vec::new()),
        unstaged: Arc::new(unstaged),
    }
}

fn changes(commit_changed: bool, tracked_changes: bool) -> Option<SubmoduleChanges> {
    Some(SubmoduleChanges {
        commit_changed,
        tracked_changes,
        untracked: false,
    })
}

fn loads_submodules(effects: &[Effect]) -> bool {
    effects
        .iter()
        .any(|effect| matches!(effect, Effect::LoadSubmodules { .. }))
}

fn has_inner_changes(state: &AppState) -> bool {
    state.repos[0].submodules.ready().unwrap()[0]
        .sync
        .unwrap()
        .has_inner_changes
}

fn load(state: &mut AppState, id: RepoId, result: Result<RepoStatus, Error>) -> Vec<Effect> {
    let inputs = super::test_inputs::clock();
    let effects = effects::status_loaded(&inputs, state, id, result);
    state.repos[0].loads_in_flight = Default::default();
    effects
}

#[test]
fn changes_inside_come_from_the_status_without_a_list_read() {
    let (mut state, id) = state();
    let rev = state.repos[0].submodules_rev;

    let effects = load(
        &mut state,
        id,
        Ok(status(vec![entry("vendor/lib", changes(false, true))])),
    );
    assert!(has_inner_changes(&state));
    assert!(!loads_submodules(&effects), "nothing moved");
    assert_ne!(state.repos[0].submodules_rev, rev);

    let rev = state.repos[0].submodules_rev;
    load(
        &mut state,
        id,
        Ok(status(vec![entry("vendor/lib", changes(false, true))])),
    );
    assert_eq!(state.repos[0].submodules_rev, rev, "unchanged rows stay");

    let untracked_only = SubmoduleChanges {
        untracked: true,
        ..SubmoduleChanges::default()
    };
    load(
        &mut state,
        id,
        Ok(status(vec![entry("vendor/lib", Some(untracked_only))])),
    );
    assert!(
        !has_inner_changes(&state),
        "untracked files alone are not changes a commit or stash would take"
    );
}

#[test]
fn a_moved_checkout_or_one_just_moved_back_re_reads_the_list() {
    let (mut state, id) = state();
    let effects = load(&mut state, id, Ok(status(vec![entry("README.md", None)])));
    assert!(!loads_submodules(&effects), "no submodule in the status");

    let effects = load(
        &mut state,
        id,
        Ok(status(vec![entry("vendor/lib", changes(true, false))])),
    );
    assert!(loads_submodules(&effects), "a checkout that moved");

    let effects = load(&mut state, id, Ok(status(vec![])));
    assert!(loads_submodules(&effects), "a checkout back in sync");

    let effects = load(&mut state, id, Ok(status(vec![entry("vendor/lib", None)])));
    assert!(loads_submodules(&effects), "changes Git did not say");

    let effects = load(
        &mut state,
        id,
        Err(Error::new(ErrorKind::Backend("status failed".into()))),
    );
    assert!(!loads_submodules(&effects), "a failed status reads nothing");
}

#[test]
fn the_worktree_lane_alone_refreshes_the_facts_too() {
    let (mut state, id) = state();
    let effects = effects::worktree_status_loaded(
        &super::test_inputs::clock(),
        &mut state,
        id,
        Ok(vec![entry("vendor/lib", changes(true, true))]),
    );
    assert!(loads_submodules(&effects));
    assert!(has_inner_changes(&state));
}

#[test]
fn a_conflicted_or_unloaded_submodule_does_not_re_read_the_list() {
    let (mut state, id) = state();
    let conflicted = FileStatus {
        kind: FileStatusKind::Conflicted,
        ..entry("vendor/lib", None)
    };
    let effects = load(&mut state, id, Ok(status(vec![conflicted])));
    assert!(!loads_submodules(&effects), "a conflict has no drift");
    // The status before this one listed nothing either.
    let effects = load(&mut state, id, Ok(status(vec![])));
    assert!(!loads_submodules(&effects));

    let listed = state.repos[0].submodules.ready().unwrap()[0].clone();
    state.repos[0].set_submodules(Loadable::Ready(vec![Submodule {
        checked_out_head: None,
        status: SubmoduleStatus::NotInitialized,
        sync: None,
        ..listed
    }]));
    let effects = load(
        &mut state,
        id,
        Ok(status(vec![entry("vendor/lib", changes(true, false))])),
    );
    assert!(
        !loads_submodules(&effects),
        "nothing is checked out to count"
    );
}

#[test]
fn a_list_that_failed_to_load_is_not_re_read_by_a_status() {
    let (mut state, id) = state();
    state.repos[0].set_submodules(Loadable::Error("list failed".into()));
    let effects = load(
        &mut state,
        id,
        Ok(status(vec![entry("vendor/lib", changes(true, false))])),
    );
    assert!(!loads_submodules(&effects));
}

#[test]
fn a_loaded_list_takes_the_inner_changes_of_the_status_shown() {
    let (mut state, id) = state();
    load(
        &mut state,
        id,
        Ok(status(vec![entry("vendor/lib", changes(true, true))])),
    );
    let listed = state.repos[0].submodules.ready().unwrap()[0].clone();
    let fresh = Submodule {
        sync: Some(SubmoduleSync {
            drift: Some(SubmoduleDrift {
                ahead: 1,
                behind: 0,
            }),
            has_inner_changes: false,
        }),
        ..listed
    };
    effects::submodules_loaded(
        &super::test_inputs::clock(),
        &mut state,
        id,
        Ok(vec![fresh]),
    );
    assert!(has_inner_changes(&state));
}

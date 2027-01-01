use super::*;
use crate::model::{AppState, RepoState};
use crate::store::repository_runtime::RepositoryRuntimes;
use gitcomet_core::domain::{CommitId, DiffArea, DiffTarget, RepoSpec};
use gitcomet_core::process::{GitExecutableAvailability, GitExecutablePreference, GitRuntimeState};
use std::path::{Path, PathBuf};
use std::sync::atomic::AtomicU64;

fn available_state_with_repo(repo_id: RepoId) -> AppState {
    let mut state = AppState {
        git_runtime: GitRuntimeState {
            preference: GitExecutablePreference::SystemPath,
            availability: GitExecutableAvailability::Available {
                version_output: "git version 2.0.0".to_string(),
            },
        },
        ..Default::default()
    };
    state.repos.push(RepoState::new_opening(
        repo_id,
        RepoSpec {
            workdir: std::path::PathBuf::from("/tmp/repo"),
        },
    ));
    state.active_repo = Some(repo_id);
    state
}

fn dispatch(state: &mut AppState, msg: Msg) {
    let mut repos: RepositoryRuntimes = Default::default();
    let id_alloc = AtomicU64::new(99);
    let _ = reduce(&mut repos, &id_alloc, state, msg);
}

fn repo(state: &AppState, repo_id: RepoId) -> &RepoState {
    state.repos.iter().find(|r| r.id == repo_id).unwrap()
}

#[test]
fn move_over_a_preview_keeps_only_the_source_identity_even_after_the_local_broadcast() {
    use gitcomet_core::{
        domain::FileSource,
        filesystem::{OperationId, OperationResult, PathChange},
    };
    let id = RepoId(1);
    for local in [false, true] {
        let mut state = available_state_with_repo(id);
        let root = state.repos[0].spec.workdir.clone();
        let open = |state: &mut AppState, path: &str| {
            dispatch(
                state,
                Msg::OpenFileContent {
                    repo_id: id,
                    source: FileSource::WorkingDirectory,
                    path: path.into(),
                },
            );
            state.repos[0].navigation.history_entry().unwrap()
        };
        let destination = open(&mut state, "destination");
        let source = open(&mut state, "source");
        let changes = vec![PathChange {
            old: Some(root.join("source")),
            new: Some(root.join("destination")),
        }];
        let delayed = OperationId::allocate();
        let operation = OperationId::allocate();
        if local {
            dispatch(
                &mut state,
                Msg::FilesystemFinished(OperationResult {
                    id: operation,
                    items: Vec::new(),
                    changes: changes.clone(),
                    journal: None,
                    saved_version: None,
                    moved_versions: Default::default(),
                    undo_available: true,
                    redo_available: false,
                }),
            );
            dispatch(
                &mut state,
                Msg::AcknowledgeFilesystemResults(vec![operation]),
            );
            assert!(
                state
                    .filesystem
                    .awaiting_path_broadcast
                    .contains(&operation)
            );
        }
        let notify = |operation| Msg::FilesystemPathsChanged {
            operation,
            journal: None,
            changes: changes.clone(),
        };
        dispatch(&mut state, notify(operation));
        dispatch(&mut state, notify(operation));
        let history = &state.repos[0].navigation.main_history;
        assert!(history.get(destination).is_none());
        assert_eq!(
            history.get(source).unwrap().diff_target,
            Some(DiffTarget::working_tree(
                "destination".into(),
                DiffArea::Unstaged
            ))
        );
        assert_eq!(history.current_id(), Some(source));

        let replacement = open(&mut state, "source");
        dispatch(&mut state, notify(operation));
        assert_eq!(state.repos[0].open_file_path(), Some(Path::new("source")));
        dispatch(&mut state, notify(delayed));
        assert_eq!(
            state.repos[0].open_file_path(),
            Some(Path::new("destination"))
        );
        let history = &state.repos[0].navigation.main_history;
        assert!(history.get(source).is_none());
        assert_eq!(history.current_id(), Some(replacement));
        assert!(history.get(replacement).is_some());
        assert!(state.filesystem.awaiting_path_broadcast.is_empty());
    }
}

#[test]
fn directory_move_preserves_the_index_path_for_a_deletion_and_retires_removed_untracked_files() {
    use gitcomet_core::domain::{FileStatus, FileStatusKind, RepoStatus};
    use gitcomet_core::filesystem::PathChange;
    let id = RepoId(1);
    let mut state = available_state_with_repo(id);
    let root = state.repos[0].spec.workdir.clone();
    let path = PathBuf::from("folder/file");
    let other = PathBuf::from("folder/other");
    let status = |first, second| {
        Loadable::Ready(Arc::new(RepoStatus {
            unstaged: Arc::new(vec![
                FileStatus {
                    path: path.clone(),
                    kind: first,
                    conflict: None,
                    submodule: None,
                },
                FileStatus {
                    path: other.clone(),
                    kind: second,
                    conflict: None,
                    submodule: None,
                },
            ]),
            ..Default::default()
        }))
    };
    let select = |path| Msg::SelectDiff {
        repo_id: id,
        target: DiffTarget::working_tree(path, DiffArea::Unstaged),
    };
    state.repos[0].set_status(status(FileStatusKind::Modified, FileStatusKind::Modified));
    dispatch(&mut state, select(path.clone()));
    let modified = state.repos[0].navigation.history_entry().unwrap();
    state.repos[0].set_status(status(FileStatusKind::Untracked, FileStatusKind::Modified));
    dispatch(&mut state, select(path.clone()));
    let untracked = state.repos[0].navigation.history_entry().unwrap();
    assert_ne!(modified, untracked);
    dispatch(&mut state, select(other.clone()));
    let modified = state.repos[0].navigation.history_entry().unwrap();
    state.repos[0].set_status(status(FileStatusKind::Untracked, FileStatusKind::Deleted));
    dispatch(&mut state, select(other.clone()));
    let deleted = state.repos[0].navigation.history_entry().unwrap();
    assert_ne!(modified, deleted);
    state.repos[0].set_status(Loadable::NotLoaded);
    dispatch(
        &mut state,
        Msg::FilesystemPathsChanged {
            operation: gitcomet_core::filesystem::OperationId::allocate(),
            journal: None,
            changes: vec![PathChange {
                old: Some(root.join("folder")),
                new: Some(root.join("moved")),
            }],
        },
    );
    let new_path = PathBuf::from("moved/file");
    let history = &state.repos[0].navigation.main_history;
    assert_eq!(
        history.get(untracked).unwrap().diff_target,
        Some(DiffTarget::working_tree(
            new_path.clone(),
            DiffArea::Unstaged
        ))
    );
    assert_eq!(
        history.get(deleted).unwrap().diff_target,
        Some(DiffTarget::working_tree(other.clone(), DiffArea::Unstaged))
    );
    assert_eq!(
        state.repos[0].diff_state.diff_target,
        Some(DiffTarget::working_tree(other, DiffArea::Unstaged))
    );
    dispatch(
        &mut state,
        Msg::FilesystemPathsChanged {
            operation: gitcomet_core::filesystem::OperationId::allocate(),
            journal: None,
            changes: vec![PathChange {
                old: Some(root.join(new_path)),
                new: None,
            }],
        },
    );
    assert!(
        state.repos[0]
            .navigation
            .main_history
            .get(untracked)
            .is_none()
    );
    assert!(
        state.repos[0]
            .navigation
            .main_history
            .get(deleted)
            .is_some()
    );
}

#[test]
fn leaving_a_removed_editor_does_not_restore_its_missing_file_to_viewer_history() {
    use gitcomet_core::{domain::FileSource, filesystem::PathChange};
    let id = RepoId(1);
    let mut state = available_state_with_repo(id);
    let root = state.repos[0].spec.workdir.clone();
    let open = |path: &str| Msg::OpenFileContent {
        repo_id: id,
        source: FileSource::WorkingDirectory,
        path: path.into(),
    };
    dispatch(&mut state, open("keep"));
    dispatch(&mut state, open("removed"));
    dispatch(
        &mut state,
        Msg::OpenFileEditor {
            repo_id: id,
            path: "removed".into(),
        },
    );
    dispatch(
        &mut state,
        Msg::FilesystemPathsChanged {
            operation: gitcomet_core::filesystem::OperationId::allocate(),
            journal: None,
            changes: vec![PathChange {
                old: Some(root.join("removed")),
                new: None,
            }],
        },
    );
    dispatch(
        &mut state,
        Msg::RememberDocumentInRepository {
            repo_id: id,
            path: "remembered".into(),
        },
    );
    dispatch(&mut state, Msg::ExitDiffEditMode { repo_id: id });
    dispatch(&mut state, open("next"));
    dispatch(&mut state, Msg::ViewerNavBack { repo_id: id });
    assert_eq!(
        state.repos[0].open_file_path(),
        Some(Path::new("remembered"))
    );
}

#[test]
fn reopening_a_recreated_file_in_an_inactive_tab_records_a_new_identity() {
    use gitcomet_core::{
        domain::FileSource,
        filesystem::{OperationId, OperationResult, PathChange},
    };
    let (a, b) = (RepoId(1), RepoId(2));
    let mut state = available_state_with_repo(a);
    state.repos.push(RepoState::new_opening(
        b,
        RepoSpec {
            workdir: "/other".into(),
        },
    ));
    let root = state.repos[0].spec.workdir.clone();
    let file = || Msg::OpenFileContent {
        repo_id: a,
        source: FileSource::WorkingDirectory,
        path: "name".into(),
    };
    dispatch(&mut state, file());
    let old = state.repos[0].navigation.history_entry().unwrap();
    dispatch(&mut state, Msg::SetActiveRepo { repo_id: b });
    let deletion = vec![PathChange {
        old: Some(root.join("name")),
        new: None,
    }];
    let op = OperationId::allocate();
    dispatch(
        &mut state,
        Msg::FilesystemFinished(OperationResult {
            id: op,
            items: Vec::new(),
            changes: deletion.clone(),
            journal: None,
            saved_version: None,
            moved_versions: Default::default(),
            undo_available: true,
            redo_available: false,
        }),
    );
    dispatch(
        &mut state,
        Msg::FilesystemPathsChanged {
            operation: gitcomet_core::filesystem::OperationId::allocate(),
            journal: None,
            changes: vec![PathChange {
                old: None,
                new: Some(root.join("name")),
            }],
        },
    );
    let before = state.nav_visit_seq;
    dispatch(&mut state, file());
    dispatch(&mut state, Msg::AcknowledgeFilesystemResults(vec![op]));
    let repeat = || Msg::FilesystemPathsChanged {
        operation: op,
        journal: None,
        changes: deletion.clone(),
    };
    dispatch(&mut state, repeat());
    dispatch(&mut state, repeat());
    assert!(state.filesystem.awaiting_path_broadcast.is_empty());
    assert_eq!(state.nav_visit_seq, before);
    dispatch(&mut state, Msg::SetActiveRepo { repo_id: a });
    let history = &state.repos[0].navigation.main_history;
    let new = history.current_id().unwrap();
    assert_ne!(old, new);
    assert!(history.get(new).is_some());
    assert!(history.get(old).is_none());
}

#[test]
fn repo_watch_degraded_pushes_warning_notification() {
    let mut state = AppState::default();
    dispatch(
        &mut state,
        Msg::RepoWatchReport {
            repo_id: RepoId(1),
            report: crate::msg::WatchReport::Degraded(crate::msg::WatchWarning::Partial(
                crate::msg::RepoWatchDegradedReason::TooManyFolders { dir_count: 9000 },
            )),
        },
    );
    assert_eq!(state.notifications.len(), 1);
    let note = &state.notifications[0];
    assert_eq!(note.kind, crate::model::AppNotificationKind::Warning);
    assert!(
        note.message.contains("9000"),
        "warning should mention the folder count: {}",
        note.message
    );

    // A partial watch failure surfaces a (distinct) warning too — not just the stderr log.
    dispatch(
        &mut state,
        Msg::RepoWatchReport {
            repo_id: RepoId(1),
            report: crate::msg::WatchReport::Degraded(crate::msg::WatchWarning::Partial(
                crate::msg::RepoWatchDegradedReason::WatchLimitReached { unwatched_dirs: 42 },
            )),
        },
    );
    assert_eq!(state.notifications.len(), 2);
    let note = &state.notifications[1];
    assert_eq!(note.kind, crate::model::AppNotificationKind::Warning);
    assert!(
        note.message.contains("42"),
        "partial-watch warning should mention the unwatched count: {}",
        note.message
    );
}

/// A linked-worktree row is a third kind of history selection, and selecting
/// one clears the commit selection. Left out of the navigation machinery it
/// read as "the view went back to the log": the entry for the commit the user
/// came from was overwritten in place, so Back skipped it, and no snapshot
/// could reproduce the worktree row on the way forward.
#[test]
fn selecting_a_worktree_row_is_a_navigation_step_of_its_own() {
    let repo_id = RepoId(1);
    let mut state = available_state_with_repo(repo_id);
    let commit = CommitId("abc".into());
    let worktree = std::path::PathBuf::from("/tmp/wt/a");

    dispatch(
        &mut state,
        Msg::SelectCommit {
            request_id: None,
            repo_id,
            commit_id: commit.clone(),
        },
    );
    dispatch(
        &mut state,
        Msg::SelectWorktreeUncommitted {
            request_id: None,
            repo_id,
            path: worktree.clone(),
        },
    );
    assert_eq!(
        repo(&state, repo_id).history_state.selected_commit,
        None,
        "the worktree row displaces the commit selection"
    );

    test_support::global_nav_step(&mut state, repo_id, crate::model::ViewNavDir::Back);
    assert_eq!(
        repo(&state, repo_id).history_state.selected_commit.as_ref(),
        Some(&commit),
        "back must return to the commit the worktree row was selected from"
    );
    assert_eq!(repo(&state, repo_id).history_state.worktree_selection, None);

    test_support::global_nav_step(&mut state, repo_id, crate::model::ViewNavDir::Forward);
    assert_eq!(
        repo(&state, repo_id)
            .history_state
            .worktree_selection
            .as_ref(),
        Some(&worktree),
        "forward must reproduce the worktree row, not just clear the commit"
    );
    assert_eq!(repo(&state, repo_id).history_state.selected_commit, None);
}

#[test]
fn opening_a_file_diff_is_recorded_and_back_restores_the_log() {
    let repo_id = RepoId(1);
    let mut state = available_state_with_repo(repo_id);
    let target = DiffTarget::working_tree(std::path::PathBuf::from("a.txt"), DiffArea::Unstaged);

    dispatch(
        &mut state,
        Msg::SelectDiff {
            repo_id,
            target: target.clone(),
        },
    );
    assert_eq!(repo(&state, repo_id).diff_state.diff_target, Some(target));
    // Origin (history log) seeded + the diff.
    assert_eq!(repo(&state, repo_id).navigation.main_history.len(), 2);

    test_support::global_nav_step(&mut state, repo_id, crate::model::ViewNavDir::Back);
    assert_eq!(
        repo(&state, repo_id).diff_state.diff_target,
        None,
        "back closes the file diff and shows the history log"
    );

    test_support::global_nav_step(&mut state, repo_id, crate::model::ViewNavDir::Forward);
    assert!(
        repo(&state, repo_id).diff_state.diff_target.is_some(),
        "forward reopens the file diff"
    );
}

#[test]
fn commit_then_file_diffs_are_all_remembered() {
    let repo_id = RepoId(1);
    let mut state = available_state_with_repo(repo_id);
    let commit_a = CommitId("aaa".into());
    let file1 = DiffTarget::commit(commit_a.clone(), std::path::PathBuf::from("file1.rs"));
    let file2 = DiffTarget::commit(commit_a.clone(), std::path::PathBuf::from("file2.rs"));

    dispatch(
        &mut state,
        Msg::SelectCommit {
            request_id: None,
            repo_id,
            commit_id: commit_a.clone(),
        },
    );
    dispatch(
        &mut state,
        Msg::SelectDiff {
            repo_id,
            target: file1.clone(),
        },
    );
    dispatch(
        &mut state,
        Msg::SelectDiff {
            repo_id,
            target: file2.clone(),
        },
    );

    let history = &repo(&state, repo_id).navigation.main_history;
    assert!(
        history
            .entries()
            .any(|e| e.diff_target == Some(file1.clone()))
    );
    assert!(
        history
            .entries()
            .any(|e| e.diff_target == Some(file2.clone()))
    );

    // Back must step one-by-one: file2 diff -> file1 diff -> commit details
    // (commit selected, no diff) -> history log.
    test_support::global_nav_step(&mut state, repo_id, crate::model::ViewNavDir::Back);
    assert_eq!(
        repo(&state, repo_id).diff_state.diff_target,
        Some(file1.clone())
    );

    test_support::global_nav_step(&mut state, repo_id, crate::model::ViewNavDir::Back);
    let r = repo(&state, repo_id);
    assert_eq!(r.diff_state.diff_target, None, "should show commit details");
    assert_eq!(
        r.history_state.selected_commit.as_ref(),
        Some(&commit_a),
        "commit should still be selected at the details step"
    );

    test_support::global_nav_step(&mut state, repo_id, crate::model::ViewNavDir::Back);
    assert_eq!(
        repo(&state, repo_id).history_state.selected_commit,
        None,
        "final back returns to the history log with no commit selected"
    );
}

#[test]
fn choosing_the_file_shown_again_is_a_canvas_request_and_a_reload_is_not() {
    let repo_id = RepoId(1);
    let mut state = available_state_with_repo(repo_id);
    let target = DiffTarget::working_tree(std::path::PathBuf::from("a.txt"), DiffArea::Unstaged);
    let requests = |state: &AppState| repo(state, repo_id).navigation.canvas_requests;
    dispatch(
        &mut state,
        Msg::SelectDiff {
            repo_id,
            target: target.clone(),
        },
    );
    assert_eq!(requests(&state), 1);
    let target_rev = repo(&state, repo_id).diff_state.diff_target_rev;
    dispatch(&mut state, Msg::SelectDiff { repo_id, target });
    assert_eq!(requests(&state), 2);
    assert_eq!(
        repo(&state, repo_id).diff_state.diff_target_rev,
        target_rev,
        "the target stays the same"
    );
    dispatch(
        &mut state,
        Msg::RepoExternallyChanged {
            repo_id,
            change: crate::msg::RepoExternalChange {
                worktree: true,
                ..Default::default()
            },
        },
    );
    assert_eq!(requests(&state), 2, "a reload is no request");
}

#[test]
fn exact_replay_leaves_canvas_routing_to_the_window_and_a_reveal_requests_it() {
    let repo_id = RepoId(1);
    let mut state = available_state_with_repo(repo_id);
    let requests = |state: &AppState| repo(state, repo_id).navigation.canvas_requests;
    let select = |path: &str| Msg::SelectDiff {
        repo_id,
        target: DiffTarget::working_tree(std::path::PathBuf::from(path), DiffArea::Unstaged),
    };
    for (msg, expected) in [(select("a.txt"), 1), (select("b.txt"), 2)] {
        dispatch(&mut state, msg);
        assert_eq!(requests(&state), expected);
    }
    let beside = |state: &AppState, dir| {
        test_support::global_nav_neighbour(state, repo_id, dir)
            .expect("the history has a step that way")
    };
    let lifetime = repo(&state, repo_id).lifetime();
    let seek = |entry| test_support::seek_entry(repo_id, lifetime, entry);
    let back = beside(&state, crate::model::ViewNavDir::Back);
    dispatch(&mut state, seek(back));
    assert_eq!(requests(&state), 2, "after a seek back");
    let forward = beside(&state, crate::model::ViewNavDir::Forward);
    dispatch(&mut state, seek(forward));
    assert_eq!(requests(&state), 2, "after a seek forward");
    // A new step drops what was ahead of the entry `back` names.
    dispatch(&mut state, seek(back));
    dispatch(&mut state, select("c.txt"));
    assert_eq!(requests(&state), 3);
    for (msg, expected) in [
        // An entry the history no longer holds, and no file versions to
        // step through.
        (seek(forward), 3),
        (Msg::ViewerNavBack { repo_id }, 3),
        (
            Msg::RevealCommit {
                repo_id,
                reference: CommitId("abc".into()),
                request: 1,
            },
            4,
        ),
        // Answered late, after the user may have moved on.
        (
            Msg::Internal(crate::msg::InternalMsg::CommitRevealResolved {
                repo_id,
                reference: CommitId("abc".into()),
                result: Err(gitcomet_core::error::Error::new(
                    gitcomet_core::error::ErrorKind::Backend("unknown revision".to_string()),
                )),
            }),
            4,
        ),
        (Msg::ClearDiffSelection { repo_id }, 4),
    ] {
        let label = format!("{msg:?}");
        dispatch(&mut state, msg);
        assert_eq!(requests(&state), expected, "after {label}");
    }
}

fn pushes(msg: &Msg) -> bool {
    msg.class()
        .navigation
        .is_some_and(|(_, kind)| kind.visit().is_some())
}

#[test]
fn view_navigation_messages_push_others_fold_in_place() {
    // User navigations create a new global back/forward step.
    assert!(pushes(&Msg::SelectDiff {
        repo_id: RepoId(1),
        target: DiffTarget::working_tree(std::path::PathBuf::from("a.txt"), DiffArea::Unstaged),
    }));
    assert!(pushes(&Msg::SelectCommit {
        request_id: None,
        repo_id: RepoId(1),
        commit_id: CommitId("a".into()),
    }));
    // The file-content viewer's own back/forward does NOT land a global
    // step — it operates on a separate viewer-level stack so it does not
    // pollute the global back/forward history.
    assert!(!pushes(&Msg::ViewerNavBack { repo_id: RepoId(1) }));
    // Background / non-navigation messages do not push a step (they are
    // folded into the current entry in place, so they can't pollute history).
    assert!(!pushes(&Msg::ReportError {
        repo_id: None,
        message: String::new(),
    }));
}

#[test]
fn closure_and_replay_messages_are_not_view_navigations() {
    assert!(!pushes(&Msg::ClearDiffSelection { repo_id: RepoId(1) }));
    assert!(!pushes(&Msg::ClearCommitSelection {
        request_id: None,
        repo_id: RepoId(1),
        close_diff: false,
    }));
    assert!(!pushes(&Msg::ViewerNavBack { repo_id: RepoId(1) }));
    assert!(!pushes(&Msg::ViewerNavForward { repo_id: RepoId(1) }));
    assert!(!pushes(&Msg::CloseInlineSubmoduleDiff {
        repo_id: RepoId(1)
    }));
    assert!(pushes(&Msg::OpenInlineSubmoduleDiff {
        origin: crate::model::ForeignDiffOrigin::Submodule,
        repo_id: RepoId(1),
        submodule_repo_path: std::path::PathBuf::from("/tmp/sub"),
        parent_submodule_path: std::path::PathBuf::from("sub"),
        entries: vec![].into(),
        selected_ix: 0,
    }));
}

#[test]
fn close_inline_submodule_diff_folds_in_place_and_does_not_bloat_nav_history() {
    // Closing a sub-view must fold in-place: if the snapshot after
    // closing matches a previous entry, it should collapse back to that
    // entry rather than pushing a duplicate.
    let repo_id = RepoId(1);
    let mut state = available_state_with_repo(repo_id);

    // Seed: select a working tree diff (entries: [origin, diff], cursor=1).
    let target = DiffTarget::working_tree(std::path::PathBuf::from("a.txt"), DiffArea::Unstaged);
    dispatch(
        &mut state,
        Msg::SelectDiff {
            repo_id,
            target: target.clone(),
        },
    );
    assert_eq!(repo(&state, repo_id).navigation.main_history.len(), 2);
    assert_eq!(repo(&state, repo_id).navigation.main_history.cursor, 1);

    // Open inline submodule diff.
    dispatch(
        &mut state,
        Msg::OpenInlineSubmoduleDiff {
            origin: crate::model::ForeignDiffOrigin::Submodule,
            repo_id,
            submodule_repo_path: std::path::PathBuf::from("/tmp/repo/vendor/first"),
            parent_submodule_path: std::path::PathBuf::from("vendor/first"),
            entries: vec![].into(),
            selected_ix: 0,
        },
    );

    // Close inline submodule diff — must fold, not push.
    dispatch(&mut state, Msg::CloseInlineSubmoduleDiff { repo_id });
    assert_eq!(
        repo(&state, repo_id).navigation.main_history.len(),
        2,
        "close must not add a new nav entry"
    );
    assert_eq!(
        repo(&state, repo_id).navigation.main_history.cursor,
        1,
        "cursor must not advance past the parent diff"
    );
}

#[test]
fn clearing_diff_folds_in_place_and_single_back_goes_to_commit_details() {
    let repo_id = RepoId(1);
    let mut state = available_state_with_repo(repo_id);
    let commit_a = CommitId("aaa".into());
    let file = DiffTarget::commit(commit_a.clone(), std::path::PathBuf::from("file1.rs"));

    dispatch(
        &mut state,
        Msg::SelectCommit {
            request_id: None,
            repo_id,
            commit_id: commit_a.clone(),
        },
    );
    dispatch(
        &mut state,
        Msg::SelectDiff {
            repo_id,
            target: file.clone(),
        },
    );
    // User clicks the same committed file again, which dispatches
    // ClearDiffSelection to close the diff view.
    dispatch(&mut state, Msg::ClearDiffSelection { repo_id });

    let entries = &repo(&state, repo_id).navigation.main_history;
    // After folding in-place, no duplicate entry remains—the file
    // diff entry is collapsed back into the commit-details entry.
    assert_eq!(
        entries.len(),
        2,
        "fold-and-collapse must not create a new entry"
    );
    assert_eq!(
        repo(&state, repo_id).navigation.main_history.cursor,
        1,
        "cursor should be back at the commit-details step"
    );

    // One Back step from the commit-details view goes to the
    // history log (origin), confirming the stack did not bloat.
    test_support::global_nav_step(&mut state, repo_id, crate::model::ViewNavDir::Back);
    let r = repo(&state, repo_id);
    assert_eq!(r.diff_state.diff_target, None);
    assert_eq!(r.history_state.selected_commit, None);
    assert!(!r.navigation.main_history.can_back());
}

#[test]
fn clearing_diff_without_folding_previous_allows_correct_back() {
    let repo_id = RepoId(1);
    let mut state = available_state_with_repo(repo_id);
    let commit_a = CommitId("aaa".into());
    let commit_b = CommitId("bbb".into());
    let file = DiffTarget::commit(commit_a.clone(), std::path::PathBuf::from("file1.rs"));

    dispatch(
        &mut state,
        Msg::SelectCommit {
            request_id: None,
            repo_id,
            commit_id: commit_a.clone(),
        },
    );
    dispatch(
        &mut state,
        Msg::SelectDiff {
            repo_id,
            target: file.clone(),
        },
    );
    // Switch to a different commit (no fold-collapse because the
    // new state differs from the previous entry).
    dispatch(
        &mut state,
        Msg::SelectCommit {
            request_id: None,
            repo_id,
            commit_id: commit_b.clone(),
        },
    );

    let r = repo(&state, repo_id);
    assert_eq!(
        r.navigation.main_history.len(),
        4,
        "select-commit pushes a new entry when the commit changes"
    );
    assert_eq!(r.navigation.main_history.cursor, 3);
    assert_eq!(r.history_state.selected_commit.as_ref(), Some(&commit_b));

    test_support::global_nav_step(&mut state, repo_id, crate::model::ViewNavDir::Back);
    let r = repo(&state, repo_id);
    assert_eq!(
        r.diff_state.diff_target,
        Some(file),
        "back should reopen the file diff"
    );
    assert_eq!(r.history_state.selected_commit.as_ref(), Some(&commit_a));
}

#[test]
fn browsing_committed_files_within_a_commit_keeps_commit_selected_on_back() {
    let repo_id = RepoId(1);
    let mut state = available_state_with_repo(repo_id);
    let commit_a = CommitId("aaa".into());
    let file_a = DiffTarget::commit(commit_a.clone(), std::path::PathBuf::from("src/a.rs"));
    let file_b = DiffTarget::commit(commit_a.clone(), std::path::PathBuf::from("src/b.rs"));
    let file_c = DiffTarget::commit(commit_a.clone(), std::path::PathBuf::from("src/c.rs"));

    dispatch(
        &mut state,
        Msg::SelectCommit {
            request_id: None,
            repo_id,
            commit_id: commit_a.clone(),
        },
    );
    dispatch(
        &mut state,
        Msg::SelectDiff {
            repo_id,
            target: file_a.clone(),
        },
    );
    dispatch(
        &mut state,
        Msg::SelectDiff {
            repo_id,
            target: file_b.clone(),
        },
    );
    dispatch(
        &mut state,
        Msg::SelectDiff {
            repo_id,
            target: file_c.clone(),
        },
    );

    let r = repo(&state, repo_id);
    // Origin + commit details + three file diffs = 5 entries.
    assert_eq!(
        r.navigation.main_history.len(),
        5,
        "each file selection must push a distinct history entry"
    );
    assert_eq!(r.navigation.main_history.cursor, 4);
    assert_eq!(r.diff_state.diff_target, Some(file_c.clone()));

    // ── Back 1: file_c → file_b ──
    test_support::global_nav_step(&mut state, repo_id, crate::model::ViewNavDir::Back);
    let r = repo(&state, repo_id);
    assert_eq!(
        r.diff_state.diff_target,
        Some(file_b.clone()),
        "first back must return to the previously viewed file (b)"
    );
    assert_eq!(
        r.history_state.selected_commit.as_ref(),
        Some(&commit_a),
        "commit must remain selected while browsing files"
    );
    assert_eq!(r.navigation.main_history.cursor, 3);

    // ── Back 2: file_b → file_a ──
    test_support::global_nav_step(&mut state, repo_id, crate::model::ViewNavDir::Back);
    let r = repo(&state, repo_id);
    assert_eq!(
        r.diff_state.diff_target,
        Some(file_a.clone()),
        "second back must return to the first opened file (a)"
    );
    assert_eq!(r.history_state.selected_commit.as_ref(), Some(&commit_a));
    assert_eq!(r.navigation.main_history.cursor, 2);

    // ── Back 3: file_a → commit details (no diff, commit still selected) ──
    test_support::global_nav_step(&mut state, repo_id, crate::model::ViewNavDir::Back);
    let r = repo(&state, repo_id);
    assert_eq!(
        r.diff_state.diff_target, None,
        "third back closes the last file diff and shows commit details"
    );
    assert_eq!(
        r.history_state.selected_commit.as_ref(),
        Some(&commit_a),
        "commit must still be selected — back must not deselect the commit"
    );
    assert_eq!(r.navigation.main_history.cursor, 1);

    // ── Back 4: commit details → history log ──
    test_support::global_nav_step(&mut state, repo_id, crate::model::ViewNavDir::Back);
    let r = repo(&state, repo_id);
    assert_eq!(r.diff_state.diff_target, None);
    assert_eq!(
        r.history_state.selected_commit, None,
        "only the fourth back returns to the history log"
    );
    assert_eq!(r.navigation.main_history.cursor, 0);
    assert!(!r.navigation.main_history.can_back());
}

#[test]
fn toggling_the_working_tree_folds_into_the_current_step_like_a_ctrl_click() {
    let toggle = Msg::ToggleHistoryWorkingTree {
        request_id: None,
        repo_id: RepoId(1),
        tree: crate::model::SelectedWorkingTree::Own,
    };
    let ctrl_click = Msg::SelectCommitMulti {
        request_id: None,
        repo_id: RepoId(1),
        commit_id: CommitId("a".into()),
        mode: crate::msg::CommitSelectMode::Toggle,
        clicked_index: None,
        visible_order: None,
    };
    assert_eq!(toggle.class().navigation, ctrl_click.class().navigation);
    assert!(!pushes(&toggle));
}

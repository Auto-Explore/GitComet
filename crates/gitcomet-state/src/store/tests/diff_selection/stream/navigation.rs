use super::{
    AppState, Arc, CommitDetails, CommitFileChange, CommitId, DiffSelectionMode, DiffStreamMsg,
    DiffTarget, FileStatusKind, Loadable, Msg, REPO, StreamScope, content_loads, dispatch, repo,
    select, stream_state, unstaged,
};
use crate::msg::InternalMsg;
use crate::store::reducer::test_support::seek_entry;

fn details() -> CommitDetails {
    CommitDetails {
        id: CommitId("first".into()),
        message: String::new(),
        author_name: String::new(),
        author_email: String::new(),
        authored_at_unix: 0,
        committed_at: String::new(),
        committed_at_unix: 0,
        parent_ids: Vec::new(),
        files: vec![CommitFileChange::new(
            "a.rs".into(),
            FileStatusKind::Modified,
        )],
    }
}

fn choose_commit(state: &mut AppState, id: &str) {
    dispatch(
        state,
        Msg::SelectCommit {
            repo_id: REPO,
            commit_id: CommitId(id.into()),
            request_id: None,
        },
    );
}

fn leave_then_return(state: &mut AppState) {
    let entry = repo(state).navigation.history_entry().unwrap();
    let lifetime = repo(state).lifetime();
    choose_commit(state, "second");
    let mut second = details();
    second.id = CommitId("second".into());
    state.repos[0].set_commit_details(Loadable::Ready(Arc::new(second)));
    dispatch(state, seek_entry(REPO, lifetime, entry));
    assert_eq!(repo(state).navigation.history_entry(), Some(entry));
}

fn return_to_commit() -> AppState {
    let mut state = stream_state(DiffSelectionMode::Stream);
    choose_commit(&mut state, "first");
    state.repos[0].set_commit_details(Loadable::Ready(Arc::new(details())));
    select(&mut state, DiffTarget::commit(details().id, "a.rs".into()));
    assert!(repo(&state).diff_state.stream_scope.is_some());
    leave_then_return(&mut state);
    assert!(repo(&state).navigation.awaiting_diff_stream());
    assert!(repo(&state).diff_state.stream_scope.is_none());
    state
}

fn deliver_details(state: &mut AppState, data: CommitDetails) {
    let effects = dispatch(
        state,
        Msg::Internal(InternalMsg::CommitDetailsLoaded {
            repo_id: REPO,
            commit_id: data.id.clone(),
            result: Ok(data.into()),
        }),
    );
    assert_eq!(content_loads(&effects), 0);
}

#[test]
fn returning_to_a_commit_resumes_its_stream_when_the_file_list_arrives() {
    let mut state = return_to_commit();
    let visits = state.nav_visit_seq;
    let request = repo(&state).diff_state.selection_request_rev;
    deliver_details(&mut state, details());
    let diff = &repo(&state).diff_state;
    assert_eq!(
        diff.stream_scope,
        Some(StreamScope::Commit {
            commit_id: details().id
        })
    );
    assert_eq!(diff.selection_request_rev, request + 1);
    assert!(matches!(diff.diff, Loadable::NotLoaded));
    assert!(matches!(diff.diff_file, Loadable::NotLoaded));
    assert_eq!(state.nav_visit_seq, visits);
    deliver_details(&mut state, details());
    assert_eq!(repo(&state).diff_state.selection_request_rev, request + 1);
}

#[test]
fn a_new_selection_or_mode_supersedes_the_deferred_stream_restore() {
    for change_mode in [true, false] {
        let mut state = return_to_commit();
        if change_mode {
            dispatch(
                &mut state,
                DiffStreamMsg::SetMode {
                    mode: DiffSelectionMode::Single,
                },
            );
        } else {
            select(&mut state, DiffTarget::commit(details().id, "a.rs".into()));
        }
        deliver_details(&mut state, details());
        assert_eq!(repo(&state).diff_state.stream_scope, None);
    }
}

#[test]
fn a_restored_comparison_waits_for_its_own_list() {
    let mut state = stream_state(DiffSelectionMode::Stream);
    let from = CommitId("start".into());
    let to = CommitId("end".into());
    dispatch(
        &mut state,
        Msg::CompareCommitRange {
            repo_id: REPO,
            from: from.clone(),
            to: to.clone(),
            from_label: "start".into(),
            to_label: "end".into(),
        },
    );
    let target = DiffTarget::commit_range(from.clone(), Some(to.clone()), Some("a.rs".into()));
    select(&mut state, target);
    leave_then_return(&mut state);
    let request = repo(&state).history_state.range_files_request;
    let reply = |request| {
        Msg::Internal(InternalMsg::RangeFilesLoaded {
            repo_id: REPO,
            request,
            from: from.clone(),
            to: Some(to.clone()),
            result: Ok(gitcomet_core::services::Comparison::new(
                from.clone(),
                details().files,
            )),
        })
    };
    dispatch(&mut state, reply(request.wrapping_sub(1)));
    assert_eq!(repo(&state).diff_state.stream_scope, None);
    dispatch(&mut state, reply(request));
    assert_eq!(
        repo(&state).diff_state.stream_scope,
        Some(StreamScope::Range { from, to: Some(to) })
    );
}

#[test]
fn a_restored_worktree_file_can_wait_for_status() {
    let mut state = stream_state(DiffSelectionMode::Stream);
    select(&mut state, unstaged("a.rs"));
    let status = repo(&state).status.ready().unwrap().as_ref().clone();
    state.repos[0].set_status(Loadable::Loading);
    leave_then_return(&mut state);
    assert_eq!(repo(&state).diff_state.stream_scope, None);
    dispatch(
        &mut state,
        Msg::Internal(InternalMsg::StatusLoaded {
            repo_id: REPO,
            result: Ok(status),
        }),
    );
    assert!(matches!(
        repo(&state).diff_state.stream_scope,
        Some(StreamScope::Worktree { .. })
    ));
}

#[test]
fn returning_with_the_stream_off_can_reopen_its_visible_file_without_a_new_visit() {
    use crate::msg::NavigationMsg;
    use gitcomet_core::domain::DiffArea;
    let original = unstaged("a.rs");
    let other = unstaged("b.rs");
    for (saved, expected) in [
        (other.clone(), other.clone()),
        (unstaged("missing.rs"), original.clone()),
        (
            DiffTarget::working_tree("c.rs".into(), DiffArea::Staged),
            original.clone(),
        ),
        (other.clone().in_worktree("other".into()), original.clone()),
        (
            DiffTarget::commit(details().id, "b.rs".into()),
            original.clone(),
        ),
    ] {
        let mut state = stream_state(DiffSelectionMode::Stream);
        select(&mut state, original.clone());
        let entry = repo(&state).navigation.history_entry().unwrap();
        choose_commit(&mut state, "second");
        dispatch(
            &mut state,
            DiffStreamMsg::SetMode {
                mode: DiffSelectionMode::Single,
            },
        );
        let mut message = seek_entry(REPO, repo(&state).lifetime(), entry);
        let Msg::Navigation(NavigationMsg::Restore { stream_file, .. }) = &mut message else {
            unreachable!()
        };
        *stream_file = Some(Box::new(saved.clone()));
        let visits = state.nav_visit_seq;
        dispatch(&mut state, message);
        let repo = repo(&state);
        assert_eq!(
            repo.diff_state.diff_target.as_ref(),
            Some(&expected),
            "{saved:?}"
        );
        assert_eq!(repo.navigation.history_entry(), Some(entry));
        assert_eq!(state.nav_visit_seq, visits);
        assert!(!repo.navigation.awaiting_diff_stream());
        assert_eq!(
            repo.navigation
                .main_history
                .get(entry)
                .unwrap()
                .diff_target
                .as_ref(),
            Some(&original)
        );
    }
}

#[test]
fn restored_file_missing_from_the_list_is_left_in_the_single_file_view() {
    let mut state = return_to_commit();
    let mut absent = details();
    absent.files.clear();
    deliver_details(&mut state, absent);
    assert!(!repo(&state).navigation.awaiting_diff_stream());
    assert_eq!(repo(&state).diff_state.stream_scope, None);
    deliver_details(&mut state, details());
    assert_eq!(repo(&state).diff_state.stream_scope, None);
}

#[test]
fn restored_submodule_keeps_the_summary_instead_of_joining_the_stream() {
    let mut state = return_to_commit();
    let mut submodule = details();
    submodule.files[0].is_submodule = true;
    dispatch(
        &mut state,
        Msg::Internal(InternalMsg::CommitDetailsLoaded {
            repo_id: REPO,
            commit_id: submodule.id.clone(),
            result: Ok(submodule.into()),
        }),
    );
    assert!(!repo(&state).navigation.awaiting_diff_stream());
    assert_eq!(repo(&state).diff_state.stream_scope, None);
    assert!(matches!(
        repo(&state).diff_state.submodule_summary,
        Loadable::Loading
    ));
}

#[test]
fn ready_stream_navigation_does_not_load_the_selected_file_twice() {
    let mut state = stream_state(DiffSelectionMode::Stream);
    select(&mut state, unstaged("a.rs"));
    let entry = repo(&state).navigation.history_entry().unwrap();
    let message = seek_entry(REPO, repo(&state).lifetime(), entry);
    choose_commit(&mut state, "second");
    let effects = dispatch(&mut state, message);
    assert_eq!(content_loads(&effects), 0);
    let diff = &repo(&state).diff_state;
    assert!(diff.stream_scope.is_some());
    assert!(matches!(diff.diff, Loadable::NotLoaded));
    assert!(matches!(diff.diff_file, Loadable::NotLoaded));
}

#[test]
fn turning_the_stream_back_on_while_a_restore_is_loading_uses_the_incoming_list() {
    let mut state = return_to_commit();
    for mode in [DiffSelectionMode::Single, DiffSelectionMode::Stream] {
        dispatch(&mut state, DiffStreamMsg::SetMode { mode });
    }
    deliver_details(&mut state, details());
    assert!(repo(&state).diff_state.stream_scope.is_some());
}

#[test]
fn delayed_status_restores_the_summary_for_a_marker_only_submodule() {
    let (_dir, mut state) = super::marker_submodule_stream_state(DiffSelectionMode::Stream);
    select(&mut state, unstaged("vendor/lib"));
    let status = repo(&state).status.ready().unwrap().as_ref().clone();
    state.repos[0].set_status(Loadable::Loading);
    leave_then_return(&mut state);
    let effects = dispatch(
        &mut state,
        Msg::Internal(InternalMsg::StatusLoaded {
            repo_id: REPO,
            result: Ok(status),
        }),
    );
    assert_eq!(repo(&state).diff_state.stream_scope, None);
    assert!(matches!(
        repo(&state).diff_state.submodule_summary,
        Loadable::Loading
    ));
    assert!(effects.iter().any(|effect| matches!(effect, super::Effect::LoadSubmoduleSummary { target, .. } if target == &unstaged("vendor/lib"))), "{effects:?}");
}

#[test]
fn unverified_worktree_hint_cannot_displace_the_original_file() {
    let mut state = stream_state(DiffSelectionMode::Stream);
    select(&mut state, unstaged("a.rs"));
    let entry = repo(&state).navigation.history_entry().unwrap();
    let mut msg = seek_entry(REPO, repo(&state).lifetime(), entry);
    let Msg::Navigation(crate::msg::NavigationMsg::Restore { stream_file, .. }) = &mut msg else {
        unreachable!()
    };
    *stream_file = Some(Box::new(unstaged("missing.rs")));
    choose_commit(&mut state, "second");
    dispatch(
        &mut state,
        DiffStreamMsg::SetMode {
            mode: DiffSelectionMode::Single,
        },
    );
    state.repos[0].set_status(Loadable::Loading);
    dispatch(&mut state, msg);
    assert_eq!(repo(&state).diff_state.diff_target, Some(unstaged("a.rs")));
}

use super::*;
use crate::model::{
    NAV_HISTORY_CAP, NavEntryId, NavInputId, NavRequestId, NavigationOutcome, NavigationResult,
    NavigationTarget, NavigationVisit, NavigationVisitKind,
};
use crate::msg::NavigationMsg;
use gitcomet_core::domain::HistorySubject;

const A: RepoId = RepoId(1);
const B: RepoId = RepoId(2);

fn tabs() -> AppState {
    let mut state = AppState::test_default();
    for (id, path) in [(A, "first"), (B, "second")] {
        let mut repo = RepoState::new_opening(
            id,
            RepoSpec {
                workdir: path.into(),
            },
        );
        repo.set_open(Loadable::Ready(()));
        state.repos.push(repo);
    }
    state.active_repo = Some(A);
    state
}

fn dispatch(state: &mut AppState, msg: Msg) -> Vec<Effect> {
    reduce(
        &mut RepositoryRuntimes::default(),
        &AtomicU64::new(3),
        state,
        msg,
    )
}

fn select(state: &mut AppState, commit: &str) -> NavEntryId {
    let repo_id = state.active_repo.unwrap();
    dispatch(
        state,
        Msg::SelectCommit {
            repo_id,
            commit_id: CommitId(commit.into()),
            request_id: None,
        },
    );
    state
        .repos
        .iter()
        .find(|repo| repo.id == repo_id)
        .unwrap()
        .navigation
        .history_entry()
        .unwrap()
}

fn restore(repo_id: RepoId, lifetime: u64, request: u64, target: NavigationTarget) -> Msg {
    Msg::Navigation(NavigationMsg::Restore {
        request: NavRequestId(request),
        repo_id,
        lifetime,
        target,
        stream_file: None,
        cancellation: CancellationToken::new(),
    })
}

fn result(
    request: u64,
    outcome: NavigationOutcome,
    through_visit: u64,
) -> Option<NavigationResult> {
    Some(NavigationResult {
        request: NavRequestId(request),
        outcome,
        through_visit,
    })
}

#[test]
fn coalesced_snapshots_preserve_history_and_tab_visits_on_both_sides_of_an_ack() {
    use NavigationVisitKind::{History, RepositoryActivated};
    let mut state = tabs();
    let before = state.clone();
    let (a, b) = (state.repos[0].lifetime(), state.repos[1].lifetime());
    let first = select(&mut state, "first");
    let second = select(&mut state, "second");
    dispatch(&mut state, Msg::SetActiveRepo { repo_id: B });
    let b_root = state.repos[1].navigation.history_entry().unwrap();
    let third = select(&mut state, "third");
    dispatch(
        &mut state,
        restore(A, a, 2, NavigationTarget::HistoryEntry(first)),
    );
    dispatch(
        &mut state,
        Msg::Navigation(NavigationMsg::Acknowledge {
            request: NavRequestId(3),
        }),
    );
    let last = select(&mut state, "last");

    let visit = |seq, repo_id, lifetime, entry, kind| NavigationVisit {
        seq,
        repo_id,
        lifetime,
        entry,
        kind,
    };
    assert_eq!(
        state.nav_visits_after(before.nav_visit_seq),
        &[
            visit(1, A, a, Some(first), History),
            visit(2, A, a, Some(second), History),
            visit(3, B, b, Some(b_root), RepositoryActivated),
            visit(4, B, b, Some(third), History),
            visit(5, A, a, Some(last), History),
        ]
    );
    assert!(before.nav_visits_after(0).is_empty());
    assert_eq!(state.nav_result, result(2, NavigationOutcome::Applied, 4));
    assert_eq!(state.nav_ack, Some(NavRequestId(3)));
    assert_eq!(state.nav_ack_through, 4);
    assert_eq!(
        state.nav_visits_after(state.nav_ack_through),
        &[visit(5, A, a, Some(last), History)]
    );
}

/// Back/forward entries are shared between snapshots until a navigation writes
/// them, so a dispatch that stays on its view does not copy every tab's history.
#[test]
fn dispatches_that_stay_on_a_view_keep_the_history_shared() {
    let mut state = tabs();
    select(&mut state, "aaaa");
    select(&mut state, "bbbb");
    let snapshot = state.clone();

    dispatch(
        &mut state,
        Msg::SetFileBrowserSearch {
            repo_id: A,
            query: "lib".into(),
        },
    );

    for (before, after) in snapshot.repos.iter().zip(&state.repos) {
        let (before, after) = (&before.navigation, &after.navigation);
        assert!(after.main_history.shares_entries_with(&before.main_history));
        assert!(after.view_history.shares_entries_with(&before.view_history));
    }
}

#[test]
fn evicted_seek_declines_and_explicit_root_preserves_every_remaining_entry() {
    let mut state = tabs();
    let lifetime = state.repos[0].lifetime();
    let ids: Vec<_> = (0..NAV_HISTORY_CAP + 5)
        .map(|i| select(&mut state, &i.to_string()))
        .collect();
    let visits = state.nav_visit_seq;
    let retained = &ids[5..];
    assert_eq!(state.nav_visits_after(0).len(), NAV_HISTORY_CAP);
    assert_eq!(state.nav_visits_after(0)[0].seq, 6);
    assert_eq!(state.nav_visits_after(visits - 2).len(), 2);
    assert!(state.repos[0].navigation.main_history.get(ids[0]).is_none());
    let shown = state.repos[0].main_view_snapshot();
    assert!(
        dispatch(
            &mut state,
            restore(A, lifetime, 10, NavigationTarget::HistoryEntry(ids[0]))
        )
        .is_empty()
    );
    assert_eq!(
        state.nav_result,
        result(10, NavigationOutcome::Declined, visits)
    );
    assert_eq!(state.repos[0].main_view_snapshot(), shown);

    dispatch(
        &mut state,
        restore(A, lifetime, 11, NavigationTarget::HistoryRoot),
    );
    assert_eq!(
        state.nav_result,
        result(11, NavigationOutcome::Applied, visits)
    );
    assert_eq!(state.repos[0].main_view_snapshot(), Default::default());
    assert_eq!(state.repos[0].navigation.history_entry(), None);
    let history = &state.repos[0].navigation.main_history;
    assert!(retained.iter().all(|id| history.get(*id).is_some()));
    assert_eq!(history.len(), NAV_HISTORY_CAP);
    dispatch(
        &mut state,
        restore(A, lifetime, 12, NavigationTarget::HistoryEntry(retained[0])),
    );
    assert_eq!(state.repos[0].navigation.history_entry(), Some(retained[0]));
    assert_eq!(state.nav_visit_seq, visits);
}

#[test]
fn repeated_working_tree_visits_branch_from_their_exact_entries() {
    let mut state = tabs();
    let lifetime = state.repos[0].lifetime();
    assert_eq!(state.repos[0].navigation.history_entry(), None);
    assert_eq!(state.repos[0].navigation.initial_history_entry(), None);
    let first = select(&mut state, "first");
    let initial = state.repos[0].navigation.initial_history_entry().unwrap();
    let root = |state: &mut AppState| {
        dispatch(
            state,
            Msg::ClearCommitSelection {
                repo_id: A,
                request_id: Some(1),
                close_diff: true,
            },
        );
        state.repos[0].navigation.history_entry().unwrap()
    };
    let middle = root(&mut state);
    let second = select(&mut state, "second");
    let last = root(&mut state);
    assert_ne!(initial, middle);
    assert_ne!(middle, last);
    assert_eq!(
        state
            .nav_visits_after(0)
            .iter()
            .map(|v| v.entry)
            .collect::<Vec<_>>(),
        [Some(first), Some(middle), Some(second), Some(last)]
    );
    dispatch(
        &mut state,
        restore(A, lifetime, 4, NavigationTarget::HistoryEntry(middle)),
    );
    let branch = select(&mut state, "branch");
    let history = &state.repos[0].navigation.main_history;
    for id in [initial, first, middle, branch] {
        assert!(history.get(id).is_some());
    }
    assert!(history.get(last).is_none());
    let visits = state.nav_visit_seq;
    dispatch(
        &mut state,
        restore(A, lifetime, 5, NavigationTarget::HistoryRoot),
    );
    assert_eq!(state.repos[0].navigation.history_entry(), Some(initial));
    assert_eq!(state.nav_visit_seq, visits);
}

#[test]
fn selecting_the_working_tree_row_from_a_diff_journals_its_final_entry() {
    let mut state = tabs();
    select(&mut state, "row");
    dispatch(
        &mut state,
        Msg::SelectDiff {
            repo_id: A,
            target: DiffTarget::commit(CommitId("row".into()), "file".into()),
        },
    );
    let before = state.nav_visit_seq;
    dispatch(
        &mut state,
        Msg::ClearCommitSelection {
            repo_id: A,
            request_id: Some(5),
            close_diff: true,
        },
    );
    let visits = state.nav_visits_after(before);
    assert_eq!(visits.len(), 1);
    let root = visits[0].entry.unwrap();
    assert_eq!(state.repos[0].navigation.history_entry(), Some(root));
    assert_eq!(
        state.repos[0].navigation.main_history.get(root),
        Some(&Default::default())
    );
}

#[test]
fn closing_the_active_tab_records_its_automatic_neighbor_before_a_later_switch() {
    let c = RepoId(3);
    for close in [
        Msg::CloseRepo { repo_id: A },
        Msg::CloseRepos {
            repo_ids: vec![A],
            activate_after: None,
        },
    ] {
        let mut state = tabs();
        let mut third = RepoState::new_opening(
            c,
            RepoSpec {
                workdir: "third".into(),
            },
        );
        third.set_open(Loadable::Ready(()));
        state.repos.push(third);
        dispatch(&mut state, close);
        dispatch(&mut state, Msg::SetActiveRepo { repo_id: c });
        let visits = state.nav_visits_after(0);
        assert_eq!(visits.iter().map(|v| v.repo_id).collect::<Vec<_>>(), [B, c]);
        assert!(
            visits
                .iter()
                .all(|v| v.kind == NavigationVisitKind::RepositoryActivated && v.entry.is_some())
        );
    }
}

#[test]
fn deliberate_public_input_cancels_and_rolls_back_before_its_selection_reduces() {
    let (store, _) = AppStore::new_test(Arc::new(FailingBackend));
    store.disable_repo_monitors_for_test();
    let mut state = tabs();
    let (a, b) = (state.repos[0].lifetime(), state.repos[1].lifetime());
    let origin = select(&mut state, "origin");
    store.replace_snapshot_for_test(Arc::new(state));
    let request = NavRequestId(23);
    let token = CancellationToken::new();
    store.arm_navigation_input(request, token.clone(), None);
    store.arm_navigation_input(
        request,
        token.clone(),
        Some((A, a, NavigationTarget::HistoryEntry(origin))),
    );
    store.dispatch(NavigationMsg::Restore {
        request,
        repo_id: B,
        lifetime: b,
        target: NavigationTarget::KeepHistory,
        stream_file: None,
        cancellation: token.clone(),
    });
    store.barrier_for_test().recv().unwrap();
    assert_eq!(store.snapshot().active_repo, Some(B));
    let pause = store.pause_worker_for_test();
    store.dispatch(NavigationMsg::WindowInput {
        input: NavInputId(1),
        repo_id: A,
        lifetime: a,
    });
    store.dispatch(NavigationMsg::Acknowledge {
        request: NavRequestId(24),
    });
    store.interrupt_navigation_input(NavRequestId(22));
    assert!(!store.disarm_navigation_input(NavRequestId(22)));
    assert!(!token.is_cancelled());
    assert_eq!(store.navigation_input_epoch(), 0);
    store.clone().dispatch(Msg::SelectCommit {
        repo_id: A,
        commit_id: CommitId("manual".into()),
        request_id: Some(3),
    });
    assert!(token.is_cancelled());
    assert_eq!(store.navigation_input_epoch(), 1);
    assert_eq!(store.snapshot().nav_dispatch_ack, 0);
    assert_eq!(store.snapshot().active_repo, Some(B));
    drop(pause);
    store.barrier_for_test().recv().unwrap();
    let state = store.snapshot();
    assert_eq!(state.active_repo, Some(A));
    assert_eq!(
        state.repos[0].history_state.selected_commit,
        Some(CommitId("manual".into()))
    );
    assert_eq!(state.nav_result, result(23, NavigationOutcome::Declined, 2));
    assert_eq!(state.nav_visit_seq, 3);
    assert_eq!(state.nav_dispatch_ack, 1);

    let next = CancellationToken::new();
    store.arm_navigation_input(NavRequestId(25), next.clone(), None);
    assert!(store.disarm_navigation_input(NavRequestId(25)));
    store.dispatch(Msg::SetActiveRepo { repo_id: B });
    assert!(!next.is_cancelled());
    store.dispatch(Msg::SetActiveRepo { repo_id: B });
    assert_eq!(store.navigation_input_epoch(), 3);
    store.barrier_for_test().recv().unwrap();
    assert_eq!(store.snapshot().nav_dispatch_ack, 3);
    store.shutdown_for_test().recv().unwrap();
}

#[test]
fn window_input_receipts_capture_the_named_tab_and_do_not_block_rollback() {
    let mut state = tabs();
    let (a, b) = (state.repos[0].lifetime(), state.repos[1].lifetime());
    let origin = select(&mut state, "origin");
    dispatch(&mut state, restore(B, b, 7, NavigationTarget::KeepHistory));
    for (input, lifetime) in [(1, a), (2, b)] {
        dispatch(
            &mut state,
            NavigationMsg::WindowInput {
                input: NavInputId(input),
                repo_id: A,
                lifetime,
            }
            .into(),
        );
    }
    let receipts = state.nav_visits_after(1);
    assert_eq!(receipts.len(), 2);
    assert_eq!(
        (receipts[0].repo_id, receipts[0].lifetime, receipts[0].entry),
        (A, a, Some(origin))
    );
    assert_eq!(
        receipts[0].kind,
        NavigationVisitKind::WindowInput(NavInputId(1))
    );
    assert_eq!(
        (receipts[1].repo_id, receipts[1].lifetime, receipts[1].entry),
        (A, b, None)
    );
    assert_eq!(state.nav_result, result(7, NavigationOutcome::Applied, 1));
    assert_eq!(state.active_repo, Some(B));
    assert!(state.nav_publication.is_some());
    dispatch(
        &mut state,
        NavigationMsg::Cancel {
            request: NavRequestId(7),
            origin: Some((A, a, NavigationTarget::HistoryEntry(origin))),
        }
        .into(),
    );
    assert_eq!(state.active_repo, Some(A));
    assert_eq!(state.nav_visit_seq, 3);
    assert_eq!(state.nav_result, result(7, NavigationOutcome::Declined, 3));
    for i in 0..NAV_HISTORY_CAP {
        select(&mut state, &i.to_string());
    }
    assert!(
        state
            .nav_visits_after(0)
            .iter()
            .all(|visit| visit.kind == NavigationVisitKind::History)
    );
    assert_eq!(state.nav_input_ack, Some(NavInputId(2)));
}

#[test]
fn window_visit_activates_its_live_tab_in_order_and_supersedes_an_unseen_restore() {
    let mut state = tabs();
    let (a, b) = (state.repos[0].lifetime(), state.repos[1].lifetime());
    let entry = select(&mut state, "visible in A");
    let shown = state.repos[0].main_view_snapshot();
    let before = state.nav_visit_seq;
    dispatch(&mut state, Msg::SetActiveRepo { repo_id: B });
    dispatch(&mut state, restore(B, b, 7, NavigationTarget::KeepHistory));
    let applied = state.nav_result;
    assert_eq!(applied, result(7, NavigationOutcome::Applied, before + 1));
    let window_visit = |input, lifetime| {
        NavigationMsg::WindowVisit {
            input: NavInputId(input),
            repo_id: A,
            lifetime,
        }
        .into()
    };
    dispatch(&mut state, window_visit(1, b));
    assert_eq!(state.active_repo, Some(B));
    assert_eq!(state.nav_last_store_visit, before + 1);
    assert!(state.nav_publication.is_some());
    dispatch(&mut state, window_visit(2, a));
    assert_eq!(state.active_repo, Some(A));
    assert!(state.nav_publication.is_none());
    assert_eq!(state.repos[0].main_view_snapshot(), shown);
    assert_eq!(state.repos[0].navigation.history_entry(), Some(entry));
    let visits = state.nav_visits_after(before);
    assert_eq!(visits.len(), 3);
    assert_eq!(
        (visits[0].repo_id, &visits[0].kind),
        (B, &NavigationVisitKind::RepositoryActivated)
    );
    assert_eq!((visits[1].lifetime, visits[1].entry), (b, None));
    assert_eq!(
        (visits[2].repo_id, visits[2].entry, &visits[2].kind),
        (
            A,
            Some(entry),
            &NavigationVisitKind::WindowInput(NavInputId(2))
        )
    );
    assert_eq!(state.nav_input_ack, Some(NavInputId(2)));
    dispatch(
        &mut state,
        NavigationMsg::Cancel {
            request: NavRequestId(7),
            origin: Some((B, b, NavigationTarget::HistoryRoot)),
        }
        .into(),
    );
    assert_eq!(state.active_repo, Some(A));
    assert_eq!(state.nav_visit_seq, before + 3);
    assert_eq!(state.nav_result, applied);

    dispatch(&mut state, restore(A, a, 8, NavigationTarget::KeepHistory));
    dispatch(&mut state, window_visit(3, a));
    assert_eq!(state.nav_last_store_visit, before + 4);
    assert!(state.nav_publication.is_none());
}

#[test]
fn keep_history_resumes_the_interrupted_comparison_without_changing_its_endpoints() {
    let mut state = tabs();
    let lifetime = state.repos[0].lifetime();
    dispatch(
        &mut state,
        Msg::CompareCommitRange {
            repo_id: A,
            from: CommitId("base".into()),
            to: CommitId("tip".into()),
            from_label: "base".into(),
            to_label: "tip".into(),
        },
    );
    let wanted = state.repos[0].main_view_snapshot();
    let original = state.repos[0].history_state.range_files_request;
    dispatch(&mut state, Msg::SetActiveRepo { repo_id: B });
    let effects = dispatch(
        &mut state,
        restore(A, lifetime, 8, NavigationTarget::KeepHistory),
    );
    assert_eq!(state.repos[0].main_view_snapshot(), wanted);
    assert!(matches!(
        state.repos[0].history_state.range_files,
        Loadable::Loading
    ));
    assert!(effects.iter().any(
        |e| matches!(e, Effect::LoadRangeFiles { repo_id: A, load, .. } if load.request != original)
    ));
}

#[test]
fn first_open_preserves_the_exact_root_already_journaled_for_the_new_tab() {
    let mut state = tabs();
    dispatch(&mut state, Msg::OpenRepo("new-repo".into()));
    let visit = state.nav_visits_after(0)[0].clone();
    let root = visit.entry.unwrap();
    let spec = state.repos.last().unwrap().spec.clone();
    dispatch(
        &mut state,
        Msg::Internal(crate::msg::InternalMsg::RepoOpenedOk {
            repo_id: visit.repo_id,
            repo: Arc::new(DummyRepo::new(&spec.workdir)),
            spec,
            preferences: None,
            repository_mode: gitcomet_core::domain::RepositoryMode::WorkingTree,
            head_commit: None,
        }),
    );
    select(&mut state, "after open");
    dispatch(
        &mut state,
        restore(
            visit.repo_id,
            visit.lifetime,
            1,
            NavigationTarget::HistoryEntry(root),
        ),
    );
    assert_eq!(state.nav_result, result(1, NavigationOutcome::Applied, 2));
    assert_eq!(
        state.repos.last().unwrap().navigation.history_entry(),
        Some(root)
    );
}

#[test]
fn exact_replay_keeps_the_file_revision_with_following_or_pinned_files() {
    use gitcomet_core::domain::FileSource;
    for (follow, expected) in [(true, "row"), (false, "pinned")] {
        let mut state = tabs();
        let lifetime = state.repos[0].lifetime();
        state.sidebar_mode = crate::model::SidebarMode::Files;
        state.repos[0].file_browser.set_active(true);
        state.file_browser_settings.follow_selected_commit = follow;
        dispatch(
            &mut state,
            Msg::SetFileBrowserSource {
                repo_id: A,
                source: FileSource::Commit(CommitId("pinned".into())),
            },
        );
        select(&mut state, "row");
        let revision = CommitId("file".into());
        dispatch(
            &mut state,
            Msg::OpenFileContent {
                repo_id: A,
                source: gitcomet_core::domain::FileSource::Commit(revision.clone()),
                path: "one.rs".into(),
            },
        );
        let entry = state.repos[0].navigation.history_entry().unwrap();
        select(&mut state, "other row");
        dispatch(
            &mut state,
            restore(A, lifetime, 1, NavigationTarget::HistoryEntry(entry)),
        );
        let a = &state.repos[0];
        assert_eq!(
            a.history_state.selected_commit,
            Some(CommitId("row".into()))
        );
        assert_eq!(
            a.diff_state.diff_target,
            Some(DiffTarget::commit(revision, "one.rs".into()))
        );
        assert!(a.diff_state.content_preview);
        assert_eq!(
            a.file_browser.source,
            FileSource::Commit(CommitId(expected.into()))
        );
        assert!(a.file_browser.pending_reopen.is_none());
    }
}

#[test]
fn exact_root_supersedes_a_reveal_that_was_still_resolving() {
    let mut state = tabs();
    let lifetime = state.repos[0].lifetime();
    dispatch(
        &mut state,
        Msg::RevealCommit {
            repo_id: A,
            reference: CommitId("pending".into()),
            request: 1,
        },
    );
    assert!(state.repos[0].history_state.reveal_target.is_some());
    dispatch(
        &mut state,
        restore(A, lifetime, 17, NavigationTarget::HistoryRoot),
    );
    assert_eq!(state.repos[0].history_state.reveal_target, None);
    assert_eq!(state.nav_visit_seq, 0);
}

#[test]
fn active_open_and_reload_cancel_history_but_only_reload_preserves_the_worktree_diff() {
    use crate::msg::InternalMsg;

    for reload in [false, true] {
        let mut state = tabs();
        select(&mut state, "previous");
        let target = DiffTarget::working_tree("changed".into(), DiffArea::Unstaged);
        let subject = HistorySubject::File(PathBuf::from("history.rs"));
        let opening = CancellationToken::new();
        let repo = &mut state.repos[0];
        repo.set_diff_target(Some(target.clone()));
        let request = repo
            .history_state
            .begin_file_history(subject.clone(), opening.clone());
        let action = if reload {
            Msg::ReloadRepo { repo_id: A }
        } else {
            Msg::Internal(InternalMsg::RepoOpenedOk {
                repo_id: A,
                repo: Arc::new(DummyRepo::new(&repo.spec.workdir)),
                spec: repo.spec.clone(),
                preferences: None,
                repository_mode: gitcomet_core::domain::RepositoryMode::WorkingTree,
                head_commit: None,
            })
        };
        dispatch(&mut state, action);
        let repo = &mut state.repos[0];
        assert_eq!(repo.diff_state.diff_target, reload.then_some(target));
        assert_eq!(repo.history_state.selected_commit, None);
        assert!(opening.is_cancelled());
        assert_eq!(repo.history_state.file_history_subject, None);
        assert!(matches!(
            repo.history_state.file_history,
            Loadable::NotLoaded
        ));

        let current = CancellationToken::new();
        repo.history_state
            .begin_file_history(subject.clone(), current.clone());
        dispatch(
            &mut state,
            Msg::Internal(InternalMsg::FileHistoryLoaded {
                request,
                repo_id: A,
                subject: subject.clone(),
                cursor: None,
                result: Ok(Arc::new(gitcomet_core::domain::LogPage {
                    commits: Vec::new(),
                    next_cursor: None,
                })),
            }),
        );
        let history = &state.repos[0].history_state;
        assert!(history.matches_file_history_opening(&subject, &current));
        assert!(matches!(history.file_history, Loadable::Loading));
    }
}

#[test]
fn reload_and_close_invalidate_exact_requests_before_either_tab_changes() {
    let mut state = tabs();
    let lifetime = state.repos[0].lifetime();
    let stale = select(&mut state, "before reload");
    dispatch(&mut state, Msg::ReloadRepo { repo_id: A });
    let live = select(&mut state, "after reload");
    dispatch(&mut state, Msg::SetActiveRepo { repo_id: B });
    let active_entry = select(&mut state, "stay here");
    let epoch = state.repos[1].load_epoch;
    let visits = state.nav_visit_seq;
    assert!(
        dispatch(
            &mut state,
            restore(A, lifetime, 1, NavigationTarget::HistoryEntry(stale))
        )
        .is_empty()
    );
    assert_eq!(state.repos[0].navigation.history_entry(), Some(live));
    assert_eq!(
        state.nav_result,
        result(1, NavigationOutcome::Declined, visits)
    );
    dispatch(&mut state, Msg::CloseRepo { repo_id: A });
    assert!(
        dispatch(
            &mut state,
            restore(A, lifetime, 2, NavigationTarget::HistoryRoot)
        )
        .is_empty()
    );
    assert_eq!(
        state.nav_result,
        result(2, NavigationOutcome::Declined, visits)
    );

    let mut replacement = tabs().repos.remove(0);
    let snapshot = snapshot_with_commit(Some(CommitId("replacement".into())));
    replacement.navigation.main_history.record(snapshot);
    let replacement_id = replacement.navigation.history_entry().unwrap();
    assert_ne!(replacement.lifetime(), lifetime);
    state.repos.push(replacement);
    for target in [
        NavigationTarget::HistoryEntry(replacement_id),
        NavigationTarget::HistoryRoot,
        NavigationTarget::KeepHistory,
    ] {
        assert!(dispatch(&mut state, restore(A, lifetime, 3, target)).is_empty());
        assert_eq!(
            state.nav_result,
            result(3, NavigationOutcome::Declined, visits)
        );
        assert_eq!(state.active_repo, Some(B));
        assert_eq!(
            state.repos[0].navigation.history_entry(),
            Some(active_entry)
        );
        assert_eq!(state.repos[0].load_epoch, epoch);
    }
}

#[test]
fn unavailable_worktree_entries_decline_before_switching_or_moving_the_cursor() {
    use crate::model::{BareModeConversionState, ComparisonSource, RangeSelection};
    use gitcomet_core::domain::RepositoryMode;
    for (mode, conversion) in [
        (RepositoryMode::Bare, BareModeConversionState::Idle),
        (
            RepositoryMode::WorkingTree,
            BareModeConversionState::Converting,
        ),
        (
            RepositoryMode::WorkingTree,
            BareModeConversionState::Reopening,
        ),
    ] {
        let mut state = tabs();
        let repo = &mut state.repos[1];
        let lifetime = repo.lifetime();
        repo.repository_mode = Some(mode);
        repo.bare_mode_conversion = conversion;
        let base = CommitId("base".into());
        let record = |repo: &mut RepoState, diff, range| {
            repo.navigation
                .main_history
                .record(crate::model::MainViewSnapshot {
                    diff_target: diff,
                    range_selection: range,
                    ..Default::default()
                });
            NavigationTarget::HistoryEntry(repo.navigation.history_entry().unwrap())
        };
        let blocked = [
            record(
                repo,
                Some(DiffTarget::working_tree("live".into(), DiffArea::Unstaged)),
                None,
            ),
            record(
                repo,
                Some(DiffTarget::commit_range(base.clone(), None, None)),
                None,
            ),
            record(
                repo,
                None,
                Some(RangeSelection {
                    from: base.clone(),
                    to: None,
                    from_label: "base".into(),
                    to_label: "working tree".into(),
                    options: Default::default(),
                    base: None,
                    source: ComparisonSource::Explicit,
                }),
            ),
        ];
        let historical = record(
            repo,
            Some(DiffTarget::commit(base, "historical".into())),
            None,
        );
        let cursor = repo.navigation.history_entry();
        let before = repo.main_view_snapshot();
        let epoch = state.repos[0].load_epoch;
        for target in blocked {
            assert!(!target.available_in(&state.repos[1]));
            assert!(dispatch(&mut state, restore(B, lifetime, 8, target)).is_empty());
            assert_eq!(state.active_repo, Some(A));
            assert_eq!(state.repos[0].load_epoch, epoch);
            assert_eq!(state.repos[1].navigation.history_entry(), cursor);
            assert_eq!(state.repos[1].main_view_snapshot(), before);
            assert!(state.repos[1].feedback.last_error.is_none());
            assert_eq!(state.nav_result, result(8, NavigationOutcome::Declined, 0));
        }
        assert!(historical.available_in(&state.repos[1]));
        dispatch(&mut state, restore(B, lifetime, 9, historical));
        assert_eq!(state.nav_result, result(9, NavigationOutcome::Applied, 0));
        assert_eq!(state.active_repo, Some(B));
    }
}

#[test]
fn keep_history_activates_without_replaying_the_cursor_or_resetting_the_file_view() {
    let mut state = tabs();
    let lifetime = state.repos[0].lifetime();
    let older = select(&mut state, "older");
    select(&mut state, "left");
    dispatch(
        &mut state,
        Msg::OpenFileContent {
            repo_id: A,
            source: gitcomet_core::domain::FileSource::Commit(CommitId("left".into())),
            path: "left.rs".into(),
        },
    );
    dispatch(&mut state, Msg::SetActiveRepo { repo_id: B });
    let a = &mut state.repos[0];
    a.navigation.main_history.seek(older).unwrap();
    let shown = a.main_view_snapshot();
    let selection_rev = a.history_state.selected_commit_rev;
    let target_rev = a.diff_state.diff_target_rev;
    let file = a.navigation.view_history.current_id();
    let visits = state.nav_visit_seq;
    assert!(shown.content_preview && shown.diff_target.is_some());
    assert_ne!(a.navigation.main_history.current(), Some(&shown));
    dispatch(
        &mut state,
        restore(A, lifetime, 8, NavigationTarget::KeepHistory),
    );
    assert_eq!(state.active_repo, Some(A));
    assert_eq!(
        state.nav_result,
        result(8, NavigationOutcome::Applied, visits)
    );
    let a = &state.repos[0];
    assert_eq!(a.main_view_snapshot(), shown);
    assert_eq!(a.history_state.selected_commit_rev, selection_rev);
    assert_eq!(a.diff_state.diff_target_rev, target_rev);
    assert_eq!(a.navigation.history_entry(), Some(older));
    assert_eq!(a.navigation.view_history.current_id(), file);
    assert_eq!(state.nav_visit_seq, visits);
}

#[test]
fn rollback_requires_its_applied_request_an_unchanged_visit_sequence_and_a_live_origin() {
    let mut state = tabs();
    let (a, b) = (state.repos[0].lifetime(), state.repos[1].lifetime());
    let origin = select(&mut state, "origin");
    let rollback = |request| {
        Msg::Navigation(NavigationMsg::Cancel {
            request: NavRequestId(request),
            origin: Some((A, a, NavigationTarget::HistoryEntry(origin))),
        })
    };
    dispatch(&mut state, restore(B, b, 7, NavigationTarget::KeepHistory));
    dispatch(&mut state, rollback(7));
    assert_eq!(state.active_repo, Some(A));
    assert_eq!(state.repos[0].navigation.history_entry(), Some(origin));
    assert_eq!(state.nav_result, result(7, NavigationOutcome::Declined, 1));
    assert_eq!(state.nav_visit_seq, 1);
    assert!(dispatch(&mut state, rollback(7)).is_empty());

    dispatch(&mut state, restore(B, b, 8, NavigationTarget::HistoryRoot));
    let newer = select(&mut state, "newer visit");
    assert!(state.nav_publication.is_none());
    assert!(dispatch(&mut state, rollback(8)).is_empty());
    assert_eq!(state.nav_result, result(8, NavigationOutcome::Applied, 1));
    assert_eq!(state.repos[1].navigation.history_entry(), Some(newer));
    dispatch(
        &mut state,
        restore(B, b, 9, NavigationTarget::HistoryEntry(newer)),
    );
    assert!(dispatch(&mut state, rollback(8)).is_empty());
    assert_eq!(state.nav_result, result(9, NavigationOutcome::Applied, 2));
    assert!(state.nav_publication.is_some());
    dispatch(&mut state, Msg::ReloadRepo { repo_id: A });
    assert!(dispatch(&mut state, rollback(9)).is_empty());
    assert_eq!(state.active_repo, Some(B));
    assert_eq!(state.nav_result, result(9, NavigationOutcome::Applied, 2));
    assert!(state.nav_publication.is_none());
}

#[test]
fn known_removal_retires_live_preview_and_editor_ids_even_after_same_name_recreation() {
    use gitcomet_core::domain::FileSource;
    use gitcomet_core::filesystem::PathChange;
    for move_out in [false, true] {
        let directory = tempfile::tempdir().unwrap();
        let root = directory.path().join("repo");
        std::fs::create_dir(&root).unwrap();
        let mut state = tabs();
        state.repos[0].set_spec(RepoSpec {
            workdir: root.clone(),
        });
        let lifetime = state.repos[0].lifetime();
        let path = PathBuf::from("name.txt");
        let absolute = root.join(&path);
        std::fs::write(&absolute, "original").unwrap();
        let open = |source| Msg::OpenFileContent {
            repo_id: A,
            source,
            path: path.clone(),
        };
        let edit = || Msg::OpenFileEditor {
            repo_id: A,
            path: path.clone(),
        };
        let current = |state: &AppState| state.repos[0].navigation.history_entry().unwrap();
        dispatch(
            &mut state,
            open(FileSource::Commit(CommitId("immutable".into()))),
        );
        let historical = current(&state);
        dispatch(
            &mut state,
            Msg::SelectDiff {
                repo_id: A,
                target: DiffTarget::working_tree(path.clone(), DiffArea::Unstaged),
            },
        );
        let patch = current(&state);
        dispatch(&mut state, open(FileSource::WorkingDirectory));
        let preview = current(&state);
        dispatch(&mut state, edit());
        let editor = current(&state);
        let forward = if move_out {
            dispatch(
                &mut state,
                open(FileSource::Commit(CommitId("elsewhere".into()))),
            );
            let forward = current(&state);
            dispatch(
                &mut state,
                restore(A, lifetime, 2, NavigationTarget::HistoryEntry(editor)),
            );
            Some(forward)
        } else {
            None
        };
        let moved_to = move_out.then(|| directory.path().join("moved"));
        if let Some(to) = &moved_to {
            std::fs::rename(&absolute, to).unwrap();
        } else {
            std::fs::remove_file(&absolute).unwrap();
        }
        let visit = state.nav_visit_seq;
        dispatch(
            &mut state,
            Msg::FilesystemPathsChanged {
                operation: gitcomet_core::filesystem::OperationId::allocate(),
                journal: None,
                changes: vec![PathChange {
                    old: Some(absolute.clone()),
                    new: moved_to,
                }],
            },
        );
        assert_eq!(current(&state), editor);
        assert!(state.repos[0].diff_state.edit_mode);
        assert_eq!(state.nav_visit_seq, visit);
        if let Some(id) = forward {
            assert!(state.repos[0].navigation.main_history.can_forward());
            assert!(NavigationTarget::HistoryEntry(id).available_in(&state.repos[0]));
        }
        std::fs::write(&absolute, "replacement").unwrap();
        dispatch(
            &mut state,
            Msg::FilesystemPathsChanged {
                operation: gitcomet_core::filesystem::OperationId::allocate(),
                journal: None,
                changes: vec![PathChange {
                    old: None,
                    new: Some(absolute),
                }],
            },
        );
        for id in [preview, editor] {
            let target = NavigationTarget::HistoryEntry(id);
            assert!(!target.available_in(&state.repos[0]));
            assert!(dispatch(&mut state, restore(A, lifetime, 3, target)).is_empty());
            assert_eq!(
                state.nav_result,
                result(3, NavigationOutcome::Declined, visit)
            );
        }
        dispatch(&mut state, edit());
        let replacement = current(&state);
        assert_ne!(replacement, editor);
        assert_eq!(state.nav_visit_seq, visit + 1);
        for id in [historical, patch, replacement] {
            let target = NavigationTarget::HistoryEntry(id);
            assert!(target.available_in(&state.repos[0]));
            dispatch(&mut state, restore(A, lifetime, 4, target));
            assert_eq!(
                state.nav_result,
                result(4, NavigationOutcome::Applied, visit + 1)
            );
            assert_eq!(current(&state), id);
        }
        assert!(state.repos[0].navigation.main_history.get(editor).is_none());
    }
}

#[test]
fn undoing_a_move_out_of_the_repository_brings_back_the_visits_it_retired() {
    use gitcomet_core::domain::FileSource;
    use gitcomet_core::filesystem::{Filesystem, Operation, Request, TransferIntent};
    let directory = tempfile::tempdir().unwrap();
    let base = canonicalize_or_original(directory.path().to_path_buf());
    let root = base.join("repo");
    let outside = base.join("outside");
    std::fs::create_dir(&root).unwrap();
    std::fs::create_dir(&outside).unwrap();
    let mut state = tabs();
    state.repos[0].set_spec(RepoSpec {
        workdir: root.clone(),
    });
    let lifetime = state.repos[0].lifetime();
    let absolute = root.join("a.rs");
    std::fs::write(&absolute, "contents").unwrap();
    std::fs::write(root.join("b.rs"), "other").unwrap();
    let open = |path: &str| Msg::OpenFileContent {
        repo_id: A,
        source: FileSource::WorkingDirectory,
        path: path.into(),
    };
    dispatch(&mut state, open("a.rs"));
    let visit = state.repos[0].navigation.history_entry().unwrap();
    let file = state.repos[0].navigation.view_history.current_id().unwrap();
    dispatch(&mut state, open("b.rs"));
    let available = |state: &AppState| {
        let repo = &state.repos[0];
        (
            NavigationTarget::HistoryEntry(visit).available_in(repo),
            repo.navigation.view_history.get(file).is_some(),
        )
    };
    let mut filesystem = Filesystem::default();
    let mut run = |state: &mut AppState, operation| {
        let result = filesystem.execute(Request::new(operation), |_| {});
        assert!(result.succeeded(), "{:#?}", result.items);
        dispatch(state, Msg::FilesystemFinished(result));
    };
    run(
        &mut state,
        Operation::Transfer {
            sources: vec![absolute.clone()],
            destination: outside,
            intent: TransferIntent::Move,
        },
    );
    assert_eq!(available(&state), (false, false));
    run(&mut state, Operation::Undo);
    assert_eq!(std::fs::read_to_string(&absolute).unwrap(), "contents");
    assert_eq!(available(&state), (true, true));
    dispatch(
        &mut state,
        restore(A, lifetime, 1, NavigationTarget::HistoryEntry(visit)),
    );
    assert_eq!(
        state.repos[0].diff_state.diff_target,
        Some(DiffTarget::working_tree("a.rs".into(), DiffArea::Unstaged))
    );
    run(&mut state, Operation::Redo);
    assert_eq!(available(&state), (false, false));
}

#[test]
fn undoing_a_trash_brings_back_its_visits_but_a_file_created_in_its_place_does_not() {
    use gitcomet_core::domain::FileSource;
    use gitcomet_core::filesystem::{JournalMove, OperationId, PathChange};
    let directory = tempfile::tempdir().unwrap();
    let root = directory.path().to_path_buf();
    let mut state = tabs();
    state.repos[0].set_spec(RepoSpec {
        workdir: root.clone(),
    });
    let absolute = root.join("a.rs");
    std::fs::write(&absolute, "contents").unwrap();
    std::fs::write(root.join("b.rs"), "other").unwrap();
    let open = |path: &str| Msg::OpenFileContent {
        repo_id: A,
        source: FileSource::WorkingDirectory,
        path: path.into(),
    };
    dispatch(&mut state, open("a.rs"));
    let visit = state.repos[0].navigation.history_entry().unwrap();
    let file = state.repos[0].navigation.view_history.current_id().unwrap();
    dispatch(&mut state, open("b.rs"));
    let available = |state: &AppState| {
        let repo = &state.repos[0];
        (
            NavigationTarget::HistoryEntry(visit).available_in(repo),
            repo.navigation.view_history.get(file).is_some(),
        )
    };
    let (trash, create) = (OperationId::allocate(), OperationId::allocate());
    let removed = (Some(absolute.clone()), None);
    let returned = (None, Some(absolute.clone()));
    for (journal, (old, new), expected) in [
        (JournalMove::Applied(trash), removed.clone(), false),
        (JournalMove::Applied(create), returned.clone(), false),
        (JournalMove::Undone(create), removed, false),
        (JournalMove::Undone(trash), returned, true),
    ] {
        dispatch(
            &mut state,
            Msg::FilesystemPathsChanged {
                operation: OperationId::allocate(),
                changes: vec![PathChange { old, new }],
                journal: Some(journal),
            },
        );
        assert_eq!(available(&state), (expected, expected), "after {journal:?}");
    }
    let history = &state.repos[0].navigation;
    assert_eq!(
        history.main_history.peek_step(ViewNavDir::Back),
        history.main_history.get(visit)
    );
    assert!(history.view_history.can_back());
}

#[test]
fn undoing_a_merge_of_a_folder_out_of_the_repository_brings_back_its_files_visits() {
    use gitcomet_core::domain::FileSource;
    use gitcomet_core::filesystem::{
        ConflictChoice, ConflictResolution, DiskVersion, Filesystem, Operation, Request,
        TransferIntent,
    };
    let directory = tempfile::tempdir().unwrap();
    let base = canonicalize_or_original(directory.path().to_path_buf());
    let root = base.join("repo");
    let outside = base.join("outside");
    let folder = root.join("d");
    std::fs::create_dir_all(&folder).unwrap();
    std::fs::create_dir_all(outside.join("d")).unwrap();
    std::fs::write(folder.join("a.rs"), "contents").unwrap();
    std::fs::write(root.join("b.rs"), "other").unwrap();
    let mut state = tabs();
    state.repos[0].set_spec(RepoSpec {
        workdir: root.clone(),
    });
    let open = |path: &str| Msg::OpenFileContent {
        repo_id: A,
        source: FileSource::WorkingDirectory,
        path: path.into(),
    };
    dispatch(&mut state, open("d/a.rs"));
    let visit = state.repos[0].navigation.history_entry().unwrap();
    let file = state.repos[0].navigation.view_history.current_id().unwrap();
    dispatch(&mut state, open("b.rs"));
    let available = |state: &AppState| {
        let repo = &state.repos[0];
        (
            NavigationTarget::HistoryEntry(visit).available_in(repo),
            repo.navigation.view_history.get(file).is_some(),
        )
    };
    let mut merge = Request::new(Operation::Transfer {
        sources: vec![folder.clone()],
        destination: outside.clone(),
        intent: TransferIntent::Move,
    });
    merge.resolutions.insert(
        outside.join("d"),
        ConflictResolution {
            expected: DiskVersion::read(&outside.join("d")).unwrap(),
            choice: ConflictChoice::Merge,
        },
    );
    let mut filesystem = Filesystem::default();
    for request in [merge, Request::new(Operation::Undo)] {
        let result = filesystem.execute(request, |_| {});
        assert!(result.succeeded(), "{:#?}", result.items);
        dispatch(&mut state, Msg::FilesystemFinished(result));
    }
    assert_eq!(
        std::fs::read_to_string(folder.join("a.rs")).unwrap(),
        "contents"
    );
    assert_eq!(available(&state), (true, true));
}

#[test]
fn undoing_a_trash_brings_back_only_the_visits_of_the_files_it_restores() {
    use gitcomet_core::domain::FileSource;
    use gitcomet_core::filesystem::{JournalMove, OperationId, PathChange};
    let directory = tempfile::tempdir().unwrap();
    let root = directory.path().to_path_buf();
    let mut state = tabs();
    state.repos[0].set_spec(RepoSpec {
        workdir: root.clone(),
    });
    for name in ["kept.rs", "restored.rs", "other.rs"] {
        std::fs::write(root.join(name), name).unwrap();
    }
    let mut visits = Vec::new();
    for name in ["kept.rs", "restored.rs", "other.rs"] {
        dispatch(
            &mut state,
            Msg::OpenFileContent {
                repo_id: A,
                source: FileSource::WorkingDirectory,
                path: name.into(),
            },
        );
        visits.push(state.repos[0].navigation.history_entry().unwrap());
    }
    let available = |state: &AppState, visit| {
        NavigationTarget::HistoryEntry(visit).available_in(&state.repos[0])
    };
    let trash = OperationId::allocate();
    let notify = |journal, changes| Msg::FilesystemPathsChanged {
        operation: OperationId::allocate(),
        changes,
        journal: Some(journal),
    };
    let removed = |name: &str| PathChange {
        old: Some(root.join(name)),
        new: None,
    };
    dispatch(
        &mut state,
        notify(
            JournalMove::Applied(trash),
            vec![removed("kept.rs"), removed("restored.rs")],
        ),
    );
    dispatch(
        &mut state,
        notify(
            JournalMove::Undone(trash),
            vec![PathChange {
                old: None,
                new: Some(root.join("restored.rs")),
            }],
        ),
    );
    assert!(!available(&state, visits[0]), "kept.rs did not come back");
    assert!(available(&state, visits[1]));
}

#[test]
fn exact_replay_follows_a_known_live_rename_and_opens_a_deleted_historical_file() {
    let directory = tempfile::tempdir().unwrap();
    let mut state = tabs();
    let spec = RepoSpec {
        workdir: directory.path().into(),
    };
    state.repos[0].set_spec(spec);
    let lifetime = state.repos[0].lifetime();
    let old = PathBuf::from("old.txt");
    let new = PathBuf::from("new.txt");
    let from = directory.path().join(&old);
    let to = directory.path().join(&new);
    std::fs::write(&from, "contents").unwrap();
    let revision = CommitId("deletion".into());
    select(&mut state, revision.as_ref());
    state.repos[0].set_commit_details(Loadable::Ready(Arc::new(CommitDetails {
        id: revision.clone(),
        message: String::new(),
        author_name: String::new(),
        author_email: String::new(),
        authored_at_unix: 0,
        committed_at: String::new(),
        committed_at_unix: 0,
        parent_ids: Vec::new(),
        files: vec![CommitFileChange::new(old.clone(), FileStatusKind::Deleted)],
    })));
    let historical = DiffTarget::commit(revision, old.clone());
    dispatch(
        &mut state,
        Msg::SelectDiff {
            repo_id: A,
            target: historical.clone(),
        },
    );
    let history_id = state.repos[0].navigation.history_entry().unwrap();
    dispatch(
        &mut state,
        Msg::OpenFileContent {
            repo_id: A,
            source: gitcomet_core::domain::FileSource::WorkingDirectory,
            path: old,
        },
    );
    let live_id = state.repos[0].navigation.history_entry().unwrap();
    let visits = state.nav_visit_seq;
    std::fs::rename(&from, &to).unwrap();
    dispatch(
        &mut state,
        Msg::FilesystemPathsChanged {
            operation: gitcomet_core::filesystem::OperationId::allocate(),
            journal: None,
            changes: vec![gitcomet_core::filesystem::PathChange {
                old: Some(from),
                new: Some(to.clone()),
            }],
        },
    );
    let moved = DiffTarget::working_tree(new, DiffArea::Unstaged);
    assert_eq!(state.repos[0].navigation.history_entry(), Some(live_id));
    assert_eq!(state.repos[0].diff_state.diff_target.as_ref(), Some(&moved));
    assert_eq!(state.nav_visit_seq, visits);
    dispatch(&mut state, Msg::SetActiveRepo { repo_id: B });
    dispatch(
        &mut state,
        restore(A, lifetime, 4, NavigationTarget::HistoryEntry(live_id)),
    );
    assert_eq!(state.repos[0].diff_state.diff_target.as_ref(), Some(&moved));
    assert!(state.repos[0].diff_state.content_preview);

    std::fs::remove_file(&to).unwrap();
    dispatch(
        &mut state,
        Msg::FilesystemPathsChanged {
            operation: gitcomet_core::filesystem::OperationId::allocate(),
            journal: None,
            changes: vec![gitcomet_core::filesystem::PathChange {
                old: Some(to),
                new: None,
            }],
        },
    );
    dispatch(&mut state, Msg::SetActiveRepo { repo_id: B });
    let effects = dispatch(
        &mut state,
        restore(A, lifetime, 5, NavigationTarget::HistoryEntry(history_id)),
    );
    assert_eq!(
        state.nav_result,
        result(5, NavigationOutcome::Applied, visits + 2)
    );
    assert_eq!(
        state.repos[0].diff_state.diff_target.as_ref(),
        Some(&historical)
    );
    assert_eq!(state.repos[0].navigation.history_entry(), Some(history_id));
    assert!(effects.iter().any(|effect| matches!(
        effect,
        Effect::LoadSelectedDiff {
            repo_id: A,
            preview_text_side: Some(gitcomet_core::domain::DiffPreviewTextSide::Old),
            ..
        }
    )));
}

fn reload_log(state: &mut AppState, ids: &[&str]) {
    let repo = &mut state.repos[0];
    repo.loads_in_flight.clear();
    let seq = repo
        .loads_in_flight
        .request_log(crate::model::PendingLogLoad {
            walk: LogScope::CurrentBranch.into(),
            author: None,
            focus: Default::default(),
            limit: 200,
            cursor: None,
        })
        .unwrap();
    let commits = ids
        .iter()
        .map(|id| Commit {
            id: CommitId((*id).into()),
            parent_ids: gitcomet_core::domain::CommitParentIds::new(),
            summary: "s".into(),
            author: "a".into(),
            time: SystemTime::UNIX_EPOCH,
        })
        .collect();
    dispatch(
        state,
        Msg::Internal(crate::msg::InternalMsg::LogLoaded {
            repo_id: A,
            seq,
            scope: LogScope::CurrentBranch,
            cursor: None,
            result: Ok(Arc::new(LogPage {
                commits,
                next_cursor: None,
            })
            .into()),
        }),
    );
}

fn enter_a_without_restoring(state: &mut AppState, by_window: bool) {
    let lifetime = state.repos[0].lifetime();
    dispatch(state, Msg::SetActiveRepo { repo_id: B });
    let enter = if by_window {
        NavigationMsg::WindowVisit {
            input: NavInputId(1),
            repo_id: A,
            lifetime,
        }
        .into()
    } else {
        restore(A, lifetime, 1, NavigationTarget::KeepHistory)
    };
    dispatch(state, enter);
    assert_eq!(state.active_repo, Some(A));
}

#[test]
fn entering_a_tab_without_a_restore_lets_a_reload_drop_vanished_selected_commits() {
    for by_window in [false, true] {
        let mut state = tabs();
        reload_log(&mut state, &["kept", "gone"]);
        select(&mut state, "kept");
        dispatch(
            &mut state,
            Msg::SelectCommitMulti {
                request_id: None,
                repo_id: A,
                commit_id: CommitId("gone".into()),
                mode: crate::msg::CommitSelectMode::Toggle,
                clicked_index: None,
                visible_order: None,
            },
        );
        assert_eq!(
            state.repos[0].history_state.multi_selection.commits.len(),
            2
        );
        enter_a_without_restoring(&mut state, by_window);
        reload_log(&mut state, &["kept"]);
        assert_eq!(
            *state.repos[0].history_state.multi_selection.commits,
            vec![CommitId("kept".into())],
            "entered by window visit: {by_window}"
        );
    }
}

#[test]
fn entering_a_tab_without_a_restore_keeps_the_preview_following_the_browse_point() {
    use gitcomet_core::domain::{FileEntry, FileEntryKind, FileSource};
    for by_window in [false, true] {
        let mut state = tabs();
        state.sidebar_mode = crate::model::SidebarMode::Files;
        state.file_browser_settings.follow_selected_commit = true;
        state.repos[0].file_browser.set_active(true);
        select(&mut state, "first");
        let path = PathBuf::from("one.rs");
        dispatch(
            &mut state,
            Msg::OpenFileContent {
                repo_id: A,
                source: FileSource::Commit(CommitId("first".into())),
                path: path.clone(),
            },
        );
        select(&mut state, "second");
        let second = FileSource::Commit(CommitId("second".into()));
        assert_eq!(state.repos[0].file_browser.source, second);
        enter_a_without_restoring(&mut state, by_window);
        dispatch(
            &mut state,
            Msg::Internal(crate::msg::InternalMsg::FileBrowserLoaded {
                cancellation: None,
                repo_id: A,
                source: second,
                result: Ok(vec![FileEntry {
                    name: "one.rs".into(),
                    path: Arc::new(path.clone()),
                    kind: FileEntryKind::File,
                    depth: 0,
                    ignored: false,
                }]),
            }),
        );
        assert_eq!(
            state.repos[0].diff_state.diff_target,
            Some(DiffTarget::commit(CommitId("second".into()), path)),
            "entered by window visit: {by_window}"
        );
    }
}

#[test]
fn a_restore_naming_a_step_rewritten_in_place_since_lands_on_the_rewrite() {
    let mut state = tabs();
    let lifetime = state.repos[0].lifetime();
    let named = select(&mut state, "first");
    dispatch(
        &mut state,
        Msg::SelectCommitMulti {
            request_id: None,
            repo_id: A,
            commit_id: CommitId("second".into()),
            mode: crate::msg::CommitSelectMode::Toggle,
            clicked_index: None,
            visible_order: None,
        },
    );
    let rewrite = state.repos[0].navigation.history_entry().unwrap();
    assert_ne!(rewrite, named, "the toggle rewrites the step in place");
    select(&mut state, "third");

    dispatch(
        &mut state,
        restore(A, lifetime, 1, NavigationTarget::HistoryEntry(named)),
    );
    assert_eq!(
        state.nav_result.map(|result| result.outcome),
        Some(NavigationOutcome::Applied)
    );
    assert_eq!(state.repos[0].navigation.history_entry(), Some(rewrite));
}

#[test]
fn an_exact_restore_of_a_listed_commit_lets_a_reload_drop_it_once_it_vanishes() {
    let mut state = tabs();
    let lifetime = state.repos[0].lifetime();
    reload_log(&mut state, &["old", "new"]);
    let entry = select(&mut state, "old");
    select(&mut state, "new");
    dispatch(
        &mut state,
        restore(A, lifetime, 1, NavigationTarget::HistoryEntry(entry)),
    );
    assert_eq!(
        state.repos[0].history_state.selected_commit,
        Some(CommitId("old".into()))
    );
    reload_log(&mut state, &["new"]);
    let history = &state.repos[0].history_state;
    assert!(history.multi_selection.commits.is_empty());
    assert_eq!(history.selected_commit, None);
}

#[test]
fn an_exact_restore_beyond_the_loaded_page_survives_reloads_until_one_lists_it() {
    let mut state = tabs();
    let lifetime = state.repos[0].lifetime();
    reload_log(&mut state, &["tip", "deep"]);
    let entry = select(&mut state, "deep");
    select(&mut state, "tip");
    reload_log(&mut state, &["tip"]);
    dispatch(
        &mut state,
        restore(A, lifetime, 1, NavigationTarget::HistoryEntry(entry)),
    );
    let deep = Some(CommitId("deep".into()));
    reload_log(&mut state, &["tip"]);
    assert_eq!(state.repos[0].history_state.selected_commit, deep);
    reload_log(&mut state, &["tip", "deep"]);
    assert_eq!(state.repos[0].history_state.selected_commit, deep);
    reload_log(&mut state, &["tip"]);
    assert_eq!(state.repos[0].history_state.selected_commit, None);
}
